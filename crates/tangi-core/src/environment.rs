//! Explicit package-scoped runtime environments. TypeScript configuration never grants globals.
use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

use globset::Glob;
use serde_json::{Map, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Runtime {
    Es,
    Browser,
    Node,
    Bun,
    Worker,
}

impl Runtime {
    pub const ALL: [Self; 5] = [Self::Es, Self::Browser, Self::Node, Self::Bun, Self::Worker];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Es => "es",
            Self::Browser => "browser",
            Self::Node => "node",
            Self::Bun => "bun",
            Self::Worker => "worker",
        }
    }
    fn parse(value: &Value) -> Result<Self, String> {
        use crate::suggestions::{Spelling, spelling};

        if let Some(name) = value.as_str() {
            if let Some(runtime) = Self::ALL.into_iter().find(|r| r.as_str() == name) {
                return Ok(runtime);
            }
            if let Spelling::Unique(correct) =
                spelling(name, Self::ALL.into_iter().map(Self::as_str))
            {
                return Err(format!(
                    "unknown runtime {name:?}; did you mean \"{correct}\"?"
                ));
            }
        }
        Err(format!(
            "runtime must be one of {}",
            Self::ALL.map(Self::as_str).join(", ")
        ))
    }
}

#[derive(Clone, Debug)]
pub struct Environment {
    pub name: String,
    pub runtime: Runtime,
    pub types: Vec<String>,
    pub conditions: Vec<String>,
    pub files: Vec<String>,
}

impl Environment {
    pub fn effective_conditions(&self) -> Vec<String> {
        let defaults: &[&str] = match self.runtime {
            Runtime::Es => &["import", "default"],
            Runtime::Browser | Runtime::Worker => &["browser", "import", "default"],
            Runtime::Node => &["node", "import", "default"],
            Runtime::Bun => &["bun", "node", "import", "default"],
        };
        let mut conditions: Vec<String> = defaults.iter().map(|s| (*s).into()).collect();
        for condition in &self.conditions {
            if !conditions.contains(condition) {
                conditions.push(condition.clone());
            }
        }
        conditions
    }
}

#[derive(Clone, Debug)]
pub struct Config {
    pub root: PathBuf,
    pub path: PathBuf,
    pub environments: Vec<Environment>,
    pub lints: crate::lint::Policy,
    matchers: Vec<globset::GlobSet>,
}

/// The rule that selected the active environments, shared by CLI and editor explanations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SelectionReason<'a> {
    Suffix(&'a str),
    Include(Vec<&'a str>),
    Shared,
    Single,
}

impl std::fmt::Display for SelectionReason<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Suffix(name) => write!(f, "suffix .{name}"),
            Self::Include(patterns) => write!(f, "include glob(s): {}", patterns.join(", ")),
            Self::Shared => f.write_str("shared (no suffix or include rule)"),
            Self::Single => f.write_str("single environment (no suffix or include rule)"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Selection<'a> {
    pub environments: Vec<&'a Environment>,
    pub reason: SelectionReason<'a>,
}

/// Resolve an absolute lexical path, normalizing Windows verbatim prefixes.
pub fn absolute(path: &Path) -> PathBuf {
    let path = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(path)
    };
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            // Windows canonicalizes the project root to a verbatim path, but
            // editor buffers and CLI inputs may use the ordinary drive form.
            #[cfg(windows)]
            Component::Prefix(prefix) => match prefix.kind() {
                std::path::Prefix::VerbatimDisk(drive) => {
                    result.push(format!("{}:", char::from(drive)));
                }
                std::path::Prefix::VerbatimUNC(server, share) => {
                    let mut unc = std::ffi::OsString::from(r"\\");
                    unc.push(server);
                    unc.push(r"\");
                    unc.push(share);
                    result.push(unc);
                }
                _ => result.push(prefix.as_os_str()),
            },
            Component::CurDir => {}
            Component::ParentDir => {
                result.pop();
            }
            other => result.push(other.as_os_str()),
        }
    }
    result
}

pub fn is_config_file(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name == "tangi.config.tg")
}

/// Both names remain discovery inputs, but only the native file is loaded.
pub fn precedence_warning(path: &Path) -> Option<String> {
    if !is_config_file(path) {
        return None;
    }
    let jsonc = path.with_file_name("tangi.jsonc");
    jsonc.is_file().then(|| {
        format!(
            "using {}; ignoring {} as the project configuration",
            path.display(),
            jsonc.display()
        )
    })
}

fn discover(dir: &Path, inputs: &mut BTreeSet<PathBuf>) -> Option<PathBuf> {
    let mut current = absolute(if dir.is_file() {
        dir.parent().unwrap_or(dir)
    } else {
        dir
    });
    loop {
        let config = current.join("tangi.jsonc");
        let special = current.join("tangi.config.tg");
        inputs.insert(config.clone());
        inputs.insert(special.clone());
        let manifest = current.join("package.json");
        inputs.insert(manifest.clone());
        if special.is_file() {
            return Some(special);
        }
        if config.is_file() {
            return Some(config);
        }
        if manifest.is_file() || !current.pop() {
            return None;
        }
    }
}

fn strings(value: Option<&Value>, field: &str) -> Result<Vec<String>, String> {
    match value {
        None => Ok(Vec::new()),
        Some(Value::Array(values)) => values
            .iter()
            .map(|value| {
                value
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .ok_or_else(|| format!("{field} must contain nonempty strings"))
            })
            .collect(),
        _ => Err(format!("{field} must be an array of strings")),
    }
}

fn normalize_types(
    object: &mut Map<String, Value>,
    base: &Path,
    inputs: &mut BTreeSet<PathBuf>,
) -> Result<(), String> {
    if let Some(value) = object.get_mut("types") {
        let values = strings(Some(value), "types")?;
        let mut normalized = Vec::new();
        for entry in values {
            if entry.starts_with("./") || entry.starts_with("../") {
                if entry.contains('\\') {
                    return Err(format!(
                        "local declaration {entry:?} must use / path separators"
                    ));
                }
                if !entry.ends_with(".d.ts") {
                    return Err(format!(
                        "local type declaration {entry:?} must end in .d.ts"
                    ));
                }
                let path = absolute(&base.join(&entry));
                inputs.insert(path.clone());
                normalized.push(Value::String(path.to_string_lossy().into_owned()));
            } else {
                let package = entry.strip_prefix('@').unwrap_or(&entry);
                let valid_parts = package.split('/').all(|part| {
                    !part.is_empty()
                        && part
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
                });
                if !valid_parts
                    || entry.starts_with('.')
                    || entry.contains("..")
                    || entry.ends_with(".d.ts")
                    || entry.split('/').count() != if entry.starts_with('@') { 2 } else { 1 }
                {
                    return Err(format!(
                        "type {entry:?} must be a declaration package name or an explicit relative .d.ts path"
                    ));
                }
                normalized.push(Value::String(entry));
            }
        }
        *value = Value::Array(normalized);
    }
    Ok(())
}

fn merge(base: &mut Map<String, Value>, child: Map<String, Value>) {
    for (key, value) in child {
        if key == "lints"
            && let (Some(Value::Object(old)), Value::Object(new)) = (base.get_mut(&key), &value)
        {
            old.extend(new.clone());
            continue;
        }
        if key == "environments"
            && let (Some(Value::Object(old)), Value::Object(new)) = (base.get_mut(&key), &value)
        {
            for (name, env) in new {
                if let Value::Object(next) = env {
                    match old.get_mut(name) {
                        Some(Value::Object(previous)) => {
                            previous.extend(next.clone());
                        }
                        Some(previous @ Value::String(_)) => {
                            let mut expanded = Map::new();
                            expanded.insert("runtime".into(), previous.clone());
                            expanded.extend(next.clone());
                            *previous = Value::Object(expanded);
                        }
                        _ => {
                            old.insert(name.clone(), env.clone());
                        }
                    }
                } else {
                    old.insert(name.clone(), env.clone());
                }
            }
            continue;
        }
        base.insert(key, value);
    }
}

// serde_json's Value normally silently accepts duplicate keys, hiding configuration mistakes.
struct UniqueValue(Value);
impl<'de> serde::Deserialize<'de> for UniqueValue {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = UniqueValue;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a JSON value without duplicate keys")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Self::Value, A::Error> {
                let mut values = Map::new();
                while let Some((key, UniqueValue(value))) =
                    map.next_entry::<String, UniqueValue>()?
                {
                    if values.insert(key.clone(), value).is_some() {
                        return Err(serde::de::Error::custom(format!(
                            "duplicate config key {key:?}"
                        )));
                    }
                }
                Ok(UniqueValue(Value::Object(values)))
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> Result<Self::Value, A::Error> {
                let mut values = Vec::new();
                while let Some(UniqueValue(value)) = seq.next_element()? {
                    values.push(value);
                }
                Ok(UniqueValue(Value::Array(values)))
            }
            fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<Self::Value, E> {
                Ok(UniqueValue(Value::String(value.into())))
            }
            fn visit_bool<E: serde::de::Error>(self, value: bool) -> Result<Self::Value, E> {
                Ok(UniqueValue(Value::Bool(value)))
            }
            fn visit_i64<E: serde::de::Error>(self, value: i64) -> Result<Self::Value, E> {
                Ok(UniqueValue(value.into()))
            }
            fn visit_u64<E: serde::de::Error>(self, value: u64) -> Result<Self::Value, E> {
                Ok(UniqueValue(value.into()))
            }
            fn visit_f64<E: serde::de::Error>(self, value: f64) -> Result<Self::Value, E> {
                Ok(UniqueValue(Value::from(value)))
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(UniqueValue(Value::Null))
            }
        }
        deserializer.deserialize_any(Visitor)
    }
}

fn static_config(source: &str) -> Result<Value, String> {
    use crate::parser::ast::{Arg, ConstBinding, Expr, ExprKind, ItemKind};
    use std::collections::BTreeMap;
    // A chain of references can double the expanded tree at each binding.
    // Charge copies before allocating, including strings and container nodes.
    fn value(
        expr: &Expr,
        locals: &BTreeMap<String, (Value, usize)>,
        budget: &mut usize,
    ) -> Result<Value, String> {
        let charge = match &expr.kind {
            ExprKind::String(text) => text.len(),
            ExprKind::Identifier(name) => {
                locals
                    .get(name)
                    .ok_or_else(|| format!("unknown static config constant {name:?}"))?
                    .1
            }
            ExprKind::Object(fields) => fields.iter().map(|(key, _)| key.len()).sum(),
            _ => 0,
        };
        *budget = budget
            .checked_sub(charge + size_of::<Value>())
            .ok_or("static configuration expands beyond 4 MiB")?;
        match &expr.kind {
            ExprKind::String(text) => Ok(Value::String(text.clone())),
            ExprKind::Identifier(name) => Ok(locals[name].0.clone()),
            ExprKind::Array(items) => items.iter().map(|item| value(item, locals, budget)).collect::<Result<Vec<_>, _>>().map(Value::Array),
            ExprKind::Object(fields) => {
                let mut object = Map::new();
                for (key, expr) in fields {
                    if object.insert(key.clone(), value(expr, locals, budget)?).is_some() {
                        return Err(format!("duplicate config key {key:?}"));
                    }
                }
                Ok(Value::Object(object))
            }
            _ => Err("config values must be static strings, arrays, records, or previously declared local constants".into()),
        }
    }
    let program = crate::parser::Parser::parse(source).map_err(|errors| {
        errors
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n")
    })?;
    let mut imported = false;
    let mut budget = 4 * 1024 * 1024;
    let mut locals = BTreeMap::new();
    let mut defined = BTreeSet::new();
    let mut exported = None;
    for item in program.items {
        match item.kind {
            ItemKind::Import(import) if !imported && locals.is_empty() && import.source == "tangi/config"
                && import.default_import.is_none() && import.for_specifiers.is_empty()
                && import.specifiers.len() == 1 && import.specifiers[0].name == "defineConfig"
                && import.specifiers[0].alias.is_none() => imported = true,
            ItemKind::Const(decl) if imported && exported.is_none() && !decl.exported && !decl.mutable && decl.type_ann.is_none() => {
                let ConstBinding::Name(name) = decl.binding else { return Err("config constants require simple names".into()); };
                if name == "defineConfig" || locals.contains_key(&name) { return Err(format!("duplicate config binding {name:?}")); }
                let before = budget;
                let result = if let ExprKind::Call { callee, type_args, args } = &decl.value.kind {
                    if !matches!(&callee.kind, ExprKind::Identifier(name) if name == "defineConfig") || !type_args.is_empty() {
                        return Err("only defineConfig({...}) calls are allowed in config".into());
                    }
                    let [Arg::Positional(argument)] = args.as_slice() else { return Err("defineConfig requires one static record".into()); };
                    let result = value(argument, &locals, &mut budget)?;
                    if !result.is_object() { return Err("defineConfig requires a static record".into()); }
                    defined.insert(name.clone());
                    result
                } else { value(&decl.value, &locals, &mut budget)? };
                locals.insert(name, (result, before - budget));
            }
            ItemKind::DefaultExport(export) if exported.is_none() && defined.contains(&export.name) => {
                exported = locals.remove(&export.name).map(|(value, _)| value);
            }
            _ => return Err("config requires import { defineConfig } from \"tangi/config\", static local constants, and export default of a defineConfig binding".into()),
        }
    }
    exported.ok_or_else(|| "config requires export default of a defineConfig binding".into())
}

fn parse_config(path: &Path, source: &str) -> Result<Value, String> {
    if is_config_file(path) {
        static_config(source)
    } else {
        serde_json::from_str::<UniqueValue>(&crate::resolve::strip_jsonc_comments(source))
            .map(|value| value.0)
            .map_err(|error| format!("invalid {}: {error}", path.display()))
    }
}

/// Validate editor-provided text, including relative JSONC inheritance.
pub fn validate_source(path: &Path, source: &str) -> Result<(), String> {
    let path = absolute(path);
    let mut inputs = BTreeSet::new();
    let identity = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
    let object = load_source(&path, source, &mut vec![identity], &mut inputs)?;
    Config::from_object(path, &object).map(|_| ())
}

fn load_file(
    path: &Path,
    stack: &mut Vec<PathBuf>,
    inputs: &mut BTreeSet<PathBuf>,
) -> Result<Map<String, Value>, String> {
    let path = absolute(path);
    let identity = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
    inputs.insert(path.clone());
    if stack.contains(&identity) {
        return Err(format!(
            "environment config inheritance cycle: {} -> {}",
            stack
                .iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join(" -> "),
            path.display()
        ));
    }
    stack.push(identity);
    let result = (|| {
        let text = std::fs::read_to_string(&path)
            .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
        load_source(&path, &text, stack, inputs)
    })();
    stack.pop();
    result.map_err(|error: String| format!("{}: {error}", path.display()))
}

fn load_source(
    path: &Path,
    text: &str,
    stack: &mut Vec<PathBuf>,
    inputs: &mut BTreeSet<PathBuf>,
) -> Result<Map<String, Value>, String> {
    let value = parse_config(path, text)?;
    let Value::Object(mut object) = value else {
        return Err("environment config must be an object".into());
    };
    for key in object.keys() {
        if ![
            "$schema",
            "extends",
            "runtime",
            "environments",
            "types",
            "conditions",
            "lints",
        ]
        .contains(&key.as_str())
        {
            return Err(format!("unknown environment config setting {key:?}"));
        }
    }
    let base = path.parent().unwrap();
    normalize_types(&mut object, base, inputs)?;
    if let Some(Value::Object(environments)) = object.get_mut("environments") {
        for env in environments.values_mut() {
            if let Value::Object(env) = env {
                normalize_types(env, base, inputs)?;
            }
        }
    }
    let mut inherited = Map::new();
    if let Some(extends) = object.remove("extends") {
        let extends = extends
            .as_str()
            .ok_or("extends must be an explicit relative .jsonc path")?;
        if !(extends.starts_with("./") || extends.starts_with("../"))
            || !extends.ends_with(".jsonc")
        {
            return Err("extends must be an explicit ./ or ../ .jsonc path".into());
        }
        inherited = load_file(&base.join(extends), stack, inputs)?;
    }
    merge(&mut inherited, object);
    Ok(inherited)
}

fn combined(defaults: &[String], additions: Vec<String>) -> Vec<String> {
    let mut result = defaults.to_vec();
    for entry in additions {
        if !result.contains(&entry) {
            result.push(entry);
        }
    }
    result
}

impl Config {
    pub fn load(dir: &Path) -> Result<Option<Self>, String> {
        Self::load_tracking(dir, &mut BTreeSet::new())
    }

    pub(crate) fn load_tracking(
        dir: &Path,
        inputs: &mut BTreeSet<PathBuf>,
    ) -> Result<Option<Self>, String> {
        let Some(path) = discover(dir, inputs) else {
            return Ok(None);
        };
        let result = load_file(&path, &mut Vec::new(), inputs)
            .and_then(|object| Self::from_object(path.clone(), &object));
        result.map(Some).map_err(|error| {
            if let Some(warning) = precedence_warning(&path) {
                format!("warning: {warning}\n{error}")
            } else {
                error
            }
        })
    }

    fn from_object(path: PathBuf, object: &Map<String, Value>) -> Result<Self, String> {
        if object.contains_key("runtime") && object.contains_key("environments") {
            return Err(
                "runtime and environments conflict; choose a single runtime or named environments"
                    .into(),
            );
        }
        let types = strings(object.get("types"), "types")?;
        let conditions = strings(object.get("conditions"), "conditions")?;
        let mut environments = Vec::new();
        let mut matchers = Vec::new();
        let entries: Vec<(String, Value)> = if let Some(runtime) = object.get("runtime") {
            vec![(
                Runtime::parse(runtime)?.as_str().to_owned(),
                runtime.clone(),
            )]
        } else {
            object
                .get("environments")
                .and_then(Value::as_object)
                .filter(|map| !map.is_empty())
                .ok_or("configure runtime or a nonempty environments object")?
                .iter()
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect()
        };
        for (name, value) in entries {
            if name.is_empty()
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            {
                return Err(format!(
                    "invalid environment name {name:?}; use letters, digits, _ or -"
                ));
            }
            let (runtime, extra_types, extra_conditions, files) =
                if let Some(env) = value.as_object() {
                    for key in env.keys() {
                        if !["runtime", "types", "conditions", "include"].contains(&key.as_str()) {
                            return Err(format!("unknown setting {key:?} in environment {name}"));
                        }
                    }
                    (
                        Runtime::parse(
                            env.get("runtime")
                                .ok_or_else(|| format!("environment {name} requires runtime"))?,
                        )?,
                        strings(env.get("types"), "types")?,
                        strings(env.get("conditions"), "conditions")?,
                        strings(env.get("include"), "include")?,
                    )
                } else {
                    (Runtime::parse(&value)?, Vec::new(), Vec::new(), Vec::new())
                };
            let mut matcher = globset::GlobSetBuilder::new();
            for pattern in &files {
                if Path::new(pattern).is_absolute()
                    || pattern.contains('\\')
                    || pattern.split('/').any(|p| p == "..")
                {
                    return Err(format!(
                        "environment {name} include {pattern:?} must be package-relative"
                    ));
                }
                matcher.add(
                    Glob::new(pattern).map_err(|error| {
                        format!("environment {name} include {pattern:?}: {error}")
                    })?,
                );
            }
            matchers.push(
                matcher
                    .build()
                    .map_err(|error| format!("environment {name} includes: {error}"))?,
            );
            environments.push(Environment {
                name,
                runtime,
                types: combined(&types, extra_types),
                conditions: combined(&conditions, extra_conditions),
                files,
            });
        }
        Ok(Self {
            root: path
                .parent()
                .ok_or("missing configuration directory")?
                .to_owned(),
            path,
            environments,
            matchers,
            lints: crate::lint::parse(object.get("lints"))?,
        })
    }

    /// A portable library has no host-specific entry point. A named ES
    /// environment inside a multi-target app still has its own file boundary.
    pub fn is_portable(&self) -> bool {
        matches!(self.environments.as_slice(), [env] if env.runtime == Runtime::Es)
    }

    pub fn select(&self, path: &Path) -> Result<Vec<&Environment>, String> {
        self.explain(path).map(|selection| selection.environments)
    }

    pub fn explain(&self, path: &Path) -> Result<Selection<'_>, String> {
        let path = absolute(path);
        let relative = path.strip_prefix(&self.root).map_err(|_| {
            format!(
                "{} is outside environment package {}",
                path.display(),
                self.root.display()
            )
        })?;
        let mut parent = if path == self.root {
            None
        } else {
            path.parent()
        };
        while let Some(dir) = parent {
            if dir == self.root {
                break;
            }
            if dir.join("package.json").is_file() {
                return Err(format!(
                    "{} belongs to nested package {}; load its own environment config",
                    path.display(),
                    dir.display()
                ));
            }
            parent = dir.parent();
        }
        let suffix = path
            .file_stem()
            .and_then(|s| s.to_str())
            .and_then(|s| s.rsplit_once('.'))
            .and_then(|(_, suffix)| self.environments.iter().find(|env| env.name == suffix));
        let mut included = Vec::new();
        for (env, matcher) in self.environments.iter().zip(&self.matchers) {
            if matcher.is_match(relative) {
                included.push(env);
            }
        }
        if included.len() > 1 {
            return Err(format!(
                "ambiguous environment include rules for {}: {}",
                path.display(),
                included
                    .iter()
                    .map(|env| env.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        if let Some(suffix) = suffix {
            if included.first().is_some_and(|env| env.name != suffix.name) {
                return Err(format!(
                    "conflicting environment rules for {}: suffix selects {}, include selects {}",
                    path.display(),
                    suffix.name,
                    included[0].name
                ));
            }
            return Ok(Selection {
                environments: vec![suffix],
                reason: SelectionReason::Suffix(suffix.name.as_str()),
            });
        }
        if !included.is_empty() {
            let index = self
                .environments
                .iter()
                .position(|env| std::ptr::eq(env, included[0]))
                .unwrap();
            let patterns = self.matchers[index]
                .matches(relative)
                .into_iter()
                .map(|index| included[0].files[index].as_str())
                .collect();
            return Ok(Selection {
                environments: included,
                reason: SelectionReason::Include(patterns),
            });
        }
        Ok(Selection {
            environments: self.environments.iter().collect(),
            reason: if self.environments.len() == 1 {
                SelectionReason::Single
            } else {
                SelectionReason::Shared
            },
        })
    }
}

/// Inputs include absent discovery/extends candidates so file creation invalidates caches.
pub fn inputs(dir: &Path) -> Vec<PathBuf> {
    let mut inputs = BTreeSet::new();
    if let Some(path) = discover(dir, &mut inputs) {
        let _ = load_file(&path, &mut Vec::new(), &mut inputs);
    }
    inputs.into_iter().collect()
}

#[cfg(test)]
mod tests;
