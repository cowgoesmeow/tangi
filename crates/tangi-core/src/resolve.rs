//! Module resolver for cross-file import resolution.
//!
//! Resolves relative `.tg` imports by parsing the imported file and extracting
//! exported symbols (types, functions, for-block functions, consts).

pub(super) mod foreign_edges;
mod nominal_scope;
pub mod runtime;
pub mod workspace;

#[cfg(feature = "native")]
mod config;
#[cfg(feature = "native")]
pub use config::with_compiler_options;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::parser::Parser;
use crate::parser::ast::{
    ConstBinding, ForBlock, FunctionDecl, ImportDecl, ItemKind, Program, RecordEntry, TraitDecl,
    TypeDecl, TypeDef, TypeExpr, TypeExprKind,
};

/// Raw parsed tsconfig.json data (shared between TsconfigPaths and probe tsconfig generation).
pub struct ParsedTsconfig {
    /// Absolute path to the tsconfig.json file
    pub tsconfig_path: PathBuf,
    /// Resolved absolute baseUrl directory. Falls back to the directory
    /// holding the tsconfig when `baseUrl` is not set, because the probe
    /// tsconfig needs some base either way.
    pub base_url: PathBuf,
    /// The same directory, but only when `compilerOptions.baseUrl` is
    /// actually set. TypeScript resolves a bare specifier against
    /// `baseUrl` only then, so a reader that asks "does this tsconfig
    /// claim the specifier" must not read the fallback as a setting.
    pub explicit_base_url: Option<PathBuf>,
    /// Raw compilerOptions.paths object (if present)
    pub paths: Option<serde_json::Map<String, serde_json::Value>>,
}

impl ParsedTsconfig {
    /// Parse the nearest tsconfig.json from a project directory.
    pub fn from_project_dir(project_dir: &Path) -> Option<Self> {
        #[cfg(feature = "native")]
        {
            config::parsed(project_dir)
        }
        #[cfg(not(feature = "native"))]
        {
            let tsconfig_path = find_tsconfig_from(project_dir)?;
            Self::from_config(&tsconfig_path, &mut HashSet::new(), &mut None)
        }
    }

    #[cfg(not(feature = "native"))]
    fn from_config(
        path: &Path,
        active: &mut HashSet<PathBuf>,
        inputs: &mut Option<&mut Vec<PathBuf>>,
    ) -> Option<Self> {
        if let Some(inputs) = inputs.as_deref_mut() {
            inputs.push(dependency_path(path));
        }
        let path = path.canonicalize().ok()?;
        if !active.insert(path.clone()) {
            return None;
        }
        let content = std::fs::read_to_string(&path).ok()?;
        let json: serde_json::Value = serde_json::from_str(&strip_jsonc_comments(&content)).ok()?;
        let dir = path.parent()?;
        let mut inherited: Option<Self> = None;
        let mut invalid_base = false;
        let bases: Vec<&str> = match json.get("extends") {
            Some(serde_json::Value::String(base)) => vec![base.as_str()],
            Some(serde_json::Value::Array(bases)) => {
                bases.iter().filter_map(|base| base.as_str()).collect()
            }
            _ => Vec::new(),
        };
        for base in bases {
            // Package-based configs belong to TypeScript. Only follow filesystem
            // config bases here; never invent a second node_modules resolver.
            if base.starts_with('.') || Path::new(base).is_absolute() {
                let mut base_path = dir.join(base);
                if !base_path.is_file() {
                    if let Some(inputs) = inputs.as_deref_mut() {
                        let missing = dependency_path(&base_path);
                        base_path.as_mut_os_string().push(".json");
                        if !base_path.is_file() {
                            inputs.push(missing);
                        }
                    } else {
                        base_path.as_mut_os_string().push(".json");
                    }
                }
                let Some(parsed) = Self::from_config(&base_path, active, inputs) else {
                    if inputs.is_none() {
                        return None;
                    }
                    invalid_base = true;
                    continue;
                };
                if let Some(previous) = &mut inherited {
                    if parsed.explicit_base_url.is_some() {
                        previous.explicit_base_url = parsed.explicit_base_url;
                    }
                    if parsed.paths.is_some() {
                        previous.paths = parsed.paths;
                        previous.base_url = parsed.base_url;
                    }
                } else {
                    inherited = Some(parsed);
                }
            }
        }
        if invalid_base {
            active.remove(&path);
            return None;
        }
        let explicit_base_url = json
            .pointer("/compilerOptions/baseUrl")
            .and_then(|v| v.as_str())
            .map(|base| dir.join(base))
            .or_else(|| inherited.as_ref()?.explicit_base_url.clone());
        let paths = json
            .pointer("/compilerOptions/paths")
            .and_then(|v| v.as_object())
            .cloned();
        let paths_base = if paths.is_some() {
            dir.to_path_buf()
        } else {
            inherited
                .as_ref()
                .map_or_else(|| dir.to_path_buf(), |parsed| parsed.base_url.clone())
        };
        let paths = paths.or_else(|| inherited.and_then(|parsed| parsed.paths));
        active.remove(&path);
        Some(Self {
            tsconfig_path: path,
            base_url: explicit_base_url.clone().unwrap_or(paths_base),
            explicit_base_url,
            paths,
        })
    }
}

/// Parsed tsconfig.json path aliases.
/// Maps alias prefixes (e.g. "#/") to their target directories.
#[derive(Debug, Clone, Default)]
pub struct TsconfigPaths {
    /// Alias prefix -> resolved base directories (e.g. "#/*" -> ["/abs/path/src"])
    pub mappings: Vec<(String, Vec<PathBuf>)>,
    /// `compilerOptions.baseUrl`, when the tsconfig sets it. TypeScript
    /// resolves a bare specifier such as `src/lib/helper` against this
    /// directory, so a specifier that lands here is a path and not an
    /// npm package (#1465).
    pub base_url: Option<PathBuf>,
}

impl TsconfigPaths {
    /// Parse path aliases from the nearest tsconfig.json.
    pub fn from_project_dir(project_dir: &Path) -> Self {
        let Some(parsed) = ParsedTsconfig::from_project_dir(project_dir) else {
            return Self::default();
        };
        let base_url = parsed.explicit_base_url.clone();

        let Some(ref paths) = parsed.paths else {
            return Self {
                mappings: Vec::new(),
                base_url,
            };
        };

        let mut mappings = Vec::new();
        for (pattern, targets) in paths {
            let Some(targets) = targets.as_array() else {
                continue;
            };

            let resolved_dirs: Vec<PathBuf> = targets
                .iter()
                .filter_map(|t| t.as_str())
                .map(|target| parsed.base_url.join(target))
                .collect();

            if !resolved_dirs.is_empty() {
                mappings.push((pattern.clone(), resolved_dirs));
            }
        }

        mappings.sort_by(|(a, _), (b, _)| {
            let rank = |pattern: &str| {
                (
                    usize::from(!pattern.contains('*')),
                    pattern.find('*').unwrap_or(pattern.len()),
                    pattern.len(),
                )
            };
            rank(b).cmp(&rank(a))
        });
        Self { mappings, base_url }
    }

    /// Try to resolve a specifier using tsconfig path aliases.
    /// Returns the resolved file path if found.
    pub fn resolve(&self, specifier: &str) -> Option<PathBuf> {
        self.resolve_with(specifier, Path::is_file)
    }

    fn resolve_with(
        &self,
        specifier: &str,
        mut exists: impl FnMut(&Path) -> bool,
    ) -> Option<PathBuf> {
        for (pattern, targets) in &self.mappings {
            if let Some(capture) = alias_capture(pattern, specifier) {
                for target in targets {
                    let candidate = PathBuf::from(target.to_string_lossy().replace('*', capture));
                    if let Some(found) = resolve_module_file(&candidate, &mut exists) {
                        return Some(found);
                    }
                }
                // Only the most specific matching pattern applies.
                return None;
            }
        }
        None
    }

    /// Check if a specifier matches any path alias.
    pub fn matches(&self, specifier: &str) -> bool {
        self.mappings
            .iter()
            .any(|(pattern, _)| alias_capture(pattern, specifier).is_some())
    }

    /// True when this tsconfig claims the specifier as a path rather
    /// than leaving it to `node_modules`: a `paths` alias covers it, or
    /// `baseUrl` is set and a file sits at that relative path.
    ///
    /// Callers that decide whether a bare specifier names an npm package
    /// must ask this first. `src/lib/helper` under `baseUrl` and
    /// `@app/lib/helper` under a `paths` alias both look exactly like
    /// package specifiers otherwise (#1465).
    pub fn claims(&self, specifier: &str) -> bool {
        if self.matches(specifier) {
            return true;
        }
        let Some(base_url) = &self.base_url else {
            return false;
        };
        if resolve_module_file(&base_url.join(specifier), Path::is_file).is_some() {
            return true;
        }

        // The file is not there, but the directory it would sit in is,
        // so the specifier is a path this project got wrong and not a
        // package anybody can install. `src/lib/typo` must not produce
        // "bun add src".
        specifier
            .split_once('/')
            .is_some_and(|(head, _)| base_url.join(head).is_dir())
    }
}

fn alias_capture<'a>(pattern: &str, specifier: &'a str) -> Option<&'a str> {
    if let Some((prefix, suffix)) = pattern.split_once('*') {
        specifier.strip_prefix(prefix)?.strip_suffix(suffix)
    } else {
        (pattern == specifier).then_some("")
    }
}

/// Tangi owns only source files; all other specifiers are resolved by TSRS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportSource {
    Tangi(PathBuf),
    Foreign,
}

/// Classify relative, aliased and linked package imports.
pub fn classify_import(
    base_dir: &Path,
    source: &str,
    tsconfig_paths: &TsconfigPaths,
) -> ImportSource {
    classify_import_with(base_dir, source, tsconfig_paths, Path::is_file)
}

/// Resolve Tangi candidates in the same order for disk, open buffers and editor navigation.
pub fn classify_import_with(
    base_dir: &Path,
    source: &str,
    tsconfig_paths: &TsconfigPaths,
    exists: impl FnMut(&Path) -> bool,
) -> ImportSource {
    match classify_source(base_dir, source, tsconfig_paths, exists) {
        Ok(Some(path)) if path.extension().is_some_and(|ext| ext == "tg") => {
            ImportSource::Tangi(path)
        }
        _ => ImportSource::Foreign,
    }
}

/// The graph keeps lookup errors for diagnostics. Navigation needs only successful paths.
pub fn classify_source(
    base_dir: &Path,
    source: &str,
    paths: &TsconfigPaths,
    exists: impl FnMut(&Path) -> bool,
) -> Result<Option<PathBuf>, String> {
    classify_source_for(base_dir, source, paths, &[], exists)
}

pub fn classify_source_for(
    base_dir: &Path,
    source: &str,
    paths: &TsconfigPaths,
    conditions: &[String],
    mut exists: impl FnMut(&Path) -> bool,
) -> Result<Option<PathBuf>, String> {
    if source.starts_with('.') || Path::new(source).is_absolute() {
        return Ok(resolve_path_if(base_dir, source, exists));
    }
    if let Some(path) = paths.resolve_with(source, &mut exists) {
        return Ok(Some(path));
    }
    if let Some(base) = &paths.base_url
        && let Some(path) = resolve_module_file(&base.join(source), exists)
    {
        return Ok(Some(path));
    }
    if conditions.is_empty() {
        workspace::resolve(base_dir, source)
    } else {
        workspace::resolve_configured(base_dir, source, conditions)
    }
}

/// Local foreign-file suffixes used for alias diagnostics, not package resolution.
const MODULE_SUFFIXES: [&str; 6] = [
    ".ts",
    ".tsx",
    ".d.ts",
    "/index.ts",
    "/index.tsx",
    "/index.d.ts",
];

/// Find the file a module path names, or `None` when nothing is there.
fn resolve_module_file(candidate: &Path, mut exists: impl FnMut(&Path) -> bool) -> Option<PathBuf> {
    if let Some(path) = resolve_path_if(Path::new(""), &candidate.to_string_lossy(), &mut exists) {
        return Some(path);
    }
    if candidate
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            matches!(
                ext,
                "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs" | "json" | "tg"
            )
        })
    {
        return exists(candidate).then(|| candidate.to_path_buf());
    }
    for suffix in MODULE_SUFFIXES {
        let path = PathBuf::from(format!("{}{suffix}", candidate.display()));
        if exists(&path) {
            return Some(path);
        }
    }
    if exists(candidate) {
        return Some(candidate.to_path_buf());
    }

    None
}

/// Strip comments and trailing commas from JSONC content so it can be parsed by serde_json.
/// Handles `//` line comments, `/* */` block comments, and trailing commas before `}` or `]`.
pub fn strip_jsonc_comments(input: &str) -> String {
    // Blank comments rather than deleting them: serde's byte offsets and line
    // numbers must still point into the original config. Only ASCII is changed.
    let mut bytes = input.as_bytes().to_vec();
    let mut comma = None;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                comma = None;
                i += 1;
                while i < bytes.len() {
                    match bytes[i] {
                        b'\\' => i += 2,
                        b'"' => break,
                        _ => i += 1,
                    }
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                while i < bytes.len() && !matches!(bytes[i], b'\r' | b'\n') {
                    bytes[i] = b' ';
                    i += 1;
                }
                continue;
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                let start = i;
                i += 2;
                while i + 1 < bytes.len() && &bytes[i..i + 2] != b"*/" {
                    i += 1;
                }
                if i + 1 >= bytes.len() {
                    // Leave the opening slash for serde to reject.
                    break;
                }
                i += 2;
                for byte in &mut bytes[start..i] {
                    if !matches!(*byte, b'\r' | b'\n') {
                        *byte = b' ';
                    }
                }
                continue;
            }
            b',' => {
                comma = bytes[..i]
                    .iter()
                    .rev()
                    .find(|b| !b.is_ascii_whitespace())
                    .filter(|&&b| !matches!(b, b'{' | b'[' | b','))
                    .map(|_| i);
            }
            b'}' | b']' => {
                if let Some(index) = comma.take() {
                    bytes[index] = b' ';
                }
            }
            ch if ch.is_ascii_whitespace() => {}
            _ => comma = None,
        }
        i += 1;
    }
    String::from_utf8(bytes).expect("only complete comments and ASCII commas were blanked")
}

/// Find the nearest tsconfig.json by walking up from a directory.
pub fn find_tsconfig_from(dir: &Path) -> Option<PathBuf> {
    let mut current = dir.to_path_buf();
    loop {
        let tsconfig = current.join("tsconfig.json");
        if tsconfig.exists() {
            return Some(tsconfig);
        }
        if !current.pop() {
            return None;
        }
    }
}

/// Files that control a project's resolution and package environment.
///
/// Existing inputs are canonical; missing relative config bases are retained as
/// absolute paths so watchers can recover when a broken inheritance chain is fixed.
pub fn project_inputs(dir: &Path) -> Vec<PathBuf> {
    let dir = dependency_path(dir);
    let mut inputs = crate::environment::inputs(&dir);
    #[cfg(feature = "native")]
    inputs.extend(config::inputs(&dir));
    #[cfg(not(feature = "native"))]
    if let Some(config) = find_tsconfig_from(&dir) {
        ParsedTsconfig::from_config(&config, &mut HashSet::new(), &mut Some(&mut inputs));
    }

    let mut found_package = false;
    let mut found_lock = false;
    let mut found_workspace = false;
    for ancestor in dir.ancestors() {
        let package = ancestor.join("package.json");
        if package.is_file() {
            let workspace = !found_workspace
                && std::fs::read(&package)
                    .ok()
                    .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
                    .is_some_and(|json| json.get("workspaces").is_some());
            if !found_package || workspace {
                inputs.push(dependency_path(&package));
            }
            found_package = true;
            found_workspace |= workspace;
        }
        if !found_lock {
            for name in ["bun.lock", "bun.lockb"] {
                let lock = ancestor.join(name);
                if lock.is_file() {
                    inputs.push(dependency_path(&lock));
                    found_lock = true;
                }
            }
            if found_lock && package.is_file() {
                inputs.push(dependency_path(&package));
            }
        }
    }
    inputs.sort();
    inputs.dedup();
    inputs
}

/// Type namespace captured at a function's defining module, before re-exports
/// combine declarations with unrelated private names.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct ImportTypeScope {
    pub type_decls: Vec<TypeDecl>,
    pub type_origins: HashMap<String, PathBuf>,
    pub foreign_type_names: Vec<String>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ImportedDispatch {
    pub slot: usize,
    pub cases: Vec<(TypeExpr, TypeExpr)>,
}

/// An imported callable carries its contract, never its implementation tree.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ImportedFunction {
    #[serde(default)]
    pub dispatch: Option<ImportedDispatch>,
    #[serde(default)]
    pub overload_signatures: Vec<ImportedFunction>,
    #[serde(default)]
    pub declaration_span: Option<crate::lexer::span::Span>,
    pub exported: bool,
    pub async_fn: bool,
    pub name: String,
    pub type_params: Vec<crate::parser::ast::TypeParam>,
    pub params: Vec<crate::parser::ast::Param>,
    #[serde(default)]
    pub contracts: Vec<crate::parser::ast::Contract>,
    pub return_type: Option<TypeExpr>,
    pub predicate: Option<Box<(String, TypeExpr)>>,
}

impl From<&FunctionDecl> for ImportedFunction {
    fn from(decl: &FunctionDecl) -> Self {
        Self {
            exported: decl.exported,
            async_fn: decl.async_fn,
            name: decl.name.clone(),
            type_params: decl.type_params.clone(),
            params: decl.params.clone(),
            contracts: decl.contracts.clone(),
            dispatch: None,
            overload_signatures: decl
                .overload_signatures
                .iter()
                .map(ImportedFunction::from)
                .collect(),
            declaration_span: Some(decl.body.span),
            return_type: decl.return_type.clone(),
            predicate: decl.predicate.clone(),
        }
    }
}

/// Lexical type context retained only for native probe projection.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct ProbeTypeScope {
    pub declarations: Vec<TypeDecl>,
    /// Producer-local values referenced by `typeof` in a declaration.
    #[serde(default)]
    pub constants: Vec<(String, TypeExpr)>,
    /// Local binding, producer module, exported binding, generic parameters.
    pub type_bindings: Vec<(String, PathBuf, String, Vec<String>)>,
    pub foreign_imports: Vec<(Option<PathBuf>, ImportDecl)>,
}

/// Symbols exported from a resolved module.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct ResolvedImports {
    /// Unqualified bindings that may not be forwarded through a public barrel.
    #[serde(default)]
    pub internal_names: HashSet<String>,
    /// Stable source keys, not checker arena indices. Includes transitive declarations.
    pub origins: HashMap<String, (PathBuf, crate::lexer::span::Span)>,
    /// Exported type declarations: name -> TypeDecl
    pub type_decls: Vec<TypeDecl>,
    /// Producer-captured construction contracts, immune to consumer name collisions.
    #[serde(default)]
    pub record_bindings: HashMap<String, TypeDecl>,
    /// Exported record binding -> exported runtime factory in this module.
    #[serde(default)]
    pub record_factories: HashMap<String, String>,
    #[serde(default)]
    pub struct_constructors: std::collections::BTreeSet<String>,
    /// Exported callable contracts, without implementation bodies.
    pub function_decls: Vec<ImportedFunction>,
    /// Checked predicate signatures retain private validator contracts without
    /// exporting their implementation bindings.
    #[serde(default)]
    pub brand_validator_types: HashMap<String, Vec<TypeExpr>>,
    /// Only source dependencies used by bounded branded-literal evaluation.
    #[serde(default)]
    pub brand_literal_scopes: HashMap<String, Program>,
    #[serde(default)]
    pub value_type_scopes: HashMap<String, PathBuf>,
    #[serde(default)]
    pub type_scopes: HashMap<PathBuf, ImportTypeScope>,
    /// Exported for-block declarations
    pub for_blocks: Vec<ForBlock>,
    /// Receivers whose inherent methods are exported through a public namespace,
    /// rather than as implementation helper bindings.
    #[serde(default)]
    pub method_namespaces: std::collections::BTreeSet<String>,
    /// Trait coherence sees the entire graph, but a bare import can only
    /// emit methods actually exported by its immediate target.
    pub(crate) inherited_impls: Vec<ForBlock>,
    /// Keep source order for bare imports. Only explicitly typed values have signatures.
    pub const_names: Vec<String>,
    pub const_annotations: HashMap<String, TypeExpr>,
    /// Exported trait declarations
    pub trait_decls: Vec<TraitDecl>,
    /// npm type names referenced in exported signatures (transitively needed)
    pub foreign_type_names: Vec<String>,
    /// npm/external import declarations from the resolved .tg file.
    /// Used by probe_gen to emit the imports needed to resolve structural type
    /// aliases (e.g. `type Database = DrizzleD1Database<Schema>` needs
    /// `drizzle-orm` imported).
    pub npm_imports: Vec<ImportDecl>,
    #[serde(default)]
    pub(crate) probe_module: PathBuf,
    #[serde(default)]
    pub(crate) probe_scopes: HashMap<PathBuf, ProbeTypeScope>,
}

impl ResolvedImports {
    fn restrict_to_package(&mut self, importer: &Path, producer: &Path, graph: &mut ImportGraph) {
        if self.internal_names.is_empty()
            && !self
                .for_blocks
                .iter()
                .chain(&self.inherited_impls)
                .any(|b| b.functions.iter().any(|f| f.internal))
            && !self.type_decls.iter().any(|d| d.internal)
            && !self.trait_decls.iter().any(|d| d.internal)
        {
            return;
        }
        let owner = workspace::package_boundary(producer);
        let consumer = workspace::package_boundary(importer);
        let allowed = owner == consumer;
        graph
            .dependencies
            .extend([owner, consumer].into_iter().filter(|p| p.is_file()));
        if allowed {
            return;
        }
        let names = &self.internal_names;
        self.type_decls.retain(|d| !d.internal);
        self.trait_decls.retain(|d| !d.internal);
        self.record_bindings.retain(|_, d| !d.internal);
        self.record_factories.retain(|n, _| !names.contains(n));
        self.struct_constructors
            .retain(|name| !names.contains(name));
        self.function_decls.retain(|d| !names.contains(&d.name));
        self.const_names.retain(|n| !names.contains(n));
        self.const_annotations.retain(|n, _| !names.contains(n));
        for blocks in [&mut self.for_blocks, &mut self.inherited_impls] {
            blocks.retain_mut(|block| {
                block.functions.retain(|f| !f.internal);
                !block.functions.is_empty()
            });
        }
    }

    /// Semantic receiver identity, while the written name remains the emitted prefix.
    pub(crate) fn receiver_identity<'a>(&'a self, written: &'a str) -> &'a str {
        self.type_decls
            .iter()
            .find(|decl| decl.name == written)
            .and_then(|decl| match &decl.def {
                TypeDef::Alias(TypeExpr {
                    kind: TypeExprKind::Named { name, .. },
                    ..
                }) => Some(name),
                _ => None,
            })
            .filter(|name| name.contains("::"))
            .map_or(written, String::as_str)
    }

    pub(crate) fn implementations(&self) -> impl Iterator<Item = &ForBlock> {
        self.for_blocks
            .iter()
            .filter(|block| block.trait_name.is_some())
            .chain(&self.inherited_impls)
    }
}

/// Resolve all relative imports for a given file.
///
/// Returns a map from import source (e.g., `"./types"`) to its resolved symbols.
/// Non-relative imports (npm packages) are skipped, unless they match a tsconfig path alias.
/// Circular imports are handled by tracking visited files.
pub fn resolve_imports(
    file_path: &Path,
    program: &Program,
    tsconfig_paths: &TsconfigPaths,
) -> HashMap<String, ResolvedImports> {
    resolve_imports_with_paths(file_path, program, tsconfig_paths).0
}

/// Parsed dependency cache. Only syntax is cached: exports must be recomputed
/// against the current import graph, configuration and editor overlays.
pub type ResolveCache = HashMap<PathBuf, (u64, std::sync::Arc<Program>)>;

/// Every importing module's source-to-target mapping, including transitive edges.
pub(crate) type ResolutionEdges = HashMap<PathBuf, Vec<runtime::Edge>>;

/// Source fingerprints actually read by the latest dependency resolution.
/// Missing candidates and invalid syntax cannot form a reusable disk entry.
pub fn dependency_hashes(
    cache: &ResolveCache,
    paths: &HashSet<PathBuf>,
) -> Option<HashMap<PathBuf, u64>> {
    paths
        .iter()
        .map(|path| cache.get(path).map(|(hash, _)| (path.clone(), *hash)))
        .collect()
}

/// Resolve imports while reusing unchanged dependency syntax.
/// The returned dependencies include missing relative candidates, as absolute,
/// lexically normalized paths (existing files use their canonical paths).
pub fn resolve_imports_cached<'a>(
    file_path: &Path,
    program: &Program,
    tsconfig_paths: &TsconfigPaths,
    cache: &mut ResolveCache,
    overlay: impl Fn(&Path) -> Option<&'a str>,
) -> (HashMap<String, ResolvedImports>, HashSet<PathBuf>) {
    let (resolved, dependencies, _) =
        resolve_imports_checked(file_path, program, tsconfig_paths, cache, overlay);
    (resolved, dependencies)
}

/// Resolve the native graph and report failures at the importing declaration.
pub fn resolve_imports_checked<'a>(
    file_path: &Path,
    program: &Program,
    tsconfig_paths: &TsconfigPaths,
    cache: &mut ResolveCache,
    overlay: impl Fn(&Path) -> Option<&'a str>,
) -> (
    HashMap<String, ResolvedImports>,
    HashSet<PathBuf>,
    Vec<crate::diagnostic::Diagnostic>,
) {
    let (resolved, dependencies, diagnostics, _) = resolve_imports_inner_with_cache(
        file_path,
        program,
        tsconfig_paths,
        Some(cache),
        overlay,
        None,
        false,
    );
    (resolved, dependencies, diagnostics)
}

pub fn resolve_imports_with_paths(
    file_path: &Path,
    program: &Program,
    tsconfig_paths: &TsconfigPaths,
) -> (HashMap<String, ResolvedImports>, HashSet<PathBuf>) {
    let (resolved, dependencies, _, _) = resolve_imports_inner_with_cache(
        file_path,
        program,
        tsconfig_paths,
        None,
        |_| None,
        None,
        false,
    );
    (resolved, dependencies)
}

pub(crate) fn resolve_imports_inner_with_cache<'a>(
    file_path: &Path,
    program: &Program,
    tsconfig_paths: &TsconfigPaths,
    mut cache: Option<&mut ResolveCache>,
    overlay: impl Fn(&Path) -> Option<&'a str>,
    target: Option<(
        &crate::environment::Config,
        &crate::environment::Environment,
    )>,
    capture_edges: bool,
) -> (
    HashMap<String, ResolvedImports>,
    HashSet<PathBuf>,
    Vec<crate::diagnostic::Diagnostic>,
    ResolutionEdges,
) {
    let root = dependency_path(file_path);
    let mut graph = ImportGraph {
        conditions: target.map_or_else(Vec::new, |(_, env)| env.effective_conditions()),
        runtime_enabled: target.is_some(),
        capture_edges,
        ..Default::default()
    };
    graph.active.insert(root.clone());
    let results = resolve_imports_inner(
        &root,
        program,
        &mut graph,
        tsconfig_paths,
        &mut cache,
        &overlay,
    );
    if let Some((config, environment)) = target {
        runtime::check(&root, config, environment, &mut graph, &mut cache, &overlay);
    }
    graph.dependencies.remove(&root);
    if capture_edges {
        normalize_resolution_edges(&mut graph.edges);
    }
    (results, graph.dependencies, graph.diagnostics, graph.edges)
}

/// Rediscover a closed graph without materializing exported declarations.
/// Content reads and negative resolution probes are identical to full resolution.
pub(crate) fn discover_imports(
    file_path: &Path,
    program: &Program,
    tsconfig_paths: &TsconfigPaths,
    cache: &mut ResolveCache,
) -> (
    HashSet<PathBuf>,
    Vec<crate::diagnostic::Diagnostic>,
    ResolutionEdges,
) {
    let root = dependency_path(file_path);
    let mut graph = ImportGraph {
        capture_edges: true,
        discovery_only: true,
        ..Default::default()
    };
    graph.active.insert(root.clone());
    resolve_imports_inner(
        &root,
        program,
        &mut graph,
        tsconfig_paths,
        &mut Some(cache),
        &|_| None,
    );
    normalize_resolution_edges(&mut graph.edges);
    graph.dependencies.remove(&root);
    (graph.dependencies, graph.diagnostics, graph.edges)
}

/// Evidence describes distinct resolution decisions, not how many import paths
/// reached a module. Full analysis can revisit a shared module while discovery
/// visits it once; both must retain the same decisions, including conflicts.
fn normalize_resolution_edges(edges: &mut ResolutionEdges) {
    for edges in edges.values_mut() {
        edges.sort_unstable_by(|a, b| {
            let key = |edge: &runtime::Edge| {
                (
                    edge.span.start,
                    edge.span.end,
                    edge.span.line,
                    edge.span.column,
                    edge.erased,
                )
            };
            a.source
                .cmp(&b.source)
                .then_with(|| a.path.cmp(&b.path))
                .then_with(|| key(a).cmp(&key(b)))
        });
        edges.dedup();
    }
}

/// Normalize unsaved paths too, so nested `../` imports match overlay keys.
fn dependency_path(path: &Path) -> PathBuf {
    if let Ok(path) = path.canonicalize() {
        return path;
    }
    let absolute = if path.is_absolute() {
        path.to_owned()
    } else {
        std::env::current_dir().unwrap_or_default().join(path)
    };
    let mut normalized = PathBuf::new();
    for component in absolute.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                normalized.pop();
            }
            component => normalized.push(component.as_os_str()),
        }
    }
    normalized
}

fn dependency_exists<'a>(
    path: &Path,
    dependencies: &mut HashSet<PathBuf>,
    probes: &mut HashMap<std::ffi::OsString, (PathBuf, bool)>,
    cache: &mut Option<&mut ResolveCache>,
    overlay: &impl Fn(&Path) -> Option<&'a str>,
) -> bool {
    if let Some((_, exists)) = probes.get(path.as_os_str()) {
        return *exists;
    }
    let candidate = path;
    let path = dependency_path(candidate);
    dependencies.insert(path.clone());
    let exists = overlay(&path).is_some() || path.is_file();
    probes.insert(candidate.as_os_str().to_owned(), (path.clone(), exists));
    if !exists && let Some(cache) = cache.as_deref_mut() {
        cache.remove(&path);
    }
    exists
}

#[derive(Default)]
struct ImportGraph {
    conditions: Vec<String>,
    active: HashSet<PathBuf>,
    dependencies: HashSet<PathBuf>,
    diagnostics: Vec<crate::diagnostic::Diagnostic>,
    edges: ResolutionEdges,
    runtime_enabled: bool,
    capture_edges: bool,
    discovery_only: bool,
    discovered: HashSet<PathBuf>,
    // A diamond must not consume two revisions of the same dependency.
    // Cross-analysis cache entries are still validated on the first read.
    syntax: HashMap<PathBuf, std::sync::Arc<Program>>,
    literal_evidence:
        HashMap<PathBuf, HashMap<crate::parser::ast::ExprId, std::sync::Arc<crate::checker::Type>>>,
    inferred_signatures: HashMap<PathBuf, HashMap<crate::parser::ast::ExprId, ImportedFunction>>,
    // Resolution-local only: a later analysis must observe newly created configs.
    configs: HashMap<PathBuf, Option<PathBuf>>,
    // Filesystem observations belong to this graph, never the persistent syntax
    // cache: new analyses must see created/deleted candidates and overlay edits.
    // Preserve spelling: Path equality ignores trailing separators, but the
    // filesystem distinguishes a symlink-to-file from that path followed by `/`.
    probes: HashMap<std::ffi::OsString, (PathBuf, bool)>,
}

impl ImportGraph {
    fn config(&mut self, dir: &Path) -> Option<PathBuf> {
        if let Some(config) = self.configs.get(dir) {
            return config.clone();
        }
        let mut current = dir;
        let config = loop {
            if let Some(config) = self.configs.get(current) {
                break config.clone();
            }
            let candidate = current.join("tsconfig.json");
            if candidate.exists() {
                break Some(candidate);
            }
            let Some(parent) = current.parent() else {
                break None;
            };
            current = parent;
        };
        // Every directory crossed has the same nearest config. Retaining those
        // answers avoids rewalking shared ancestors for sibling source trees.
        let mut directory = dir;
        loop {
            self.configs.insert(directory.to_owned(), config.clone());
            if directory == current {
                break;
            }
            directory = directory.parent().expect("ancestor reached above");
        }
        config
    }

    // A linked package's aliases belong to its producer, never its consumer.
    fn producer_paths(&mut self, path: &Path, importer: &Path) -> Option<TsconfigPaths> {
        let producer = path.parent().unwrap_or(Path::new("."));
        let consumer = importer.parent().unwrap_or(Path::new("."));
        // Both paths are normalized. Siblings necessarily share a config.
        if producer == consumer {
            return None;
        }
        let config = self.config(producer);
        if (config.is_none() && workspace::manifest(path).is_none())
            || config == self.config(consumer)
        {
            return None;
        }
        self.dependencies.extend(config);
        Some(TsconfigPaths::from_project_dir(producer))
    }

    fn track(&mut self, source: &str, path: &Path) {
        self.dependencies.insert(path.to_owned());
        if !source.starts_with('.')
            && let Some(manifest) = workspace::manifest(path)
        {
            self.dependencies.insert(manifest);
        }
    }
}

fn resolve_import_path<'a>(
    source: &str,
    graph: &mut ImportGraph,
    tsconfig_paths: &TsconfigPaths,
    cache: &mut Option<&mut ResolveCache>,
    overlay: &impl Fn(&Path) -> Option<&'a str>,
    importer: &Path,
    span: crate::lexer::span::Span,
) -> Option<PathBuf> {
    let base_dir = importer.parent().unwrap_or(Path::new("."));
    if graph.runtime_enabled || graph.capture_edges {
        graph
            .edges
            .entry(importer.to_owned())
            .or_default()
            .push(runtime::Edge {
                source: source.to_owned(),
                path: None,
                span,
                erased: false,
            });
    }
    let resolved_path = match classify_source_for(
        base_dir,
        source,
        tsconfig_paths,
        &graph.conditions,
        |path| {
            dependency_exists(
                path,
                &mut graph.dependencies,
                &mut graph.probes,
                cache,
                overlay,
            )
        },
    ) {
        Ok(Some(path)) => path,
        Ok(None)
            if graph.runtime_enabled
                && (source.starts_with('.') || Path::new(source).is_absolute()) =>
        {
            let candidate = base_dir.join(source);
            let mut exists = |path: &Path| {
                dependency_exists(
                    path,
                    &mut graph.dependencies,
                    &mut graph.probes,
                    cache,
                    overlay,
                )
            };
            resolve_module_file(&candidate, &mut exists).or_else(|| {
                [
                    ".js",
                    ".jsx",
                    ".mjs",
                    ".cjs",
                    ".mts",
                    ".cts",
                    "/index.js",
                    "/index.mjs",
                    "/index.cjs",
                ]
                .into_iter()
                .map(|suffix| PathBuf::from(format!("{}{suffix}", candidate.display())))
                .find(|path| exists(path))
            })?
        }
        Ok(None) => return None,
        Err(message) => {
            graph
                .diagnostics
                .push(import_diagnostic(importer, source, span, message));
            return None;
        }
    };
    let path = graph
        .probes
        .get(resolved_path.as_os_str())
        .map_or_else(|| dependency_path(&resolved_path), |(path, _)| path.clone());
    if crate::environment::is_config_file(&path) {
        graph.diagnostics.push(import_diagnostic(
            importer,
            source,
            span,
            "tangi.config.tg is configuration, not an application module",
        ));
        return None;
    }
    if let Some(edge) = graph
        .edges
        .get_mut(importer)
        .and_then(|edges| edges.last_mut())
    {
        edge.path = Some(path.clone());
    }
    graph.track(source, &path);
    Some(path)
}

fn resolve_single_import<'a>(
    source: &str,
    graph: &mut ImportGraph,
    tsconfig_paths: &TsconfigPaths,
    cache: &mut Option<&mut ResolveCache>,
    overlay: &impl Fn(&Path) -> Option<&'a str>,
    importer: &Path,
    span: crate::lexer::span::Span,
) -> Option<ResolvedImports> {
    let path = resolve_import_path(
        source,
        graph,
        tsconfig_paths,
        cache,
        overlay,
        importer,
        span,
    )?;
    if path.extension().is_none_or(|extension| extension != "tg") {
        return None;
    }
    if !graph.active.insert(path.clone()) {
        graph.diagnostics.push(import_diagnostic(
            importer,
            source,
            span,
            format!("circular import of {}", path.display()),
        ));
        return Some(ResolvedImports::default());
    }
    let result = (|| {
        let parsed = if let Some(program) = graph.syntax.get(&path) {
            program.clone()
        } else {
            let disk;
            let text = if let Some(text) = overlay(&path) {
                text
            } else {
                disk = match std::fs::read_to_string(&path) {
                    Ok(text) => text,
                    Err(error) => {
                        graph.diagnostics.push(import_diagnostic(
                            importer,
                            source,
                            span,
                            error.to_string(),
                        ));
                        return None;
                    }
                };
                crate::timings::record_read(&path);
                &disk
            };
            let hash = crate::build::cache::ModuleInterface::fingerprint(text.as_bytes());
            let parsed = if let Some((_, program)) = cache
                .as_deref()
                .and_then(|cache| cache.get(&path))
                .filter(|(cached_hash, _)| *cached_hash == hash)
            {
                program.clone()
            } else {
                let program = match Parser::new(text).parse_program() {
                    Ok(program) => std::sync::Arc::new(program),
                    Err(errors) => {
                        graph.diagnostics.push(import_diagnostic(
                            importer,
                            source,
                            span,
                            format!("invalid source {}: {errors:?}", path.display()),
                        ));
                        return None;
                    }
                };
                if let Some(cache) = cache.as_deref_mut() {
                    cache.insert(path.clone(), (hash, program.clone()));
                }
                program
            };
            graph.syntax.insert(path.clone(), parsed.clone());
            parsed
        };
        if graph.discovery_only && !graph.discovered.insert(path.clone()) {
            return Some(ResolvedImports::default());
        }
        let producer = graph.producer_paths(&path, importer);
        let mut resolved = resolve_from_source(
            &path,
            &parsed,
            graph,
            producer.as_ref().unwrap_or(tsconfig_paths),
            cache,
            overlay,
        );
        resolved.restrict_to_package(importer, &path, graph);
        Some(resolved)
    })();
    if result.is_none()
        && let Some(cache) = cache.as_deref_mut()
    {
        cache.remove(&path);
    }
    graph.active.remove(&path);
    result
}

// Literal contracts are captured in producer scope without evaluating code.
pub(crate) fn literal_contract(expr: &crate::parser::ast::Expr) -> Option<TypeExpr> {
    fn literal(expr: &crate::parser::ast::Expr, exact: bool) -> Option<TypeExpr> {
        use crate::parser::ast::{ExprKind, RecordField, UnaryOp};
        let named = |name: String, type_args: Vec<TypeExpr>| TypeExprKind::Named {
            name,
            type_args,
            bounds: Vec::new(),
        };
        let kind = match &expr.kind {
            ExprKind::Unary {
                op: UnaryOp::Readonly,
                operand,
            } => return literal(operand, true),
            ExprKind::Grouped(inner) => return literal(inner, exact),
            ExprKind::String(value) if exact => TypeExprKind::StringLiteral(value.clone()),
            ExprKind::String(_) | ExprKind::TemplateLiteral(_) => named("string".into(), vec![]),
            ExprKind::Bool(value) => named(
                if exact {
                    value.to_string()
                } else {
                    "boolean".into()
                },
                vec![],
            ),
            ExprKind::Number(value) => named(
                if exact {
                    value.replace('_', "")
                } else {
                    "number".into()
                },
                vec![],
            ),
            ExprKind::Null => named("null".into(), vec![]),
            ExprKind::Unary {
                op: UnaryOp::Neg,
                operand,
            } => {
                let ExprKind::Number(value) = &operand.kind else {
                    return None;
                };
                named(
                    if exact {
                        format!("-{}", value.replace('_', ""))
                    } else {
                        "number".into()
                    },
                    vec![],
                )
            }
            ExprKind::Array(items) | ExprKind::Tuple(items) => {
                let parts = items
                    .iter()
                    .map(|item| literal(item, exact))
                    .collect::<Option<Vec<_>>>()?;
                let target = if exact || matches!(expr.kind, ExprKind::Tuple(_)) {
                    TypeExprKind::Tuple(parts)
                } else {
                    named(
                        "Array".into(),
                        vec![TypeExpr {
                            kind: named("OneOf".into(), parts),
                            span: expr.span,
                        }],
                    )
                };
                if exact {
                    named(
                        "Readonly".into(),
                        vec![TypeExpr {
                            kind: target,
                            span: expr.span,
                        }],
                    )
                } else {
                    target
                }
            }
            ExprKind::Object(fields) => {
                let fields = fields
                    .iter()
                    .map(|(name, value)| {
                        Some(RecordField {
                            sensitive: false,
                            name: name.clone(),
                            type_ann: literal(value, exact)?,
                            default: None,
                            default_scope: None,
                            span: value.span,
                        })
                    })
                    .collect::<Option<Vec<_>>>()?;
                let target = TypeExprKind::Record(fields);
                if exact {
                    named(
                        "Readonly".into(),
                        vec![TypeExpr {
                            kind: target,
                            span: expr.span,
                        }],
                    )
                } else {
                    target
                }
            }
            _ => return None,
        };
        Some(TypeExpr {
            kind,
            span: expr.span,
        })
    }
    literal(expr, false)
}

fn capture_value_types(target: &mut TypeExpr, values: &HashMap<String, TypeExpr>) {
    match &mut target.kind {
        TypeExprKind::TypeOf(name) => {
            if let Some(contract) = values.get(name) {
                *target = contract.clone();
            }
        }
        TypeExprKind::Named { type_args, .. }
        | TypeExprKind::Tuple(type_args)
        | TypeExprKind::Intersection(type_args) => {
            for argument in type_args {
                capture_value_types(argument, values);
            }
        }
        TypeExprKind::Array(inner) => capture_value_types(inner, values),
        TypeExprKind::Record(fields) => {
            for field in fields {
                capture_value_types(&mut field.type_ann, values);
            }
        }
        TypeExprKind::Function {
            params,
            return_type,
            type_params,
        } => {
            for parameter in params {
                capture_value_types(&mut parameter.type_ann, values);
            }
            capture_value_types(return_type, values);
            for parameter in type_params {
                if let Some(default) = &mut parameter.default {
                    capture_value_types(default, values);
                }
            }
        }
        TypeExprKind::StringLiteral(_) => {}
    }
}

fn capture_decl_value_types(declaration: &mut TypeDecl, values: &HashMap<String, TypeExpr>) {
    match &mut declaration.def {
        TypeDef::Alias(target) => capture_value_types(target, values),
        TypeDef::Record(entries) => {
            for entry in entries {
                match entry {
                    RecordEntry::Field(field) => capture_value_types(&mut field.type_ann, values),
                    RecordEntry::Spread(spread) => {
                        if let Some(target) = &mut spread.type_expr {
                            capture_value_types(target, values);
                        }
                    }
                }
            }
        }
        TypeDef::Union(variants) => {
            for variant in variants {
                for field in &mut variant.fields {
                    capture_value_types(&mut field.type_ann, values);
                }
            }
        }
        TypeDef::StringLiteralUnion(_) => {}
    }
}

// A conservative demand filter, not an inference rule. Numeric/boolean
// expressions cannot supply literal-string contracts and need no extra check.
fn may_return_literal(expr: &crate::parser::ast::Expr, branch: bool) -> bool {
    use crate::parser::ast::ExprKind;
    match &expr.kind {
        ExprKind::String(_) => branch,
        ExprKind::Number(_)
        | ExprKind::Bool(_)
        | ExprKind::Null
        | ExprKind::Binary { .. }
        | ExprKind::TemplateLiteral(_) => false,
        ExprKind::Block(items) => items.last().is_some_and(
            |item| matches!(&item.kind, ItemKind::Expr(expr) if may_return_literal(expr, branch)),
        ),
        ExprKind::If {
            branches,
            otherwise,
        } => {
            branches
                .iter()
                .any(|branch| may_return_literal(&branch.body, true))
                || may_return_literal(otherwise, true)
        }
        ExprKind::Match { arms, .. } => arms.iter().any(|arm| may_return_literal(&arm.body, true)),
        _ => true,
    }
}

/// Extract exports from syntax using the current dependency graph.
#[allow(clippy::cognitive_complexity)]
#[allow(clippy::too_many_lines)]
fn resolve_from_source<'a>(
    resolved_path: &Path,
    program: &Program,
    graph: &mut ImportGraph,
    tsconfig_paths: &TsconfigPaths,
    cache: &mut Option<&mut ResolveCache>,
    overlay: &impl Fn(&Path) -> Option<&'a str>,
) -> ResolvedImports {
    let mut imports = ResolvedImports::default();

    // Also resolve transitive imports from the imported file
    let mut transitive = resolve_imports_inner(
        resolved_path,
        program,
        graph,
        tsconfig_paths,
        cache,
        overlay,
    );
    // Warm receipts need discovery evidence, not cloned/flattened exports.
    // Transitive traversal above still reads content and records every edge.
    if graph.discovery_only {
        return imports;
    }
    imports.probe_module = resolved_path.to_owned();
    let imported_constructor_names: HashSet<_> = program
        .items
        .iter()
        .filter_map(|item| {
            let ItemKind::Import(decl) = &item.kind else {
                return None;
            };
            Some(decl.specifiers.iter().filter_map(|spec| {
                transitive
                    .get(&decl.source)
                    .filter(|module| module.struct_constructors.contains(&spec.name))
                    .map(|_| spec.alias.as_ref().unwrap_or(&spec.name).clone())
            }))
        })
        .flatten()
        .collect();
    for module in transitive.values() {
        imports.probe_scopes.extend(module.probe_scopes.clone());
    }
    let mut probe_scope = ProbeTypeScope::default();
    let mut probe_binding_identities = HashSet::new();
    for item in &program.items {
        let (source, specifiers) = match &item.kind {
            ItemKind::TypeDecl(decl) => {
                probe_scope.declarations.push(decl.clone());
                continue;
            }
            ItemKind::Import(decl) => {
                if !transitive.contains_key(&decl.source) {
                    if !decl.source.starts_with('.') {
                        probe_scope.foreign_imports.push((None, decl.clone()));
                    } else if let Some(dir) = resolved_path.parent()
                        && let Some(path) = resolve_ts_path(dir, &decl.source)
                    {
                        probe_scope.foreign_imports.push((Some(path), decl.clone()));
                    }
                    continue;
                }
                (
                    &decl.source,
                    decl.specifiers
                        .iter()
                        .map(|spec| (&spec.name, spec.alias.as_ref().unwrap_or(&spec.name)))
                        .collect::<Vec<_>>(),
                )
            }
            ItemKind::ReExport(decl) => (
                &decl.source,
                decl.specifiers
                    .iter()
                    .map(|spec| (&spec.name, spec.alias.as_ref().unwrap_or(&spec.name)))
                    .collect::<Vec<_>>(),
            ),
            _ => continue,
        };
        let Some(module) = transitive.get(source) else {
            continue;
        };
        for (exported, local) in specifiers {
            if let Some(decl) = module.record_bindings.get(exported).or_else(|| {
                module
                    .type_decls
                    .iter()
                    .rev()
                    .find(|decl| decl.exported && decl.name == *exported)
            }) {
                // Importing and forwarding one symbol is one binding in the
                // producer namespace, even through different barrel paths.
                let identity = module.origins.get(exported).map_or_else(
                    || (module.probe_module.clone(), 0, 0, exported.clone()),
                    |(path, span)| (path.clone(), span.start, span.end, String::new()),
                );
                if !probe_binding_identities.insert((local.clone(), identity)) {
                    continue;
                }
                probe_scope.type_bindings.push((
                    local.clone(),
                    module.probe_module.clone(),
                    exported.clone(),
                    decl.type_params.clone(),
                ));
            }
        }
    }
    // Keep private catalog values inside their producer's probe namespace.
    // A consumer can shadow the name without changing the imported type.
    if !probe_scope.declarations.is_empty() {
        let mut referenced = HashSet::new();
        for declaration in &probe_scope.declarations {
            collect_type_decl_type_names(declaration, &mut referenced);
        }
        for item in &program.items {
            if let ItemKind::Const(decl) = &item.kind
                && let ConstBinding::Name(name) = &decl.binding
                && referenced.contains(name)
                && let Some(annotation) = decl
                    .type_ann
                    .clone()
                    .or_else(|| literal_contract(&decl.value))
            {
                probe_scope.constants.push((name.clone(), annotation));
            }
        }
    }
    imports
        .probe_scopes
        .insert(resolved_path.to_owned(), probe_scope);
    let mut factories = HashMap::new();
    for item in &program.items {
        match &item.kind {
            ItemKind::ForBlock(block)
                if block.trait_name.as_deref().is_some_and(|name| name != "Eq") =>
            {
                if let Some(name) = block.type_name.base_name() {
                    factories.insert(name.clone(), format!("{name}__make"));
                }
            }
            ItemKind::Import(import) => {
                if let Some(module) = transitive.get(&import.source) {
                    for spec in &import.specifiers {
                        if module.record_factories.contains_key(&spec.name) {
                            let local = spec.alias.as_ref().unwrap_or(&spec.name);
                            factories.insert(local.clone(), format!("{local}__make"));
                        }
                    }
                }
            }
            _ => {}
        }
    }

    // Only explicit re-exports forward callable bindings. Ordinary dependencies
    // contribute signature types, but a bare importer cannot import their functions.
    for item in &program.items {
        let ItemKind::ReExport(decl) = &item.kind else {
            continue;
        };
        let Some(module) = transitive.get(&decl.source) else {
            continue;
        };
        for spec in &decl.specifiers {
            if module.internal_names.contains(&spec.name) {
                continue;
            }
            let name = spec.alias.as_ref().unwrap_or(&spec.name);
            if let Some(declaration) = module.record_bindings.get(&spec.name).or_else(|| {
                module
                    .type_decls
                    .iter()
                    .rev()
                    .find(|ty| ty.exported && ty.name == spec.name)
            }) {
                // A re-export renames the nominal declaration itself. Turning a
                if module.struct_constructors.contains(&spec.name) {
                    imports.struct_constructors.insert(name.clone());
                }
                // struct into a structural alias here discards its impl owner.
                let exported = if matches!(declaration.def, TypeDef::Record(_)) {
                    let mut exported = declaration.clone();
                    exported.name.clone_from(name);
                    exported
                } else {
                    crate::record_resolution::binding(declaration, name, item.span)
                };
                imports
                    .record_bindings
                    .insert(name.clone(), exported.clone());
                if module.record_factories.contains_key(&spec.name) {
                    imports
                        .record_factories
                        .insert(name.clone(), format!("{name}__make"));
                }
                if let Some(origin) = module.origins.get(&spec.name) {
                    imports.origins.insert(name.clone(), origin.clone());
                }
                if module.method_namespaces.contains(&spec.name) {
                    imports.method_namespaces.insert(name.clone());
                }
                imports.type_decls.push(exported);
                for block in &module.for_blocks {
                    if block.trait_name.as_deref().is_some_and(|name| name != "Eq")
                        || block.type_name.base_name().as_deref() != Some(spec.name.as_str())
                    {
                        continue;
                    }
                    let mut forwarded = block.clone();
                    forwarded.functions.retain(|function| !function.internal);
                    if forwarded.functions.is_empty() {
                        continue;
                    }
                    if let TypeExprKind::Named { name: receiver, .. } =
                        &mut forwarded.type_name.kind
                    {
                        receiver.clone_from(name);
                    }
                    imports.method_namespaces.insert(name.clone());
                    imports.for_blocks.push(forwarded);
                }
            }
            if let Some(func) = module.function_decls.iter().find(|f| f.name == spec.name) {
                let mut exported = func.clone();
                if let Some(alias) = &spec.alias {
                    exported.name.clone_from(alias);
                }
                imports.function_decls.push(exported);
            } else if module.const_names.contains(&spec.name) {
                imports.const_names.push(name.clone());
                if let Some(annotation) = module.const_annotations.get(&spec.name) {
                    imports
                        .const_annotations
                        .insert(name.clone(), annotation.clone());
                }
            }
            if let Some(scope) = module.value_type_scopes.get(&spec.name) {
                imports
                    .value_type_scopes
                    .insert(name.clone(), scope.clone());
            }
        }
    }

    // Transitive declarations are needed to expand records, but do not
    // introduce bindings into this module's exported signatures.
    let mut native_names = HashSet::new();
    let mut type_origins = HashMap::new();
    let mut type_sources = HashMap::new();
    for item in &program.items {
        match &item.kind {
            ItemKind::TypeDecl(decl) => {
                native_names.insert(&decl.name);
                type_origins.insert(decl.name.clone(), resolved_path.to_owned());
            }
            ItemKind::Import(decl) => {
                let Some(module) = transitive.get(&decl.source) else {
                    continue;
                };
                for spec in &decl.specifiers {
                    if let Some(alias) = &spec.alias
                        && let Some(declaration) =
                            module.record_bindings.get(&spec.name).or_else(|| {
                                module
                                    .type_decls
                                    .iter()
                                    .rev()
                                    .find(|ty| ty.exported && ty.name == spec.name)
                            })
                    {
                        let mut renamed =
                            crate::record_resolution::binding(declaration, alias, spec.span);
                        native_names.insert(alias);
                        renamed.exported = false;
                        imports.type_decls.push(renamed);
                        if let Some((origin, _)) = module.origins.get(&spec.name) {
                            type_origins.insert(alias.clone(), origin.clone());
                        }
                    }
                    if spec.alias.is_none()
                        && module
                            .type_decls
                            .iter()
                            .any(|ty| ty.exported && ty.name == spec.name)
                    {
                        native_names.insert(&spec.name);
                        if let Some((origin, _)) = module.origins.get(&spec.name) {
                            type_origins.insert(spec.name.clone(), origin.clone());
                            type_sources.insert(&spec.name, &decl.source);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    // Capture producer evidence before merging consumes dependency bindings.
    // Cache within this graph only: editor overlays/config changes start a new graph.
    let mut reflected_values = HashSet::new();
    for item in &program.items {
        if let ItemKind::TypeDecl(declaration) = &item.kind {
            collect_type_decl_type_names(declaration, &mut reflected_values);
        }
    }
    let needs_literal_evidence = program.items.iter().any(|item| match &item.kind {
        ItemKind::TypeDecl(decl) => decl.attrs.brand && !decl.attrs.validators.is_empty(),
        ItemKind::Function(decl) => {
            decl.exported
                && (decl.overload
                    || (decl.return_type.is_none()
                        && (decl.async_fn
                            || crate::checker::body_has_promise_await(&decl.body)
                            || may_return_literal(&decl.body, false)))
                    || decl.params.iter().any(|param| param.type_ann.is_none()))
        }
        ItemKind::ForBlock(block) => block
            .functions
            .iter()
            .any(|decl| block.exports(decl) && decl.return_type.is_none()),
        ItemKind::Const(declaration) => declaration.type_ann.is_none()
            && (declaration.exported || matches!(&declaration.binding, ConstBinding::Name(name) if reflected_values.contains(name)))
            && literal_contract(&declaration.value).is_none(),
        _ => false,
    });
    if needs_literal_evidence && !graph.literal_evidence.contains_key(resolved_path) {
        let types = {
            crate::timings::record_path("checked", resolved_path);
            let _check = crate::timings::CHECK.start();
            crate::checker::Checker::with_imports(transitive.clone())
                .check_with_types(program)
                .2
        };
        let signatures = program
            .items
            .iter()
            .flat_map(|item| match &item.kind {
                ItemKind::Function(decl) => std::slice::from_ref(decl),
                ItemKind::ForBlock(block) => block.functions.as_slice(),
                _ => &[],
            })
            .filter_map(|decl| {
                let resolution = types.resolution();
                if !decl.exported
                    || !(decl.params.iter().any(|param| param.type_ann.is_none())
                        || decl.overload
                        || resolution.inferred_returns.contains_key(&decl.body.id))
                {
                    return None;
                }
                let mut function = ImportedFunction::from(decl);
                if let Some(dispatch) = resolution.overloads.get(&decl.body.id) {
                    let convert = |ty| {
                        crate::checker::inferred_type_annotation(ty, decl.body.span, &mut |id| {
                            resolution
                                .generic_names
                                .get(&id)
                                .cloned()
                                .unwrap_or_default()
                        })
                    };
                    let cases = dispatch
                        .cases
                        .iter()
                        .map(|(input, output)| Some((convert(input)?, convert(output)?)))
                        .collect::<Option<Vec<_>>>()?;
                    if function.return_type.is_none() && !function.async_fn {
                        function.return_type = convert(&crate::checker::Type::TsUnion(
                            dispatch.cases.iter().map(|(_, ty)| ty.clone()).collect(),
                        ));
                    }
                    function.dispatch = Some(ImportedDispatch {
                        slot: dispatch.slot,
                        cases,
                    });
                }
                if let Some(generics) = resolution.inferred_generics.get(&decl.body.id) {
                    function.type_params.extend(generics.iter().cloned());
                }
                for param in &mut function.params {
                    if param.type_ann.is_none() {
                        param.type_ann = resolution.inferred_params.get(&param.span).cloned();
                    }
                }
                if function.return_type.is_none() {
                    function.return_type = resolution.inferred_returns.get(&decl.body.id).cloned();
                    if function.async_fn
                        && let Some(ret) = &function.return_type
                        && let TypeExprKind::Named {
                            name, type_args, ..
                        } = &ret.kind
                        && name == "Promise"
                        && type_args.len() == 1
                    {
                        function.return_type = Some(type_args[0].clone());
                    }
                }
                Some((decl.body.id, function))
            })
            .collect();
        graph
            .inferred_signatures
            .insert(resolved_path.to_owned(), signatures);
        // Retain exposed return/value contracts, not the whole checked HIR.
        let returns = program
            .items
            .iter()
            .filter_map(|item| match &item.kind {
                ItemKind::Function(decl) if decl.exported && decl.return_type.is_none() => {
                    let id = decl.body.id;
                    types.get(&id).map(|ty| (id, ty.clone()))
                }
                ItemKind::Const(declaration)
                    if (declaration.exported && declaration.type_ann.is_none())
                        || matches!(&declaration.binding, ConstBinding::Name(name) if reflected_values.contains(name)) =>
                {
                    let id = declaration.value.id;
                    types.get(&id).map(|ty| (id, ty.clone()))
                }
                _ => None,
            })
            .chain(
                program
                    .items
                    .iter()
                    .flat_map(|item| {
                        let ItemKind::TypeDecl(decl) = &item.kind else {
                            return &[][..];
                        };
                        decl.attrs.validators.as_slice()
                    })
                    .filter_map(|validator| {
                        types
                            .get(&validator.predicate.id)
                            .map(|ty| (validator.predicate.id, ty.clone()))
                    }),
            )
            .collect();
        graph
            .literal_evidence
            .insert(resolved_path.to_owned(), returns);
    }
    let inferred_types = graph.literal_evidence.get(resolved_path);

    // Merge in source order. The same source can occur in multiple imports.
    let mut bound_types = Vec::new();
    let mut bound_origins = Vec::new();
    for item in &program.items {
        let source = match &item.kind {
            ItemKind::Import(decl) => &decl.source,
            ItemKind::ReExport(decl) => &decl.source,
            _ => continue,
        };
        let Some(mut resolved) = transitive.remove(source) else {
            continue;
        };
        // Keep the actual type binding ahead of incidental dependencies,
        // even when an unrelated imported value also uses this type name.
        for decl in resolved.type_decls {
            if decl.exported && type_sources.get(&decl.name) == Some(&source) {
                if let Some(entry) = resolved.origins.remove_entry(&decl.name) {
                    bound_origins.push(entry);
                }
                // A local alias can forward this binding. Keep its fields in
                // producer scope, just as for a renamed import.
                bound_types.push(resolved.record_bindings.remove(&decl.name).unwrap_or(decl));
            } else {
                imports.type_decls.push(decl);
            }
        }
        imports.origins.extend(resolved.origins);
        imports.type_scopes.extend(resolved.type_scopes);
        imports
            .brand_validator_types
            .extend(resolved.brand_validator_types);
        imports
            .brand_literal_scopes
            .extend(resolved.brand_literal_scopes);
        imports
            .inherited_impls
            .append(&mut resolved.inherited_impls);
        imports.inherited_impls.extend(
            resolved
                .for_blocks
                .into_iter()
                .filter(|block| block.trait_name.is_some()),
        );
        imports.trait_decls.append(&mut resolved.trait_decls);
        for name in resolved.foreign_type_names {
            if !imports.foreign_type_names.contains(&name) {
                imports.foreign_type_names.push(name);
            }
        }
    }
    imports.origins.extend(bound_origins);
    imports.type_decls.extend(bound_types);

    let value_contracts: HashMap<String, TypeExpr> = program
        .items
        .iter()
        .filter_map(|item| {
            let ItemKind::Const(declaration) = &item.kind else {
                return None;
            };
            let ConstBinding::Name(name) = &declaration.binding else {
                return None;
            };
            let contract = declaration
                .type_ann
                .clone()
                .or_else(|| literal_contract(&declaration.value))
                .or_else(|| {
                    inferred_types
                        .and_then(|types| types.get(&declaration.value.id))
                        .and_then(|ty| {
                            let ty = ty.deep_resolved();
                            crate::checker::inferred_type_annotation(
                                &ty,
                                declaration.value.span,
                                &mut |_| String::new(),
                            )
                        })
                });
            contract.map(|contract| (name.clone(), contract))
        })
        .collect();
    // Collect ALL type decls (exported and non-exported) to build a type map
    // for resolving spreads within this file's scope.
    let mut all_type_decls: Vec<TypeDecl> = Vec::new();
    for item in &program.items {
        if let ItemKind::TypeDecl(decl) = &item.kind {
            let mut declaration = decl.clone();
            crate::record_resolution::scope_default_initializers(&mut declaration, resolved_path);
            capture_decl_value_types(&mut declaration, &value_contracts);
            all_type_decls.push(declaration);
        }
    }

    // Include transitive types in the type map so spreads referencing
    // re-exported types can also be resolved.
    let mut type_map: HashMap<String, TypeDecl> = HashMap::new();
    for decl in &imports.type_decls {
        type_map.insert(decl.name.clone(), decl.clone());
    }
    for decl in &all_type_decls {
        type_map.insert(decl.name.clone(), decl.clone());
    }

    // Flatten spreads in all type decls so importers get fully resolved records.
    let flattened_map = flatten_spreads_in_type_decls(&type_map);

    // Collect exported for-blocks first so we can find their type dependencies.
    // `ForBlock::exports` decides which methods leave the module. Codegen
    // reads the same function, so the table below and the emitted `export`
    // keyword name the same set.
    let mut exported_for_blocks = Vec::new();
    for item in &program.items {
        if let ItemKind::ForBlock(block) = &item.kind {
            let mut exported_block = block.clone();
            if let Some(name) = &block.trait_name {
                // The contract, not the spelling on an implementation, controls access.
                let contract = program
                    .items
                    .iter()
                    .find_map(|item| match &item.kind {
                        ItemKind::TraitDecl(t) if &t.name == name => Some(t),
                        _ => None,
                    })
                    .or_else(|| imports.trait_decls.iter().find(|t| &t.name == name));
                if let Some(contract) = contract {
                    if !contract.exported {
                        continue;
                    }
                    for method in &mut exported_block.functions {
                        method.internal = contract.internal;
                    }
                }
            }
            let class_constructor = block.type_name.base_name().is_some_and(|owner| {
                program.items.iter().any(|item| {
                    matches!(&item.kind,
                    ItemKind::TypeDecl(decl) if decl.name == owner && decl.attrs.class.is_some())
                })
            });
            exported_block
                .functions
                .retain(|f| block.exports(f) || (class_constructor && f.name == "constructor"));
            if let Some(signatures) = graph.inferred_signatures.get(resolved_path) {
                for function in &mut exported_block.functions {
                    if let Some(signature) = signatures.get(&function.body.id) {
                        function.type_params = signature.type_params.clone();
                        function.params = signature.params.clone();
                        function.return_type = signature.return_type.clone();
                    }
                }
            }
            if !exported_block.functions.is_empty() {
                exported_block.origin = Some(resolved_path.to_owned());
                exported_for_blocks.push(exported_block);
            }
        }
    }

    // Collect type names referenced in exported signatures and type declarations
    let mut referenced_types: HashSet<String> = HashSet::new();
    for block in &exported_for_blocks {
        for func in &block.functions {
            collect_fn_type_names(func, &mut referenced_types);
        }
    }
    for item in &program.items {
        match &item.kind {
            ItemKind::Function(func) if func.exported => {
                collect_fn_type_names(func, &mut referenced_types);
            }
            ItemKind::TypeDecl(decl) if decl.exported => {
                // Follow the fields importers receive, not a private spread
                // target that has already been flattened out of the export.
                collect_type_decl_type_names(
                    flattened_map.get(&decl.name).unwrap_or(decl),
                    &mut referenced_types,
                );
            }
            _ => {}
        }
    }

    // Track exported type names so we don't duplicate them
    let mut exported_type_names: HashSet<String> = HashSet::new();

    for item in &program.items {
        let name = match &item.kind {
            ItemKind::Function(f) => Some(&f.name),
            ItemKind::TypeDecl(t) => Some(&t.name),
            ItemKind::TraitDecl(t) => Some(&t.name),
            ItemKind::Const(c) => match &c.binding {
                ConstBinding::Name(name) => Some(name),
                binding => {
                    if c.exported {
                        let mut register = |name: &str| {
                            imports.const_names.push(name.to_owned());
                            imports
                                .origins
                                .insert(name.to_owned(), (resolved_path.to_owned(), item.span));
                            if c.internal {
                                imports.internal_names.insert(name.to_owned());
                            }
                        };
                        match binding {
                            ConstBinding::Object(fields) => {
                                fields.iter().for_each(|f| register(f.bound_name()))
                            }
                            ConstBinding::Tuple(names) => names.iter().for_each(|n| register(n)),
                            ConstBinding::Name(_) => unreachable!(),
                        }
                    }
                    None
                }
            },
            _ => None,
        };
        if let Some(name) = name {
            let internal = match &item.kind {
                ItemKind::Function(d) => d.internal,
                ItemKind::TypeDecl(d) => d.internal,
                ItemKind::TraitDecl(d) => d.internal,
                ItemKind::Const(d) => d.internal,
                _ => false,
            };
            if internal {
                imports.internal_names.insert(name.clone());
            }
            imports
                .origins
                .insert(name.clone(), (resolved_path.to_owned(), item.span));
        }
        match &item.kind {
            ItemKind::TypeDecl(decl) if decl.exported => {
                exported_type_names.insert(decl.name.clone());
                if crate::record_resolution::has_struct_constructor_or(
                    &decl.name,
                    |name| type_map.get(name),
                    |name| imported_constructor_names.contains(name),
                ) {
                    imports.struct_constructors.insert(decl.name.clone());
                }
                // Use the flattened version if available
                if let Some(flattened) = flattened_map.get(&decl.name) {
                    imports.type_decls.push(flattened.clone());
                } else {
                    imports
                        .type_decls
                        .push(type_map.get(&decl.name).unwrap_or(decl).clone());
                }
            }
            ItemKind::Function(decl) if decl.exported => {
                let mut function = graph
                    .inferred_signatures
                    .get(resolved_path)
                    .and_then(|functions| functions.get(&decl.body.id))
                    .cloned()
                    .unwrap_or_else(|| ImportedFunction::from(decl));
                if function.return_type.is_none()
                    && let Some(ty) = inferred_types.and_then(|types| types.get(&decl.body.id))
                    && let (Some(values), promise) = {
                        let (payload, promise) = match ty.as_ref() {
                            crate::checker::Type::Promise(inner) => (inner.as_ref(), true),
                            ty => (
                                ty,
                                decl.async_fn || crate::checker::body_has_promise_await(&decl.body),
                            ),
                        };
                        let values = match payload {
                            crate::checker::Type::StringLiteral(value) => {
                                Some(vec![value.as_str()])
                            }
                            ty => ty.as_string_literal_variants(),
                        };
                        (values, promise)
                    }
                {
                    let literal = TypeExpr {
                        kind: TypeExprKind::Named {
                            name: "OneOf".to_string(),
                            type_args: values
                                .into_iter()
                                .map(|value| TypeExpr {
                                    kind: TypeExprKind::StringLiteral(value.to_string()),
                                    span: decl.body.span,
                                })
                                .collect(),
                            bounds: Vec::new(),
                        },
                        span: decl.body.span,
                    };
                    function.return_type = Some(if promise {
                        TypeExpr {
                            kind: TypeExprKind::Named {
                                name: "Promise".to_string(),
                                type_args: vec![literal],
                                bounds: Vec::new(),
                            },
                            span: decl.body.span,
                        }
                    } else {
                        literal
                    });
                }
                imports.function_decls.push(function);
            }
            ItemKind::TraitDecl(decl) if decl.exported => {
                imports.trait_decls.push(decl.clone());
            }
            ItemKind::Const(decl) if decl.exported => {
                if let ConstBinding::Name(name) = &decl.binding {
                    imports.const_names.push(name.clone());
                    if let Some(annotation) = value_contracts.get(name) {
                        collect_type_names(annotation, &mut referenced_types);
                        imports
                            .const_annotations
                            .insert(name.clone(), annotation.clone());
                    }
                }
            }
            _ => {}
        }
    }

    imports.for_blocks.extend(exported_for_blocks);
    for declaration in &imports.type_decls {
        if declaration.exported
            && exported_type_names.contains(&declaration.name)
            && ((!declaration.opaque && matches!(declaration.def, TypeDef::Record(_)))
                || declaration.attrs.eq
                || declaration.attrs.patch.is_some())
        {
            imports.method_namespaces.insert(declaration.name.clone());
        }
    }
    for block in &imports.for_blocks {
        if block.trait_name.as_deref().is_none_or(|name| name == "Eq")
            && let Some(owner) = block.type_name.base_name()
            && exported_type_names.contains(&owner)
            && imports.type_decls.iter().any(|decl| {
                decl.exported
                    && decl.name == owner
                    && matches!(decl.def, TypeDef::Record(_) | TypeDef::Union(_))
            })
        {
            imports.method_namespaces.insert(owner);
        }
    }

    // Exported signatures can reach private declarations through other private
    // declarations. Walk each name once so recursive records stay bounded.
    let mut pending: Vec<_> = referenced_types.iter().cloned().collect();
    while let Some(name) = pending.pop() {
        if let Some(decl) = flattened_map.get(&name).or_else(|| type_map.get(&name)) {
            let mut dependencies = HashSet::new();
            collect_type_decl_type_names(decl, &mut dependencies);
            for dependency in dependencies {
                if !decl.type_params.contains(&dependency)
                    && referenced_types.insert(dependency.clone())
                {
                    pending.push(dependency);
                }
            }
        }
    }

    // Include non-exported types that are referenced by exported signatures
    for decl in &all_type_decls {
        if !exported_type_names.contains(&decl.name) && referenced_types.contains(&decl.name) {
            if let Some(flattened) = flattened_map.get(&decl.name) {
                imports.type_decls.push(flattened.clone());
            } else {
                imports.type_decls.push(decl.clone());
            }
        }
    }

    // An unrelated transitive declaration must not mask a foreign binding.
    for name in &referenced_types {
        if !native_names.contains(name)
            && !crate::type_layout::is_builtin_type(name)
            && !crate::type_layout::is_ts_utility_type(name)
            && !value_contracts.contains_key(name)
        {
            imports.foreign_type_names.push(name.clone());
        }
    }

    // Collect npm/external import declarations so probe_gen can emit them when
    // resolving structural type aliases (e.g. `type Database = DrizzleD1Database<Schema>`
    // needs the drizzle-orm import to be available in the TypeScript probe).
    for item in &program.items {
        if let ItemKind::Import(decl) = &item.kind {
            let is_relative = decl.source.starts_with('.');
            if !is_relative {
                imports.npm_imports.push(decl.clone());
            }
        }
    }

    let mut has_local_signatures = false;
    for item in &program.items {
        let name = match &item.kind {
            ItemKind::Function(func) if func.exported => &func.name,
            ItemKind::Const(decl) if decl.exported && decl.type_ann.is_some() => {
                let ConstBinding::Name(name) = &decl.binding else {
                    continue;
                };
                name
            }
            _ => continue,
        };
        imports
            .value_type_scopes
            .insert(name.clone(), resolved_path.to_owned());
        has_local_signatures = true;
    }
    if has_local_signatures {
        imports.type_scopes.insert(
            resolved_path.to_owned(),
            ImportTypeScope {
                type_decls: imports.type_decls.clone(),
                type_origins,
                foreign_type_names: imports.foreign_type_names.clone(),
            },
        );
    }
    for declaration in all_type_decls.iter().filter(|decl| decl.exported) {
        if crate::record_resolution::factory(
            &declaration.name,
            |name| type_map.get(name).map(|decl| decl.def.clone()),
            &factories,
        )
        .is_some()
        {
            imports.record_factories.insert(
                declaration.name.clone(),
                format!("{}__make", declaration.name),
            );
        }
    }
    if let Some(types) = inferred_types {
        for decl in &all_type_decls {
            if !decl.attrs.brand || decl.attrs.validators.is_empty() {
                continue;
            }
            let mut generics = HashMap::new();
            let mut parameters = decl.type_params.iter();
            let signatures: Option<Vec<_>> = decl
                .attrs
                .validators
                .iter()
                .map(|validator| {
                    crate::checker::inferred_type_annotation(
                        types.get(&validator.predicate.id)?,
                        validator.span,
                        &mut |id| {
                            generics
                                .entry(id)
                                .or_insert_with(|| {
                                    parameters
                                        .next()
                                        .cloned()
                                        .unwrap_or_else(|| format!("T{id}"))
                                })
                                .clone()
                        },
                    )
                })
                .collect();
            if let Some(signatures) = signatures {
                imports
                    .brand_validator_types
                    .insert(decl.name.clone(), signatures);
            }
        }
    }
    if all_type_decls
        .iter()
        .any(|decl| decl.attrs.brand && !decl.attrs.validators.is_empty())
    {
        let bindings: HashMap<_, _> = program
            .items
            .iter()
            .filter_map(|item| match &item.kind {
                ItemKind::Function(function) => Some((function.name.as_str(), item)),
                ItemKind::Const(decl) if !decl.mutable => match &decl.binding {
                    crate::parser::ast::ConstBinding::Name(name) => Some((name.as_str(), item)),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        let mut pending = Vec::new();
        for decl in &all_type_decls {
            for validator in &decl.attrs.validators {
                crate::walk::walk_expr(&validator.predicate, &mut |expr| {
                    if let crate::parser::ast::ExprKind::Identifier(name) = &expr.kind {
                        pending.push(name.clone());
                    }
                });
            }
        }
        let mut seen = HashSet::new();
        let mut items = Vec::new();
        while let Some(name) = pending.pop() {
            if !seen.insert(name.clone()) {
                continue;
            }
            let Some(item) = bindings.get(name.as_str()) else {
                continue;
            };
            crate::walk::walk_item(item, &mut |expr| {
                if let crate::parser::ast::ExprKind::Identifier(name) = &expr.kind {
                    pending.push(name.clone());
                }
            });
            items.push((*item).clone());
        }
        imports.brand_literal_scopes.insert(
            resolved_path.display().to_string(),
            Program {
                items,
                span: program.span,
                resolution: Default::default(),
                recovery: Vec::new(),
            },
        );
    }
    nominal_scope::finish(&mut imports, &type_map, &all_type_decls, resolved_path);

    imports
}

fn resolve_imports_inner<'a>(
    file_path: &Path,
    program: &Program,
    graph: &mut ImportGraph,
    tsconfig_paths: &TsconfigPaths,
    cache: &mut Option<&mut ResolveCache>,
    overlay: &impl Fn(&Path) -> Option<&'a str>,
) -> HashMap<String, ResolvedImports> {
    let mut results = HashMap::new();

    for item in &program.items {
        let source = match &item.kind {
            ItemKind::Import(decl) => &decl.source,
            ItemKind::ReExport(decl) => &decl.source,
            _ => continue,
        };
        if results.contains_key(source) {
            continue;
        }
        let diagnostic_start = graph.diagnostics.len();
        if let Some(resolved) = resolve_single_import(
            source,
            graph,
            tsconfig_paths,
            cache,
            overlay,
            file_path,
            item.span,
        ) {
            results.insert(source.clone(), resolved);
        }
        // Diagnostic has no filename field: retain the original location in its
        // message, but underline the root import that led to that failure.
        for diagnostic in &mut graph.diagnostics[diagnostic_start..] {
            diagnostic.span = item.span;
        }
    }
    if graph.runtime_enabled
        && let Some(edges) = graph.edges.get_mut(file_path)
    {
        runtime::classify_edges(program, &results, edges);
    }

    results
}

fn import_diagnostic(
    importer: &Path,
    source: &str,
    span: crate::lexer::span::Span,
    message: impl std::fmt::Display,
) -> crate::diagnostic::Diagnostic {
    crate::diagnostic::Diagnostic::error(
        format!(
            "{}:{}:{}: import {source:?}: {message}",
            importer.display(),
            span.line,
            span.column
        ),
        span,
    )
}

/// Flatten record type spreads in a set of type declarations.
///
/// This resolves `...OtherType` entries in record types by looking up the
/// spread target in the provided type map and inlining its fields. This
/// ensures that exported types have no unresolved spread references, so
/// importers don't need the spread target in their own scope.
fn flatten_spreads_in_type_decls(
    type_map: &HashMap<String, TypeDecl>,
) -> HashMap<String, TypeDecl> {
    let mut result = HashMap::new();

    for (name, decl) in type_map {
        let TypeDef::Record(entries) = &decl.def else {
            continue;
        };

        let has_spreads = entries.iter().any(|e| matches!(e, RecordEntry::Spread(_)));
        if !has_spreads {
            continue;
        }

        let mut flat_fields: Vec<RecordEntry> = Vec::new();

        for entry in entries {
            match entry {
                RecordEntry::Field(_) => {
                    flat_fields.push(entry.clone());
                }
                RecordEntry::Spread(spread) => {
                    // Look up the spread target type in the file's type map
                    if let Some(target_decl) = type_map.get(&spread.type_name)
                        && let TypeDef::Record(target_entries) = &target_decl.def
                    {
                        // Recursively flatten the target if it also has spreads
                        let resolved_entries =
                            resolve_spread_entries(target_entries, type_map, &mut HashSet::new());
                        for target_entry in resolved_entries {
                            if let RecordEntry::Field(_) = &target_entry {
                                flat_fields.push(target_entry);
                            }
                        }
                    }
                    // Unknown spread targets are left out; the checker will report the error
                }
            }
        }

        let mut flattened = decl.clone();
        flattened.def = TypeDef::Record(flat_fields);
        result.insert(name.clone(), flattened);
    }

    result
}

/// Recursively resolve spread entries, handling chains like A spreads B spreads C.
fn resolve_spread_entries(
    entries: &[RecordEntry],
    type_map: &HashMap<String, TypeDecl>,
    visited: &mut HashSet<String>,
) -> Vec<RecordEntry> {
    let mut result = Vec::new();

    for entry in entries {
        match entry {
            RecordEntry::Field(_) => {
                result.push(entry.clone());
            }
            RecordEntry::Spread(spread) => {
                // Guard against circular spreads
                if visited.contains(&spread.type_name) {
                    continue;
                }
                visited.insert(spread.type_name.clone());

                if let Some(target_decl) = type_map.get(&spread.type_name)
                    && let TypeDef::Record(target_entries) = &target_decl.def
                {
                    let resolved = resolve_spread_entries(target_entries, type_map, visited);
                    result.extend(resolved);
                }

                visited.remove(&spread.type_name);
            }
        }
    }

    result
}

/// Resolve a relative import path to a TypeScript file.
/// Include adjacent declarations as well as implementation and index modules.
/// Used when the import doesn't resolve to a `.tg` file.
pub fn resolve_ts_path(base_dir: &Path, source: &str) -> Option<PathBuf> {
    let base = base_dir.join(source);
    let extension = base.extension().and_then(|extension| extension.to_str());
    if matches!(extension, Some("ts" | "tsx")) && base.is_file() {
        return Some(base);
    }
    for ext in ["ts", "tsx", "d.ts"] {
        let candidate = if matches!(extension, Some("ts" | "tsx" | "js" | "jsx")) {
            base.with_extension(ext)
        } else {
            base.with_added_extension(ext)
        };
        if candidate.is_file() {
            return Some(candidate);
        }
    }

    for ext in ["ts", "tsx", "d.ts"] {
        let candidate = base.join("index").with_extension(ext);
        if candidate.is_file() {
            return Some(candidate);
        }
    }

    None
}

/// Resolve a relative import path to an actual file path.
/// Tries `source.tg` first, then `source/index.tg`.
#[cfg(test)]
fn resolve_path(base_dir: &Path, source: &str) -> Option<PathBuf> {
    resolve_path_if(base_dir, source, Path::is_file)
}

fn resolve_path_if(
    base_dir: &Path,
    source: &str,
    mut exists: impl FnMut(&Path) -> bool,
) -> Option<PathBuf> {
    let base = base_dir.join(source);
    if let Some(ext) = base.extension().and_then(|ext| ext.to_str()) {
        match ext {
            "tg" => return exists(&base).then_some(base),
            "ts" | "tsx" | "js" | "jsx" | "mts" | "cts" | "mjs" | "cjs" | "json" => return None,
            _ => {}
        }
    }
    // `./service.server` names `service.server.tg`, never `service.tg`.
    let candidate = base.with_added_extension("tg");
    if exists(&candidate) {
        return Some(candidate);
    }
    let index_candidate = base.join("index.tg");
    if exists(&index_candidate) {
        return Some(index_candidate);
    }

    None
}

/// Direct type dependencies, including private names needed for hydration.
pub(crate) fn collect_type_decl_type_names(decl: &TypeDecl, names: &mut HashSet<String>) {
    match &decl.def {
        TypeDef::Record(fields) => {
            for entry in fields {
                match entry {
                    RecordEntry::Field(field) => collect_type_names(&field.type_ann, names),
                    RecordEntry::Spread(spread) => {
                        names.insert(spread.type_name.clone());
                        if let Some(ty) = &spread.type_expr {
                            collect_type_names(ty, names);
                        }
                    }
                }
            }
        }
        TypeDef::Union(variants) => {
            for variant in variants {
                for field in &variant.fields {
                    collect_type_names(&field.type_ann, names);
                }
            }
        }
        TypeDef::Alias(type_expr) => {
            collect_type_names(type_expr, names);
        }
        TypeDef::StringLiteralUnion(_) => {}
    }
}

pub(crate) fn collect_fn_type_names(func: &FunctionDecl, names: &mut HashSet<String>) {
    for param in &func.params {
        if let Some(type_ann) = &param.type_ann {
            collect_type_names(type_ann, names);
        }
    }
    if let Some(ret) = &func.return_type {
        collect_type_names(ret, names);
    }
}

/// Recursively collect named type references from a type expression.
pub(crate) fn collect_type_names(type_expr: &TypeExpr, names: &mut HashSet<String>) {
    match &type_expr.kind {
        TypeExprKind::Named {
            name, type_args, ..
        } => {
            names.insert(name.clone());
            for arg in type_args {
                collect_type_names(arg, names);
            }
        }
        TypeExprKind::Array(inner) => collect_type_names(inner, names),
        TypeExprKind::Tuple(parts) => {
            for part in parts {
                collect_type_names(part, names);
            }
        }
        TypeExprKind::Function {
            params,
            return_type,
            type_params,
        } => {
            for param in params {
                collect_type_names(&param.type_ann, names);
            }
            collect_type_names(return_type, names);
            for parameter in type_params {
                names.remove(&parameter.name);
                for bound in &parameter.bounds {
                    names.insert(bound.clone());
                }
                if let Some(default) = &parameter.default {
                    collect_type_names(default, names);
                }
            }
        }
        TypeExprKind::Record(fields) => {
            for field in fields {
                collect_type_names(&field.type_ann, names);
            }
        }
        TypeExprKind::TypeOf(name) => {
            // typeof references a value binding, not a type — but the root name
            // should still be tracked for import resolution
            let root = name.split('.').next().unwrap_or(name);
            names.insert(root.to_string());
        }
        TypeExprKind::Intersection(types) => {
            for ty in types {
                collect_type_names(ty, names);
            }
        }
        TypeExprKind::StringLiteral(_) => {}
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn config_lookup_is_scoped_to_one_resolution() {
        let root = tempfile::tempdir().unwrap();
        let nested = root.path().join("src/nested");
        std::fs::create_dir_all(&nested).unwrap();
        let outer = root.path().join("tsconfig.json");
        std::fs::write(&outer, "{}").unwrap();
        let mut graph = ImportGraph::default();
        assert_eq!(graph.config(&nested), Some(outer));
        let inner = nested.join("tsconfig.json");
        std::fs::write(&inner, "{}").unwrap();
        assert_eq!(ImportGraph::default().config(&nested), Some(inner));
    }

    #[test]
    fn config_lookup_keeps_nearest_sibling_config() {
        let root = tempfile::tempdir().unwrap();
        let first = root.path().join("src/first");
        let second = root.path().join("src/second/nested");
        std::fs::create_dir_all(&first).unwrap();
        std::fs::create_dir_all(&second).unwrap();
        let outer = root.path().join("tsconfig.json");
        let inner = root.path().join("src/second/tsconfig.json");
        std::fs::write(&outer, "{}").unwrap();
        std::fs::write(&inner, "{}").unwrap();
        let mut graph = ImportGraph::default();
        assert_eq!(graph.config(&first), Some(outer));
        assert_eq!(graph.config(&second), Some(inner));
    }

    #[test]
    #[ignore = "scaled micro-measurement"]
    fn measure_thousand_file_sibling_configs() {
        let root = tempfile::tempdir().unwrap();
        let directories: Vec<_> = (0..100)
            .map(|index| {
                let path = root.path().join(format!("src/a/b/c/module{index}"));
                std::fs::create_dir_all(&path).unwrap();
                path
            })
            .collect();
        std::fs::write(root.path().join("tsconfig.json"), "{}").unwrap();
        let start = std::time::Instant::now();
        for directory in &directories {
            std::hint::black_box(find_tsconfig_from(directory));
        }
        let uncached = start.elapsed();
        let mut graph = ImportGraph::default();
        let start = std::time::Instant::now();
        for directory in &directories {
            std::hint::black_box(graph.config(directory));
        }
        eprintln!(
            "1000 files in 100 sibling directories, first lookups: uncached {uncached:?}, graph-local {:?}",
            start.elapsed()
        );
    }

    #[test]
    #[ignore = "scaled micro-measurement"]
    fn measure_thousand_file_config_lookup() {
        let root = tempfile::tempdir().unwrap();
        let nested = root.path().join("src/a/b/c");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(root.path().join("tsconfig.json"), "{}").unwrap();
        let start = std::time::Instant::now();
        for _ in 0..1000 {
            std::hint::black_box(find_tsconfig_from(&nested));
        }
        let uncached = start.elapsed();
        let start = std::time::Instant::now();
        let mut graph = ImportGraph::default();
        for _ in 0..1000 {
            std::hint::black_box(graph.config(&nested));
        }
        eprintln!(
            "1000 same-directory config lookups: uncached {uncached:?}, graph-local {:?}",
            start.elapsed()
        );
    }

    #[test]
    fn candidate_probes_refresh_between_analyses() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("leaf.tg");
        let mut dependencies = HashSet::new();
        let mut probes = HashMap::new();
        let mut cache = ResolveCache::new();
        assert!(!dependency_exists(
            &path,
            &mut dependencies,
            &mut probes,
            &mut Some(&mut cache),
            &|_| None,
        ));
        assert!(dependencies.contains(&path));
        std::fs::write(&path, "export let value = 1").unwrap();
        assert!(dependency_exists(
            &path,
            &mut HashSet::new(),
            &mut HashMap::new(),
            &mut Some(&mut cache),
            &|_| None,
        ));
        std::fs::remove_file(&path).unwrap();
        assert!(!dependency_exists(
            &path,
            &mut HashSet::new(),
            &mut HashMap::new(),
            &mut Some(&mut cache),
            &|_| None,
        ));
        assert!(dependency_exists(
            &path,
            &mut HashSet::new(),
            &mut HashMap::new(),
            &mut Some(&mut cache),
            &|_| Some("export const value = 2"),
        ));
    }

    #[cfg(unix)]
    #[test]
    fn symlink_probe_with_trailing_separator_does_not_hide_target_overlay() {
        let (_dir, base) = setup_files(&[
            ("main.tg", ""),
            ("sub/real.tg", "export struct Disk { value: number }"),
        ]);
        let base = base.canonicalize().unwrap();
        let link = base.join("link.tg");
        std::os::unix::fs::symlink("sub/real.tg", &link).unwrap();
        let target = base.join("sub/real.tg").canonicalize().unwrap();
        let overlay = "export struct Overlay { value: string }";
        let program = parse_program(
            "import { Disk } from \"./link.tg/\"\nimport { Overlay } from \"./link.tg\"",
        );
        let (imports, dependencies, diagnostics) = resolve_imports_checked(
            &base.join("main.tg"),
            &program,
            &TsconfigPaths::default(),
            &mut ResolveCache::default(),
            |path| (path == target).then_some(overlay),
        );
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        assert_eq!(imports["./link.tg/"].type_decls[0].name, "Disk");
        assert_eq!(imports["./link.tg"].type_decls[0].name, "Overlay");
        assert!(dependencies.contains(&target));
        assert!(dependencies.contains(&link));
    }

    #[test]
    #[ignore = "scaled micro-measurement"]
    fn measure_thousand_file_candidate_probes() {
        let root = tempfile::tempdir().unwrap();
        let paths: Vec<_> = (0..100)
            .map(|index| {
                let path = root.path().join(format!("leaf{index}.tg"));
                std::fs::write(&path, "export let value = 1").unwrap();
                path
            })
            .collect();
        // 1,000 importers with ten shared dependencies: 10,000 edge probes.
        let start = std::time::Instant::now();
        for index in 0..10_000 {
            let path = dependency_path(&paths[index % paths.len()]);
            std::hint::black_box(path.is_file());
        }
        let uncached = start.elapsed();
        let mut probes = HashMap::new();
        let mut dependencies = HashSet::new();
        let start = std::time::Instant::now();
        for index in 0..10_000 {
            std::hint::black_box(dependency_exists(
                &paths[index % paths.len()],
                &mut dependencies,
                &mut probes,
                &mut None,
                &|_| None,
            ));
        }
        eprintln!(
            "1000-file shared graph probes: uncached {uncached:?}, graph-local {:?}",
            start.elapsed()
        );
        assert_eq!(dependencies.len(), paths.len());
    }

    #[test]
    fn checked_graph_reports_nested_cycles_at_root_import() {
        let (_dir, base) = setup_files(&[
            (
                "a.tg",
                "import { B } from \"./b\"\nexport struct A { x: number }",
            ),
            (
                "b.tg",
                "import { A } from \"./a\"\nexport struct B { x: number }",
            ),
        ]);
        let program = parse_program("import { A } from \"./a\"");
        let (_, _, diagnostics) = resolve_imports_checked(
            &base.join("main.tg"),
            &program,
            &TsconfigPaths::default(),
            &mut ResolveCache::default(),
            |_| None,
        );
        assert_eq!(diagnostics.len(), 1);
        assert!(diagnostics[0].message.contains("circular import"));
        assert!(diagnostics[0].message.contains("b.tg"));
        assert_eq!(diagnostics[0].span, program.items[0].span);
    }

    #[test]
    fn checked_graph_reports_nested_invalid_sources() {
        let (_dir, base) = setup_files(&[
            (
                "a.tg",
                "import { B } from \"./b\"\nexport struct A { x: number }",
            ),
            ("b.tg", "export type"),
        ]);
        let program = parse_program("import { A } from \"./a\"");
        let (_, _, diagnostics) = resolve_imports_checked(
            &base.join("main.tg"),
            &program,
            &TsconfigPaths::default(),
            &mut ResolveCache::default(),
            |_| None,
        );
        assert_eq!(diagnostics.len(), 1);
        assert!(diagnostics[0].message.contains("invalid source"));
        assert!(diagnostics[0].message.contains("a.tg"));
        assert_eq!(diagnostics[0].span, program.items[0].span);
    }

    #[test]
    fn nested_graph_uses_producer_aliases() {
        let (_dir, base) = setup_files(&[
            (
                "consumer/tsconfig.json",
                r##"{"compilerOptions":{"paths":{"#/*":["./wrong/*"]}}}"##,
            ),
            (
                "producer/tsconfig.json",
                r##"{"compilerOptions":{"paths":{"#/*":["./src/*"]}}}"##,
            ),
            (
                "producer/src/index.tg",
                "import { Leaf } from \"#/leaf\"\nexport struct Result { ...Leaf }",
            ),
            (
                "producer/src/leaf.tg",
                "export struct Leaf { value: number }",
            ),
        ]);
        let program = parse_program("import { Result } from \"../producer/src/index\"");
        let (resolved, deps, diagnostics) = resolve_imports_checked(
            &base.join("consumer/main.tg"),
            &program,
            &TsconfigPaths::from_project_dir(&base.join("consumer")),
            &mut ResolveCache::default(),
            |_| None,
        );
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        assert!(deps.contains(&base.join("producer/src/leaf.tg")));
        assert!(
            resolved["../producer/src/index"]
                .type_decls
                .iter()
                .any(|decl| decl.name == "Leaf")
        );
    }

    #[cfg(unix)]
    #[test]
    fn checked_graph_propagates_direct_and_nested_workspace_errors() {
        let (_dir, base) = setup_files(&[
            (
                "package.json",
                r#"{"private":true,"workspaces":["packages/*"]}"#,
            ),
            (
                "packages/lib/package.json",
                r#"{"name":"lib","exports":{".":{"tangi":"./src/index.tg"}}}"#,
            ),
            (
                "packages/lib/src/index.tg",
                "export struct Model { x: number }",
            ),
            (
                "entry.tg",
                "import { Model } from \"lib/missing\"\nexport struct Entry { x: number }",
            ),
        ]);
        fs::create_dir_all(base.join("node_modules")).unwrap();
        std::os::unix::fs::symlink(base.join("packages/lib"), base.join("node_modules/lib"))
            .unwrap();
        for source in [
            "import { Model } from \"lib/missing\"",
            "import { Entry } from \"./entry\"",
        ] {
            let program = parse_program(source);
            let (_, _, diagnostics) = resolve_imports_checked(
                &base.join("main.tg"),
                &program,
                &TsconfigPaths::default(),
                &mut ResolveCache::default(),
                |_| None,
            );
            assert_eq!(diagnostics.len(), 1);
            assert!(diagnostics[0].message.contains("lib/missing"));
            assert_eq!(diagnostics[0].span, program.items[0].span);
        }
    }

    #[test]
    fn dependency_fingerprints_are_evicted_for_missing_or_invalid_sources() {
        let (_dir, base) = setup_files(&[("leaf.tg", "export struct Leaf { x: number }")]);
        let root = base.join("main.tg");
        let program = parse_program("import { Leaf } from \"./leaf\"");
        let paths = TsconfigPaths::default();
        let mut cache = ResolveCache::default();
        let (_, deps) = resolve_imports_cached(&root, &program, &paths, &mut cache, |_| None);
        assert_eq!(
            dependency_hashes(&cache, &deps).unwrap()[&base.join("leaf.tg")],
            crate::build::cache::ModuleInterface::fingerprint(b"export struct Leaf { x: number }"),
        );
        fs::write(base.join("leaf.tg"), "export type").unwrap();
        let (_, deps) = resolve_imports_cached(&root, &program, &paths, &mut cache, |_| None);
        assert!(dependency_hashes(&cache, &deps).is_none());
        fs::write(base.join("leaf.tg"), "export struct Leaf { x: number }").unwrap();
        resolve_imports_cached(&root, &program, &paths, &mut cache, |_| None);
        fs::remove_file(base.join("leaf.tg")).unwrap();
        let (_, deps) = resolve_imports_cached(&root, &program, &paths, &mut cache, |_| None);
        assert!(dependency_hashes(&cache, &deps).is_none());
        assert!(!cache.contains_key(&base.join("leaf.tg")));
    }

    #[test]
    fn warm_resolution_preserves_shared_dependencies_across_import_branches() {
        let (_dir, base) = setup_files(&[
            (
                "left.tg",
                "import { Leaf } from \"./leaf\"\nexport struct Left { ...Leaf }",
            ),
            (
                "right.tg",
                "import { Leaf } from \"./leaf\"\nexport struct Right { ...Leaf }",
            ),
            ("leaf.tg", "export struct Leaf { value: number }"),
        ]);
        let root = base.join("main.tg");
        let program =
            parse_program("import { Left } from \"./left\"\nimport { Right } from \"./right\"");
        let mut cache = ResolveCache::default();
        for _ in 0..2 {
            let (imports, deps) = resolve_imports_cached(
                &root,
                &program,
                &TsconfigPaths::default(),
                &mut cache,
                |_| None,
            );
            assert!(deps.contains(&base.join("leaf.tg")));
            for source in ["./left", "./right"] {
                assert!(
                    imports[source]
                        .type_decls
                        .iter()
                        .any(|decl| decl.name == "Leaf")
                );
            }
        }
    }

    fn assert_warm_matches_clean(
        root: &Path,
        program: &Program,
        paths: &TsconfigPaths,
        cache: &mut ResolveCache,
    ) -> (HashMap<String, ResolvedImports>, HashSet<PathBuf>) {
        let warm = resolve_imports_cached(root, program, paths, cache, |_| None);
        let clean = resolve_imports_with_paths(root, program, paths);
        assert_eq!(
            serde_json::to_value(&warm.0).unwrap(),
            serde_json::to_value(&clean.0).unwrap()
        );
        assert_eq!(warm.1, clean.1);
        warm
    }

    #[test]
    fn warm_resolution_tracks_transitive_edits_creation_deletion_and_shadowing() {
        let (_dir, base) = setup_files(&[
            (
                "entry.tg",
                "import { Leaf } from \"./leaf\"\nexport struct Entry { ...Leaf }",
            ),
            ("leaf/index.tg", "export struct Leaf { before: number }"),
        ]);
        let root = base.join("main.tg");
        let program = parse_program("import { Entry } from \"./entry\"");
        let paths = TsconfigPaths::default();
        let mut cache = ResolveCache::default();
        assert_warm_matches_clean(&root, &program, &paths, &mut cache);
        let (_, deps) = assert_warm_matches_clean(&root, &program, &paths, &mut cache);
        assert!(deps.contains(&base.join("leaf.tg")));
        assert!(deps.contains(&base.join("leaf/index.tg").canonicalize().unwrap()));
        fs::write(
            base.join("leaf/index.tg"),
            "export struct Leaf { changed: string }",
        )
        .unwrap();
        assert_warm_matches_clean(&root, &program, &paths, &mut cache);
        fs::write(
            base.join("leaf.tg"),
            "export struct Leaf { shadow: boolean }",
        )
        .unwrap();
        let (_, deps) = assert_warm_matches_clean(&root, &program, &paths, &mut cache);
        assert!(!deps.contains(&base.join("leaf/index.tg")));
        fs::remove_file(base.join("leaf.tg")).unwrap();
        assert_warm_matches_clean(&root, &program, &paths, &mut cache);
        fs::remove_file(base.join("leaf/index.tg")).unwrap();
        let (_, deps) = assert_warm_matches_clean(&root, &program, &paths, &mut cache);
        assert!(deps.contains(&base.join("leaf.tg")));
        assert!(deps.contains(&base.join("leaf/index.tg")));
        fs::write(
            base.join("leaf.tg"),
            "export struct Leaf { created: number }",
        )
        .unwrap();
        assert_warm_matches_clean(&root, &program, &paths, &mut cache);
    }

    #[test]
    fn warm_resolution_uses_current_alias_configuration() {
        let (_dir, base) = setup_files(&[
            (
                "entry.tg",
                "import { Leaf } from \"leaf\"\nexport struct Entry { ...Leaf }",
            ),
            ("one/leaf.tg", "export struct Leaf { one: number }"),
            ("two/leaf.tg", "export struct Leaf { two: string }"),
        ]);
        let root = base.join("main.tg");
        let program = parse_program("import { Entry } from \"./entry\"");
        let mut cache = ResolveCache::default();
        for directory in ["one", "two", "one"] {
            let paths = TsconfigPaths {
                mappings: vec![("leaf".into(), vec![base.join(directory).join("leaf")])],
                base_url: None,
            };
            let (_, deps) = assert_warm_matches_clean(&root, &program, &paths, &mut cache);
            assert!(deps.contains(&base.join(directory).join("leaf.tg")));
        }
    }

    #[test]
    fn warm_resolution_tracks_nested_unsaved_modules_and_overlay_edits() {
        let (_dir, base) = setup_files(&[(
            "entry.tg",
            "import { Leaf } from \"./unsaved/../nested/leaf\"\nexport struct Entry { ...Leaf }",
        )]);
        let root = base.join("main.tg");
        let program = parse_program("import { Entry } from \"./entry\"");
        let paths = TsconfigPaths::default();
        let mut cache = ResolveCache::default();
        for text in [
            "import { Deep } from \"./deeper/value\"\nexport struct Leaf { ...Deep }",
            "import { Deep } from \"./deeper/value\"\nexport struct Leaf { extra: string, ...Deep }",
        ] {
            for deep in [
                "export struct Deep { first: number }",
                "export struct Deep { second: string }",
            ] {
                let overlay = |path: &Path| {
                    if path == base.join("nested/leaf.tg") {
                        Some(text)
                    } else if path == base.join("nested/deeper/value.tg") {
                        Some(deep)
                    } else {
                        None
                    }
                };
                let warm = resolve_imports_cached(&root, &program, &paths, &mut cache, overlay);
                let clean = resolve_imports_cached(
                    &root,
                    &program,
                    &paths,
                    &mut ResolveCache::default(),
                    overlay,
                );
                assert_eq!(
                    serde_json::to_value(&warm.0).unwrap(),
                    serde_json::to_value(&clean.0).unwrap()
                );
                assert_eq!(warm.1, clean.1);
                assert!(warm.1.contains(&base.join("nested/deeper/value.tg")));
                assert!(
                    warm.0["./entry"]
                        .type_decls
                        .iter()
                        .any(|decl| decl.name == "Deep")
                );
            }
        }
        let (disk, _) = assert_warm_matches_clean(&root, &program, &paths, &mut cache);
        assert!(
            !disk["./entry"]
                .type_decls
                .iter()
                .any(|decl| decl.name == "Deep")
        );
    }

    // ── tsconfig claims a specifier (#1465) ──────────────────

    /// `baseUrl` makes a bare specifier a path. E013 must not read one
    /// as a package and print "bun add src".
    #[test]
    fn claims_a_bare_specifier_that_base_url_resolves() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("src/lib")).unwrap();
        std::fs::write(root.path().join("src/lib/helper.ts"), "export const x = 1;").unwrap();
        let paths = TsconfigPaths {
            mappings: Vec::new(),
            base_url: Some(root.path().to_path_buf()),
        };

        assert!(paths.claims("src/lib/helper"));
    }

    /// The file is missing but the directory is there, so the specifier
    /// is still a path this project got wrong, not a package.
    #[test]
    fn claims_a_base_url_directory_even_when_the_file_is_missing() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("src/lib")).unwrap();
        let paths = TsconfigPaths {
            mappings: Vec::new(),
            base_url: Some(root.path().to_path_buf()),
        };

        assert!(paths.claims("src/lib/typo"));
    }

    /// A real package name must stay unclaimed, or `baseUrl` would hide
    /// every missing package in the project.
    #[test]
    fn does_not_claim_a_package_name_under_base_url() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("src")).unwrap();
        let paths = TsconfigPaths {
            mappings: Vec::new(),
            base_url: Some(root.path().to_path_buf()),
        };

        assert!(!paths.claims("react"));
        assert!(!paths.claims("@scope/thing"));
    }

    /// Without `baseUrl` nothing is claimed by path, so the fallback
    /// base that the probe tsconfig uses must not leak in here.
    #[test]
    fn does_not_claim_anything_without_an_explicit_base_url() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("src/lib")).unwrap();
        std::fs::write(root.path().join("src/lib/helper.ts"), "export const x = 1;").unwrap();
        let paths = TsconfigPaths {
            mappings: Vec::new(),
            base_url: None,
        };

        assert!(!paths.claims("src/lib/helper"));
    }

    use super::*;
    use std::fs;
    use tempfile::TempDir;

    #[test]
    fn jsonc_preserves_strings_and_source_positions() {
        let text = r#"{
          "url": "https://example.org/a/*b*/,}",
          "escaped": "\"//", /* π
          */ "list": [1, // comment
          ], // trailing
        }"#;
        let clean = strip_jsonc_comments(text);
        assert_eq!(clean.len(), text.len());
        assert_eq!(clean.lines().count(), text.lines().count());
        let value: serde_json::Value = serde_json::from_str(&clean).unwrap();
        assert_eq!(value["url"], "https://example.org/a/*b*/,}");
        assert_eq!(value["escaped"], "\"//");
        assert_eq!(value["list"], serde_json::json!([1]));
        assert!(serde_json::from_str::<serde_json::Value>(&strip_jsonc_comments("{} /*")).is_err());
    }

    #[test]
    fn project_inputs_tracks_inheritance_and_workspace_environment() {
        let (_dir, base) = setup_files(&[
            ("package.json", r#"{"workspaces":["packages/*"]}"#),
            ("bun.lock", ""),
            ("bun.lockb", ""),
            ("tsconfig.json", "{}"),
            ("config/shared.json", "{}"),
            ("config/first.json", r#"{"extends":"./shared.json"}"#),
            ("config/second.json", r#"{"extends":"./shared.json"}"#),
            ("packages/app/package.json", "{}"),
            (
                "packages/app/tsconfig.json",
                r#"{"extends":["../../config/first","../../config/second.json","@vendor/config"]}"#,
            ),
            ("packages/app/src/main.tg", ""),
            ("packages/other/package.json", "{}"),
        ]);
        let mut expected = [
            "package.json",
            "bun.lock",
            "bun.lockb",
            "config/shared.json",
            "config/first.json",
            "config/second.json",
            "packages/app/package.json",
            "packages/app/tsconfig.json",
        ]
        .map(|path| base.join(path).canonicalize().unwrap())
        .to_vec();
        expected.sort();
        let inputs = project_inputs(&base.join("packages/app/src"));
        for path in expected {
            assert!(inputs.contains(&path), "{}", path.display());
        }
        let other = project_inputs(&base.join("packages/other"));
        assert!(other.contains(&base.join("tsconfig.json").canonicalize().unwrap()));
        assert!(!other.contains(&base.join("packages/app/tsconfig.json")));
    }

    #[test]
    fn project_inputs_keeps_broken_bases_for_recovery() {
        let (_dir, base) = setup_files(&[
            (
                "tsconfig.json",
                r#"{"extends":["./missing","./bad.json","./cycle.json","./good.json"]}"#,
            ),
            ("bad.json", "{"),
            ("cycle.json", r#"{"extends":"./tsconfig.json"}"#),
            ("good.json", r#"{"extends":"./nested/base.json"}"#),
        ]);
        let inputs = project_inputs(&base);
        for path in [
            "tsconfig.json",
            "missing",
            "missing.json",
            "bad.json",
            "cycle.json",
            "good.json",
            "nested/base.json",
        ] {
            assert!(
                inputs.contains(&dependency_path(&base.join(path))),
                "{path}"
            );
        }
        fs::write(base.join("missing.json"), "{}").unwrap();
        fs::write(base.join("bad.json"), "{}").unwrap();
        fs::write(base.join("cycle.json"), "{}").unwrap();
        fs::create_dir(base.join("nested")).unwrap();
        fs::write(base.join("nested/base.json"), "{}").unwrap();
        let recovered = project_inputs(&base);
        assert!(recovered.contains(&base.join("nested/base.json").canonicalize().unwrap()));
        assert!(!recovered.contains(&base.join("nested/base.json.json")));
    }

    #[test]
    fn inherited_aliases_keep_the_declaring_config_directory() {
        let (_dir, base) = setup_files(&[
            (
                "config/base.json",
                r#"{"compilerOptions":{"paths":{"@/*":["../lib/*"]}}}"#,
            ),
            ("app/tsconfig.json", r#"{"extends":"../config/base"}"#),
            ("lib/value.tg", "export struct Model { x: number }"),
        ]);
        let paths = TsconfigPaths::from_project_dir(&base.join("app"));
        let ImportSource::Tangi(path) = classify_import(&base.join("app"), "@/value", &paths)
        else {
            panic!("inherited alias must resolve Tangi source");
        };
        assert_eq!(
            path.canonicalize().unwrap(),
            base.join("lib/value.tg").canonicalize().unwrap()
        );
        let program = parse_program("import { Model } from \"@/value\"");
        let imports = resolve_imports(&base.join("app/main.tg"), &program, &paths);
        assert_eq!(imports["@/value"].type_decls[0].name, "Model");
    }

    #[test]
    fn inherited_base_url_resolves_transitive_tangi_imports() {
        let (_dir, base) = setup_files(&[
            (
                "config/base.json",
                r#"{"compilerOptions":{"baseUrl":"../lib"}}"#,
            ),
            ("app/tsconfig.json", r#"{"extends":"../config/base.json"}"#),
            ("lib/value.tg", "export struct Model { x: number }"),
            (
                "lib/entry.tg",
                "import { Model } from \"value\"\nexport struct Entry { ...Model }",
            ),
        ]);
        let paths = TsconfigPaths::from_project_dir(&base.join("app"));
        let program = parse_program("import { Entry } from \"entry\"");
        let (imports, deps) =
            resolve_imports_with_paths(&base.join("app/main.tg"), &program, &paths);
        assert!(
            imports["entry"]
                .type_decls
                .iter()
                .any(|decl| decl.name == "Entry")
        );
        assert!(deps.contains(&base.join("lib/value.tg").canonicalize().unwrap()));
    }

    #[test]
    fn classifier_respects_explicit_foreign_extensions_and_alias_patterns() {
        let (_dir, base) = setup_files(&[
            (
                "tsconfig.json",
                r#"{"compilerOptions":{"paths":{"exact":["value.tg"],"@/*.tg":["*.tg"],"@/special/*":["foreign/*"],"@/*":["*"]}}}"#,
            ),
            ("value.tg", ""),
            ("value.ts", ""),
            ("foreign/value.ts", ""),
            ("special/value.tg", ""),
        ]);
        let paths = TsconfigPaths::from_project_dir(&base);
        assert_eq!(
            classify_import(&base, "./value.ts", &paths),
            ImportSource::Foreign
        );
        assert!(matches!(
            classify_import(&base, "./value", &paths),
            ImportSource::Tangi(_)
        ));
        assert!(matches!(
            classify_import(&base, "exact", &paths),
            ImportSource::Tangi(_)
        ));
        assert!(!paths.matches("exact/child"));
        assert!(matches!(
            classify_import(&base, "@/value.tg", &paths),
            ImportSource::Tangi(_)
        ));
        assert_eq!(
            classify_import(&base, "@/special/value", &paths),
            ImportSource::Foreign
        );
        assert_eq!(
            classify_import(&base, "some-package", &paths),
            ImportSource::Foreign
        );
    }

    #[test]
    fn cyclic_config_inheritance_terminates() {
        let (_dir, base) = setup_files(&[
            ("tsconfig.json", r#"{"extends":"./base.json"}"#),
            ("base.json", r#"{"extends":"./tsconfig.json"}"#),
        ]);
        assert!(ParsedTsconfig::from_project_dir(&base).is_none());
    }

    /// Helper: create a temp dir, write files, and return (TempDir, base_path).
    fn setup_files(files: &[(&str, &str)]) -> (TempDir, PathBuf) {
        let dir = TempDir::new().unwrap();
        for (name, content) in files {
            let path = dir.path().join(name);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(&path, content).unwrap();
        }
        let base = dir.path().to_path_buf();
        (dir, base)
    }

    /// Helper: parse a source string into a Program.
    fn parse_program(source: &str) -> Program {
        Parser::new(source).parse_program().unwrap()
    }

    // ── Path resolution ───────────────────────────────────────────

    #[test]
    fn resolve_path_fl_suffix() {
        let (_dir, base) = setup_files(&[("types.tg", "const x = 1")]);
        let result = resolve_path(&base, "./types");
        assert!(result.is_some());
        assert!(result.unwrap().ends_with("types.tg"));
    }

    #[test]
    fn resolve_path_index_fallback() {
        let (_dir, base) = setup_files(&[("utils/index.tg", "const y = 2")]);
        let result = resolve_path(&base, "./utils");
        assert!(result.is_some());
        assert!(result.unwrap().ends_with("index.tg"));
    }

    #[test]
    fn resolve_path_prefer_fl_over_index() {
        let (_dir, base) =
            setup_files(&[("mod.tg", "const a = 1"), ("mod/index.tg", "const b = 2")]);
        let result = resolve_path(&base, "./mod");
        assert!(result.is_some());
        // Should prefer mod.tg
        assert!(result.unwrap().ends_with("mod.tg"));
    }

    #[test]
    fn resolve_path_missing_file() {
        let (_dir, base) = setup_files(&[]);
        let result = resolve_path(&base, "./nonexistent");
        assert!(result.is_none());
    }

    // ── Empty / no-import programs ────────────────────────────────

    #[test]
    fn empty_program_no_imports() {
        let (_dir, base) = setup_files(&[("main.tg", "")]);
        let main_path = base.join("main.tg");
        let program = parse_program("");
        let result = resolve_imports(&main_path, &program, &TsconfigPaths::default());
        assert!(result.is_empty());
    }

    #[test]
    fn program_without_imports() {
        let (_dir, base) = setup_files(&[("main.tg", "const x = 1")]);
        let main_path = base.join("main.tg");
        let program = parse_program("const x = 1");
        let result = resolve_imports(&main_path, &program, &TsconfigPaths::default());
        assert!(result.is_empty());
    }

    // ── npm imports skipped ───────────────────────────────────────

    #[test]
    fn npm_imports_skipped() {
        let (_dir, base) = setup_files(&[("main.tg", "")]);
        let main_path = base.join("main.tg");
        let program = parse_program("import { useState } from \"react\"");
        let result = resolve_imports(&main_path, &program, &TsconfigPaths::default());
        assert!(result.is_empty());
    }

    // ── Exported types, functions, consts extracted ────────────────

    #[test]
    fn exported_type_extracted() {
        let (_dir, base) = setup_files(&[
            ("main.tg", ""),
            ("types.tg", "export struct User { name: string }"),
        ]);
        let main_path = base.join("main.tg");
        let program = parse_program("import { User } from \"./types\"");
        let result = resolve_imports(&main_path, &program, &TsconfigPaths::default());
        let resolved = result.get("./types").unwrap();
        assert_eq!(resolved.type_decls.len(), 1);
        assert_eq!(resolved.type_decls[0].name, "User");
    }

    #[test]
    fn exported_function_extracted() {
        let (_dir, base) =
            setup_files(&[("main.tg", ""), ("helpers.tg", "export fn greet() { 1 }")]);
        let main_path = base.join("main.tg");
        let program = parse_program("import { greet } from \"./helpers\"");
        let result = resolve_imports(&main_path, &program, &TsconfigPaths::default());
        let resolved = result.get("./helpers").unwrap();
        assert_eq!(resolved.function_decls.len(), 1);
        assert_eq!(resolved.function_decls[0].name, "greet");
    }

    #[test]
    fn bare_import_sees_only_public_functions_of_the_immediate_module() {
        let (_dir, base) = setup_files(&[
            ("main.tg", ""),
            (
                "leaf.tg",
                "export fn helper() { 1 }\nexport fn shared() { 2 }",
            ),
            (
                "middle.tg",
                r#"import { helper } from "./leaf"
export { shared as renamed } from "./leaf"
export fn local() { helper() }"#,
            ),
        ]);
        let program = parse_program(r#"import from "./middle""#);
        let modules = resolve_imports(&base.join("main.tg"), &program, &TsconfigPaths::default());
        let names: Vec<_> = modules["./middle"]
            .function_decls
            .iter()
            .map(|f| f.name.as_str())
            .collect();
        assert_eq!(names, ["renamed", "local"]);
    }

    #[test]
    fn exported_const_extracted() {
        let (_dir, base) = setup_files(&[("main.tg", ""), ("config.tg", "export const MAX = 100")]);
        let main_path = base.join("main.tg");
        let program = parse_program("import { MAX } from \"./config\"");
        let result = resolve_imports(&main_path, &program, &TsconfigPaths::default());
        let resolved = result.get("./config").unwrap();
        assert_eq!(resolved.const_names, vec!["MAX".to_string()]);
    }

    // ── Non-exported items excluded ───────────────────────────────

    #[test]
    fn non_exported_items_excluded() {
        let (_dir, base) = setup_files(&[
            ("main.tg", ""),
            (
                "internal.tg",
                "struct Secret { key: string }\nfn helper() { 1 }\nconst private = 42",
            ),
        ]);
        let main_path = base.join("main.tg");
        let program = parse_program("import { Secret } from \"./internal\"");
        let result = resolve_imports(&main_path, &program, &TsconfigPaths::default());
        let resolved = result.get("./internal").unwrap();
        assert!(resolved.type_decls.is_empty());
        assert!(resolved.function_decls.is_empty());
        assert!(resolved.const_names.is_empty());
    }

    // ── Multiple imports from same module ─────────────────────────

    #[test]
    fn multiple_imports_same_module() {
        let (_dir, base) = setup_files(&[
            ("main.tg", ""),
            (
                "lib.tg",
                "export struct A { x: number }\nexport fn b() { 1 }",
            ),
        ]);
        let main_path = base.join("main.tg");
        let program = parse_program("import { A } from \"./lib\"\nimport { b } from \"./lib\"");
        let result = resolve_imports(&main_path, &program, &TsconfigPaths::default());
        // Should only resolve once
        assert_eq!(result.len(), 1);
        let resolved = result.get("./lib").unwrap();
        assert!(!resolved.type_decls.is_empty());
        assert!(!resolved.function_decls.is_empty());
    }

    // ── For-block exports ─────────────────────────────────────────

    #[test]
    fn for_block_exported_functions() {
        let (_dir, base) = setup_files(&[
            ("main.tg", ""),
            (
                "ext.tg",
                "impl User { export fn greet(self): string { self.name } }",
            ),
        ]);
        let main_path = base.join("main.tg");
        let program = parse_program("import { User } from \"./ext\"");
        let result = resolve_imports(&main_path, &program, &TsconfigPaths::default());
        let resolved = result.get("./ext").unwrap();
        // The exported for-block function should be present
        assert!(!resolved.for_blocks.is_empty());
        assert_eq!(resolved.for_blocks[0].functions.len(), 1);
    }

    #[test]
    fn block_level_export_for_exports_all_methods() {
        // `export impl X { ... }` should export every method in the block,
        // matching per-method `export fn` behavior.
        let (_dir, base) = setup_files(&[
            ("main.tg", ""),
            (
                "ext.tg",
                "export impl User {\n    fn greet(self): string { self.name }\n    fn shout(self): string { self.name }\n}",
            ),
        ]);
        let main_path = base.join("main.tg");
        let program = parse_program("import { User } from \"./ext\"");
        let result = resolve_imports(&main_path, &program, &TsconfigPaths::default());
        let resolved = result.get("./ext").unwrap();
        assert_eq!(resolved.for_blocks.len(), 1);
        assert_eq!(resolved.for_blocks[0].functions.len(), 2);
        assert!(resolved.for_blocks[0].functions.iter().all(|f| f.exported));
    }

    // ── Missing files handled gracefully ──────────────────────────

    #[test]
    fn missing_import_file_no_panic() {
        let (_dir, base) = setup_files(&[("main.tg", "")]);
        let main_path = base.join("main.tg");
        let program = parse_program("import { foo } from \"./missing\"");
        let result = resolve_imports(&main_path, &program, &TsconfigPaths::default());
        // Missing file should not appear in results
        assert!(!result.contains_key("./missing"));
    }

    // ── Edge cases ────────────────────────────────────────────────

    #[test]
    fn dotted_relative_import() {
        let (_dir, base) = setup_files(&[("sub/main.tg", ""), ("lib.tg", "export const X = 1")]);
        let main_path = base.join("sub/main.tg");
        let program = parse_program("import { X } from \"../lib\"");
        let result = resolve_imports(&main_path, &program, &TsconfigPaths::default());
        assert!(result.contains_key("../lib"));
    }

    #[test]
    fn exported_trait_extracted() {
        let (_dir, base) = setup_files(&[
            ("main.tg", ""),
            (
                "traits.tg",
                "export trait Display { fn show(self): string }",
            ),
        ]);
        let main_path = base.join("main.tg");
        let program = parse_program("import { Display } from \"./traits\"");
        let result = resolve_imports(&main_path, &program, &TsconfigPaths::default());
        let resolved = result.get("./traits").unwrap();
        assert_eq!(resolved.trait_decls.len(), 1);
        assert_eq!(resolved.trait_decls[0].name, "Display");
    }

    #[test]
    fn resolve_index_in_subdir() {
        let (_dir, base) = setup_files(&[
            ("main.tg", ""),
            ("components/index.tg", "export fn Button() { 1 }"),
        ]);
        let main_path = base.join("main.tg");
        let program = parse_program("import { Button } from \"./components\"");
        let result = resolve_imports(&main_path, &program, &TsconfigPaths::default());
        let resolved = result.get("./components").unwrap();
        assert_eq!(resolved.function_decls.len(), 1);
    }

    // ── Spread flattening during import ──────────────────────────

    #[test]
    fn spread_flattened_on_export() {
        // WithRating is not exported, but Product uses ...WithRating.
        // The resolver should flatten the spread so importers get a flat record.
        let (_dir, base) = setup_files(&[
            ("main.tg", ""),
            (
                "types.tg",
                "struct WithRating { rating: number }\nexport struct Product { ...WithRating, title: string }",
            ),
        ]);
        let main_path = base.join("main.tg");
        let program = parse_program("import { Product } from \"./types\"");
        let result = resolve_imports(&main_path, &program, &TsconfigPaths::default());
        let resolved = result.get("./types").unwrap();

        // Product should be present
        assert_eq!(resolved.type_decls.len(), 1);
        let product = &resolved.type_decls[0];
        assert_eq!(product.name, "Product");

        // The record should have no spreads — they should be flattened to fields
        if let TypeDef::Record(entries) = &product.def {
            for entry in entries {
                assert!(
                    matches!(entry, RecordEntry::Field(_)),
                    "expected all entries to be fields after flattening, but found a spread"
                );
            }
            // Should have both rating and title fields
            let field_names: Vec<&str> = entries
                .iter()
                .filter_map(|e| e.as_field().map(|f| f.name.as_str()))
                .collect();
            assert!(
                field_names.contains(&"rating"),
                "expected flattened field 'rating', got: {:?}",
                field_names
            );
            assert!(
                field_names.contains(&"title"),
                "expected field 'title', got: {:?}",
                field_names
            );
        } else {
            panic!("expected Product to be a Record type");
        }
    }

    #[test]
    fn spread_chain_flattened_on_export() {
        // A spreads into B, B spreads into C — C should be fully flat.
        let (_dir, base) = setup_files(&[
            ("main.tg", ""),
            (
                "types.tg",
                "struct A { x: number }\nstruct B { ...A, y: string }\nexport struct C { ...B, z: boolean }",
            ),
        ]);
        let main_path = base.join("main.tg");
        let program = parse_program("import { C } from \"./types\"");
        let result = resolve_imports(&main_path, &program, &TsconfigPaths::default());
        let resolved = result.get("./types").unwrap();

        let c_decl = &resolved.type_decls[0];
        assert_eq!(c_decl.name, "C");

        if let TypeDef::Record(entries) = &c_decl.def {
            let field_names: Vec<&str> = entries
                .iter()
                .filter_map(|e| e.as_field().map(|f| f.name.as_str()))
                .collect();
            assert_eq!(
                field_names.len(),
                3,
                "expected 3 fields, got: {:?}",
                field_names
            );
            assert!(field_names.contains(&"x"));
            assert!(field_names.contains(&"y"));
            assert!(field_names.contains(&"z"));
        } else {
            panic!("expected C to be a Record type");
        }
    }

    // ── TypeScript path resolution ───────────────────────────────

    #[test]
    fn resolve_ts_path_ts_suffix() {
        let (_dir, base) = setup_files(&[("utils.ts", "export function foo() {}")]);
        let result = resolve_ts_path(&base, "./utils");
        assert!(result.is_some());
        assert!(result.unwrap().ends_with("utils.ts"));
    }

    #[test]
    fn resolve_ts_path_tsx_suffix() {
        let (_dir, base) = setup_files(&[("Button.tsx", "export function Button() {}")]);
        let result = resolve_ts_path(&base, "./Button");
        assert!(result.is_some());
        assert!(result.unwrap().ends_with("Button.tsx"));
    }

    #[test]
    fn resolve_ts_path_prefers_ts_over_tsx() {
        let (_dir, base) = setup_files(&[
            ("mod.ts", "export const a = 1"),
            ("mod.tsx", "export const b = 2"),
        ]);
        let result = resolve_ts_path(&base, "./mod");
        assert!(result.is_some());
        assert!(result.unwrap().ends_with("mod.ts"));
    }

    #[test]
    fn resolve_ts_path_index_fallback() {
        let (_dir, base) = setup_files(&[("utils/index.ts", "export const x = 1")]);
        let result = resolve_ts_path(&base, "./utils");
        assert!(result.is_some());
        assert!(result.unwrap().ends_with("index.ts"));
    }

    #[test]
    fn resolve_ts_path_missing() {
        let (_dir, base) = setup_files(&[]);
        let result = resolve_ts_path(&base, "./nonexistent");
        assert!(result.is_none());
    }

    #[test]
    fn resolve_ts_path_not_used_when_fl_exists() {
        // When both .tg and .ts exist, resolve_path should find .tg
        // and resolve_ts_path should find .ts — but the resolver
        // only calls resolve_ts_path when .tg resolution fails.
        let (_dir, base) = setup_files(&[
            ("types.tg", "export struct X { y: number }"),
            ("types.ts", "export struct X { y: number }"),
        ]);
        let tg_result = resolve_path(&base, "./types");
        let ts_result = resolve_ts_path(&base, "./types");
        assert!(tg_result.unwrap().ends_with("types.tg"));
        assert!(ts_result.unwrap().ends_with("types.ts"));
    }
}
