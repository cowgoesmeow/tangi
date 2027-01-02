//! In-process TSRS. A project has at most one borrowed immutable revision.
//! No TSRS object ID escapes the snapshot that allocated it.
mod editor;
mod emit;
pub use editor::EditorSymbol;
mod exports;
pub use exports::LinkedExports;
mod globals;
mod inputs;
mod projection;
mod source_graph;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Value, json};
use tsrs_api::{Handler, Response, Session, SessionOptions};
use tsrs_vfs::{FS, bundled, osvfs};

use crate::environment::{Environment, Runtime};

impl Environment {
    pub fn apply_options(&self, options: &mut Value) {
        let libs: &[&str] = match self.runtime {
            Runtime::Browser => &["es2022", "dom", "dom.iterable"],
            Runtime::Worker => &["es2022", "webworker"],
            _ => &["es2022"],
        };
        let mut types: Vec<&str> = match self.runtime {
            Runtime::Node => vec!["node"],
            Runtime::Bun => vec!["bun"],
            _ => Vec::new(),
        };
        for package in &self.types {
            if !Path::new(package).is_absolute() && !types.contains(&package.as_str()) {
                types.push(package);
            }
        }
        options["lib"] = json!(libs);
        options["types"] = json!(types);
        options["customConditions"] = json!(self.effective_conditions());
        options["noLib"] = json!(false);
        options["module"] = json!("esnext");
        options["moduleResolution"] = json!("bundler");
    }
}

#[cfg(test)]
mod environment_tests {
    use super::*;

    fn environment(runtime: Runtime) -> Environment {
        Environment {
            name: runtime.as_str().into(),
            runtime,
            types: vec![],
            conditions: vec![],
            files: vec![],
        }
    }

    #[test]
    fn configured_libs_expose_real_runtime_capabilities() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let dir = tempfile::tempdir_in(root).unwrap();
        let file = dir.path().join("query.ts");
        for (runtime, source) in [
            (Runtime::Es, "const n: number = Math.max(1, 2);"),
            (
                Runtime::Browser,
                "const timer: number = setTimeout(() => {}, 1); fetch('/'); document.title;",
            ),
            (
                Runtime::Worker,
                "const timer: number = setTimeout(() => {}, 1); fetch('/');",
            ),
            (
                Runtime::Node,
                "const timer: NodeJS.Timeout = setTimeout(() => {}, 1); fetch('https://example.com');",
            ),
            (
                Runtime::Bun,
                "Bun.serve({ fetch() { return new Response('ok'); } }); globalThis.Bun.serve; fetch('https://example.com');",
            ),
        ] {
            let mut project = Project::configured(dir.path(), &environment(runtime)).unwrap();
            let snapshot = project.snapshot(&file, source).unwrap();
            assert!(snapshot.diagnostics().unwrap().is_empty(), "{runtime:?}");
            let globals = project.globals(Some(source), true).unwrap();
            if runtime == Runtime::Bun {
                let bun = globals
                    .globals
                    .iter()
                    .find(|(name, _)| name == "Bun")
                    .unwrap();
                assert!(
                    matches!(&bun.1, crate::checker::Type::Record(fields) if fields.iter().any(|(name, _)| name == "serve"))
                );
                assert!(globals.globals.iter().any(|(name, _)| name == "globalThis"));
            }
        }
        for runtime in [Runtime::Es, Runtime::Worker, Runtime::Node] {
            let mut project = Project::configured(dir.path(), &environment(runtime)).unwrap();
            let source = "document.title; Bun.serve({}); globalThis.Bun;";
            assert!(
                !project
                    .snapshot(&file, source)
                    .unwrap()
                    .diagnostics()
                    .unwrap()
                    .is_empty(),
                "{runtime:?}"
            );
        }
    }

    #[test]
    fn configured_ambient_scope_ignores_imported_and_hoisted_globals() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("tsconfig.json"),
            r#"{"compilerOptions":{"types":["leaked"],"lib":["es2022","dom"]}}"#,
        )
        .unwrap();
        let package = dir.path().join("node_modules/@types/leaked");
        std::fs::create_dir_all(&package).unwrap();
        std::fs::write(
            package.join("index.d.ts"),
            "declare const hoistedCapability: number;",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("sdk.d.ts"),
            "export const value: number; declare global { const importedCapability: number; }",
        )
        .unwrap();
        let mut project = Project::configured(dir.path(), &environment(Runtime::Es)).unwrap();
        let file = dir.path().join("query.ts");
        project
            .snapshot(&file, "import {value} from './sdk'; value;")
            .unwrap();
        let revision = project.current.as_ref().unwrap().id;
        let globals = project
            .globals(
                Some("importedCapability hoistedCapability document globalThis.Bun Math"),
                true,
            )
            .unwrap();
        assert!(globals.globals.iter().any(|(name, _)| name == "Math"));
        assert!(!globals.globals.iter().any(|(name, _)| matches!(
            name.as_str(),
            "importedCapability" | "hoistedCapability" | "document" | "Bun"
        )));
        assert_eq!(project.current.as_ref().unwrap().id, revision);
        assert!(project.session.snapshot_data(revision).is_ok());
    }

    #[test]
    fn missing_explicit_declarations_are_actionable() {
        let dir = tempfile::tempdir().unwrap();
        let mut env = environment(Runtime::Es);
        env.types.push("absent-capabilities".into());
        let error = Project::configured(dir.path(), &env).err().unwrap();
        assert!(error.contains("absent-capabilities") && error.contains("install"));
    }

    #[test]
    fn explicit_local_declarations_and_shadowed_names_are_supported() {
        let dir = tempfile::tempdir().unwrap();
        let declarations = dir.path().join("custom.d.ts");
        std::fs::write(&declarations, "declare const customCapability: number;").unwrap();
        let mut env = environment(Runtime::Es);
        env.types.push(declarations.to_str().unwrap().into());
        let mut project = Project::configured(dir.path(), &env).unwrap();
        let file = dir.path().join("query.ts");
        let source = "export {}; const Bun = { serve: () => 1 }; const document = { title: 'local' }; customCapability; Bun.serve(); document.title;";
        assert!(
            project
                .snapshot(&file, source)
                .unwrap()
                .diagnostics()
                .unwrap()
                .is_empty()
        );
        let globals = project.globals(Some(source), true).unwrap();
        assert!(
            globals
                .globals
                .iter()
                .any(|(name, _)| name == "customCapability")
        );
        assert!(
            !globals
                .globals
                .iter()
                .any(|(name, _)| name == "Bun" || name == "document")
        );
    }
}

// TSRS requires an explicit close. Projects and their snapshots can outlive
// one another, so only the last owner may shut down the underlying session.
struct SharedSession(Arc<Session>, Arc<inputs::Inputs>);

impl std::ops::Deref for SharedSession {
    type Target = Session;

    fn deref(&self) -> &Session {
        &self.0
    }
}

pub struct Project {
    root: PathBuf,
    session: Arc<SharedSession>,
    current: Option<Arc<Revision>>,
    dependencies: Vec<PathBuf>,
    source_shape: Option<u64>,
    source_updates: serde_json::Map<String, Value>,
    source_updates_pending: bool,
    pub(crate) environment: Option<Environment>,
    ambient: Option<Arc<Revision>>,
}

struct Revision {
    file: PathBuf,
    id: u64,
    project: u64,
    session: Arc<SharedSession>,
    query_fingerprint: Option<u64>,
    editor_globals: std::sync::OnceLock<Arc<[String]>>,
}

pub struct Snapshot<'p> {
    session: &'p Session,
    id: u64,
    project: u64,
    file: &'p Path,
    source: &'p str,
    revision: Option<Arc<Revision>>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Problem {
    pub code: u32,
    pub start: usize,
    pub end: usize,
    pub message: String,
}

pub struct ForeignType<'s> {
    snapshot: &'s Snapshot<'s>,
    id: u64,
    flags: u64,
    tuple: bool,
}

/// A lazy foreign type retains the exact checker revision that assigned its ID.
#[derive(Clone)]
pub(crate) struct TypeReference {
    revision: Arc<Revision>,
    id: u64,
    flags: u64,
    tuple: bool,
}

pub fn expression_symbol_key(start: usize, end: usize) -> String {
    format!("__tangi_receiver_{start}_{end}")
}

fn number(value: &Value, key: &str) -> Result<u64, String> {
    value[key]
        .as_u64()
        .ok_or_else(|| format!("TSRS: missing numeric {key}"))
}

fn request(session: &Session, method: &str, params: &Value) -> Result<Value, String> {
    #[cfg(all(test, target_os = "linux"))]
    profile::request(method);
    let body = serde_json::to_vec(params).map_err(|e| e.to_string())?;
    match session
        .handle_request(method, &body)
        .map_err(|e| format!("TSRS {method}: {e}"))?
    {
        Response::Json(text) => {
            serde_json::from_str(&text).map_err(|e| format!("TSRS {method}: {e}"))
        }
        Response::Binary(_) => Err(format!("TSRS {method}: expected JSON")),
    }
}

impl Project {
    pub(super) fn acquire<'a>(
        slot: &'a mut Option<Self>,
        root: &Path,
    ) -> Result<&'a mut Self, String> {
        match slot {
            Some(project) => {
                project.refresh_sources()?;
                Ok(project)
            }
            None => Ok(slot.insert(Self::open(root)?)),
        }
    }

    fn refresh_sources(&mut self) -> Result<(), String> {
        if let Some(changed) = self.session.1.source_updates(&mut self.source_updates) {
            if changed {
                self.ambient = None;
                self.source_updates_pending = true;
            }
        } else {
            *self = match &self.environment {
                Some(environment) => Self::configured(&self.root, environment)?,
                None => Self::open(&self.root)?,
            };
        }
        Ok(())
    }

    pub fn open(root: &Path) -> Result<Self, String> {
        let root = root
            .canonicalize()
            .map_err(|e| format!("{}: {e}", root.display()))?;
        // A verbatim Windows prefix would become the host of a file:// URI.
        #[cfg(windows)]
        let root = crate::environment::absolute(&root);
        let inputs = Arc::new(inputs::Inputs::new(osvfs::fs()));
        // The native compiler may be newer than the installed TypeScript.
        // Having lib.es5.d.ts is not sufficient: an omitted target uses the
        // native compiler's latest standard library (for example ES2026).
        let default_lib = if crate::resolve::find_tsconfig_from(&root).is_some() {
            crate::resolve::with_compiler_options(&root, |options| {
                options
                    .lib
                    .is_none()
                    .then(|| tsrs_tsoptions::get_default_lib_file_name(options))
                    .filter(|_| !options.no_lib.is_true())
            })?
        } else {
            Some("lib.es2022.full.d.ts")
        };
        let options = SessionOptions::new(
            root.to_str().ok_or("non-UTF8 project root")?.into(),
            root.ancestors()
                .map(|dir| dir.join("node_modules/typescript/lib"))
                // TypeScript 7 also ships a launcher-only lib/ directory.
                .find(|dir| {
                    inputs.file_exists(&dir.join("lib.es5.d.ts").to_string_lossy())
                        && default_lib.is_none_or(|name| {
                            inputs.file_exists(&dir.join(name).to_string_lossy())
                        })
                })
                .and_then(|dir| dir.into_os_string().into_string().ok())
                .unwrap_or_else(bundled::lib_path),
            Arc::new(bundled::wrap_fs(inputs.clone())),
            false,
        );
        Ok(Self::in_session(
            root,
            Arc::new(SharedSession(Session::new(options), inputs)),
        ))
    }

    fn in_session(root: PathBuf, session: Arc<SharedSession>) -> Self {
        Self {
            root,
            session,
            current: None,
            dependencies: Vec::new(),
            environment: None,
            source_shape: None,
            source_updates: serde_json::Map::new(),
            source_updates_pending: false,
            ambient: None,
        }
    }

    pub fn configured(root: &Path, environment: &Environment) -> Result<Self, String> {
        Self::open(root)?.with_environment(environment)
    }

    // Targets share the VFS and library cache, not program handles or revisions.
    pub(super) fn for_environment(&self, environment: &Environment) -> Result<Self, String> {
        Self::in_session(self.root.clone(), Arc::clone(&self.session)).with_environment(environment)
    }

    fn with_environment(mut self, environment: &Environment) -> Result<Self, String> {
        let mut options = json!({});
        environment.apply_options(&mut options);
        for package in options["types"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            let installed = self.root.ancestors().any(|dir| {
                let modules = dir.join("node_modules");
                modules.join(package).join("package.json").is_file()
                    || modules
                        .join("@types")
                        .join(package.trim_start_matches('@').replace('/', "__"))
                        .join("package.json")
                        .is_file()
            });
            if !installed {
                return Err(format!(
                    "environment '{}': missing declaration package '{package}'; install it or its @types package",
                    environment.name
                ));
            }
        }
        for path in &environment.types {
            if Path::new(path).is_absolute() && !Path::new(path).is_file() {
                return Err(format!(
                    "environment '{}': declaration file '{path}' does not exist",
                    environment.name
                ));
            }
        }
        self.environment = Some(environment.clone());
        Ok(self)
    }

    /// Canonical TypeScript inputs and manifests read by the latest query.
    pub(super) fn take_dependencies(&mut self) -> Vec<PathBuf> {
        std::mem::take(&mut self.dependencies)
    }

    pub fn snapshot<'p>(
        &'p mut self,
        file: &'p Path,
        source: &'p str,
    ) -> Result<Snapshot<'p>, String> {
        self.refresh_sources()?;
        self.snapshot_in_revision(file, source)
    }

    /// Query the revision already selected by acquisition or import analysis.
    pub(super) fn snapshot_in_revision<'p>(
        &'p mut self,
        file: &'p Path,
        source: &'p str,
    ) -> Result<Snapshot<'p>, String> {
        #[cfg(windows)]
        let file = &crate::environment::absolute(file);
        let graph =
            source_graph::SourceGraph::collect_configured(file, source, self.environment.as_ref())?;
        self.snapshot_with_graph(file, source, graph)
    }

    fn query_config(
        &self,
        file: &Path,
        graph: &source_graph::SourceGraph,
    ) -> Result<Value, String> {
        let options = json!({
                "strict":true,"noEmit":true,"skipLibCheck":true,"noUnusedLocals":false,
                "noUnusedParameters":false,"composite":false,"incremental":false
        });
        let mut config = json!({"files":[file],"include":[]});
        config["compilerOptions"] = options;
        // TSRS defaults to no automatic @types. Tangi discovers visible
        // packages unless the project (including its bases) sets `types`.
        if self.environment.is_none()
            && crate::resolve::with_compiler_options(&self.root, |options| options.types.is_none())?
        {
            config["compilerOptions"]["types"] = json!(["*"]);
        }
        if let Some(path) = crate::resolve::find_tsconfig_from(&self.root) {
            config["extends"] = json!(path);
        } else {
            config["compilerOptions"]["module"] = json!("esnext");
            config["compilerOptions"]["moduleResolution"] = json!("bundler");
            config["compilerOptions"]["target"] = json!("es2022");
            config["compilerOptions"]["jsx"] = json!("preserve");
        }
        graph.configure(&mut config);
        if let Some(environment) = &self.environment {
            environment.apply_options(&mut config["compilerOptions"]);
            // A tsconfig typeRoots override must not hide the selected
            // profile or redirect explicit declarations to unrelated roots.
            let roots: Vec<PathBuf> = self
                .root
                .ancestors()
                .flat_map(|dir| [dir.join("node_modules/@types"), dir.join("node_modules")])
                .collect();
            config["compilerOptions"]["typeRoots"] = json!(roots);
            let files = config["files"]
                .as_array_mut()
                .ok_or("TSRS: missing input files")?;
            for path in &environment.types {
                if Path::new(path).is_absolute() {
                    files.push(json!(path));
                }
            }
        }
        Ok(config)
    }

    fn snapshot_with_graph<'p>(
        &'p mut self,
        file: &Path,
        source: &'p str,
        mut graph: source_graph::SourceGraph,
    ) -> Result<Snapshot<'p>, String> {
        // Content-only source edits reuse parsed libraries. Discovery/config
        // changes still retire the VFS; graph topology changes retire its query.
        let shape = graph.shape(file);
        if self.source_shape.is_some_and(|old| old != shape) {
            *self = match &self.environment {
                Some(environment) => Self::configured(&self.root, environment)?,
                None => Self::open(&self.root)?,
            };
        }
        self.source_shape = Some(shape);
        self.dependencies = std::mem::take(&mut graph.dependencies);
        let config_path = self.root.join(".tangi-query.json");
        // A query edit and explicit source overlays may reuse the program only
        // while their graph topology and discovery/configuration inputs agree.
        if self.current.as_ref().is_some_and(|old| old.file != file) {
            // A different root cannot update this revision. Release its program
            // and checker before constructing the replacement, not afterwards.
            self.current = None;
        }
        let previous = self.current.as_ref();
        let mut files = self.source_updates.clone();
        files.extend(std::mem::take(&mut graph.files));
        files.insert(
            file.to_str()
                .ok_or("non-UTF8 virtual file path")?
                .to_owned(),
            json!(source),
        );
        // Dependency edits enter this key through refresh_sources; discovery,
        // compilation target and resolution changes replace the project.
        use std::hash::{Hash, Hasher};
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        for (path, contents) in &files {
            path.hash(&mut hash);
            contents.as_str().hash(&mut hash);
        }
        let query_fingerprint = hash.finish();
        let unchanged =
            previous.is_some_and(|current| current.query_fingerprint == Some(query_fingerprint));
        if !unchanged {
            let next = if let Some(old) = previous {
                let mut params = json!({
                    "snapshot":old.id, "changes":{"ensurePrograms":true,
                        "fileSystem":{"kind":"layer"}
                    }
                });
                params["changes"]["fileSystem"]["files"] = Value::Object(files);
                request(&self.session, "updateSnapshot", &params)?
            } else {
                let config = self.query_config(file, &graph)?;
                files.insert(
                    config_path
                        .to_str()
                        .ok_or("non-UTF8 config path")?
                        .to_owned(),
                    json!(config.to_string()),
                );
                let mut params = json!({
                    "openProjects":[config_path], "fileSystem":{"kind":"layer"}
                });
                params["fileSystem"]["files"] = Value::Object(files);
                request(&self.session, "createSnapshot", &params)?
            };
            let mut revision = Revision {
                file: file.to_owned(),
                session: Arc::clone(&self.session),
                id: number(&next, "snapshot")?,
                project: 0,
                query_fingerprint: Some(query_fingerprint),
                editor_globals: Default::default(),
            };
            // Updates enumerate changed projects only. An unchanged query keeps
            // its project handle in the successor, unlike a fresh snapshot.
            revision.project = match next["projects"].as_array().and_then(|list| {
                list.iter()
                    .find(|p| p["configFileName"].as_str().map(Path::new) == Some(&config_path))
            }) {
                Some(project) => number(project, "handle")?,
                None => {
                    previous
                        .ok_or("TSRS did not open the virtual project")?
                        .project
                }
            };
            self.current = Some(Arc::new(revision));
        }
        self.source_updates_pending = false;
        let current = self.current.as_ref().unwrap();
        Ok(Snapshot {
            session: &self.session,
            id: current.id,
            project: current.project,
            file: &current.file,
            source,
            revision: Some(Arc::clone(current)),
        })
    }
}

impl Drop for SharedSession {
    fn drop(&mut self) {
        self.0.close();
    }
}

impl Drop for Revision {
    fn drop(&mut self) {
        // Do not continue with a session whose previous revision could not be retired.
        if !matches!(
            request(&self.session, "release", &json!({"snapshot":self.id})),
            Ok(Value::Bool(true))
        ) {
            self.session.close();
        }
    }
}

impl Snapshot<'_> {
    fn query(&self, method: &str, mut params: Value) -> Result<Value, String> {
        params["snapshot"] = json!(self.id);
        params["project"] = json!(self.project);
        request(self.session, method, &params)
    }

    pub fn diagnostics(&self) -> Result<Vec<Problem>, String> {
        use tsrs_core::context::{CheckerLifetime, Context, with_checker_lifetime};

        let data = self
            .session
            .snapshot_data(self.id)
            .map_err(|e| e.to_string())?;
        let program = data
            .get_program(tsrs_project::Handle(self.project))
            .map_err(|e| e.to_string())?;
        let file = program
            .get_source_file(self.file.to_str().ok_or("non-UTF8 virtual path")?)
            .ok_or("TSRS: missing virtual module")?;
        // The virtual source is already UTF-8. Keep diagnostic spans in bytes
        // instead of serializing source lines and rescanning for UTF-16 offsets.
        let ctx = with_checker_lifetime(&Context::background(), CheckerLifetime::API);
        let syntax = program.get_syntactic_diagnostics(&ctx, Some(file));
        let semantic = program.get_semantic_diagnostics(&ctx, Some(file));
        syntax
            .into_iter()
            .chain(semantic)
            .map(|d| {
                if d.file() != Some(file) {
                    return Err(format!(
                        "TSRS diagnostic outside virtual file: {}",
                        d.localize()
                    ));
                }
                Ok(Problem {
                    code: u32::try_from(d.code()).map_err(|e| e.to_string())?,
                    start: d.pos().ok_or("missing diagnostic start")? as usize,
                    end: d.end().ok_or("missing diagnostic end")? as usize,
                    message: d.localize(),
                })
            })
            .collect()
    }

    /// Ask the owning checker whether an argument lost a required fixed length.
    pub(crate) fn array_to_fixed_tuple_argument(&self, start: usize) -> Result<bool, String> {
        let data = self
            .session
            .snapshot_data(self.id)
            .map_err(|e| e.to_string())?;
        let program = data
            .get_program(tsrs_project::Handle(self.project))
            .map_err(|e| e.to_string())?;
        let file = program
            .get_source_file(self.file.to_str().ok_or("non-UTF8 virtual path")?)
            .ok_or("TSRS: missing virtual module")?;
        let position = u32::try_from(start).map_err(|e| e.to_string())?;
        let mut node = tsrs_ast::get_node_at_position(file, position, false);
        loop {
            if node.kind() == tsrs_ast::Kind::CallExpression {
                for (index, argument) in node.arguments().iter().enumerate() {
                    if argument
                        .pos()
                        .source_offset()
                        .is_some_and(|pos| pos <= position)
                        && argument
                            .end()
                            .source_offset()
                            .is_some_and(|end| position < end)
                    {
                        let mut checker = program.get_type_checker(&Default::default());
                        let expected =
                            checker.get_contextual_type_for_argument_at_index_exported(node, index);
                        let actual = checker.get_type_at_location(*argument);
                        return Ok(
                            expected.is_tuple_type() && checker.is_array_type_exported(actual)
                        );
                    }
                }
            }
            let Some(parent) = node.parent() else {
                return Ok(false);
            };
            node = parent;
        }
    }

    fn parameter_modifiers(&self, symbol: &Value) -> Result<Option<(bool, bool)>, String> {
        let Some(handle) = symbol["valueDeclaration"]
            .as_str()
            .or_else(|| symbol["declarations"].as_array()?.first()?.as_str())
        else {
            return Ok(None);
        };
        let handle = Self::request_handle(handle)?;
        let data = self
            .session
            .snapshot_data(self.id)
            .map_err(|e| e.to_string())?;
        let program = data
            .get_program(tsrs_project::Handle(self.project))
            .map_err(|e| e.to_string())?;
        let node = self
            .session
            .resolve_node_handle(program, &handle)
            .map_err(|e| e.to_string())?;
        if node.kind() != tsrs_ast::Kind::Parameter {
            return Ok(None);
        }
        let parameter = node.as_parameter_declaration();
        Ok(Some((
            parameter.question_token().is_some() || parameter.initializer().is_some(),
            parameter.dot_dot_dot_token().is_some(),
        )))
    }

    pub(crate) fn receiver_sensitive(&self, ty: &ForeignType<'_>) -> Result<bool, String> {
        let signatures = self.query("getSignaturesOfType", json!({"type":ty.id,"kind":0}))?;
        for signature in signatures.as_array().into_iter().flatten() {
            if !signature["thisParameter"].is_null() {
                let symbol = self.query(
                    "getThisParameterOfSignature",
                    json!({"objectId":signature["id"]}),
                )?;
                let receiver = self.symbol_type(&symbol["reference"])?;
                if receiver.flags & u64::from(tsrs_checker::TypeFlags::Void.bits()) == 0 {
                    return Ok(true);
                }
                continue;
            }
            let Some(declaration) = signature["declaration"].as_str() else {
                continue;
            };
            let data = self
                .session
                .snapshot_data(self.id)
                .map_err(|e| e.to_string())?;
            let program = data
                .get_program(tsrs_project::Handle(self.project))
                .map_err(|e| e.to_string())?;
            let node = self
                .session
                .resolve_node_handle(program, &Self::request_handle(declaration)?)
                .map_err(|e| e.to_string())?;
            if matches!(
                node.kind(),
                tsrs_ast::Kind::MethodDeclaration | tsrs_ast::Kind::MethodSignature
            ) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Select construction from the actual value signature, never capitalization.
    pub(crate) fn implicit_construct(&self, end: usize) -> Result<Option<usize>, String> {
        let data = self
            .session
            .snapshot_data(self.id)
            .map_err(|e| e.to_string())?;
        let program = data
            .get_program(tsrs_project::Handle(self.project))
            .map_err(|e| e.to_string())?;
        let file = program
            .get_source_file(self.file.to_str().ok_or("non-UTF8 virtual file")?)
            .ok_or("missing virtual source file")?;
        let close = u32::try_from(end)
            .ok()
            .and_then(|n| n.checked_sub(1))
            .ok_or("invalid foreign call end")?;
        let node = tsrs_ast::get_node_at_position(file, close, false);
        if node.kind() != tsrs_ast::Kind::CallExpression {
            return Ok(None);
        }
        let expression = node.as_call_expression().expression();
        let location = self
            .session
            .node_handle_from(expression)
            .map_err(|e| e.to_string())?;
        let ty = self.query(
            "getTypeAtLocation",
            json!({"location":Self::request_handle(&location)?}),
        )?;
        let calls = self.query("getSignaturesOfType", json!({"type":ty["id"],"kind":0}))?;
        if calls.as_array().is_some_and(|s| !s.is_empty()) {
            return Ok(None);
        }
        let constructs = self.query("getSignaturesOfType", json!({"type":ty["id"],"kind":1}))?;
        if !constructs.as_array().is_some_and(|s| !s.is_empty()) {
            return Ok(None);
        }
        let mut start = expression
            .pos()
            .source_offset()
            .ok_or("missing callee offset")? as usize;
        while self
            .source
            .as_bytes()
            .get(start)
            .is_some_and(u8::is_ascii_whitespace)
        {
            start += 1;
        }
        Ok(Some(start))
    }

    pub(crate) fn call_predicate(
        &self,
        end: usize,
    ) -> Result<Option<(usize, crate::interop::TsType)>, String> {
        let data = self
            .session
            .snapshot_data(self.id)
            .map_err(|e| e.to_string())?;
        let program = data
            .get_program(tsrs_project::Handle(self.project))
            .map_err(|e| e.to_string())?;
        let file = program
            .get_source_file(self.file.to_str().ok_or("non-UTF8 virtual file")?)
            .ok_or("missing virtual source file")?;
        let close = u32::try_from(end)
            .ok()
            .and_then(|n| n.checked_sub(1))
            .ok_or("invalid foreign call end")?;
        let node = tsrs_ast::get_node_at_position(file, close, false);
        let location = self
            .session
            .node_handle_from(node)
            .map_err(|e| e.to_string())?;
        let signature = self.query(
            "getResolvedSignature",
            json!({"location":Self::request_handle(&location)?}),
        )?;
        let predicate = self.query(
            "getTypePredicateOfSignature",
            json!({"signature":signature["id"]}),
        )?;
        if predicate["kind"].as_u64() != Some(1) {
            return Ok(None);
        }
        let index = predicate["parameterIndex"]
            .as_u64()
            .ok_or("missing predicate parameter")?;
        let narrowed = self.foreign(&predicate["type"])?;
        Ok(Some((
            usize::try_from(index).map_err(|e| e.to_string())?,
            narrowed.project()?,
        )))
    }

    /// Leave the result in this snapshot until the caller selects what crosses the boundary.
    pub(crate) fn call_signature<'a>(
        &self,
        end: usize,
        args: impl Iterator<Item = &'a crate::parser::ast::Expr>,
    ) -> Result<(Vec<crate::interop::FunctionParam>, ForeignType<'_>), String> {
        self.project_signature(end, args, None)
    }

    // Ordinarily object projection visits only supplied keys. For a rejected
    // object we also need the formal fields that the caller omitted.
    pub(crate) fn project_signature<'a>(
        &self,
        end: usize,
        args: impl Iterator<Item = &'a crate::parser::ast::Expr>,
        rejected_object: Option<usize>,
    ) -> Result<(Vec<crate::interop::FunctionParam>, ForeignType<'_>), String> {
        let data = self
            .session
            .snapshot_data(self.id)
            .map_err(|e| e.to_string())?;
        let program = data
            .get_program(tsrs_project::Handle(self.project))
            .map_err(|e| e.to_string())?;
        let file = program
            .get_source_file(self.file.to_str().ok_or("non-UTF8 virtual file")?)
            .ok_or("missing virtual source file")?;
        // The closing parenthesis belongs to the call, including in a chain.
        // Descend only through containing nodes, not every preceding subtree.
        let close = u32::try_from(end)
            .ok()
            .and_then(|n| n.checked_sub(1))
            .ok_or("invalid foreign call end")?;
        let node = tsrs_ast::get_node_at_position(file, close, false);
        if !matches!(
            node.kind(),
            tsrs_ast::Kind::CallExpression | tsrs_ast::Kind::NewExpression
        ) || node.end().source_offset() != Some(close + 1)
        {
            return Err("missing foreign call node".into());
        }
        let location = self
            .session
            .node_handle_from(node)
            .map_err(|e| e.to_string())?;
        let signature = self.query(
            "getResolvedSignature",
            json!({"location":Self::request_handle(&location)?}),
        )?;
        let mut params = Vec::new();
        let symbols = self.query(
            "getParametersOfSignature",
            json!({"objectId":signature["id"]}),
        )?;
        // TSRS checked arity. Unsupplied options may refer to a library's entire type graph.
        let arguments = node.arguments();
        for ((symbol, arg), argument) in symbols
            .as_array()
            .into_iter()
            .flatten()
            .zip(args)
            .zip(arguments)
        {
            let formal = self.symbol_type(&symbol["reference"])?;
            let (mut optional, rest) = self.parameter_modifiers(symbol)?.unwrap_or_default();
            optional |= rest;
            if rejected_object == Some(params.len()) {
                params.push(crate::interop::FunctionParam {
                    optional,
                    ty: formal.project()?,
                });
                continue;
            }
            let result_error = if formal.flags == 134_217_728 {
                let argument_location = self
                    .session
                    .node_handle_from(*argument)
                    .map_err(|error| error.to_string())?;
                self.foreign(&self.query(
                    "getTypeAtLocation",
                    json!({"location":Self::request_handle(&argument_location)?}),
                )?)?
                .result_error()?
            } else {
                None
            };
            let mut ty = formal
                .project_input(arg, &mut optional, result_error.as_ref())
                .map_err(|error| {
                    format!(
                        "parameter `{}`: {error}",
                        symbol["name"].as_str().unwrap_or("?")
                    )
                })?;
            if rest && let crate::interop::TsType::Array(inner) = ty {
                ty = crate::interop::TsType::Rest(inner);
            }
            params.push(crate::interop::FunctionParam { optional, ty });
        }
        let returned = self.query(
            "getReturnTypeOfSignature",
            json!({"objectId":signature["id"]}),
        )?;
        Ok((params, self.foreign(&returned)?))
    }

    // Response handles include the syntax kind and path; requests use only
    // the node table index and snapshot-local source ID (tsrs_api_codec).
    fn request_handle(response: &str) -> Result<String, String> {
        let mut fields = response.splitn(4, '.');
        let index = fields.next().ok_or("missing node index")?;
        let file = fields.nth(1).ok_or("missing source ID")?;
        Ok(format!("{index}.{file}"))
    }

    pub fn type_at(&self, byte: usize) -> Result<ForeignType<'_>, String> {
        let pos = self
            .source
            .get(..byte)
            .ok_or("invalid query byte offset")?
            .encode_utf16()
            .count();
        self.foreign(&self.query(
            "getTypeAtPosition",
            json!({"file":self.file,"position":pos}),
        )?)
    }

    pub(crate) fn index_type_at_end(&self, end: usize) -> Result<ForeignType<'_>, String> {
        let data = self
            .session
            .snapshot_data(self.id)
            .map_err(|e| e.to_string())?;
        let program = data
            .get_program(tsrs_project::Handle(self.project))
            .map_err(|e| e.to_string())?;
        let file = program
            .get_source_file(self.file.to_str().ok_or("non-UTF8 virtual file")?)
            .ok_or("missing virtual source file")?;
        let end = u32::try_from(end).map_err(|e| e.to_string())?;
        let close = end.checked_sub(1).ok_or("invalid index expression end")?;
        let mut node = tsrs_ast::get_node_at_position(file, close, false);
        while node.kind() != tsrs_ast::Kind::ElementAccessExpression
            || node.end().source_offset() != Some(end)
        {
            node = node.parent().ok_or("missing foreign index expression")?;
        }
        let location = self
            .session
            .node_handle_from(node)
            .map_err(|e| e.to_string())?;
        self.foreign(&self.query(
            "getTypeAtLocation",
            json!({"location":Self::request_handle(&location)?}),
        )?)
    }

    fn foreign(&self, value: &Value) -> Result<ForeignType<'_>, String> {
        Ok(ForeignType {
            snapshot: self,
            id: number(value, "id")?,
            flags: number(value, "flags")?,
            tuple: value["isTupleType"] == true,
        })
    }

    fn symbol_type(&self, symbol: &Value) -> Result<ForeignType<'_>, String> {
        self.foreign(&self.query("getTypeOfSymbol", json!({"symbol":symbol}))?)
    }
}

impl<'s> ForeignType<'s> {
    pub(crate) fn reference(&self) -> Option<TypeReference> {
        Some(TypeReference {
            revision: Arc::clone(self.snapshot.revision.as_ref()?),
            id: self.id,
            flags: self.flags,
            tuple: self.tuple,
        })
    }
    pub fn flags(&self) -> u64 {
        self.flags
    }

    pub fn property(&self, name: &str) -> Result<Self, String> {
        self.lookup_property(name)?
            .map(|(ty, _)| ty)
            .ok_or_else(|| format!("missing property `{name}`"))
    }

    pub(crate) fn lookup_property(&self, name: &str) -> Result<Option<(Self, bool)>, String> {
        let symbol = self
            .snapshot
            .query("getPropertyOfType", json!({"type":self.id,"name":name}))?;
        if symbol.is_null() {
            return Ok(None);
        }
        let ty = self.snapshot.symbol_type(&symbol["reference"])?;
        Ok(Some((ty, number(&symbol, "flags")? & (1 << 24) != 0)))
    }

    pub fn members(&self) -> Result<Vec<Self>, String> {
        let parts = self
            .snapshot
            .query("getTypesOfType", json!({"objectId":self.id}))?;
        parts
            .as_array()
            .ok_or("TSRS: missing type members")?
            .iter()
            .map(|t| self.snapshot.foreign(t))
            .collect()
    }

    pub fn signature_count(&self) -> Result<usize, String> {
        let signatures = self
            .snapshot
            .query("getSignaturesOfType", json!({"type":self.id,"kind":0}))?;
        Ok(signatures
            .as_array()
            .ok_or("TSRS: missing signatures")?
            .len())
    }
}

#[cfg(test)]
mod capabilities;
#[cfg(all(test, target_os = "linux"))]
mod profile;

#[cfg(test)]
mod tests {
    use super::Project;
    use crate::environment::{Environment, Runtime};
    use crate::interop::TsType;

    #[test]
    fn implicit_nodenext_libraries_preserve_primitive_properties() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("tsconfig.json"),
            r#"{"compilerOptions":{"module":"NodeNext","moduleResolution":"NodeNext","types":[]}}"#,
        )
        .unwrap();
        let mut project = Project::open(dir.path()).unwrap();
        let file = dir.path().join("query.ts");
        let snapshot = project
            .snapshot(
                &file,
                "const size = 'hello'.length; const bad = 'hello'.missing;",
            )
            .unwrap();
        let problems = snapshot.diagnostics().unwrap();
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert_eq!(problems[0].code, 2339);
        assert!(problems[0].message.contains("missing"), "{problems:?}");
    }

    #[cfg(unix)]
    #[test]
    #[ignore = "requires the frozen workspace TypeScript 6 installation"]
    fn implicit_libraries_survive_launcher_and_older_ancestor_typescript() {
        let installed = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../node_modules/typescript/lib")
            .canonicalize()
            .expect("install the frozen workspace TypeScript");
        let tmp = tempfile::tempdir().unwrap();
        let ancestor = tmp.path().join("node_modules/typescript");
        std::fs::create_dir_all(&ancestor).unwrap();
        std::os::unix::fs::symlink(installed, ancestor.join("lib")).unwrap();
        let root = tmp.path().join("app");
        std::fs::create_dir_all(root.join("node_modules/typescript/lib")).unwrap();
        std::fs::write(
            root.join("node_modules/typescript/lib/tsc.js"),
            "// launcher",
        )
        .unwrap();
        let source = "const size = 'hello'.length; const wrong = 'hello'.missing;";
        for options in [
            r#""module":"NodeNext","moduleResolution":"NodeNext""#,
            r#""module":"NodeNext","moduleResolution":"NodeNext","target":"ES2022""#,
            r#""module":"NodeNext","moduleResolution":"NodeNext","lib":["ES2022"]"#,
        ] {
            std::fs::write(
                root.join("tsconfig.json"),
                format!(r#"{{"compilerOptions":{{"strict":true,"types":[],{options}}}}}"#),
            )
            .unwrap();
            let mut project = Project::open(&root).unwrap();
            let file = root.join("query.ts");
            let snapshot = project.snapshot(&file, source).unwrap();
            let problems = snapshot.diagnostics().unwrap();
            assert_eq!(problems.len(), 1, "{options}: {problems:?}");
            assert_eq!(problems[0].code, 2339);
            assert!(problems[0].message.contains("missing"), "{problems:?}");
        }
        for option in [r#""lib":[]"#, r#""noLib":true"#] {
            std::fs::write(
                root.join("tsconfig.json"),
                format!(r#"{{"compilerOptions":{{"types":[],{option}}}}}"#),
            )
            .unwrap();
            let mut project = Project::open(&root).unwrap();
            let file = root.join("query.ts");
            let snapshot = project.snapshot(&file, source).unwrap();
            let problems = snapshot.diagnostics().unwrap();
            assert!(
                problems
                    .iter()
                    .any(|p| p.code == 2339 && p.message.contains("length")),
                "{option}: {problems:?}"
            );
        }
    }

    #[test]
    fn projects_only_requested_fields_and_bounds_recursive_types() {
        let dir = tempfile::tempdir().unwrap();
        let mut project = Project::open(dir.path()).unwrap();
        let file = dir.path().join("query.ts");
        let source = "interface Link { next: Link; data: { id: number }; } declare const link: Link; declare const list: string[]; declare const pair: [boolean,number]; declare const result: Promise<number>;";
        let snapshot = project.snapshot(&file, source).unwrap();
        let query = |name| snapshot.type_at(source.find(name).unwrap()).unwrap();
        let link = query("link:");
        assert!(link.project().unwrap_err().contains("recursive"));
        let field = link.property("data").unwrap().project().unwrap();
        assert!(
            matches!(field, TsType::Object(fields) if fields[0].name=="id" && fields[0].ty == TsType::Primitive("number".into()))
        );
        assert_eq!(
            query("list:").project().unwrap(),
            TsType::Array(Box::new(TsType::Primitive("string".into())))
        );
        assert_eq!(
            query("pair:").project().unwrap(),
            TsType::Tuple(vec![
                TsType::Primitive("boolean".into()),
                TsType::Primitive("number".into())
            ])
        );
        assert_eq!(
            query("result:").project().unwrap(),
            TsType::Generic {
                name: "Promise".into(),
                args: vec![TsType::Primitive("number".into())]
            }
        );
    }

    #[test]
    fn rejects_open_tuple_lengths_without_losing_fixed_tuples() {
        let dir = tempfile::tempdir().unwrap();
        let mut project = Project::open(dir.path()).unwrap();
        let file = dir.path().join("query.ts");
        let source = "declare const rest: [string, ...number[]]; declare const optional: [string, number?]; declare const fixed: readonly [string, number]; declare const empty: [];";
        let snapshot = project.snapshot(&file, source).unwrap();
        let query = |name| snapshot.type_at(source.find(name).unwrap()).unwrap();
        for name in ["rest:", "optional:"] {
            assert!(
                query(name)
                    .project()
                    .unwrap_err()
                    .contains("typed TypeScript wrapper"),
                "{name}"
            );
        }
        assert_eq!(
            query("fixed:").project().unwrap(),
            TsType::Tuple(vec![
                TsType::Primitive("string".into()),
                TsType::Primitive("number".into()),
            ])
        );
        assert_eq!(query("empty:").project().unwrap(), TsType::Tuple(vec![]));
    }

    #[test]
    fn warm_queries_switch_roots_and_refresh_disk_declarations() {
        let tmp = tempfile::tempdir().unwrap();
        let mut project = Project::open(tmp.path()).unwrap();
        let declaration = tmp.path().join("sdk.d.ts");
        let source = "import { value } from './sdk'; const n: number = value;";
        for (name, ty, valid) in [
            ("a.ts", "number", true),
            ("a.ts", "string", false),
            ("b.ts", "string", false),
            ("b.ts", "number", true),
        ] {
            std::fs::write(&declaration, format!("export declare const value: {ty};")).unwrap();
            let file = tmp.path().join(name);
            let snapshot = project.snapshot(&file, source).unwrap();
            let errors = snapshot.diagnostics().unwrap();
            assert_eq!(errors.is_empty(), valid, "{name}: {errors:?}");
            if !valid {
                assert_eq!(errors[0].code, 2322);
            }
        }
    }

    #[test]
    fn shared_profiles_refresh_and_revert_declaration_overlays_independently() {
        let dir = tempfile::tempdir().unwrap();
        let environment = Environment {
            name: "test".into(),
            runtime: Runtime::Es,
            types: vec![],
            conditions: vec![],
            files: vec![],
        };
        let mut first = Project::configured(dir.path(), &environment).unwrap();
        let mut second = first.for_environment(&environment).unwrap();
        let declaration = dir.path().join("sdk.d.ts");
        let file = dir.path().join("query.ts");
        let source = "import { value } from './sdk'; const n: number = value;";
        for ty in ["number", "string", "number", "boolean", "number"] {
            std::fs::write(&declaration, format!("export declare const value: {ty};")).unwrap();
            for project in [&mut first, &mut second] {
                let problems = project
                    .snapshot(&file, source)
                    .unwrap()
                    .diagnostics()
                    .unwrap();
                if ty == "number" {
                    assert!(problems.is_empty(), "{problems:?}");
                } else {
                    assert_eq!(problems.len(), 1, "{problems:?}");
                    assert_eq!(problems[0].code, 2322);
                    assert!(problems[0].message.contains(ty), "{problems:?}");
                }
            }
        }
    }

    #[test]
    fn source_refresh_revalidates_discovery_and_configuration_after_overlays() {
        let dir = tempfile::tempdir().unwrap();
        let declaration = dir.path().join("sdk.d.ts");
        let source = "import { value } from './sdk'; const n: number = value; const nullable: number = null;";
        let file = dir.path().join("query.ts");
        let mut project = Project::open(dir.path()).unwrap();
        for ty in ["number", "string", "number"] {
            std::fs::write(&declaration, format!("export declare const value: {ty};")).unwrap();
            let problems = project
                .snapshot(&file, source)
                .unwrap()
                .diagnostics()
                .unwrap();
            assert_eq!(
                problems.len(),
                if ty == "number" { 1 } else { 2 },
                "{problems:?}"
            );
        }
        std::fs::remove_file(&declaration).unwrap();
        let problems = project
            .snapshot(&file, source)
            .unwrap()
            .diagnostics()
            .unwrap();
        assert!(
            problems.iter().any(|problem| problem.code == 2307),
            "{problems:?}"
        );
        std::fs::write(&declaration, "export declare const value: number;").unwrap();
        std::fs::write(
            dir.path().join("tsconfig.json"),
            r#"{"compilerOptions":{"strictNullChecks":false,"types":[]}}"#,
        )
        .unwrap();
        assert!(
            project
                .snapshot(&file, source)
                .unwrap()
                .diagnostics()
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn revised_exports_follow_edits_and_retire_old_handles() {
        let dir = tempfile::tempdir().unwrap();
        let mut project = Project::open(dir.path()).unwrap();
        let sdk = dir.path().join("sdk.ts");
        std::fs::write(&sdk, "export const n: number = 1;").unwrap();
        let probe = "import { n } from './sdk'; export const value = n;";
        let query = |project: &mut Project, source: &str| {
            let file = dir.path().join("probe.ts");
            let snapshot = project.snapshot(&file, source).unwrap();
            snapshot
                .exports(
                    &mut Default::default(),
                    &Default::default(),
                    |name| panic!("unresolved {name}"),
                    |name, message| panic!("unsupported {name}: {message}"),
                )
                .unwrap()
                .remove(0)
                .ts_type
        };
        let first = query(&mut project, probe);
        assert_eq!(first, crate::interop::TsType::Primitive("number".into()));
        let old = project.current.as_ref().unwrap().id;
        let edit = "import { n } from './sdk'; export const value = String(n);";
        assert_eq!(
            query(&mut project, edit),
            crate::interop::TsType::Primitive("string".into())
        );
        assert!(project.session.snapshot_data(old).is_err());
        for i in 0..16 {
            let old = project.current.as_ref().unwrap().id;
            let (source, expected) = if i % 2 == 0 {
                (probe, "number")
            } else {
                (edit, "string")
            };
            assert_eq!(
                query(&mut project, source),
                crate::interop::TsType::Primitive(expected.into())
            );
            assert!(project.session.snapshot_data(old).is_err());
        }
        std::fs::write(&sdk, "export const n: boolean = true;").unwrap();
        assert_eq!(
            query(&mut project, probe),
            crate::interop::TsType::Primitive("boolean".into())
        );
    }

    #[test]
    fn snapshot_replaces_virtual_source_and_reports_utf8_ranges() {
        let dir = tempfile::tempdir().unwrap();
        let mut project = Project::open(dir.path()).unwrap();
        let file = dir.path().join("query.ts");
        for (source, expected) in [
            ("const n = 1;", TsType::Primitive("number".into())),
            ("const n = 'ok';", TsType::StringLiteral("ok".into())),
            (
                "const n = 'changed';",
                TsType::StringLiteral("changed".into()),
            ),
            ("let n = 'wide';", TsType::Primitive("string".into())),
            (
                "const n: string = 'annotated';",
                TsType::Primitive("string".into()),
            ),
        ] {
            let snapshot = project.snapshot(&file, source).unwrap();
            assert_eq!(
                snapshot
                    .type_at(source.find(" n").unwrap() + 1)
                    .unwrap()
                    .project()
                    .unwrap(),
                expected
            );
        }
        let source = "/*𐐀*/ const wrong: string = 42;";
        let snapshot = project.snapshot(&file, source).unwrap();
        let problems = snapshot.diagnostics().unwrap();
        assert_eq!(problems.len(), 1);
        assert_eq!(problems[0].code, 2322);
        assert_eq!(&source[problems[0].start..problems[0].end], "wrong");
    }
}

#[cfg(test)]
mod foreign_queries;
