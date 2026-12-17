//! Import planning happens before querying. Never retry a failed native
//! snapshot using a declaration reconstruction.

#[cfg(feature = "native")]
mod boundary;
pub(crate) mod call_key;

#[cfg(any(feature = "native", test))]
pub(crate) mod probe_gen;
#[cfg(any(feature = "native", test))]
mod specifier_map;
#[cfg(any(feature = "native", test))]
mod typeof_resolve;

use std::collections::HashMap;
#[cfg(any(feature = "native", test))]
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[cfg(any(feature = "native", test))]
use crate::parser::ast::ItemKind;
use crate::parser::ast::Program;

use super::DtsExport;
use super::TsType;
#[cfg(any(feature = "native", test))]
use super::dts::{
    collect_function_aliases_from_file, collect_referenced_modules, expand_cross_module_aliases,
    parse_dts_exports_from_str, parse_dts_exports_with_import_sources, strip_import_sentinels,
};
#[cfg(any(feature = "native", test))]
use super::package_exports::find_package_dts;

#[cfg(any(feature = "native", test))]
use probe_gen::generate_probe;
#[cfg(any(feature = "native", test))]
use specifier_map::build_specifier_map;

/// Result of resolving TypeScript imports via tsrs.
#[derive(Default)]
pub struct TsrsResult {
    pub diagnostics: Vec<crate::diagnostic::Diagnostic>,
    pub calls: HashMap<crate::parser::ast::ExprId, TsType>,
    /// Resolved exports per import specifier.
    pub exports: HashMap<String, Vec<DtsExport>>,
    /// Generic type parameter metadata (name + optional default) collected
    /// from .d.ts declarations, keyed by the generic's declaration name
    /// (e.g. "Context"). Lets the checker pad partial type argument lists
    /// with TypeScript's own defaults when a library writes
    /// `interface Context<E = Env, P = any, I = {}>`.
    pub generic_param_defs: HashMap<String, Vec<super::dts::GenericParamInfo>>,
    /// npm imports whose package is not installed, as `import specifier
    /// → package name`. The checker turns each one into E013. A package
    /// that is installed but ships no declarations never lands here.
    /// The native adapter reports the type-resolution error separately.
    pub missing_npm_packages: HashMap<String, String>,
    /// Canonical TS/TSX sources and manifests required by this query.
    pub dependencies: Vec<PathBuf>,
}

/// Select structured call queries or an in-memory declaration projection per module.
pub struct TsrsResolver {
    #[cfg(feature = "native")]
    project_dir: PathBuf,
    #[cfg(feature = "native")]
    native: Option<super::native::Project>,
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
            if let Some(result) =
                boundary::resolve(self, program, resolved_imports, source_dir, tsconfig_paths)
            {
                return result;
            }
        }
        self.declaration_imports(program, resolved_imports, source_dir, tsconfig_paths)
    }

    fn declaration_imports(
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
            let ts_imports =
                find_relative_ts_imports(program, resolved_imports, source_dir, tsconfig_paths);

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

            let mut dependencies = Vec::new();
            let mut result = match self.run_probe(
                program,
                resolved_imports,
                &ts_imports,
                source_dir,
                &mut dependencies,
            ) {
                Ok(exports) => exports,
                Err(message) => {
                    let span = program
                        .items
                        .iter()
                        .find(|item| matches!(item.kind, ItemKind::Import(_)))
                        .map_or(program.span, |item| item.span);
                    return TsrsResult {
                        diagnostics: vec![
                            crate::diagnostic::Diagnostic::error(message, span).with_code("E059"),
                        ],
                        missing_npm_packages,
                        ..TsrsResult::default()
                    };
                }
            };
            self.enhance_import_types(&mut result, program, &ts_imports);
            // Collect generic type parameter defaults from every resolved
            // .d.ts source so the checker can pad partial type argument
            // lists (e.g. Hono's `Context<E = Env, P extends string = any,
            // I extends Input = {}>`).
            let generic_param_defs = self.collect_generic_param_defs(program, resolved_imports);
            TsrsResult {
                exports: result,
                generic_param_defs,
                missing_npm_packages,
                dependencies,
                ..TsrsResult::default()
            }
        }
    }

    /// Collect generic type parameter defaults (e.g. `E = Env`) from every
    /// npm package .d.ts referenced by the program. tsrs's probe output
    /// loses original interface declarations, so we re-read the source
    /// .d.ts for each specifier and collect defaults directly.
    #[cfg(feature = "native")]
    fn collect_generic_param_defs(
        &self,
        program: &Program,
        resolved_imports: &HashMap<String, crate::resolve::ResolvedImports>,
    ) -> HashMap<String, Vec<super::dts::GenericParamInfo>> {
        let mut out: HashMap<String, Vec<super::dts::GenericParamInfo>> = HashMap::new();
        let mut seen: HashSet<String> = HashSet::new();
        for item in &program.items {
            let crate::parser::ast::ItemKind::Import(imp) = &item.kind else {
                continue;
            };
            let specifier = imp.source.trim_matches('"');
            if resolved_imports.contains_key(specifier) {
                continue;
            }
            if !seen.insert(specifier.to_string()) {
                continue;
            }
            let Some(dts_path) = find_package_dts(&self.project_dir, specifier) else {
                continue;
            };
            let Ok(content) = std::fs::read_to_string(&dts_path) else {
                continue;
            };
            if let Ok(defs) = super::dts::collect_generic_param_defs_from_source(&content) {
                for (k, v) in defs {
                    out.entry(k).or_insert(v);
                }
            }
        }
        out
    }

    /// Run the probe system for call-site type resolution.
    #[cfg(feature = "native")]
    fn run_probe(
        &mut self,
        program: &Program,
        resolved_imports: &HashMap<String, crate::resolve::ResolvedImports>,
        ts_imports: &HashMap<String, PathBuf>,
        source_dir: &Path,
        dependencies: &mut Vec<PathBuf>,
    ) -> Result<HashMap<String, Vec<DtsExport>>, String> {
        let probe = generate_probe(program, resolved_imports, ts_imports);
        if probe.is_empty() {
            return Ok(HashMap::new());
        }

        let project = super::native::Project::acquire(&mut self.native, &self.project_dir)?;
        let dts_content = project.probe_declarations(source_dir, &probe)?;
        *dependencies = project.take_dependencies();

        if std::env::var("FLOE_DEBUG_PROBE").is_ok() {
            eprintln!("[floe] DTS OUTPUT:\n{dts_content}");
        }

        let mut exports = parse_dts_exports_with_import_sources(&dts_content)?;

        // tsrs emits cross-module type alias references as
        // `import("pkg").AliasName<args>`. `parse_dts_exports_from_str`
        // encodes the source module into the name so we can resolve those
        // references here by parsing each referenced package's `.d.ts` for
        // its function-shaped aliases. Without this, aliases like
        // `Handler<E>` from `@floeorg/hono` reach the checker as opaque
        // `Foreign` types and the lambda-hint propagation path can't read
        // the expected callback shape (#1234).
        self.expand_cross_module_aliases_in(&mut exports);

        let mapped = build_specifier_map(program, &exports, ts_imports);
        Ok(mapped)
    }

    /// Resolve cross-module type-alias references (`import("pkg").X<...>`)
    /// by parsing each referenced package's main `.d.ts`. Strips the
    /// module-source sentinel from any names that survive unexpanded so the
    /// boundary wrapper sees clean identifiers.
    #[cfg(feature = "native")]
    fn expand_cross_module_aliases_in(&self, exports: &mut [DtsExport]) {
        let mut referenced = HashSet::new();
        for export in exports.iter() {
            collect_referenced_modules(&export.ts_type, &mut referenced);
        }
        // Fast path: tsrs output had no `import("pkg").X` references, so
        // parse_dts_exports_from_str never encoded a sentinel and no
        // expansion or stripping is needed.
        if referenced.is_empty() {
            return;
        }
        let mut aliases_by_module: HashMap<String, HashMap<String, _>> = HashMap::new();
        for module in &referenced {
            if let Some(dts_path) = find_package_dts(&self.project_dir, module) {
                let aliases = collect_function_aliases_from_file(&dts_path);
                if !aliases.is_empty() {
                    aliases_by_module.insert(module.clone(), aliases);
                }
            }
        }
        for export in exports.iter_mut() {
            if !aliases_by_module.is_empty() {
                expand_cross_module_aliases(&mut export.ts_type, &aliases_by_module, 0);
            }
            strip_import_sentinels(&mut export.ts_type);
        }
    }

    /// Merge source declarations with inferred exports from the virtual module.
    #[cfg(feature = "native")]
    fn enhance_import_types(
        &mut self,
        result: &mut HashMap<String, Vec<DtsExport>>,
        program: &Program,
        ts_imports: &HashMap<String, PathBuf>,
    ) {
        // Parse .ts files for exported + non-exported type definitions
        for (specifier, ts_path) in ts_imports {
            let Ok(ts_content) = std::fs::read_to_string(ts_path) else {
                continue;
            };
            // Exported declarations
            if let Ok(ts_exports) = parse_dts_exports_from_str(&ts_content) {
                let entry = result.entry(specifier.clone()).or_default();
                for ts_export in ts_exports {
                    if let Some(existing) = entry.iter_mut().find(|e| e.name == ts_export.name) {
                        if matches!(existing.ts_type, TsType::Any)
                            && !matches!(ts_export.ts_type, TsType::Any | TsType::Unknown)
                        {
                            existing.ts_type = ts_export.ts_type;
                        }
                    } else {
                        entry.push(ts_export);
                    }
                }
            }
            // Non-exported types (interfaces used internally)
            if let Ok(all_types) = super::dts::parse_all_types_from_str(&ts_content) {
                let entry = result.entry(specifier.clone()).or_default();
                for type_def in all_types {
                    if !entry.iter().any(|e| e.name == type_def.name) {
                        entry.push(type_def);
                    }
                }
            }
        }

        // Resolve typeof references and register npm type definitions
        typeof_resolve::resolve_typeof_types(result, &self.project_dir, program);
        self.resolve_foreign_type_definitions(result, program, ts_imports);
    }

    /// Resolve named definitions used by projected fields.
    #[cfg(feature = "native")]
    fn resolve_foreign_type_definitions(
        &mut self,
        result: &mut HashMap<String, Vec<DtsExport>>,
        program: &Program,
        ts_imports: &HashMap<String, PathBuf>,
    ) {
        // Collect Named types from probe results that don't have definitions yet
        let mut types_to_resolve: Vec<(String, String)> = Vec::new(); // (type_name, specifier)

        // Index declaration files by module specifier.
        let mut import_paths: HashMap<String, PathBuf> = HashMap::new();
        for item in &program.items {
            if let crate::parser::ast::ItemKind::Import(decl) = &item.kind {
                let is_relative = decl.source.starts_with("./") || decl.source.starts_with("../");
                if !is_relative
                    && let Some(dts_path) = find_package_dts(&self.project_dir, &decl.source)
                {
                    import_paths.entry(decl.source.clone()).or_insert(dts_path);
                }
                if let Some(ts_path) = ts_imports.get(&decl.source) {
                    import_paths
                        .entry(decl.source.clone())
                        .or_insert_with(|| ts_path.clone());
                }
            }
        }

        // Pre-collect names that already have Object definitions
        let defined_names: HashSet<&str> = result
            .values()
            .flatten()
            .filter(|e| matches!(e.ts_type, TsType::Object(_)))
            .map(|e| e.name.as_str())
            .collect();
        let mut seen: HashSet<String> = HashSet::new();

        for (specifier, exports) in result.iter() {
            for export in exports {
                if let TsType::Named(name) = &export.ts_type
                    && !defined_names.contains(name.as_str())
                    && seen.insert(name.clone())
                {
                    types_to_resolve.push((name.clone(), specifier.clone()));
                }
            }
        }

        if types_to_resolve.is_empty() {
            return;
        }

        // Parse .d.ts files to find type/interface definitions
        let mut dts_types: HashMap<String, TsType> = HashMap::new();
        for source_path in import_paths.values() {
            let Ok(content) = std::fs::read_to_string(source_path) else {
                continue;
            };
            if let Ok(all_types) = super::dts::parse_all_types_from_str(&content) {
                for t in all_types {
                    if matches!(t.ts_type, TsType::Object(_)) {
                        dts_types.entry(t.name).or_insert(t.ts_type);
                    }
                }
            }
        }

        for (type_name, specifier) in types_to_resolve {
            if let Some(ts_type) = dts_types.get(&type_name)
                && let Some(exports) = result.get_mut(&specifier)
                && !exports.iter().any(|e| e.name == type_name)
            {
                exports.push(DtsExport {
                    name: type_name,
                    ts_type: ts_type.clone(),
                });
            }
        }
    }
}

/// Find imports that don't resolve to `.fl` files but do resolve to
/// `.ts`/`.tsx` files. Handles both relative imports and tsconfig path aliases.
#[cfg(any(feature = "native", test))]
fn find_relative_ts_imports(
    program: &Program,
    resolved_imports: &HashMap<String, crate::resolve::ResolvedImports>,
    source_dir: &Path,
    tsconfig_paths: &crate::resolve::TsconfigPaths,
) -> HashMap<String, PathBuf> {
    let mut ts_imports = HashMap::new();
    for item in &program.items {
        if let ItemKind::Import(decl) = &item.kind {
            // Skip already-resolved .fl imports
            if resolved_imports.contains_key(&decl.source) {
                continue;
            }

            let is_relative = decl.source.starts_with("./") || decl.source.starts_with("../");
            if is_relative {
                if let Some(ts_path) = crate::resolve::resolve_ts_path(source_dir, &decl.source) {
                    ts_imports.insert(decl.source.clone(), ts_path);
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
                r#"import trusted {{ Panel, identity }} from "./sdk"
let first() = {{
    let label = identity("𐐀")
    <Panel title={{label}} />
}}
let second() = {{
    let label = identity({value})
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

    #[test]
    fn generate_probe_basic_import() {
        let source = r#"import { useState } from "react"
let (count, setCount) = useState(0)"#;
        let program = Parser::new(source).parse_program().unwrap();
        let probe = generate_probe(&program, &HashMap::new(), &HashMap::new());

        assert!(probe.contains("import { useState } from \"react\";"));
        assert!(probe.contains("_tmp0 = useState(0);"));
        assert!(probe.contains("export let _r0_0 = _tmp0[0];"));
        assert!(probe.contains("export let _r0_1 = _tmp0[1];"));
    }

    #[test]
    fn generate_probe_with_type_args() {
        let source = r#"import { useState } from "react"
type Todo = { text: string }
let (todos, setTodos) = useState<Array<Todo>>([])"#;
        let program = Parser::new(source).parse_program().unwrap();
        let probe = generate_probe(&program, &HashMap::new(), &HashMap::new());

        assert!(probe.contains("import { useState } from \"react\";"));
        assert!(probe.contains("type Todo = {"));
        assert!(probe.contains("_tmp0 = useState<Array<Todo>>([]);"));
    }

    #[test]
    fn generate_probe_empty_for_no_npm_imports() {
        let source = r#"import { foo } from "./local"
let x = 42"#;
        let program = Parser::new(source).parse_program().unwrap();
        let probe = generate_probe(&program, &HashMap::new(), &HashMap::new());

        assert!(probe.is_empty());
    }

    #[test]
    fn generate_probe_re_exports_unused_imports() {
        let source = r#"import { useState, useEffect } from "react"
let (count, setCount) = useState(0)"#;
        let program = Parser::new(source).parse_program().unwrap();
        let probe = generate_probe(&program, &HashMap::new(), &HashMap::new());

        // Tuple binding: destructured
        assert!(probe.contains("_tmp0 = useState(0);"));
        // useState has a call probe, so it uses plain re-export
        assert!(
            probe.contains("= useState;"),
            "should re-export useState (plain, has call probe), got:\n{probe}"
        );
        // useEffect has no call probe, so it uses _expand
        assert!(
            probe.contains("_expand(useEffect)"),
            "should re-export useEffect via _expand, got:\n{probe}"
        );
    }

    #[test]
    fn type_decl_to_ts_record() {
        let source = "type Todo = { text: string, done: boolean }";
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
type Todo = { text: string, done: bool }
let (todos, setTodos) = useState<Array<Todo>>([])
let (input, setInput) = useState("")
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
type Filter = | All | Active | Completed
let (filter, setFilter) = useState<Filter>(Filter.All)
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
            assert!(ts.contains("FloeOption<string>"));
        } else {
            panic!("expected type decl");
        }
    }

    #[test]
    fn generate_probe_emits_imported_floe_function_stubs() {
        use crate::lexer::span::Span;
        use crate::resolve::ResolvedImports;

        let s = Span::new(0, 0, 0, 0);

        let source = r#"import { fetchProducts } from "./api"
import { useSuspenseQuery } from "@tanstack/react-query"

let test() ={
    let { data } = useSuspenseQuery({
        queryKey: ["products"],
        queryFn: () -> fetchProducts(),
    })
}"#;
        let program = Parser::new(source).parse_program().unwrap();

        // Build resolved imports with a mock fetchProducts function
        let mut resolved = HashMap::new();
        let fetch_fn = FunctionDecl {
            exported: true,
            async_fn: false,
            name: "fetchProducts".to_string(),
            type_params: vec![],
            params: vec![Param {
                name: "category".to_string(),
                type_ann: Some(TypeExpr {
                    kind: TypeExprKind::Named {
                        name: "string".to_string(),
                        type_args: vec![],
                        bounds: vec![],
                    },
                    span: s,
                }),
                default: Some(Expr::synthetic(ExprKind::String("".to_string()), s)),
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
        imports.function_decls.push(fetch_fn);
        resolved.insert("./api".to_string(), imports);

        let probe = generate_probe(&program, &resolved, &HashMap::new());

        // Should contain the declare function stub
        assert!(
            probe.contains("declare function fetchProducts(category?: string): Promise<"),
            "probe should emit declare function stub for imported Floe function, got:\n{probe}"
        );
        // Should contain Result<T, E> expansion
        assert!(
            probe.contains("ok: true"),
            "probe should expand Result type, got:\n{probe}"
        );
        // Should NOT contain `declare const fetchProducts: any` (free var fallback)
        assert!(
            !probe.contains("declare let fetchProducts: any"),
            "fetchProducts should not be declared as `any`, got:\n{probe}"
        );
    }

    #[test]
    fn generate_probe_includes_relative_ts_imports() {
        let source = r#"import { newDate } from "../utils/date"
let year = newDate()"#;
        let program = Parser::new(source).parse_program().unwrap();

        // Simulate a resolved TS path
        let mut ts_imports = HashMap::new();
        ts_imports.insert(
            "../utils/date".to_string(),
            PathBuf::from("/project/src/utils/date.ts"),
        );

        let probe = generate_probe(&program, &HashMap::new(), &ts_imports);

        assert!(probe.contains("import { newDate } from \"../utils/date\";"));
        // newDate has a call probe, so it uses plain re-export
        assert!(
            probe.contains("= newDate;"),
            "probe should re-export newDate, got:\n{probe}"
        );
    }

    #[test]
    fn generate_probe_object_destructure_from_ts_import() {
        let source = r#"import { useQuery } from "../hooks/use-query"
let { data, isLoading } = useQuery("key")"#;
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
let { data, isLoading } = useQuery("key")"#;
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

        let result = build_specifier_map(&program, &probe_exports, &ts_imports);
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
        // Relative imports that resolve to .fl files should not be in the probe
        let source = r#"import { User } from "./types"
let x = 42"#;
        let program = Parser::new(source).parse_program().unwrap();
        let probe = generate_probe(&program, &HashMap::new(), &HashMap::new());
        assert!(probe.is_empty());
    }

    #[test]
    fn generate_probe_includes_type_alias_probe() {
        let source = r#"import { tv, VariantProps } from "tailwind-variants"
let spinnerVariants = tv({})
typealias SpinnerProps = VariantProps<typeof spinnerVariants>"#;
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
let spinnerVariants = tv({})
typealias SpinnerProps = VariantProps<typeof spinnerVariants>"#;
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
typealias MyNum = number"#;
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

let page() ={
    <NavLink className={(state) -> "active"} to="/home" />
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
        assert!(
            probe.contains("Parameters<typeof NavLink>[0][\"className\"]"),
            "probe should extract callback param type from component props, got:\n{probe}"
        );
    }

    #[test]
    fn generate_probe_jsx_no_probe_for_event_handlers() {
        let source = r#"import { Button } from "some-lib"

let page() ={
    <Button onClick={(e) -> handle(e)} />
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

let page() ={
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

let page() ={
    <Draggable draggableId="id" index={0}>
        {(provided, snapshot) ->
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
type IssueDto = { key: string, summary: string }

let Component() ={
    let queryClient = useQueryClient()
    let data = queryClient.getQueryData<Array<IssueDto>>(["issues"])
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
        let source = r#"import trusted { Context } from "hono"

export let handler(c: Context<unknown>) -> string ={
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
            probe.contains(
                "__chain_call_Context$req$param = __chain_base_Context.req.param(null! as any);"
            ),
            "expected __chain_call_ probe with .req.param(null! as any), got:\n{probe}"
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
        let source = r#"import trusted { router, get, Context } from "hono"

type Bindings = { DB: string }

let handleUser(c: Context<{ Bindings: Bindings }>) -> string = {
    c.req.param("id")
}

export let app = router<Bindings>()
    |> get("/users/:id", handleUser)
"#;
        let program = Parser::new(source).parse_program().unwrap();
        let probe = generate_probe(&program, &HashMap::new(), &HashMap::new());

        assert!(
            probe.contains("declare const __chain_base_handleUser__Context: Context<{ Bindings: Bindings }, \"/users/:id\">;"),
            "per-function chain base must thread the registered path, got:\n{probe}"
        );
        assert!(
            probe.contains(
                "export let __chain_call_handleUser__Context$req$param = __chain_base_handleUser__Context.req.param(null! as any);"
            ),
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
        let source = r#"import trusted { router, get, Context } from "hono"

type Bindings = { DB: string }

let handleCreate(c: Context<{ Bindings: Bindings }>) -> string = {
    c.json("hi", 201)
}

export let app = router<Bindings>()
    |> get("/x", handleCreate)
"#;
        let program = Parser::new(source).parse_program().unwrap();
        let probe = generate_probe(&program, &HashMap::new(), &HashMap::new());

        assert!(
            probe.contains(
                "export let __chain_call_handleCreate__Context$json = __chain_base_handleCreate__Context.json(null! as any);"
            ),
            "depth-1 terminal-call chain must emit __chain_call_ probe, got:\n{probe}"
        );
    }

    #[test]
    fn generate_probe_skips_depth_1_bare_member_access() {
        // Complement to the depth-1 terminal-call regression: a bare member
        // read like `c.env` still adds nothing beyond the parent Context
        // probe, so the depth-1 exclusion is preserved for non-call chains.
        let source = r#"import trusted { router, get, Context } from "hono"

type Bindings = { DB: string }

let handler(c: Context<{ Bindings: Bindings }>) -> unknown = {
    c.env
}

export let app = router<Bindings>()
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
        let source = r#"import trusted { router, get, Context } from "hono"

type Bindings = { DB: string }

let handleCreate(c: Context<{ Bindings: Bindings }>) -> Response = {
    c.json("hi", 201)
}

export let app = router<Bindings>()
    |> get("/c", handleCreate)
"#;
        let program = Parser::new(source).parse_program().unwrap();
        let probe = generate_probe(&program, &HashMap::new(), &HashMap::new());

        assert!(
            probe.contains("__chain_base_handleCreate__Context.json(\"hi\", 201)"),
            "literal args should appear verbatim in the call probe, got:\n{probe}"
        );
        let fp = call_key::chain_call_fingerprint(&["\"hi\"".to_string(), "201".to_string()]);
        assert!(
            probe.contains(&format!(
                "export let __chain_call_handleCreate__Context$json__{fp} ="
            )),
            "fingerprinted probe variant missing, got:\n{probe}"
        );
    }

    #[test]
    fn generate_probe_emits_distinct_fingerprints_per_literal_tuple() {
        // A handler with two `c.json(_, status)` calls at different
        // statuses must produce two distinct `__chain_call_` probes so
        // tsrs narrows each to its own `JSONRespondReturn<T, S>` — a
        // single probe would only capture one overload result.
        let source = r#"import trusted { router, get, Context } from "hono"

type Bindings = { DB: string }

let handleUpdate(c: Context<{ Bindings: Bindings }>) -> Response = {
    match c.req.param("id") {
        None -> c.json({ error: "missing" }, 400),
        Some(_) -> c.json({ ok: true }, 200),
    }
}

export let app = router<Bindings>()
    |> get("/u/:id", handleUpdate)
"#;
        let program = Parser::new(source).parse_program().unwrap();
        let probe = generate_probe(&program, &HashMap::new(), &HashMap::new());

        let fp200 =
            call_key::chain_call_fingerprint(&["null! as any".to_string(), "200".to_string()]);
        let fp400 =
            call_key::chain_call_fingerprint(&["null! as any".to_string(), "400".to_string()]);
        assert_ne!(fp200, fp400);
        assert!(
            probe.contains(&format!("__chain_call_handleUpdate__Context$json__{fp200}"))
                && probe.contains(&format!("__chain_call_handleUpdate__Context$json__{fp400}")),
            "expected one probe per distinct literal tuple (200, 400), got:\n{probe}"
        );
    }

    #[test]
    fn generate_probe_recognizes_functional_handler_registration() {
        // Regression for #1353. `collect_handler_paths` previously required
        // the path string at arg 0 — fine for hono-native `app.get(path, h)`
        // and for the pipe form `|> get(path, h)` (whose RHS Call still has
        // path at arg 0), but the `@floeorg/hono` wrapper uses functional
        // signatures like `get(router, "/x", handler)` where the path is at
        // arg 1 and the handler at arg 2. Without a match, no
        // `__chain_base_<fn>__<Base>` was emitted, so per-function chain
        // probes never fired for the direct-call style.
        let source = r#"import trusted { router, get, Context } from "hono"

type Bindings = { DB: string }

let handleUser(c: Context<{ Bindings: Bindings }>) -> string = {
    c.req.param("id")
}

export let app = get(router<Bindings>(), "/users/:id", handleUser)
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
        let source = r#"import trusted { Context } from "hono"

type Bindings = { DB: string }

export let handler(c: Context<{ Bindings: Bindings }>) -> string = {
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
        let source = r#"import trusted { read } from "./sdk"
export let answer = read()"#;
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
        let program =
            Parser::new("import trusted { convert as invoke } from \"linked\"\nexport let run() -> number = { invoke(1) }")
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
