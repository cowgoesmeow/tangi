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
mod validation;
pub use validation::CheckBatch;

// A closed expression cannot read a host value or type. Avoid opening a
// second TSRS project just to discover ambient names for such modules.
fn independent_of_globals(program: &Program) -> bool {
    use crate::parser::ast::{Expr, ExprKind, Param, TypeExpr, TypeExprKind};

    fn primitive(ty: &TypeExpr) -> bool {
        matches!(&ty.kind, TypeExprKind::Named { name, type_args, bounds }
            if type_args.is_empty() && bounds.is_empty()
                && matches!(name.as_str(), "string" | "number" | "boolean" | "unknown" | "never"))
    }

    fn closed(expr: &Expr, params: &[Param]) -> bool {
        match &expr.kind {
            ExprKind::Number(_)
            | ExprKind::String(_)
            | ExprKind::Bool(_)
            | ExprKind::Null
            | ExprKind::Unit => true,
            ExprKind::Identifier(name) => params.iter().any(|param| &param.name == name),
            ExprKind::Grouped(inner) | ExprKind::Unary { operand: inner, .. } => {
                closed(inner, params)
            }
            ExprKind::Binary { left, right, .. } => closed(left, params) && closed(right, params),
            ExprKind::Block(items) => items
                .iter()
                .all(|item| matches!(&item.kind, ItemKind::Expr(expr) if closed(expr, params))),
            _ => false,
        }
    }

    program.items.iter().all(|item| match &item.kind {
        ItemKind::Function(f) => {
            f.type_params.is_empty()
                && f.overload_signatures.is_empty()
                && f.satisfies.is_empty()
                && f.contracts.is_empty()
                && f.predicate.is_none()
                && f.return_type.as_ref().is_none_or(primitive)
                && f.params.iter().all(|p| {
                    p.destructure.is_none()
                        && p.default.is_none()
                        && p.type_ann.as_ref().is_none_or(primitive)
                })
                && closed(&f.body, &f.params)
        }
        ItemKind::Const(c) => {
            c.satisfies.is_empty()
                && c.type_ann.as_ref().is_none_or(primitive)
                && closed(&c.value, &[])
        }
        _ => false,
    })
}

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
    #[cfg(feature = "native")]
    validation: RefCell<Option<crate::interop::native::Project>>,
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
            #[cfg(feature = "native")]
            validation: RefCell::default(),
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
            #[cfg(feature = "native")]
            {
                next.validation = self.validation;
            }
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
                let (output, declaration_code) = pass.generate(path, &source);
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

    /// Only successful source and target checks may create a clean receipt.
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
                self.validate_pass(path, source, &mut pass);
                if self.resolvers.is_some() {
                    self.remember_check(path, source, &mut pass);
                }
                if let Some((relative, interface)) = self.receipt(path, source, &mut pass)
                    && let Some(cache) = &self.cache
                {
                    let _ = cache.write(&relative, &interface);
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

    /// Only closed Tangi graphs can prove freshness from source hashes alone.
    fn receipt(
        &self,
        path: &Path,
        source: &str,
        pass: &mut AnalysePass,
    ) -> Option<(PathBuf, ModuleInterface)> {
        self.cache.as_ref()?;
        if pass.foreign
            || !pass.analysed.diagnostics.is_empty()
            || pass
                .analysed
                .resolved_imports
                .values()
                .any(|module| !module.npm_imports.is_empty())
        {
            return None;
        }
        let relative = self.relative_source(path)?;
        let dependency_hashes = resolve::dependency_hashes(&self.syntax.borrow(), &pass.dep_paths)?;
        Some((
            relative,
            ModuleInterface {
                source_hash: ModuleInterface::fingerprint(source.as_bytes()),
                dependency_hashes,
                had_errors: false,
                resolved_imports: std::mem::take(&mut pass.analysed.resolved_imports),
            },
        ))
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
        let mut globals: Option<std::sync::Arc<[String]>> = None;
        // Only native callable member candidates need ambient editor contracts.
        // Ordinary native-only buffers retain their no-TSRS fast path.
        let callable_members = source.match_indices('.').any(|(index, _)| {
            let tail = &source[index + 1..];
            // A relative import path is not a request for member completion.
            if tail.starts_with(['/', '.']) {
                return false;
            }
            let end = tail
                .find(|c: char| !c.is_alphanumeric() && c != '_' && c != '$')
                .unwrap_or(tail.len());
            ["call", "apply", "bind"]
                .iter()
                .any(|name| name.starts_with(&tail[..end]))
        });
        let mut pass = self.analyse_with(
            path,
            source,
            program,
            overlay,
            callable_members,
            |resolver, program, queried| {
                let mut current = if queried {
                    resolver.editor_symbols(program)?
                } else {
                    HashMap::new()
                };
                let names = resolver.editor_globals(source, callable_members, &mut current)?;
                if let Some(shared) = &mut globals {
                    *shared = shared
                        .iter()
                        .filter(|name| names.binary_search(name).is_ok())
                        .cloned()
                        .collect();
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
        pass.environment_globals = globals.unwrap_or_default();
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
        self.analyse_with(path, source, program, overlay, false, |_, _, _| Ok(()))
    }

    fn analyse_with<'a>(
        &self,
        path: &Path,
        source: &str,
        program: Program,
        overlay: impl Fn(&Path) -> Option<&'a str>,
        callable_members: bool,
        mut inspect: impl FnMut(&TsrsResolver, &Program, bool) -> Result<(), String>,
    ) -> AnalysePass {
        let config = match &self.config {
            Ok(None) => {
                return self.analyse_target(
                    path,
                    source,
                    program,
                    overlay,
                    callable_members,
                    inspect,
                    None,
                );
            }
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
                callable_members,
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
        callable_members: bool,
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
        let mut class_ambient = false;
        let mut ambient_source = std::borrow::Cow::Borrowed(source);
        for item in &program.items {
            match &item.kind {
                ItemKind::TypeDecl(decl) if decl.attrs.class.is_some() => class_ambient = true,
                ItemKind::Import(import) => {
                    let Some(module) = resolved.get(&import.source) else {
                        continue;
                    };
                    for spec in &import.specifiers {
                        if !module
                            .type_decls
                            .iter()
                            .any(|decl| decl.name == spec.name && decl.attrs.class.is_some())
                            && !module
                                .record_bindings
                                .get(&spec.name)
                                .is_some_and(|decl| decl.attrs.class.is_some())
                        {
                            continue;
                        }
                        class_ambient = true;
                        // Imported constructor annotations remain in the producer's
                        // contract even when the caller never spells their names.
                        for constructor in module
                            .for_blocks
                            .iter()
                            .filter(|block| {
                                block.type_name.base_name().as_deref() == Some(spec.name.as_str())
                            })
                            .flat_map(|block| &block.functions)
                            .filter(|function| function.name == "constructor")
                        {
                            for signature in
                                std::iter::once(constructor).chain(&constructor.overload_signatures)
                            {
                                for annotation in signature
                                    .params
                                    .iter()
                                    .filter_map(|param| param.type_ann.as_ref())
                                {
                                    let context = ambient_source.to_mut();
                                    context.push(' ');
                                    context.push_str(&crate::parser::ast::type_expr_to_string(
                                        annotation,
                                    ));
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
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
            if target.is_some()
                || class_ambient
                || callable_members
                || (self.ambient && !independent_of_globals(&program))
            {
                match resolver.globals(&ambient_source, result.queried) {
                    Ok(declarations) => ambient = Some(declarations),
                    Err(message) => {
                        ambient = Some(Default::default());
                        result
                            .diagnostics
                            .push(Diagnostic::error(message, program.span).with_code("E059"));
                    }
                }
            }
            if (result.queried || (target.is_some() || callable_members) && ambient.is_some())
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
                    foreign_predicates: tsrs_result.predicates,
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
            environment_globals: Default::default(),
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
    pub environment_globals: std::sync::Arc<[String]>,
    pub environment_label: Option<String>,
}

impl AnalysePass {
    fn generate(
        &self,
        path: &Path,
        source: &str,
    ) -> (crate::codegen::CodegenOutput, Option<String>) {
        let generate = || {
            crate::backend::generate(
                &self.analysed.program,
                &self.analysed.resolved_imports,
                path,
                source,
            )
        };
        let before = crate::optimizer::applied();
        let output = generate();
        let declaration = (crate::optimizer::applied() != before)
            .then(|| {
                crate::optimizer::with_options(
                    crate::optimizer::Options {
                        enabled: false,
                        explain: false,
                    },
                    generate,
                )
                .0
                .code
            })
            .filter(|code| code != &output.code);
        (output, declaration)
    }

    fn invalid(program: Program, message: String) -> Self {
        let error = Diagnostic::error(message, program.span).with_code("E060");
        let mut analysed = analyse::analyse_parsed(program, ModuleInputs::default());
        analysed.diagnostics = vec![error];
        Self {
            foreign: false,
            analysed,
            dep_paths: Default::default(),
            resolution_edges: Default::default(),
            environment_globals: Default::default(),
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
