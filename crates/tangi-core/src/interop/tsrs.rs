//! Import planning happens before querying. Never retry a failed native
//! snapshot using a declaration reconstruction.

#[cfg(feature = "native")]
mod boundary;
#[cfg(feature = "native")]
mod class_contracts;
#[cfg(feature = "native")]
pub(crate) mod contracts;
#[cfg(any(feature = "native", test))]
mod render;

#[cfg(any(feature = "native", test))]
pub(crate) mod probe_gen;
#[cfg(any(feature = "native", test))]
mod specifier_map;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[cfg(any(feature = "native", test))]
use crate::parser::ast::ItemKind;
use crate::parser::ast::Program;

use super::DtsExport;
use super::TsType;

#[cfg(test)]
use probe_gen::generate_probe;
#[cfg(any(feature = "native", test))]
use specifier_map::build_specifier_map;

/// Result of resolving TypeScript imports via tsrs.
#[derive(Default)]
pub struct TsrsResult {
    pub diagnostics: Vec<crate::diagnostic::Diagnostic>,
    pub calls: HashMap<crate::parser::ast::ExprId, TsType>,
    /// Predicate evidence from the selected foreign invocation, not its name.
    pub predicates: HashMap<crate::parser::ast::ExprId, (usize, TsType)>,
    pub constructs: std::collections::HashSet<crate::parser::ast::ExprId>,
    /// Resolved exports per import specifier.
    pub exports: HashMap<String, Vec<DtsExport>>,
    /// Generic type parameter metadata (name + optional default) collected
    /// from .d.ts declarations, keyed by the generic's declaration name
    /// (e.g. "Context"). Lets the checker pad partial type argument lists
    /// with TypeScript's own defaults when a library writes
    /// `interface Context<E = Env, P = any, I = {}>`.
    pub generic_param_defs: HashMap<String, Vec<super::GenericParamInfo>>,
    /// npm imports whose package is not installed, as `import specifier
    /// → package name`. The checker turns each one into E013. A package
    /// that is installed but ships no declarations never lands here.
    /// The native adapter reports the type-resolution error separately.
    pub missing_npm_packages: HashMap<String, String>,
    /// Canonical TS/TSX sources and manifests required by this query.
    pub dependencies: Vec<PathBuf>,
    /// Only read editor metadata and augmentations from this pass's revision.
    pub(crate) queried: bool,
    #[cfg(feature = "native")]
    pub(crate) expression_types: HashMap<crate::lexer::span::Span, super::native::TypeReference>,
}

/// Select structured call queries or an in-memory declaration projection per module.
pub struct TsrsResolver {
    #[cfg(feature = "native")]
    project_dir: PathBuf,
    #[cfg(feature = "native")]
    native: Option<super::native::Project>,
    #[cfg(feature = "native")]
    expression_types: HashMap<crate::lexer::span::Span, super::native::TypeReference>,
}

impl TsrsResolver {
    pub fn new(project_dir: &Path) -> Self {
        #[cfg(not(feature = "native"))]
        let _ = project_dir;
        Self {
            #[cfg(feature = "native")]
            project_dir: project_dir.to_path_buf(),
            #[cfg(feature = "native")]
            native: None,
            #[cfg(feature = "native")]
            expression_types: HashMap::new(),
        }
    }

    pub fn configured(
        root: &Path,
        environment: &crate::environment::Environment,
    ) -> Result<Self, String> {
        #[cfg(feature = "native")]
        {
            Ok(Self {
                project_dir: root.to_path_buf(),
                native: Some(super::native::Project::configured(root, environment)?),
                expression_types: HashMap::new(),
            })
        }
        #[cfg(not(feature = "native"))]
        {
            let _ = (root, environment);
            Err("configured environments require the native compiler".into())
        }
    }

    #[cfg(feature = "native")]
    pub(crate) fn for_environment(
        &self,
        environment: &crate::environment::Environment,
    ) -> Result<Self, String> {
        let native = self
            .native
            .as_ref()
            .ok_or("TSRS: missing configured project")?;
        Ok(Self {
            project_dir: self.project_dir.clone(),
            native: Some(native.for_environment(environment)?),
            expression_types: HashMap::new(),
        })
    }

    #[cfg(feature = "native")]
    pub(crate) fn editor_symbols(
        &self,
        program: &Program,
    ) -> Result<HashMap<String, super::native::EditorSymbol>, String> {
        let project = self
            .native
            .as_ref()
            .ok_or("TSRS: missing editor revision")?;
        let mut requests = HashMap::new();
        let members: std::collections::HashSet<&str> = program
            .items
            .iter()
            .flat_map(|item| match &item.kind {
                ItemKind::TypeDecl(decl) => decl
                    .attrs
                    .satisfies
                    .iter()
                    .map(String::as_str)
                    .chain(decl.attrs.class.as_deref().filter(|base| !base.is_empty()))
                    .collect::<Vec<_>>(),
                _ => Vec::new(),
            })
            .collect();
        for item in &program.items {
            let ItemKind::Import(decl) = &item.kind else {
                continue;
            };
            let names = requests
                .entry(decl.source.as_str())
                .or_insert_with(Vec::new);
            if let Some(local) = &decl.default_import {
                names.push(("default", local.as_str()));
            }
            for spec in &decl.specifiers {
                names.push((
                    spec.name.as_str(),
                    spec.alias.as_deref().unwrap_or(&spec.name),
                ));
            }
        }
        let mut symbols = if requests.is_empty() {
            HashMap::new()
        } else {
            project.editor_symbols(requests, &members)?
        };
        for (span, reference) in &self.expression_types {
            if let Some(symbol) = reference.editor_symbol()? {
                symbols.insert(
                    super::native::expression_symbol_key(span.start, span.end),
                    symbol,
                );
            }
        }
        Ok(symbols)
    }

    #[cfg(feature = "native")]
    pub(crate) fn editor_globals(
        &self,
        source: &str,
        callable_members: bool,
        symbols: &mut HashMap<String, super::native::EditorSymbol>,
    ) -> Result<std::sync::Arc<[String]>, String> {
        self.native
            .as_ref()
            .ok_or("TSRS: missing editor revision")?
            .editor_globals(source, callable_members, symbols)
    }

    pub(crate) fn globals(
        &mut self,
        source: &str,
        queried: bool,
    ) -> Result<super::ambient::AmbientDeclarations, String> {
        #[cfg(feature = "native")]
        {
            // Import resolution already validated and borrowed this revision.
            // Revalidating here could retire it between semantic consumers.
            let project = if queried {
                self.native
                    .as_mut()
                    .ok_or("TSRS: missing import revision")?
            } else {
                super::native::Project::acquire(&mut self.native, &self.project_dir)?
            };
            project.globals(Some(source), queried)
        }
        #[cfg(not(feature = "native"))]
        {
            let _ = (source, queried);
            Err("TSRS requires the native compiler".into())
        }
    }

    /// Select the query shape before analysis; never retry a failed snapshot.
    pub fn resolve_imports(
        &mut self,
        program: &Program,
        resolved_imports: &HashMap<String, crate::resolve::ResolvedImports>,
        source_dir: &Path,
        tsconfig_paths: &crate::resolve::TsconfigPaths,
    ) -> TsrsResult {
        #[cfg(feature = "native")]
        {
            self.expression_types.clear();
            let mut result =
                boundary::resolve(self, program, resolved_imports, source_dir, tsconfig_paths)
                    .unwrap_or_else(|| {
                        self.symbol_imports(program, resolved_imports, source_dir, tsconfig_paths)
                    });
            self.expression_types = std::mem::take(&mut result.expression_types);
            if self
                .native
                .as_ref()
                .is_some_and(|project| project.environment.is_some())
            {
                result.missing_npm_packages.remove("bun");
            }
            result
        }
        #[cfg(not(feature = "native"))]
        self.symbol_imports(program, resolved_imports, source_dir, tsconfig_paths)
    }

    fn symbol_imports(
        &mut self,
        program: &Program,
        resolved_imports: &HashMap<String, crate::resolve::ResolvedImports>,
        source_dir: &Path,
        tsconfig_paths: &crate::resolve::TsconfigPaths,
    ) -> TsrsResult {
        #[cfg(not(feature = "native"))]
        {
            let _ = (program, resolved_imports, source_dir, tsconfig_paths);
            return TsrsResult::default();
        }

        #[cfg(feature = "native")]
        {
            let mut diagnostics = Vec::new();
            let ts_imports = find_relative_ts_imports(
                program,
                resolved_imports,
                source_dir,
                tsconfig_paths,
                &mut diagnostics,
            );

            // Which npm packages are simply not installed. This reads the
            // filesystem only, so it holds whether or not tsrs runs, and it
            // is the compiler's half of E013 (#1465).
            let missing_npm_packages = super::packages::find_missing_packages(
                program,
                resolved_imports,
                tsconfig_paths,
                source_dir,
                &self.project_dir,
            );

            let mut result = TsrsResult {
                diagnostics,
                missing_npm_packages,
                ..TsrsResult::default()
            };
            if let Err(message) = self.run_probe(
                program,
                resolved_imports,
                &ts_imports,
                source_dir,
                &mut result,
            ) {
                let span = program
                    .items
                    .iter()
                    .find(|item| matches!(item.kind, ItemKind::Import(_)))
                    .map_or(program.span, |item| item.span);
                result
                    .diagnostics
                    .push(crate::diagnostic::Diagnostic::error(message, span).with_code("E059"));
            }
            result
        }
    }

    /// Run the probe system for call-site type resolution.
    #[cfg(feature = "native")]
    fn run_probe(
        &mut self,
        program: &Program,
        resolved_imports: &HashMap<String, crate::resolve::ResolvedImports>,
        ts_imports: &HashMap<String, PathBuf>,
        source_dir: &Path,
        result: &mut TsrsResult,
    ) -> Result<(), String> {
        let probe = probe_gen::plan_probe(program, resolved_imports, ts_imports);
        result.diagnostics.extend(probe.diagnostics);
        if probe.source.is_empty() {
            return Ok(());
        }

        let project = super::native::Project::acquire(&mut self.native, &self.project_dir)?;
        let file = source_dir
            .canonicalize()
            .map_err(|e| e.to_string())?
            .join(".tangi-probe.ts");
        let snapshot = project.snapshot_in_revision(&file, &probe.source)?;
        result.queried = true;
        if !probe.regions.is_empty() {
            for problem in snapshot.diagnostics()? {
                if let Some((_, span)) = probe
                    .regions
                    .iter()
                    .filter(|(range, _)| range.contains(&problem.start))
                    .min_by_key(|(range, _)| range.len())
                {
                    let mut diagnostic =
                        crate::diagnostic::Diagnostic::error(problem.message, *span)
                            .with_code(format!("TS{}", problem.code));
                    if problem.code == 2345
                        && snapshot.array_to_fixed_tuple_argument(problem.start)?
                    {
                        diagnostic = diagnostic.with_help(
                            "use a tuple literal such as `(first, second)` instead of an array; fixed tuple parameters require exactly their declared number of elements",
                        );
                    }
                    result.diagnostics.push(diagnostic);
                }
            }
        }
        let mut unsupported = Vec::new();
        let exports = snapshot.exports(
            &mut result.generic_param_defs,
            &probe.export_fields,
            |specifier| {
                if !result.missing_npm_packages.contains_key(specifier)
                    && let Some(item) = program.items.iter().find(
                        |item| matches!(&item.kind, ItemKind::Import(decl) if decl.source == specifier),
                    )
                {
                    result.diagnostics.push(
                        crate::diagnostic::Diagnostic::error(
                            format!("Cannot resolve module '{specifier}' or its type declarations"),
                            item.span,
                        )
                        .with_code("TS2307"),
                    );
                }
            },
            |name, message| unsupported.push((name.to_owned(), message.to_owned())),
        )?;
        let mut reported = std::collections::HashSet::new();
        for (name, message) in unsupported {
            if let Some(&span) = probe.export_origins.get(&name)
                && reported.insert(span)
            {
                result
                    .diagnostics
                    .push(crate::diagnostic::Diagnostic::error(message, span).with_code("E059"));
            }
        }
        result.dependencies = project.take_dependencies();
        result.exports = build_specifier_map(program, &exports, ts_imports, resolved_imports);
        Ok(())
    }
}

#[cfg(any(feature = "native", test))]
fn external_import(
    source: &str,
    ts_imports: &HashMap<String, PathBuf>,
    resolved: &HashMap<String, crate::resolve::ResolvedImports>,
) -> bool {
    !resolved.contains_key(source)
        && (ts_imports.contains_key(source)
            || !(source.starts_with("./") || source.starts_with("../")))
}

/// Find imports that don't resolve to `.tg` files but do resolve to
/// `.ts`/`.tsx` files. Handles both relative imports and tsconfig path aliases.
#[cfg(any(feature = "native", test))]
fn find_relative_ts_imports(
    program: &Program,
    resolved_imports: &HashMap<String, crate::resolve::ResolvedImports>,
    source_dir: &Path,
    tsconfig_paths: &crate::resolve::TsconfigPaths,
    diagnostics: &mut Vec<crate::diagnostic::Diagnostic>,
) -> HashMap<String, PathBuf> {
    let mut ts_imports = HashMap::new();
    for item in &program.items {
        if let ItemKind::Import(decl) = &item.kind {
            // Skip already-resolved .tg imports
            if resolved_imports.contains_key(&decl.source) {
                continue;
            }

            let is_relative = decl.source.starts_with("./") || decl.source.starts_with("../");
            if is_relative {
                if let Some(ts_path) = crate::resolve::resolve_ts_path(source_dir, &decl.source) {
                    ts_imports.insert(decl.source.clone(), ts_path);
                } else if !source_dir.join(&decl.source).is_file() {
                    diagnostics.push(
                        crate::diagnostic::Diagnostic::error(
                            format!("cannot find module `\"{}\"`", decl.source),
                            item.span,
                        )
                        .with_label("module not found")
                        .with_help("check the file path and extension")
                        .with_error_code(crate::checker::ErrorCode::ModuleNotFound),
                    );
                }
            } else if let Some(resolved_path) = tsconfig_paths.resolve(&decl.source) {
                // Tsconfig path alias that resolved to a .ts/.tsx file
                let ext = resolved_path.extension().and_then(|e| e.to_str());
                if matches!(ext, Some("ts" | "tsx")) {
                    ts_imports.insert(decl.source.clone(), resolved_path);
                }
            }
            if !ts_imports.contains_key(&decl.source)
                && let Ok(Some(path)) = crate::resolve::workspace::resolve(source_dir, &decl.source)
                && matches!(
                    path.extension().and_then(|e| e.to_str()),
                    Some("ts" | "tsx")
                )
            {
                ts_imports.insert(decl.source.clone(), path);
            }
        }
    }
    ts_imports
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::Parser;
    use crate::parser::ast::{Expr, ExprKind, FunctionDecl, Param, TypeExpr, TypeExprKind};

    // Re-import sub-module functions needed by tests
    use probe_gen::type_decl_to_ts;

    #[cfg(feature = "native")]
    #[test]
    fn declaration_change_between_imports_and_globals_preserves_analysis_revision() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(
            root.join("tsconfig.json"),
            r#"{"compilerOptions":{"types":[]}}"#,
        )
        .unwrap();
        let declaration = root.join("sdk.d.ts");
        let declaration_source = |ty| {
            format!("export function read(): {ty}; declare global {{ const capability: {ty}; }}")
        };
        std::fs::write(&declaration, declaration_source("number")).unwrap();
        let source = "import { read } from \"./sdk\"\nexport const answer = read()";
        let program = Parser::new(source).parse_program().unwrap();
        let mut resolver = TsrsResolver::new(root);
        let result = resolver.resolve_imports(&program, &HashMap::new(), root, &Default::default());
        assert!(result.queried);
        assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
        std::fs::write(&declaration, declaration_source("string")).unwrap();
        let globals = resolver.globals("capability", result.queried).unwrap();
        assert!(
            globals
                .globals
                .iter()
                .any(|(name, ty)| { name == "capability" && *ty == crate::checker::Type::Number })
        );
        let symbols = resolver.editor_symbols(&program).unwrap();
        assert!(matches!(
            &symbols["read"].ts_type,
            TsType::Function { return_type, .. }
                if **return_type == TsType::Primitive("number".into())
        ));
        let next = resolver.resolve_imports(&program, &HashMap::new(), root, &Default::default());
        assert!(next.queried);
        assert!(next.diagnostics.is_empty(), "{:?}", next.diagnostics);
        let globals = resolver.globals("capability", next.queried).unwrap();
        assert!(
            globals
                .globals
                .iter()
                .any(|(name, ty)| { name == "capability" && *ty == crate::checker::Type::String })
        );
        let symbols = resolver.editor_symbols(&program).unwrap();
        assert!(matches!(
            &symbols["read"].ts_type,
            TsType::Function { return_type, .. }
                if **return_type == TsType::Primitive("string".into())
        ));
    }

    #[cfg(feature = "native")]
    #[test]
    fn unconfigured_ambient_globals_refresh_and_revert_without_imports() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(
            root.join("tsconfig.json"),
            r#"{"compilerOptions":{"types":["ambient"]}}"#,
        )
        .unwrap();
        let package = root.join("node_modules/@types/ambient");
        std::fs::create_dir_all(&package).unwrap();
        let declaration = package.join("index.d.ts");
        let mut resolver = TsrsResolver::new(root);
        for (text, expected) in [
            (
                "declare const capability: number;",
                crate::checker::Type::Number,
            ),
            (
                "declare const capability: string;",
                crate::checker::Type::String,
            ),
            (
                "declare const capability: number;",
                crate::checker::Type::Number,
            ),
        ] {
            std::fs::write(&declaration, text).unwrap();
            let globals = resolver.globals("capability", false).unwrap();
            assert!(
                globals
                    .globals
                    .iter()
                    .any(|(name, ty)| name == "capability" && *ty == expected),
                "{:?}",
                globals.globals
            );
        }
    }

    #[cfg(feature = "native")]
    #[test]
    fn jsx_checks_local_call_results_in_their_own_scope() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(
            root.join("sdk.ts"),
            r#"
            export function Panel(props: {title: string}) { return null; }
            export function identity<T>(value: T): T { return value; }
        "#,
        )
        .unwrap();
        let mut resolver = TsrsResolver::new(root);
        for value in ["42", "\"valid\"", "42"] {
            let source = format!(
                r#"import {{ Panel, identity }} from "./sdk"
fn first() {{
    const label = identity("𐐀")
    <Panel title={{label}} />
}}
fn second() {{
    const label = identity({value})
    <Panel title={{label}} />
}}"#
            );
            let program = Parser::new(&source).parse_program().unwrap();
            let result =
                resolver.resolve_imports(&program, &HashMap::new(), root, &Default::default());
            if value == "42" {
                assert_eq!(result.diagnostics.len(), 1, "{:?}", result.diagnostics);
                let error = &result.diagnostics[0];
                assert_eq!(error.code.as_deref(), Some("TS2322"));
                assert_eq!(error.span.start as usize, source.rfind("title").unwrap());
            } else {
                assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
            }
        }
    }

    #[cfg(feature = "native")]
    #[test]
    fn standalone_handler_probe_keeps_raw_calls() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("tsconfig.json"),
            r#"{"compilerOptions":{"strict":true,"types":[]}}"#,
        )
        .unwrap();
        let package = dir.path().join("node_modules/sdk");
        std::fs::create_dir_all(&package).unwrap();
        std::fs::write(
            package.join("package.json"),
            r#"{"name":"sdk","types":"index.d.ts"}"#,
        )
        .unwrap();
        std::fs::write(
            package.join("index.d.ts"),
            "export interface Context { json(value: string, status: number): string; }",
        )
        .unwrap();
        let source = r#"import { Context } from "sdk"
fn handler(c: Context): string { c.json("ok", 201) }"#;
        let program = Parser::new(source).parse_program().unwrap();
        let probe = generate_probe(&program, &HashMap::new(), &HashMap::new());
        let mut native = None;
        let project = crate::interop::native::Project::acquire(&mut native, dir.path()).unwrap();
        let path = dir.path().join(".tangi-probe.ts");
        let snapshot = project.snapshot_in_revision(&path, &probe).unwrap();
        let diagnostics = snapshot.diagnostics().unwrap();
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
    }

    #[test]
    fn generate_probe_basic_import() {
        let source = r#"import { useState } from "react"
const (count, setCount) = useState(0)"#;
        let program = Parser::new(source).parse_program().unwrap();
        let probe = generate_probe(&program, &HashMap::new(), &HashMap::new());

        assert!(probe.contains("import { useState } from \"react\";"));
        assert!(probe.contains("_tmp0 = useState(0);"));
        assert!(probe.contains("export const _r0_0 = _tmp0[0];"));
        assert!(probe.contains("export const _r0_1 = _tmp0[1];"));
    }

    #[test]
    fn generate_probe_with_type_args() {
        let source = r#"import { useState } from "react"
struct Todo { text: string }
const (todos, setTodos) = useState<Array<Todo>>([])"#;
        let program = Parser::new(source).parse_program().unwrap();
        let probe = generate_probe(&program, &HashMap::new(), &HashMap::new());

        assert!(probe.contains("import { useState } from \"react\";"));
        assert!(probe.contains("type Todo = {"));
        assert!(probe.contains("_tmp0 = useState<Array<Todo>>([]);"));
    }

    #[test]
    fn generate_probe_empty_for_no_npm_imports() {
        let source = r#"import { foo } from "./local"
const x = 42"#;
        let program = Parser::new(source).parse_program().unwrap();
        let probe = generate_probe(&program, &HashMap::new(), &HashMap::new());

        assert!(probe.is_empty());
    }

    #[test]
    fn type_decl_to_ts_record() {
        let source = "struct Todo { text: string, done: boolean }";
        let program = Parser::new(source).parse_program().unwrap();
        if let ItemKind::TypeDecl(decl) = &program.items[0].kind {
            let ts = type_decl_to_ts(decl);
            assert!(ts.contains("text: string;"));
            assert!(ts.contains("done: boolean;"));
        } else {
            panic!("expected type decl");
        }
    }

    #[cfg(feature = "native")]
    #[test]
    fn resolve_imports_with_real_react() {
        let project = crate::find_project_dir(Path::new(env!("CARGO_MANIFEST_DIR")));
        if !project.join("node_modules/@types/react").is_dir() {
            return;
        }

        let source = r#"
import { useState } from "react"
struct Todo { text: string, done: bool }
const (todos, setTodos) = useState<Array<Todo>>([])
const (input, setInput) = useState("")
"#;
        let program = Parser::new(source).parse_program().unwrap();
        let probe = generate_probe(&program, &HashMap::new(), &HashMap::new());
        eprintln!("PROBE:\n{probe}");
        let mut resolver = TsrsResolver::new(&project);
        let result = resolver.resolve_imports(
            &program,
            &HashMap::new(),
            Path::new("."),
            &crate::resolve::TsconfigPaths::default(),
        );

        eprintln!(
            "tsrs result keys: {:?}",
            result.exports.keys().collect::<Vec<_>>()
        );
        if let Some(react_exports) = result.exports.get("react") {
            for export in react_exports {
                eprintln!("  export: {} -> {:?}", export.name, export.ts_type);
            }
            // Should have useState function type
            assert!(
                react_exports.iter().any(|e| e.name == "useState"),
                "should have useState export"
            );
            let input = react_exports
                .iter()
                .find(|e| e.name == "__probe_input_setInput")
                .expect("useState should yield a tuple");
            let TsType::Tuple(items) = &input.ts_type else {
                panic!("expected useState tuple, got {:?}", input.ts_type);
            };
            assert_eq!(items[0], TsType::Primitive("string".to_string()));
            assert!(!matches!(items[1], TsType::Unknown));
        } else {
            panic!(
                "should have react exports, got keys: {:?}",
                result.exports.keys().collect::<Vec<_>>()
            );
        }
    }

    #[cfg(feature = "native")]
    #[test]
    fn resolve_imports_union_type_with_usestate() {
        let project = crate::find_project_dir(Path::new(env!("CARGO_MANIFEST_DIR")));
        if !project.join("node_modules/@types/react").is_dir() {
            return;
        }

        let source = r#"
import { useState } from "react"
enum Filter { All, Active, Completed }
const (filter, setFilter) = useState<Filter>(Filter.All)
"#;
        let program = Parser::new(source).parse_program().unwrap();

        // Check what probe is generated
        let probe = generate_probe(&program, &HashMap::new(), &HashMap::new());
        eprintln!("PROBE:\n{probe}");

        let mut resolver = TsrsResolver::new(&project);
        let result = resolver.resolve_imports(
            &program,
            &HashMap::new(),
            Path::new("."),
            &crate::resolve::TsconfigPaths::default(),
        );

        if let Some(react_exports) = result.exports.get("react") {
            for export in react_exports {
                eprintln!("  export: {} -> {:?}", export.name, export.ts_type);
            }
            // setFilter should be Dispatch<SetStateAction<Filter>>, not Dispatch<unknown>
            let probe = react_exports
                .iter()
                .find(|e| e.name == "__probe_filter_setFilter");
            assert!(probe.is_some(), "should have probe for filter/setFilter");
            let ts_type_str = format!("{:?}", probe.unwrap().ts_type);
            assert!(
                !ts_type_str.contains("unknown"),
                "setFilter should not be unknown, got: {ts_type_str}"
            );
        } else {
            panic!("should have react exports");
        }
    }

    #[test]
    fn type_expr_to_ts_option() {
        let source = "type Foo = { bar: Option<string> }";
        let program = Parser::new(source).parse_program().unwrap();
        if let ItemKind::TypeDecl(decl) = &program.items[0].kind {
            let ts = type_decl_to_ts(decl);
            assert!(ts.contains("TangiOption<string>"));
        } else {
            panic!("expected type decl");
        }
    }

    #[test]
    fn generate_probe_emits_imported_tangi_function_stubs() {
        use crate::lexer::span::Span;
        use crate::resolve::ResolvedImports;

        let s = Span::new(0, 0, 0, 0);

        let source = r#"import { fetchProducts } from "./api"
import { useSuspenseQuery } from "@tanstack/react-query"

fn test() {
    const { data } = useSuspenseQuery({
        queryKey: ["products"],
        queryFn: () => fetchProducts(),
    })
}"#;
        let program = Parser::new(source).parse_program().unwrap();

        // Build resolved imports with a mock fetchProducts function
        let mut resolved = HashMap::new();
        let fetch_fn = FunctionDecl {
            inline: false,
            overload: false,
            overload_signatures: Vec::new(),
            signature_only: false,
            satisfies: Vec::new(),
            exported: true,
            internal: false,
            async_fn: false,
            name: "fetchProducts".to_string(),
            type_params: vec![],
            contracts: vec![],
            predicate: None,
            params: vec![Param {
                name: "category".to_string(),
                field_binding: false,
                rest: false,
                type_ann: Some(TypeExpr {
                    kind: TypeExprKind::Named {
                        name: "string".to_string(),
                        type_args: vec![],
                        bounds: vec![],
                    },
                    span: s,
                }),
                default: Some(Box::new(Expr::synthetic(
                    ExprKind::String("".to_string()),
                    s,
                ))),
                destructure: None,
                span: s,
            }],
            return_type: Some(TypeExpr {
                kind: TypeExprKind::Named {
                    name: "Promise".to_string(),
                    type_args: vec![TypeExpr {
                        kind: TypeExprKind::Named {
                            name: "Result".to_string(),
                            type_args: vec![
                                TypeExpr {
                                    kind: TypeExprKind::Tuple(vec![
                                        TypeExpr {
                                            kind: TypeExprKind::Named {
                                                name: "Array".to_string(),
                                                type_args: vec![TypeExpr {
                                                    kind: TypeExprKind::Named {
                                                        name: "Product".to_string(),
                                                        type_args: vec![],
                                                        bounds: vec![],
                                                    },
                                                    span: s,
                                                }],
                                                bounds: vec![],
                                            },
                                            span: s,
                                        },
                                        TypeExpr {
                                            kind: TypeExprKind::Named {
                                                name: "number".to_string(),
                                                type_args: vec![],
                                                bounds: vec![],
                                            },
                                            span: s,
                                        },
                                    ]),
                                    span: s,
                                },
                                TypeExpr {
                                    kind: TypeExprKind::Named {
                                        name: "ApiError".to_string(),
                                        type_args: vec![],
                                        bounds: vec![],
                                    },
                                    span: s,
                                },
                            ],
                            bounds: vec![],
                        },
                        span: s,
                    }],
                    bounds: vec![],
                },
                span: s,
            }),
            body: Box::new(Expr::synthetic(ExprKind::Unit, s)),
        };

        let mut imports = ResolvedImports::default();
        imports.function_decls.push((&fetch_fn).into());
        resolved.insert("./api".to_string(), imports);

        let probe = generate_probe(&program, &resolved, &HashMap::new());

        // Should contain the declare function stub
        assert!(
            probe.contains("declare function fetchProducts(category?: string): Promise<"),
            "probe should emit declare function stub for imported Tangi function, got:\n{probe}"
        );
        // Should contain Result<T, E> expansion
        assert!(
            probe.contains("ok: true"),
            "probe should expand Result type, got:\n{probe}"
        );
        // Should NOT contain `declare const fetchProducts: any` (free var fallback)
        assert!(
            !probe.contains("declare const fetchProducts: any"),
            "fetchProducts should not be declared as `any`, got:\n{probe}"
        );
    }

    #[test]
    fn generic_tangi_signatures_preserve_foreign_argument_checking() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        std::fs::write(
            root.join("producer.tg"),
            "export fn identity(value) { value }",
        )
        .unwrap();
        std::fs::write(
            root.join("sdk.ts"),
            "export function requireNumber(value: number): number { return value; }",
        )
        .unwrap();
        for argument in ["42", "\"wrong\""] {
            let source = format!(
                r#"
import {{ identity }} from "./producer.tg"
import {{ requireNumber }} from "./sdk"
fn localIdentity<T>(value: T): T {{ value }}
const imported = requireNumber(identity({argument}))
const local = requireNumber(localIdentity({argument}))
"#
            );
            let program = Parser::new(&source).parse_program().unwrap();
            let imported = crate::resolve::resolve_imports(
                &root.join("consumer.tg"),
                &program,
                &Default::default(),
            );
            let probe = generate_probe(
                &program,
                &imported,
                &HashMap::from([("./sdk".into(), root.join("sdk.ts"))]),
            );
            std::fs::write(root.join("probe.ts"), probe).unwrap();
            let checked = std::process::Command::new("node")
                .arg(
                    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("../../node_modules/typescript/bin/tsc"),
                )
                .args([
                    "--strict",
                    "--skipLibCheck",
                    "--noEmit",
                    "--target",
                    "esnext",
                    "--module",
                    "esnext",
                    "--moduleResolution",
                    "bundler",
                ])
                .arg(root.join("probe.ts"))
                .output()
                .unwrap();
            let diagnostics = String::from_utf8_lossy(&checked.stdout);
            if argument == "42" {
                assert!(
                    checked.status.success(),
                    "{diagnostics}{}",
                    String::from_utf8_lossy(&checked.stderr)
                );
            } else {
                assert!(
                    !checked.status.success(),
                    "invalid generic arguments were accepted"
                );
                assert_eq!(diagnostics.matches("TS2345").count(), 2, "{diagnostics}",);
            }
        }
    }

    #[test]
    fn generate_probe_includes_relative_ts_imports() {
        let source = r#"import { newDate } from "../utils/date"
const year = newDate()"#;
        let program = Parser::new(source).parse_program().unwrap();

        // Simulate a resolved TS path
        let mut ts_imports = HashMap::new();
        ts_imports.insert(
            "../utils/date".to_string(),
            PathBuf::from("/project/src/utils/date.ts"),
        );

        let probe = generate_probe(&program, &HashMap::new(), &ts_imports);

        assert!(probe.contains("import { newDate } from \"../utils/date\";"));
    }

    #[test]
    fn generate_probe_object_destructure_from_ts_import() {
        let source = r#"import { useQuery } from "../hooks/use-query"
const { data, isLoading } = useQuery("key")"#;
        let program = Parser::new(source).parse_program().unwrap();

        let mut ts_imports = HashMap::new();
        ts_imports.insert(
            "../hooks/use-query".to_string(),
            PathBuf::from("/project/src/hooks/use-query.ts"),
        );

        let probe = generate_probe(&program, &HashMap::new(), &ts_imports);

        // Should use property access instead of destructuring
        assert!(
            probe.contains("_tmp0")
                && probe.contains("_r0_0 = _tmp0.data")
                && probe.contains("_r0_1 = _tmp0.isLoading"),
            "probe should generate per-field property access, got:\n{probe}"
        );
    }

    #[test]
    fn specifier_map_object_destructure_creates_per_field_probes() {
        let source = r#"import { useQuery } from "../hooks/use-query"
const { data, isLoading } = useQuery("key")"#;
        let program = Parser::new(source).parse_program().unwrap();

        let mut ts_imports = HashMap::new();
        ts_imports.insert(
            "../hooks/use-query".to_string(),
            PathBuf::from("/project/src/hooks/use-query.ts"),
        );

        // Simulate tsrs probe exports: _r0_0 = data type, _r0_1 = isLoading type
        // Plus the re-export: _r1 = useQuery itself
        let probe_exports = vec![
            DtsExport {
                name: "_r0_0".to_string(),
                ts_type: TsType::Primitive("string".to_string()),
            },
            DtsExport {
                name: "_r0_1".to_string(),
                ts_type: TsType::Primitive("boolean".to_string()),
            },
            DtsExport {
                name: "_r1".to_string(),
                ts_type: TsType::Function {
                    params: vec![],
                    return_type: Box::new(TsType::Unknown),
                },
            },
        ];

        let result = build_specifier_map(&program, &probe_exports, &ts_imports, &HashMap::new());
        let exports = result
            .get("../hooks/use-query")
            .expect("should have specifier");
        let names: Vec<&str> = exports.iter().map(|e| e.name.as_str()).collect();

        assert!(
            names.contains(&"__probe_data_0"),
            "should have per-field probe for data, got: {names:?}"
        );
        assert!(
            names.contains(&"__probe_isLoading_0"),
            "should have per-field probe for isLoading, got: {names:?}"
        );
    }

    #[test]
    fn generate_probe_empty_when_only_fl_imports() {
        // Relative imports that resolve to .tg files should not be in the probe
        let source = r#"import { User } from "./types"
const x = 42"#;
        let program = Parser::new(source).parse_program().unwrap();
        let probe = generate_probe(&program, &HashMap::new(), &HashMap::new());
        assert!(probe.is_empty());
    }

    #[test]
    fn generate_probe_includes_type_alias_probe() {
        let source = r#"import { tv, VariantProps } from "tailwind-variants"
const spinnerVariants = tv({})
type SpinnerProps = VariantProps<typeof spinnerVariants>"#;
        let program = Parser::new(source).parse_program().unwrap();
        let probe = generate_probe(&program, &HashMap::new(), &HashMap::new());
        assert!(
            probe.contains("__tprobe_SpinnerProps"),
            "probe should contain type probe: {probe}"
        );
        assert!(
            probe.contains("VariantProps<typeof spinnerVariants>"),
            "probe should contain the type expression: {probe}"
        );
    }

    #[test]
    fn generate_probe_emits_typeof_const_for_type_probe() {
        let source = r#"import { tv, VariantProps } from "tailwind-variants"
const spinnerVariants = tv({})
type SpinnerProps = VariantProps<typeof spinnerVariants>"#;
        let program = Parser::new(source).parse_program().unwrap();
        let probe = generate_probe(&program, &HashMap::new(), &HashMap::new());
        // The probe should declare spinnerVariants so typeof can resolve
        assert!(
            probe.contains("let spinnerVariants = tv("),
            "probe should declare let for typeof resolution: {probe}"
        );
    }

    #[test]
    fn type_probe_not_emitted_for_local_only_alias() {
        let source = r#"import { useState } from "react"
type MyNum = number"#;
        let program = Parser::new(source).parse_program().unwrap();
        let probe = generate_probe(&program, &HashMap::new(), &HashMap::new());
        assert!(
            !probe.contains("__tprobe_MyNum"),
            "local-only type alias should not be probed: {probe}"
        );
    }

    #[test]
    fn generate_probe_jsx_callback_prop() {
        let source = r#"import { NavLink } from "react-router-dom"

fn page() {
    <NavLink className={(state) => "active"} to="/home" />
}"#;
        let program = Parser::new(source).parse_program().unwrap();
        let probe = generate_probe(&program, &HashMap::new(), &HashMap::new());

        // Should contain the JSX callback helper type
        assert!(
            probe.contains("type _JCB<T>"),
            "probe should contain _JCB helper type, got:\n{probe}"
        );
        // Should contain the JSX callback probe for NavLink's className
        assert!(
            probe.contains("__jsx_NavLink_className"),
            "probe should contain jsx callback probe, got:\n{probe}"
        );
    }

    #[test]
    fn generate_probe_jsx_no_probe_for_event_handlers() {
        let source = r#"import { Button } from "some-lib"

fn page() {
    <Button onClick={(e) => handle(e)} />
}"#;
        let program = Parser::new(source).parse_program().unwrap();
        let probe = generate_probe(&program, &HashMap::new(), &HashMap::new());

        // Should NOT probe event handler props (already handled by event_handler_context)
        assert!(
            !probe.contains("__jsx_Button_onClick"),
            "probe should not contain jsx callback probe for event handlers, got:\n{probe}"
        );
    }

    #[test]
    fn generate_probe_jsx_no_probe_for_non_arrow_props() {
        let source = r#"import { NavLink } from "react-router-dom"

fn page() {
    <NavLink className="static" to="/home" />
}"#;
        let program = Parser::new(source).parse_program().unwrap();
        let probe = generate_probe(&program, &HashMap::new(), &HashMap::new());

        // Should NOT probe string props (no arrow function)
        assert!(
            !probe.contains("__jsx_NavLink_className"),
            "probe should not probe non-arrow props, got:\n{probe}"
        );
    }

    #[test]
    fn generate_probe_jsx_children_render_prop() {
        let source = r#"import { Draggable } from "@hello-pangea/dnd"

fn page() {
    <Draggable draggableId="id" index={0}>
        {(provided, snapshot) =>
            <div />
        }
    </Draggable>
}"#;
        let program = Parser::new(source).parse_program().unwrap();
        let probe = generate_probe(&program, &HashMap::new(), &HashMap::new());

        // Should contain probes for each parameter position
        assert!(
            probe.contains("__jsxc_Draggable_0"),
            "probe should contain children probe for param 0, got:\n{probe}"
        );
        assert!(
            probe.contains("__jsxc_Draggable_1"),
            "probe should contain children probe for param 1, got:\n{probe}"
        );
        // Should reference the children prop via helper pattern
        assert!(
            probe.contains(".children"),
            "probe should extract from children prop, got:\n{probe}"
        );
    }

    #[test]
    fn generate_probe_inlined_member_call_preserves_type_args() {
        let source = r#"import { useQueryClient } from "@tanstack/react-query"
struct IssueDto { key: string, summary: string }

fn Component() {
    const queryClient = useQueryClient()
    const data = queryClient.getQueryData<Array<IssueDto>>(["issues"])
}"#;
        let program = Parser::new(source).parse_program().unwrap();
        let probe = generate_probe(&program, &HashMap::new(), &HashMap::new());

        assert!(
            probe.contains(".getQueryData<Array<IssueDto>>("),
            "inlined probe should preserve type arguments, got:\n{probe}"
        );
    }

    #[test]
    fn generate_probe_property_getter_then_method_call() {
        // A chain with a property getter (`.req`) followed by a method call
        // (`.param(...)`) must emit `.req` bare and `.param(null! as any)` as
        // a call so tsrs picks the right overload.
        let source = r#"import { Context } from "hono"

export fn handler(c: Context<unknown>): string {
    match c.req.param("code") {
        None -> "missing",
        Some(v) -> v,
    }
}
"#;
        let program = Parser::new(source).parse_program().unwrap();
        let probe = generate_probe(&program, &HashMap::new(), &HashMap::new());

        // The probe must emit the parameter's full TS annotation so tsrs
        // propagates the concrete generic args through the chain (#1276).
        assert!(
            probe.contains("declare const __chain_base_Context: Context<unknown>;"),
            "probe should declare the Context chain base with its full type annotation, got:\n{probe}"
        );
        // `.req` is a property, NOT a method call — it must NOT get `(null! as any)`
        assert!(
            !probe.contains(".req(null! as any)"),
            "property getter `.req` must not be invoked as a method, got:\n{probe}"
        );
        // The terminal `.param(...)` must be probed as a call so tsrs picks
        // the overload matching a string-typed key argument.
        assert!(
            probe.contains("c.req.param(\"code\",)"),
            "expected the actual key argument, got:\n{probe}"
        );
    }

    #[test]
    fn generate_probe_threads_registration_path_into_handler_context() {
        // Regression for #1281. When a handler is registered via a pipe
        // chain `|> get("/users/:id", handleUser)`, the probe must emit a
        // per-function chain base with the path threaded into Context's
        // P parameter — otherwise tsrs resolves `c.req.param("id")` via
        // the default `any` param and returns `string | undefined` rather
        // than the narrowed `string`.
        let source = r#"import { router, get, Context } from "hono"

struct Bindings { DB: string }

fn handleUser(c: Context<{ Bindings: Bindings }>): string {
    c.req.param("id")
}

export const app = router<Bindings>()
    |> get("/users/:id", handleUser)
"#;
        let program = Parser::new(source).parse_program().unwrap();
        let probe = generate_probe(&program, &HashMap::new(), &HashMap::new());

        assert!(
            probe.contains("declare const __chain_base_handleUser__Context: Context<{ Bindings: Bindings }, \"/users/:id\">;"),
            "per-function chain base must thread the registered path, got:\n{probe}"
        );
        assert!(
            probe.contains("c.req.param(\"id\",)"),
            "per-function chain call probe missing for handler body, got:\n{probe}"
        );
    }

    #[test]
    fn generate_probe_emits_depth_1_terminal_call_chain() {
        // Regression for #1351. hono's `c.json(body, status)` call chain is
        // only one member step deep — `collect_param_rooted_chains` used to
        // filter it out alongside bare `c.env` reads, and the per-function
        // walker never emitted `__chain_call_Context$json`. Without that
        // probe, tsrs's narrow `JSONRespondReturn<T, S>` return type can't
        // reach the checker. The depth-1 exclusion now applies only to bare
        // member accesses — terminal calls always emit.
        let source = r#"import { router, get, Context } from "hono"

struct Bindings { DB: string }

fn handleCreate(c: Context<{ Bindings: Bindings }>): string {
    c.json("hi", 201)
}

export const app = router<Bindings>()
    |> get("/x", handleCreate)
"#;
        let program = Parser::new(source).parse_program().unwrap();
        let probe = generate_probe(&program, &HashMap::new(), &HashMap::new());

        assert!(
            probe.contains("c.json(\"hi\",201,)"),
            "depth-1 terminal-call chain must emit __chain_call_ probe, got:\n{probe}"
        );
    }

    #[test]
    fn generate_probe_skips_depth_1_bare_member_access() {
        // Complement to the depth-1 terminal-call regression: a bare member
        // read like `c.env` still adds nothing beyond the parent Context
        // probe, so the depth-1 exclusion is preserved for non-call chains.
        let source = r#"import { router, get, Context } from "hono"

struct Bindings { DB: string }

fn handler(c: Context<{ Bindings: Bindings }>): unknown {
    c.env
}

export const app = router<Bindings>()
    |> get("/x", handler)
"#;
        let program = Parser::new(source).parse_program().unwrap();
        let probe = generate_probe(&program, &HashMap::new(), &HashMap::new());

        assert!(
            !probe.contains("__chain_handler__Context$env"),
            "bare `c.env` should not emit a depth-1 chain probe, got:\n{probe}"
        );
    }

    #[test]
    fn generate_probe_threads_literal_args_into_call_probe() {
        // Regression for #1352. hono's `c.json(body, status)` narrows its
        // return via the literal status value — `201` picks
        // `JSONRespondReturn<T, 201>`. The pre-existing probe passed a
        // single `null! as any`, losing the literal. One `__chain_call_`
        // variant per distinct rendered arg tuple now threads real
        // literal values so tsrs resolves the matching overload.
        let source = r#"import { router, get, Context } from "hono"

struct Bindings { DB: string }

fn handleCreate(c: Context<{ Bindings: Bindings }>): Response {
    c.json("hi", 201)
}

export const app = router<Bindings>()
    |> get("/c", handleCreate)
"#;
        let program = Parser::new(source).parse_program().unwrap();
        let probe = generate_probe(&program, &HashMap::new(), &HashMap::new());

        assert!(
            probe.contains("c.json(\"hi\",201,)"),
            "literal args should appear verbatim in the call probe, got:\n{probe}"
        );
    }

    #[test]
    fn handler_branches_preserve_object_arguments_and_statuses() {
        // A handler with two `c.json(_, status)` calls at different
        // statuses must produce two distinct `__chain_call_` probes so
        // tsrs narrows each to its own `JSONRespondReturn<T, S>` — a
        // single probe would only capture one overload result.
        let source = r#"import { router, get, Context } from "hono"

struct Bindings { DB: string }

fn handleUpdate(c: Context<{ Bindings: Bindings }>): Response {
    match c.req.param("id") {
        None -> c.json({ error: "missing" }, 400),
        Some(_) -> c.json({ ok: true }, 200),
    }
}

export const app = router<Bindings>()
    |> get("/u/:id", handleUpdate)
"#;
        let program = Parser::new(source).parse_program().unwrap();
        let probe = generate_probe(&program, &HashMap::new(), &HashMap::new());

        assert!(
            probe.contains("c.json({\"ok\":true,},200,)")
                && probe.contains("c.json({\"error\":\"missing\",},400,)"),
            "expected both handler calls including their object arguments, got:\n{probe}"
        );
    }

    #[test]
    fn generate_probe_recognizes_functional_handler_registration() {
        // Regression for #1353. `collect_handler_paths` previously required
        // the path string at arg 0 — fine for hono-native `app.get(path, h)`
        // and for the pipe form `|> get(path, h)` (whose RHS Call still has
        // path at arg 0), but the `@tangilang/hono` wrapper uses functional
        // signatures like `get(router, "/x", handler)` where the path is at
        // arg 1 and the handler at arg 2. Without a match, no
        // `__chain_base_<fn>__<Base>` was emitted, so per-function chain
        // probes never fired for the direct-call style.
        let source = r#"import { router, get, Context } from "hono"

struct Bindings { DB: string }

fn handleUser(c: Context<{ Bindings: Bindings }>): string {
    c.req.param("id")
}

export const app = get(router<Bindings>(), "/users/:id", handleUser)
"#;
        let program = Parser::new(source).parse_program().unwrap();
        let probe = generate_probe(&program, &HashMap::new(), &HashMap::new());

        assert!(
            probe.contains("declare const __chain_base_handleUser__Context: Context<{ Bindings: Bindings }, \"/users/:id\">;"),
            "functional handler registration should populate the per-function chain base, got:\n{probe}"
        );
    }

    #[test]
    fn generate_probe_preserves_nested_generic_type_argument() {
        // Regression for #1276. Without the full type annotation in the probe,
        // `c.env.DB` on `Context<{ Bindings: Bindings }>` collapses to the
        // bare `Context` whose default E resolves `env` to `any`. The probe
        // must emit the full annotation so tsrs threads `Bindings` through.
        let source = r#"import { Context } from "hono"

struct Bindings { DB: string }

export fn handler(c: Context<{ Bindings: Bindings }>): string {
    c.env.DB
}
"#;
        let program = Parser::new(source).parse_program().unwrap();
        let probe = generate_probe(&program, &HashMap::new(), &HashMap::new());

        assert!(
            probe.contains("declare const __chain_base_Context: Context<{ Bindings: Bindings }>;"),
            "probe must preserve nested generic type args, got:\n{probe}"
        );
    }
    #[cfg(feature = "native")]
    #[test]
    fn module_initializers_reject_opaque_results_at_the_call() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mut resolver = TsrsResolver::new(root);
        let source = r#"import { read } from "./sdk"
export const answer = read()"#;
        let program = Parser::new(source).parse_program().unwrap();
        for ty in ["any", "unknown", "number"] {
            std::fs::write(
                root.join("sdk.ts"),
                format!("export function read(): {ty} {{return 1;}}"),
            )
            .unwrap();
            let result =
                resolver.resolve_imports(&program, &HashMap::new(), root, &Default::default());
            if ty == "number" {
                assert!(result.diagnostics.is_empty());
                assert!(
                    matches!(result.calls.values().next(), Some(TsType::Function {return_type,..}) if **return_type == TsType::Primitive("number".into()))
                );
            } else {
                let [error] = result.diagnostics.as_slice() else {
                    panic!("{:?}", result.diagnostics)
                };
                assert_eq!(error.code.as_deref(), Some("E059"));
                assert_eq!(&source[error.span.start..error.span.end], "read()");
            }
        }
    }

    #[cfg(all(feature = "native", unix))]
    #[test]
    fn linked_source_calls_refresh_formals_and_diagnostics() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let package = root.join("linked");
        let app = root.join("app");
        std::fs::create_dir_all(package.join("src")).unwrap();
        std::fs::create_dir_all(app.join("node_modules")).unwrap();
        std::fs::write(package.join("package.json"), r#"{"name":"linked","exports":{".":{"source":"./src/index.ts","import":"./dist/index.js"}}}"#).unwrap();
        let input = package.join("src/index.ts");
        std::fs::write(
            &input,
            "export function convert(value: number): number { return value; }",
        )
        .unwrap();
        std::os::unix::fs::symlink(&package, app.join("node_modules/linked")).unwrap();
        let program = Parser::new(
            "import { convert as invoke } from \"linked\"\nexport fn run(): number { invoke(1) }",
        )
        .parse_program()
        .unwrap();
        let mut resolver = TsrsResolver::new(&app);
        let result = resolver.resolve_imports(&program, &HashMap::new(), &app, &Default::default());
        assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
        assert!(!result.calls.is_empty());
        assert!(result.dependencies.contains(&input.canonicalize().unwrap()));
        std::fs::write(
            &input,
            "export function convert(value: string): string { return value; }",
        )
        .unwrap();
        let result = resolver.resolve_imports(&program, &HashMap::new(), &app, &Default::default());
        assert!(
            result
                .diagnostics
                .iter()
                .any(|d| d.code.as_deref() == Some("TS2345"))
        );
    }
}
