//! Package-level compilation: orchestrates `analyse` + codegen across
//! many source files in a single project. Ambient types and tsconfig
//! paths load once per project instead of once per file. When a
//! `CacheStore` is attached, `check_file` skips re-analysing modules
//! whose source and every dependency's source fingerprint matches the
//! cached run.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::analyse::{self, ExternTypes, ModuleInputs};
use crate::diagnostic::{self, Diagnostic, Severity};
use crate::environment::{Config, Environment};
use crate::interop::TsrsResolver;
use crate::parser::Parser;
use crate::parser::ast::{ItemKind, Program};
use crate::resolve::{self, ResolvedImports, TsconfigPaths};

use super::cache::{CacheStore, ModuleInterface};

mod checks;
mod shared;

/// External suites may also carry an environment suffix (`math.test.web.tg`).
pub fn is_test_module(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == "tg")
        && path
            .file_name()
            .is_some_and(|name| name.to_string_lossy().contains(".test."))
}

fn first_test_import(dependencies: &std::collections::HashSet<PathBuf>) -> Option<&PathBuf> {
    dependencies
        .iter()
        .filter(|path| is_test_module(path))
        .min()
}

/// One compiled file's outputs.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct CompiledFile {
    pub source_path: PathBuf,
    pub dependencies: std::collections::HashSet<PathBuf>,
    pub code: String,
    #[serde(default)]
    pub declaration_code: Option<String>,
    pub has_jsx: bool,
    pub diagnostics: Vec<Diagnostic>,
    pub source: String,
}

impl CompiledFile {
    pub fn has_errors(&self) -> bool {
        self.diagnostics
            .iter()
            .any(|d| d.severity == Severity::Error)
    }
}

/// Project-rooted compiler. One instance per build / check invocation —
/// the ambient type cache and tsconfig paths load once and are reused
/// across every module.
pub struct PackageCompiler {
    project_dir: PathBuf,
    tsconfig_paths: TsconfigPaths,
    tsconfig: Option<PathBuf>,
    ambient: bool,
    cache: Option<CacheStore>,
    syntax: RefCell<resolve::ResolveCache>,
    checks: RefCell<checks::Checks>,
    config: Result<Option<Config>, String>,
    emit_target: Option<String>,
    resolvers: Option<RefCell<HashMap<String, TsrsResolver>>>,
    query_offset: Option<usize>,
}

impl PackageCompiler {
    /// Construct a compiler rooted at the directory holding
    /// `node_modules` / `package.json`.
    pub fn new(project_dir: PathBuf) -> Self {
        let tsconfig_paths = TsconfigPaths::from_project_dir(&project_dir);
        let tsconfig = resolve::find_tsconfig_from(&project_dir);
        let ambient = cfg!(feature = "native")
            && (tsconfig.is_some()
                || project_dir.ancestors().any(|dir| {
                    dir.join("node_modules/@types").is_dir()
                        || dir.join("node_modules/typescript/lib").is_dir()
                }));
        Self {
            config: Config::load(&project_dir),
            emit_target: None,
            project_dir,
            tsconfig_paths,
            tsconfig,
            ambient,
            cache: None,
            syntax: RefCell::default(),
            checks: RefCell::default(),
            resolvers: None,
            query_offset: None,
        }
    }

    /// Reuse TSRS sessions, validating loaded disk inputs before each query.
    /// Capture the checker context at one UTF-8 byte in the entry module.
    pub fn at_offset(mut self, offset: usize) -> Self {
        self.query_offset = Some(offset);
        self
    }

    /// Start a new compiler on config/package discovery changes.
    pub fn in_revision(mut self) -> Self {
        self.resolvers = Some(RefCell::default());
        self
    }
    /// Rediscover configuration before reusing content-validated import syntax
    /// and native sessions. Configured targets may change under the same name.
    pub fn next_revision(self) -> Self {
        let reuse_checks = self.closed_checks();
        let mut next = Self::new(self.project_dir).in_revision();
        if reuse_checks && next.closed_checks() {
            next.checks = self.checks;
        }
        if self.syntax.borrow().len() <= 4096 {
            next.syntax = self.syntax;
        }
        if matches!(self.config, Ok(None))
            && matches!(next.config, Ok(None))
            && self.tsconfig == next.tsconfig
        {
            next.resolvers = self.resolvers;
        }
        next
    }

    /// Release dependency trees and clean-check receipts no longer reachable from
    /// open editor documents. Content validation still runs on the next query.
    pub fn retain_editor_syntax(&self, mut live: impl FnMut(&Path) -> bool) {
        self.syntax.borrow_mut().retain(|path, _| live(path));
        self.checks.borrow_mut().retain(live);
    }

    pub fn config(&self) -> Result<Option<&Config>, &str> {
        self.config
            .as_ref()
            .map(Option::as_ref)
            .map_err(String::as_str)
    }

    /// Keep the requested typed tree for codegen without skipping other targets.
    pub fn with_emit_target(mut self, name: String) -> Self {
        self.emit_target = Some(name);
        self
    }

    pub fn paths(&self) -> &TsconfigPaths {
        &self.tsconfig_paths
    }

    /// Interfaces actually consumed by the latest analysis, not a later disk
    /// snapshot. Missing entries require conservative watch invalidation.
    pub fn dependency_signatures<'a>(
        &self,
        paths: impl IntoIterator<Item = &'a PathBuf>,
    ) -> HashMap<PathBuf, String> {
        // Configured analysis can traverse several environment graphs. Until
        // their snapshots are reconciled, no single cache entry proves what
        // every target consumed.
        if !matches!(self.config, Ok(None)) {
            return HashMap::new();
        }
        let syntax = self.syntax.borrow();
        paths
            .into_iter()
            .filter_map(|path| {
                let (_, program) = syntax.get(path)?;
                Some((path.clone(), super::watch_program_signature(program)?))
            })
            .collect()
    }

    /// Enable the on-disk cache rooted at `cache_dir`. Call sites that
    /// want incremental `tangi check` turn this on before any check
    /// runs; builders that always want fresh codegen leave it off.
    pub fn with_cache(mut self, cache_dir: PathBuf) -> Self {
        // Only persist closed Tangi graphs. Ambient declarations and aliases
        // can depend on inputs outside the positive source dependency set.
        if self.closed_checks() {
            self.cache = Some(CacheStore::for_project(cache_dir, &self.project_dir));
        }
        self
    }

    /// Compile one file through the full pipeline (parse → analyse →
    /// codegen). Parse errors surface as diagnostics on the returned
    /// `CompiledFile`.
    pub fn compile_file(&self, path: &Path, source: String) -> CompiledFile {
        match self.analyse_path(path, &source) {
            Ok(pass) => {
                // Invalid typed trees cannot provide meaningful target diagnostics.
                if pass
                    .analysed
                    .diagnostics
                    .iter()
                    .any(|d| d.severity == Severity::Error)
                {
                    return CompiledFile {
                        source_path: path.to_path_buf(),
                        dependencies: pass.dep_paths,
                        code: String::new(),
                        declaration_code: None,
                        has_jsx: false,
                        diagnostics: pass.analysed.diagnostics,
                        source,
                    };
                }
                let before = crate::optimizer::applied();
                let output = crate::backend::generate(
                    &pass.analysed.program,
                    &pass.analysed.resolved_imports,
                    path,
                    &source,
                );
                let declaration_code = (crate::optimizer::applied() != before)
                    .then(|| {
                        crate::optimizer::with_options(
                            crate::optimizer::Options {
                                enabled: false,
                                explain: false,
                            },
                            || {
                                crate::backend::generate(
                                    &pass.analysed.program,
                                    &pass.analysed.resolved_imports,
                                    path,
                                    &source,
                                )
                            },
                        )
                        .0
                        .code
                    })
                    .filter(|code| code != &output.code);
                // Codegen's own diagnostics ride with the checker's, so a
                // file that codegen could not emit reports it and fails
                // the build (#1493).
                let mut diagnostics = pass.analysed.diagnostics;
                diagnostics.extend(output.diagnostics);

                CompiledFile {
                    source_path: path.to_path_buf(),
                    dependencies: pass.dep_paths,
                    code: output.code,
                    declaration_code,
                    has_jsx: output.has_jsx,
                    diagnostics,
                    source,
                }
            }
            Err(diagnostics) => CompiledFile {
                source_path: path.to_path_buf(),
                dependencies: Default::default(),
                code: String::new(),
                declaration_code: None,
                has_jsx: false,
                diagnostics,
                source,
            },
        }
    }

    /// Check one file without invoking codegen. Returns the diagnostics
    /// only. When a cache is attached and the file's fingerprints match
    /// the last clean analyse, skips the full pipeline and returns an
    /// empty diagnostic list.
    pub fn check_file(&self, path: &Path, source: &str) -> Vec<Diagnostic> {
        if self.resolvers.is_some() && self.checked(path, source) {
            return Vec::new();
        }
        if self.cache.as_ref().is_some_and(|cache| {
            self.relative_source(path)
                .is_some_and(|relative| cache.check(&relative, source))
        }) {
            return Vec::new();
        }
        match self.analyse_path(path, source) {
            Ok(mut pass) => {
                if self.resolvers.is_some() {
                    self.remember_check(path, source, &mut pass);
                }
                if !pass.foreign && pass.analysed.diagnostics.is_empty() {
                    self.write_cache(
                        path,
                        source,
                        &pass.dep_paths,
                        pass.analysed.resolved_imports,
                    );
                }
                pass.analysed.diagnostics
            }
            Err(parse_errors) => parse_errors,
        }
    }

    /// Read the cached `ResolvedImports` for a module, if fresh. Used by
    /// downstream modules to skip re-resolving this one's interface
    /// during their own analyse pass. `None` means the cache is missing,
    /// stale, or corrupt — caller should re-resolve.
    pub fn cached_imports(
        &self,
        path: &Path,
        source: &str,
    ) -> Option<HashMap<String, ResolvedImports>> {
        let cache = self.cache.as_ref()?;
        let relative = self.relative_source(path)?;
        let interface = cache.read(&relative)?;
        let dep_sources = read_dep_sources(&interface.dependency_hashes);
        if !CacheStore::is_fresh(&interface, source, &dep_sources) {
            return None;
        }
        Some(interface.resolved_imports)
    }

    /// Persist the freshly-analysed interface so the next run can skip
    /// re-analyse. Writes are best-effort — a failure here just means
    /// the next run re-analyses, which is the same state we're in now.
    fn write_cache(
        &self,
        path: &Path,
        source: &str,
        dep_paths: &std::collections::HashSet<PathBuf>,
        resolved_imports: HashMap<String, ResolvedImports>,
    ) {
        let Some(cache) = &self.cache else { return };
        let Some(relative) = self.relative_source(path) else {
            return;
        };
        let Some(dependency_hashes) = resolve::dependency_hashes(&self.syntax.borrow(), dep_paths)
        else {
            return;
        };
        let interface = ModuleInterface {
            source_hash: ModuleInterface::fingerprint(source.as_bytes()),
            dependency_hashes,
            had_errors: false,
            resolved_imports,
        };
        let _ = cache.write(&relative, &interface);
    }

    /// Compute a stable cache key for `path`. Strips the project dir
    /// prefix so caches travel with the project rather than pinning to
    /// a particular worktree layout.
    fn relative_source(&self, path: &Path) -> Option<PathBuf> {
        let canonical = path.canonicalize().ok()?;
        canonical
            .strip_prefix(&self.project_dir)
            .ok()
            .map(|p| p.to_path_buf())
    }

    /// Shared setup for `compile_file` / `check_file`: parse, resolve
    /// imports, run tsrs, analyse.
    pub fn analyse_path(&self, path: &Path, source: &str) -> Result<AnalysePass, Vec<Diagnostic>> {
        let program = Parser::new(source)
            .parse_program()
            .map_err(|errs| diagnostic::from_parse_errors(&errs))?;
        Ok(self.analyse_parsed(path, source, program, |_| None))
    }

    /// Editor metadata is taken while the exact checking revision is still alive.
    /// CLI builds do not project unused signatures or read documentation.
    #[cfg(feature = "native")]
    pub fn analyse_editor<'a>(
        &self,
        path: &Path,
        source: &str,
        program: Program,
        overlay: impl Fn(&Path) -> Option<&'a str>,
    ) -> (
        AnalysePass,
        HashMap<String, crate::interop::native::EditorSymbol>,
    ) {
        let mut symbols: Option<HashMap<String, crate::interop::native::EditorSymbol>> = None;
        let mut globals: Option<std::collections::BTreeSet<String>> = None;
        let mut pass = self.analyse_with(
            path,
            source,
            program,
            overlay,
            |resolver, program, queried| {
                let mut current = if queried {
                    resolver.editor_symbols(program)?
                } else {
                    HashMap::new()
                };
                let names = resolver.editor_globals(source, &mut current)?;
                if let Some(shared) = &mut globals {
                    shared.retain(|name| names.contains(name));
                } else {
                    globals = Some(names);
                }
                if let Some(shared) = &mut symbols {
                    shared.retain(|name, symbol| {
                        current
                            .get(name)
                            .is_some_and(|other| other.signature == symbol.signature)
                    });
                } else {
                    symbols = Some(current);
                }
                Ok(())
            },
        );
        pass.environment_globals = globals.into_iter().flatten().collect();
        if let Ok(Some(config)) = &self.config
            && let Ok(selection) = config.explain(path)
        {
            let labels: Vec<_> = selection
                .environments
                .iter()
                .map(|env| format!("{} ({})", env.name, env.runtime.as_str()))
                .collect();
            pass.environment_label = Some(format!("{} — {}", labels.join(", "), selection.reason));
        }
        (pass, symbols.unwrap_or_default())
    }

    fn with_resolver<T>(
        &self,
        target: Option<&Environment>,
        f: impl FnOnce(&mut TsrsResolver) -> T,
    ) -> Result<T, String> {
        let create = || match target {
            None => Ok(TsrsResolver::new(&self.project_dir)),
            Some(env) => TsrsResolver::configured(&self.project_dir, env),
        };
        let Some(resolvers) = &self.resolvers else {
            return Ok(f(&mut create()?));
        };
        let mut resolvers = resolvers.borrow_mut();
        let key = target.map_or("", |env| env.name.as_str());
        if let Some(resolver) = resolvers.get_mut(key) {
            return Ok(f(resolver));
        }
        #[cfg(feature = "native")]
        let resolver = if let (Some(env), Some(peer)) = (target, resolvers.values().next()) {
            peer.for_environment(env)?
        } else {
            create()?
        };
        #[cfg(not(feature = "native"))]
        let resolver = create()?;
        Ok(f(resolvers.entry(key.to_owned()).or_insert(resolver)))
    }

    /// Shared CLI/editor semantics. Overlays shadow disk throughout the graph.
    pub fn analyse_parsed<'a>(
        &self,
        path: &Path,
        source: &str,
        program: Program,
        overlay: impl Fn(&Path) -> Option<&'a str>,
    ) -> AnalysePass {
        self.analyse_with(path, source, program, overlay, |_, _, _| Ok(()))
    }

    fn analyse_with<'a>(
        &self,
        path: &Path,
        source: &str,
        program: Program,
        overlay: impl Fn(&Path) -> Option<&'a str>,
        mut inspect: impl FnMut(&TsrsResolver, &Program, bool) -> Result<(), String>,
    ) -> AnalysePass {
        let config = match &self.config {
            Ok(None) => return self.analyse_target(path, source, program, overlay, inspect, None),
            Ok(Some(config)) => config,
            Err(message) => return AnalysePass::invalid(program, message.clone()),
        };
        let mut targets = match config.select(path) {
            Ok(targets) => targets,
            Err(message) => return AnalysePass::invalid(program, message),
        };
        if let Some(name) = &self.emit_target {
            let Some(index) = targets.iter().position(|target| target.name == *name) else {
                return AnalysePass::invalid(
                    program,
                    format!("{} is unavailable in environment {name}", path.display()),
                );
            };
            targets[index..].rotate_left(1);
        }
        let Some((last, rest)) = targets.split_last() else {
            return AnalysePass::invalid(program, "no matching runtime environment".into());
        };
        // The checker consumes the program when attaching types. Parse and lower
        // once, and only copy for additional targets of a shared module.
        let mut check = |program, target| {
            self.analyse_target(
                path,
                source,
                program,
                &overlay,
                &mut inspect,
                Some((config, target)),
            )
        };
        let mut diagnostics = Vec::new();
        let mut dependencies = std::collections::HashSet::new();
        let mut exports = shared::Exports::default();
        for target in rest {
            let pass = check(program.clone(), *target);
            exports.observe(&pass.analysed, target);
            dependencies.extend(pass.dep_paths);
            collect_diagnostics(&mut diagnostics, target, pass.analysed.diagnostics);
        }
        let mut pass = check(program, *last);
        if !rest.is_empty() {
            exports.observe(&pass.analysed, last);
        }
        pass.dep_paths.extend(dependencies);
        collect_diagnostics(
            &mut diagnostics,
            last,
            std::mem::take(&mut pass.analysed.diagnostics),
        );
        for (mut diagnostic, names) in diagnostics {
            if names.len() < targets.len() || targets.len() == 1 {
                diagnostic.message = format!("[{}] {}", names.join(", "), diagnostic.message);
            }
            pass.analysed.diagnostics.push(diagnostic);
        }
        pass.analysed.diagnostics.extend(exports.diagnostics);
        pass
    }

    fn analyse_target<'a>(
        &self,
        path: &Path,
        source: &str,
        program: Program,
        overlay: impl Fn(&Path) -> Option<&'a str>,
        inspect: impl FnOnce(&TsrsResolver, &Program, bool) -> Result<(), String>,
        selection: Option<(&Config, &Environment)>,
    ) -> AnalysePass {
        let resolve = crate::timings::RESOLVE.start();
        let source_dir = source_directory(path);
        let target = selection.map(|(_, target)| target);
        let (resolved, mut dep_paths, mut graph_diagnostics, resolution_edges) =
            resolve::resolve_imports_inner_with_cache(
                path,
                &program,
                &self.tsconfig_paths,
                Some(&mut self.syntax.borrow_mut()),
                overlay,
                selection,
                self.resolvers.is_some() && self.closed_checks(),
            );
        let foreign = program.items.iter().any(|item| match &item.kind {
            ItemKind::Import(decl) => !resolved.contains_key(&decl.source),
            ItemKind::ReExport(decl) => !resolved.contains_key(&decl.source),
            _ => false,
        });
        let query = self.with_resolver(target, |resolver| {
            let _probes = crate::timings::NATIVE_PROBES.start();
            let mut result =
                resolver.resolve_imports(&program, &resolved, &source_dir, &self.tsconfig_paths);
            #[cfg(feature = "native")]
            if let Some(env) = target {
                result
                    .diagnostics
                    .extend(crate::interop::packages::runtime_diagnostics(&program, env));
            }
            let mut ambient = None;
            if self.ambient || target.is_some() {
                match resolver.globals(source, result.queried) {
                    Ok(declarations) => ambient = Some(declarations),
                    Err(message) => {
                        ambient = Some(Default::default());
                        result
                            .diagnostics
                            .push(Diagnostic::error(message, program.span).with_code("E059"));
                    }
                }
            }
            if (result.queried || target.is_some() && ambient.is_some())
                && let Err(message) = inspect(resolver, &program, result.queried)
            {
                result
                    .diagnostics
                    .push(Diagnostic::error(message, program.span).with_code("E059"));
            }
            (result, ambient)
        });
        let (tsrs_result, ambient) = match query {
            Ok(result) => result,
            Err(message) => {
                // Resolution has already populated the syntax cache. Keep its
                // dependency graph even when native session setup fails, so
                // editor invalidation and cache lifetimes still follow imports.
                return AnalysePass {
                    dep_paths,
                    ..AnalysePass::invalid(program, message)
                };
            }
        };
        dep_paths.extend(tsrs_result.dependencies);
        if !is_test_module(path)
            && let Some(test) = first_test_import(&dep_paths)
        {
            graph_diagnostics.push(Diagnostic::error(
                format!(
                    "production module cannot import test-only module {}",
                    test.display()
                ),
                program.span,
            ));
        }
        drop(resolve);
        if crate::timings::enabled() {
            crate::timings::record_path("checked", &crate::environment::absolute(path));
        }
        #[cfg(feature = "native")]
        let contract_probe =
            crate::interop::tsrs::contracts::ContractProbe::plan(&program, &resolved);
        let mut analysed = analyse::analyse_at(
            program,
            ModuleInputs {
                resolved_imports: resolved,
                externs: ExternTypes {
                    dts_imports: tsrs_result.exports,
                    foreign_calls: tsrs_result.calls,
                    foreign_constructs: tsrs_result.constructs,
                    foreign_diagnostics: tsrs_result.diagnostics,
                    dts_generic_params: tsrs_result.generic_param_defs,
                    ambient,
                    missing_npm_packages: tsrs_result.missing_npm_packages,
                },
            },
            self.query_offset,
        );
        analysed.diagnostics.extend(graph_diagnostics);
        #[cfg(feature = "native")]
        if let Some(probe) = contract_probe {
            match self
                .with_resolver(target, |resolver| {
                    resolver.check_overload_contracts(&source_dir, probe, &analysed.program)
                })
                .and_then(std::convert::identity)
            {
                Ok(diagnostics) => analysed.diagnostics.extend(diagnostics),
                Err(message) => analysed
                    .diagnostics
                    .push(Diagnostic::error(message, analysed.program.span).with_code("E059")),
            }
        }
        #[cfg(feature = "native")]
        match self
            .with_resolver(target, |resolver| {
                resolver.check_class_contracts(
                    &source_dir,
                    &analysed.program,
                    &analysed.resolved_imports,
                )
            })
            .and_then(std::convert::identity)
        {
            Ok(diagnostics) => analysed.diagnostics.extend(diagnostics),
            Err(message) => analysed
                .diagnostics
                .push(Diagnostic::error(message, analysed.program.span).with_code("E059")),
        }
        crate::lint::apply(
            source,
            &mut analysed.diagnostics,
            selection.map(|(config, _)| &config.lints),
        );
        AnalysePass {
            foreign,
            analysed,
            dep_paths,
            resolution_edges,
            environment_globals: Vec::new(),
            environment_label: None,
        }
    }
}

/// One analyse pass over a module, and everything its callers need
/// beyond the diagnostics.
pub struct AnalysePass {
    foreign: bool,
    pub analysed: analyse::AnalysedModule,
    /// Sources and resolution inputs reached during this analysis.
    pub dep_paths: std::collections::HashSet<PathBuf>,
    resolution_edges: resolve::ResolutionEdges,
    /// Globals present in every selected ambient scope, for editor completion.
    pub environment_globals: Vec<String>,
    pub environment_label: Option<String>,
}

impl AnalysePass {
    fn invalid(program: Program, message: String) -> Self {
        let error = Diagnostic::error(message, program.span).with_code("E060");
        let mut analysed = analyse::analyse_parsed(program, ModuleInputs::default());
        analysed.diagnostics = vec![error];
        Self {
            foreign: false,
            analysed,
            dep_paths: Default::default(),
            resolution_edges: Default::default(),
            environment_globals: Vec::new(),
            environment_label: None,
        }
    }
}

fn collect_diagnostics<'a>(
    combined: &mut Vec<(Diagnostic, Vec<&'a str>)>,
    target: &'a Environment,
    diagnostics: Vec<Diagnostic>,
) {
    for diagnostic in diagnostics {
        if let Some((_, names)) = combined.iter_mut().find(|(d, _)| d == &diagnostic) {
            if names.last() != Some(&target.name.as_str()) {
                names.push(&target.name);
            }
        } else {
            combined.push((diagnostic, vec![&target.name]));
        }
    }
}

fn source_directory(path: &Path) -> PathBuf {
    path.parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .canonicalize()
        .unwrap_or_else(|_| path.parent().unwrap_or(Path::new(".")).to_path_buf())
}

/// Read every dependency source for freshness comparison. Missing files
/// are dropped so `is_fresh` reports them as changed.
fn read_dep_sources(hashes: &HashMap<PathBuf, u64>) -> HashMap<PathBuf, String> {
    hashes
        .keys()
        .filter_map(|path| {
            std::fs::read_to_string(path)
                .ok()
                .inspect(|_| crate::timings::record_read(path))
                .map(|s| (path.clone(), s))
        })
        .collect()
}
