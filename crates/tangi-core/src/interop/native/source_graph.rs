//! Source-first paths for linked workspace packages, without changing query offsets.
use std::collections::{BTreeMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};

use oxc_allocator::Allocator;
use oxc_ast::ast::Statement;
use oxc_parser::Parser;
use oxc_span::SourceType;
use serde_json::{Value, json};

#[derive(Default)]
pub(super) struct SourceGraph {
    pub paths: BTreeMap<String, Vec<PathBuf>>,
    pub dependencies: Vec<PathBuf>,
    pub files: serde_json::Map<String, Value>,
    seen: HashSet<PathBuf>,
    fingerprint: DefaultHasher,
    configuration: DefaultHasher,
    deployment: bool,
    deployment_roots: HashSet<PathBuf>,
    conditions: Vec<String>,
}

impl SourceGraph {
    pub fn collect(file: &Path, source: &str) -> Result<Self, String> {
        Self::collect_configured(file, source, None)
    }

    pub fn collect_configured(
        file: &Path,
        source: &str,
        environment: Option<&crate::environment::Environment>,
    ) -> Result<Self, String> {
        let mut graph = Self {
            conditions: environment.map_or_else(Vec::new, |env| env.effective_conditions()),
            ..Self::default()
        };
        if let Some(dir) = file.parent() {
            graph
                .paths
                .extend(crate::resolve::TsconfigPaths::from_project_dir(dir).mappings);
            if let Some(environment) = environment {
                graph.track_environment(dir, environment)?;
            }
        }
        graph.conditions.hash(&mut graph.fingerprint);
        // A different query root must not retain an old root's resolution cache.
        file.hash(&mut graph.fingerprint);
        graph.visit(file, source, true)?;
        graph.paths.hash(&mut graph.fingerprint);
        graph.dependencies.sort();
        Ok(graph)
    }

    /// Check linked implementations in memory, without changing the package
    /// specifiers that consumers of the build will load at runtime.
    pub fn deployment_configured(
        root: &Path,
        sources: &BTreeMap<PathBuf, impl AsRef<str>>,
        environment: Option<&crate::environment::Environment>,
    ) -> Result<Self, String> {
        let mut graph = Self {
            deployment: true,
            deployment_roots: sources.keys().map(|path| root.join(path)).collect(),
            conditions: environment.map_or_else(Vec::new, |env| env.effective_conditions()),
            ..Self::default()
        };
        for (path, code) in sources {
            graph.visit(&root.join(path), code.as_ref(), true)?;
        }
        Ok(graph)
    }

    fn track_environment(
        &mut self,
        dir: &Path,
        environment: &crate::environment::Environment,
    ) -> Result<(), String> {
        for declaration in &environment.types {
            let path = Path::new(declaration);
            let resolved = if path.is_absolute() {
                Some(path.to_owned())
            } else {
                let package = if declaration.starts_with('@') {
                    declaration.clone()
                } else {
                    format!("@types/{declaration}")
                };
                crate::interop::package_exports::find_package_dts_configured(
                    dir,
                    declaration,
                    &self.conditions,
                )
                .or_else(|| {
                    crate::interop::package_exports::find_package_dts_configured(
                        dir,
                        &package,
                        &self.conditions,
                    )
                })
            };
            if let Some(path) = resolved.filter(|path| path.is_file())
                && self.seen.insert(path.clone())
            {
                self.load(&path, &path, false)?;
            }
        }
        Ok(())
    }

    pub fn fingerprint(&self) -> u64 {
        self.fingerprint.finish()
    }

    pub fn shape(&self, file: &Path) -> u64 {
        let mut hash = DefaultHasher::new();
        file.hash(&mut hash);
        self.conditions.hash(&mut hash);
        self.paths.hash(&mut hash);
        self.dependencies.hash(&mut hash);
        self.configuration.finish().hash(&mut hash);
        for path in self.files.keys() {
            path.hash(&mut hash);
        }
        hash.finish()
    }

    // Hash source bytes while visiting them. Only declarations, configs and
    // manifests need a separate read; deployment never reuses a snapshot.
    fn track(&mut self, path: PathBuf, source: Option<&str>) -> Result<(), String> {
        if !self.deployment {
            path.hash(&mut self.fingerprint);
            let bytes;
            let text = if let Some(text) = source {
                text.as_bytes()
            } else {
                #[cfg(all(test, target_os = "linux"))]
                super::profile::graph_read();
                bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
                crate::timings::record_read(&path);
                &bytes
            };
            text.hash(&mut self.fingerprint);
            crate::timings::SOURCE_BYTES.add(text.len());
            if !super::inputs::source_file(&path) {
                path.hash(&mut self.configuration);
                text.hash(&mut self.configuration);
                crate::timings::SOURCE_BYTES.add(text.len());
            }
        }
        self.dependencies.push(path);
        Ok(())
    }

    fn track_source(&mut self, target: &Path, source: Option<&str>) -> Result<(), String> {
        self.track(target.to_owned(), source)?;
        if let Some(manifest) = crate::resolve::workspace::manifest(target)
            && self.seen.insert(manifest.clone())
        {
            self.track(manifest, None)?;
        }
        Ok(())
    }

    fn load(&mut self, target: &Path, projected: &Path, tangi: bool) -> Result<(), String> {
        #[cfg(all(test, target_os = "linux"))]
        super::profile::graph_read();
        let content =
            std::fs::read_to_string(target).map_err(|e| format!("{}: {e}", target.display()))?;
        crate::timings::record_read(target);
        self.track_source(target, Some(&content))?;
        if !tangi {
            self.visit(target, &content, false)?;
            if !self.deployment {
                self.files
                    .entry(target.to_string_lossy().into_owned())
                    .or_insert(Value::String(content));
            }
            return Ok(());
        }
        let compiler = crate::build::PackageCompiler::new(crate::find_project_dir(
            target.parent().ok_or("missing package directory")?,
        ));
        let compiled = compiler.compile_file(target, content);
        if compiled.has_errors() {
            return Err(format!("{}: {:?}", target.display(), compiled.diagnostics));
        }
        self.visit(projected, &compiled.code, false)?;
        self.files
            .entry(projected.to_string_lossy().into_owned())
            .or_insert(Value::String(compiled.code));
        Ok(())
    }

    fn map_request(&mut self, file: &Path, module: &str, projected: &Path) -> Result<(), String> {
        if let Some(previous) = self
            .paths
            .insert(module.to_owned(), vec![projected.to_owned()])
            && self.deployment
            && previous.first().map(PathBuf::as_path) != Some(projected)
        {
            return Err(format!(
                "{}: ambiguous workspace roots for {module}: {previous:?} and {}",
                file.display(),
                projected.display()
            ));
        }
        Ok(())
    }

    // Declarations are filesystem inputs, not virtual source replacements.
    fn track_declaration(
        &mut self,
        dir: &Path,
        module: &str,
        relative: bool,
    ) -> Result<(), String> {
        let file = if relative {
            let base = dir.join(module);
            [base.with_extension("d.ts"), base.join("index.d.ts")]
                .into_iter()
                .find(|p| p.is_file())
        } else {
            crate::resolve::with_compiler_options(dir, |options| {
                let mut options = options.clone();
                if !self.conditions.is_empty() {
                    options.custom_conditions = Some(self.conditions.clone());
                    options.module_resolution = tsrs_core::ModuleResolutionKind::BUNDLER;
                }
                crate::interop::package_exports::find_package_dts_with_options(
                    dir, module, &options,
                )
            })?
        };
        if let Some(path) = file.and_then(|file| file.canonicalize().ok())
            && self.seen.insert(path.clone())
        {
            self.load(&path, &path, false)?;
        }
        Ok(())
    }

    fn source_target(
        dir: &Path,
        module: &str,
        relative: bool,
        aliases: &crate::resolve::TsconfigPaths,
        conditions: &[String],
    ) -> Result<Option<PathBuf>, String> {
        if Path::new(module).is_absolute() {
            return Ok(Some(PathBuf::from(module)));
        }
        let candidate =
            crate::resolve::classify_source_for(dir, module, aliases, conditions, Path::is_file)?;
        if relative && candidate.is_none() {
            return Ok(crate::resolve::resolve_ts_path(dir, module));
        }
        Ok(candidate)
    }

    fn track_specifier(&mut self, module: &str) -> bool {
        // Failed resolutions have no declaration bytes to fingerprint.
        // Retire their cached lookups when the import graph changes too.
        module.hash(&mut self.fingerprint);
        module.starts_with("./") || module.starts_with("../")
    }

    fn visit_references(&mut self, dir: &Path, source: &str) -> Result<(), String> {
        if let Some(config) = crate::resolve::find_tsconfig_from(dir)
            && self.seen.insert(config.clone())
        {
            self.track(config, None)?;
        }
        // Path references carry ambient declarations and can leave the package.
        // Visit them as graph inputs so edits invalidate cached snapshots even
        // when no ordinary import names a symbol from the referenced file.
        for line in source.lines() {
            let Some(mut reference) = line
                .trim_start()
                .strip_prefix("///")
                .and_then(|line| line.trim_start().strip_prefix("<reference"))
                .filter(|tail| tail.starts_with(char::is_whitespace))
            else {
                continue;
            };
            loop {
                reference = reference.trim_start();
                let end = reference
                    .find(|character: char| !character.is_alphanumeric() && character != '-')
                    .unwrap_or(reference.len());
                if end == 0 {
                    break;
                }
                let (attribute, tail) = reference.split_at(end);
                let Some(value) = tail.trim_start().strip_prefix('=') else {
                    break;
                };
                let value = value.trim_start();
                let Some(quote @ ('\'' | '"')) = value.chars().next() else {
                    break;
                };
                let Some(end) = value[1..].find(quote) else {
                    break;
                };
                reference = &value[end + 2..];
                if attribute != "path" {
                    continue;
                }
                let path = dir.join(&value[1..end + 1]);
                if path.is_file() {
                    let path = path
                        .canonicalize()
                        .map_err(|error| format!("{}: {error}", path.display()))?;
                    if self.seen.insert(path.clone()) {
                        self.load(&path, &path, false)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn visit(&mut self, file: &Path, source: &str, query: bool) -> Result<(), String> {
        let dir = file
            .parent()
            .ok_or("TypeScript input has no parent directory")?;
        self.visit_references(dir, source)?;
        let aliases = crate::resolve::TsconfigPaths::from_project_dir(dir);
        let allocator = Allocator::default();
        let parsed = Parser::new(
            &allocator,
            source,
            SourceType::from_path(file).unwrap_or_default(),
        )
        .parse();
        let mut replacements = Vec::new();
        for statement in &parsed.program.body {
            let module = match statement {
                Statement::ImportDeclaration(import) => Some(&import.source),
                Statement::ExportAllDeclaration(export) => Some(&export.source),
                Statement::ExportNamedDeclaration(export) => export.source.as_ref(),
                _ => None,
            };
            let Some(literal) = module else { continue };
            let module = literal.value.as_str();
            let relative = self.track_specifier(module);
            if query && self.deployment && relative {
                // Companion builds retain source requests. Point TSRS at the
                // virtual sibling without shifting any later source offsets.
                let explicit = module.strip_suffix(".tg");
                if explicit.is_some() || Path::new(module).extension().is_none() {
                    let requested = dir.join(module);
                    let sibling = if explicit.is_some() {
                        requested.clone()
                    } else if requested.with_extension("tg").is_file() {
                        requested.with_extension("tg")
                    } else {
                        requested.join("index.tg")
                    };
                    if !sibling.is_file() {
                        continue;
                    }
                    let target = sibling
                        .canonicalize()
                        .map_err(|e| format!("{module}: {e}"))?;
                    let projected = crate::environment::absolute(&sibling.with_extension("tsx"));
                    if !self
                        .deployment_roots
                        .contains(&projected.with_extension("ts"))
                        && !self.deployment_roots.contains(&projected)
                        && self.seen.insert(projected.clone())
                    {
                        self.load(&target, &projected, true)?;
                    }
                    if let Some(stem) = explicit {
                        replacements.push((
                            literal.span,
                            serde_json::to_string(&format!("{stem}.js"))
                                .map_err(|e| e.to_string())?,
                        ));
                    }
                }
                continue;
            }
            let target = Self::source_target(dir, module, relative, &aliases, &self.conditions)?;
            let Some(target) = target else {
                if !self.deployment {
                    self.track_declaration(dir, module, relative)?;
                }
                continue;
            };
            let tangi = match target.extension().and_then(|ext| ext.to_str()) {
                Some("tg") if self.deployment => true,
                Some("tg") => {
                    // Track the edge for diagnostics without projecting it as TypeScript.
                    if self.seen.insert(target.clone()) {
                        self.track(target, None)?;
                    }
                    continue;
                }
                Some("ts" | "tsx") => false,
                _ => continue,
            };
            let target = target
                .canonicalize()
                .map_err(|e| format!("{}: {e}", target.display()))?;
            #[cfg(windows)]
            let target = crate::environment::absolute(&target);
            if target.to_string_lossy().ends_with(".d.ts") {
                if !self.deployment && self.seen.insert(target.clone()) {
                    self.load(&target, &target, false)?;
                }
                continue;
            }
            if target.iter().any(|part| part == "node_modules") {
                continue;
            }
            let projected = if tangi {
                // A workspace export may name a live, unsaved document already
                // in the virtual graph. Do not compile a second copy from disk.
                ["ts", "tsx"]
                    .into_iter()
                    .map(|ext| target.with_extension(ext))
                    .find(|path| self.deployment_roots.contains(path))
                    .unwrap_or_else(|| target.with_extension("tg.tsx"))
            } else {
                target.clone()
            };
            if query {
                if !relative && !Path::new(module).is_absolute() {
                    self.map_request(file, module, &projected)?;
                }
            } else {
                // JSX extension substitution selects .tsx before .ts, preserving
                // the resolved source identity without a TypeScript-only import.
                let extension = if projected.extension().is_some_and(|ext| ext == "tsx") {
                    "jsx"
                } else {
                    "js"
                };
                replacements.push((
                    literal.span,
                    serde_json::to_string(&projected.with_extension(extension))
                        .map_err(|e| e.to_string())?,
                ));
            }
            if !self.deployment_roots.contains(&projected) && self.seen.insert(target.clone()) {
                self.load(&target, &projected, tangi)?;
            }
        }
        if !replacements.is_empty() {
            let mut rewritten = source.to_owned();
            for (span, target) in replacements.into_iter().rev() {
                rewritten.replace_range(span.start as usize..span.end as usize, &target);
            }
            self.files.insert(
                file.to_str()
                    .ok_or("non-UTF8 TypeScript source path")?
                    .to_owned(),
                Value::String(rewritten),
            );
        }
        Ok(())
    }

    pub fn configure(&self, config: &mut Value) {
        config["compilerOptions"]["allowImportingTsExtensions"] = json!(true);
        if !self.paths.is_empty() {
            config["compilerOptions"]["paths"] = json!(self.paths);
        }
    }
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    #[test]
    fn linked_packages_follow_transitive_unbuilt_exports_and_refresh_types() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let app = root.join("app");
        let producer = root.join("producer");
        let sibling = root.join("sibling");
        std::fs::create_dir_all(app.join("node_modules")).unwrap();
        std::fs::create_dir_all(producer.join("src")).unwrap();
        std::fs::create_dir_all(producer.join("node_modules")).unwrap();
        std::fs::create_dir_all(sibling.join("src")).unwrap();
        for dir in [&producer, &sibling] {
            std::fs::write(
                dir.join("tsconfig.json"),
                r##"{"compilerOptions":{"baseUrl":".","paths":{"#local":["./src/local.ts"]}}}"##,
            )
            .unwrap();
        }
        std::fs::write(
            producer.join("src/local.ts"),
            "export const local = 'producer';",
        )
        .unwrap();
        std::fs::write(sibling.join("src/local.ts"), "export type Local = number;").unwrap();
        std::fs::write(app.join("tsconfig.json"), r#"{"compilerOptions":{"module":"esnext","moduleResolution":"bundler","jsx":"preserve","baseUrl":".","paths":{"@producer":["../producer/src/index.ts"]}}}"#).unwrap();
        std::fs::write(producer.join("package.json"), r#"{"name":"producer","exports":{".":{"source":"./src/index.ts","import":"./dist/index.js"}}}"#).unwrap();
        std::fs::write(sibling.join("package.json"), r#"{"name":"sibling","exports":{".":{"source":"./src/index.tsx","import":"./dist/index.js"}}}"#).unwrap();
        std::fs::write(
            producer.join("src/index.ts"),
            "export {value} from 'sibling'; export {local} from '#local';",
        )
        .unwrap();
        std::fs::write(sibling.join("src/index.tsx"), "import {Local} from '#local'; export function value(input: Local): Local { return input; }").unwrap();
        std::os::unix::fs::symlink(&producer, app.join("node_modules/producer")).unwrap();
        std::os::unix::fs::symlink(&sibling, producer.join("node_modules/sibling")).unwrap();
        let source = "import {value} from 'producer'; import {value as renamed} from '@producer'; renamed(1); value(1);";
        let graph = SourceGraph::collect(&app.join("query.ts"), source).unwrap();
        assert_eq!(
            graph.paths["producer"],
            vec![producer.join("src/index.ts").canonicalize().unwrap()]
        );
        assert!(
            graph
                .dependencies
                .contains(&sibling.join("src/index.tsx").canonicalize().unwrap())
        );
        assert_eq!(graph.paths["@producer"], graph.paths["producer"]);
        std::fs::create_dir_all(app.join("node_modules/ordinary")).unwrap();
        std::fs::write(
            app.join("node_modules/ordinary/package.json"),
            r#"{"name":"ordinary","main":"index.js"}"#,
        )
        .unwrap();
        let npm = SourceGraph::collect(&app.join("npm.ts"), "import 'ordinary';").unwrap();
        assert!(!npm.paths.contains_key("ordinary"));
        let mut project = super::super::Project::open(&app).unwrap();
        let file = app.join("query.ts");
        assert!(
            project
                .snapshot(&file, source)
                .unwrap()
                .diagnostics()
                .unwrap()
                .is_empty()
        );
        std::fs::write(
            sibling.join("src/index.tsx"),
            "export function value(input: string): string { return input; }",
        )
        .unwrap();
        let problems = project
            .snapshot(&file, source)
            .unwrap()
            .diagnostics()
            .unwrap();
        assert!(problems.iter().any(|problem| problem.code == 2345));
    }

    use super::*;

    #[test]
    fn referenced_ambient_declarations_refresh_imported_fields() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let declaration = root.join("ambient types.d.ts");
        std::fs::write(
            root.join("api.d.ts"),
            "/// <reference path = './ambient types.d.ts' />\nexport const value: GlobalValue;\n",
        )
        .unwrap();
        std::fs::write(
            &declaration,
            "export {};\ndeclare global { interface GlobalValue { value: number } }\n",
        )
        .unwrap();
        let file = root.join("query.ts");
        let source = "import { value } from './api'; const result: number = value.value;";
        let mut project = super::super::Project::open(root).unwrap();
        assert!(
            project
                .snapshot(&file, source)
                .unwrap()
                .diagnostics()
                .unwrap()
                .is_empty()
        );
        std::fs::write(
            &declaration,
            "export {};\ndeclare global { interface GlobalValue { value: string } }\n",
        )
        .unwrap();
        let problems = project
            .snapshot(&file, source)
            .unwrap()
            .diagnostics()
            .unwrap();
        assert!(
            problems.iter().any(|problem| problem.code == 2322),
            "{problems:?}"
        );
    }

    #[test]
    fn transitive_alias_preserves_same_stem_tsx_public_type() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        std::fs::write(
            dir.join("tsconfig.json"),
            r#"{"compilerOptions":{"module":"esnext","moduleResolution":"bundler","jsx":"preserve","baseUrl":".","paths":{"@entry":["./index.ts"],"@view":["./view.tsx"]}}}"#,
        )
        .unwrap();
        std::fs::write(dir.join("index.ts"), "export {value} from './bridge';").unwrap();
        std::fs::write(dir.join("bridge.ts"), "export {value} from '@view';").unwrap();
        std::fs::write(
            dir.join("view.ts"),
            "export function value(input: number): number { return input; }",
        )
        .unwrap();
        std::fs::write(
            dir.join("view.tsx"),
            "export function value(input: string): string { return input; }",
        )
        .unwrap();
        let file = dir.join("query.ts");
        let source = "import {value} from '@entry'; const result: string = value('tsx');";
        let graph = SourceGraph::collect(&file, source).unwrap();
        let bridge = dir.join("bridge.ts").canonicalize().unwrap();
        let view = dir.join("view.tsx").canonicalize().unwrap();
        assert_eq!(
            graph.files[bridge.to_str().unwrap()],
            json!(format!(
                "export {{value}} from {};",
                serde_json::to_string(&view.with_extension("jsx")).unwrap()
            ))
        );
        assert!(graph.dependencies.contains(&view));
        assert!(
            !graph
                .dependencies
                .contains(&dir.join("view.ts").canonicalize().unwrap())
        );
        let mut project = super::super::Project::open(dir).unwrap();
        let snapshot = project.snapshot(&file, source).unwrap();
        assert!(snapshot.diagnostics().unwrap().is_empty());
        // Check the rewritten transitive import itself, not just the query:
        // explicit .tsx imports would report TS5097 here.
        let bridge_problems = snapshot
            .query("getSemanticDiagnostics", json!({"files":[bridge]}))
            .unwrap();
        assert!(
            bridge_problems.is_null() || bridge_problems.as_array().is_some_and(Vec::is_empty),
            "{bridge_problems}"
        );
        drop(snapshot);
        let problems = project
            .snapshot(&file, "import {value} from '@entry'; value(123);")
            .unwrap()
            .diagnostics()
            .unwrap();
        assert_eq!(problems.len(), 1);
        assert_eq!(problems[0].code, 2345);
    }

    #[test]
    fn follows_relative_tsx_reexports_and_refreshes_dependencies() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        std::fs::write(dir.join("child.tsx"), "export const value = 1;").unwrap();
        std::fs::write(dir.join("index.ts"), "export {value} from './child';").unwrap();
        let source = "import {value as renamed} from './index'; renamed();";
        let graph = SourceGraph::collect(&dir.join("query.ts"), source).unwrap();
        assert!(
            graph
                .dependencies
                .contains(&dir.join("child.tsx").canonicalize().unwrap())
        );
        std::fs::write(dir.join("next.ts"), "export const value = 'changed';").unwrap();
        std::fs::write(dir.join("index.ts"), "export {value} from './next';").unwrap();
        let graph = SourceGraph::collect(&dir.join("query.ts"), source).unwrap();
        assert!(
            graph
                .dependencies
                .contains(&dir.join("next.ts").canonicalize().unwrap())
        );
        assert!(
            !graph
                .dependencies
                .contains(&dir.join("child.tsx").canonicalize().unwrap())
        );
    }
}
