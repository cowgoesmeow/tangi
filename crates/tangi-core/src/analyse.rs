//! Post-parse, pre-codegen orchestration.
//!
//! `analyse_module` / `analyse_parsed` is the single boundary between
//! "we have source text" and "we have a fully typed AST with diagnostics
//! and reference data". The CLI owns I/O (reading files, running tsrs,
//! loading ambient types) and hands the result in as `ModuleInputs`;
//! analyse stays pure so the LSP can call it without touching disk.

use std::collections::HashMap;
use std::sync::Arc;

use crate::checker::{Checker, Type, lower_to_typed};
use crate::diagnostic::{self, Diagnostic};
use crate::interop::DtsExport;
use crate::interop::ambient::AmbientDeclarations;
use crate::parser::Parser;
use crate::parser::ast::TypedProgram;
use crate::reference::ReferenceTracker;
use crate::resolve::ResolvedImports;

/// Types pulled from outside Tangi — TypeScript `.d.ts` exports and ambient
/// lib declarations.
/// Grouped because they all originate from the tsrs / ambient extern
/// pass and travel together through analyse.
#[derive(Debug, Default, Clone)]
pub struct ExternTypes {
    pub dts_imports: HashMap<String, Vec<DtsExport>>,
    pub foreign_diagnostics: Vec<Diagnostic>,
    pub foreign_calls: HashMap<crate::parser::ast::ExprId, crate::interop::TsType>,
    pub foreign_predicates: HashMap<crate::parser::ast::ExprId, (usize, crate::interop::TsType)>,
    pub foreign_constructs: std::collections::HashSet<crate::parser::ast::ExprId>,
    /// Generic type parameter metadata (name + optional default) keyed
    /// by the generic's declaration name. Populated alongside
    /// `dts_imports` so the checker can pad partial type argument lists
    /// with TypeScript's own defaults.
    pub dts_generic_params: HashMap<String, Vec<crate::interop::GenericParamInfo>>,
    pub ambient: Option<AmbientDeclarations>,
    /// npm imports whose package is not installed, as `import specifier
    /// → package name`. Filled by `interop::packages`; the checker
    /// reports each one as E013.
    pub missing_npm_packages: HashMap<String, String>,
}

/// Everything `analyse_module` needs beyond raw source: resolved `.tg`
/// imports and the extern-type bundle.
#[derive(Debug, Default, Clone)]
pub struct ModuleInputs {
    pub resolved_imports: HashMap<String, ResolvedImports>,
    pub externs: ExternTypes,
}

/// Source-addressed member types survive invalid enclosing expressions, so
/// editors can complete an unfinished projection without rechecking the file.
#[derive(Debug, Clone)]
pub struct MemberAccess {
    pub span: crate::lexer::span::Span,
    pub receiver_span: crate::lexer::span::Span,
    pub receiver_type: Arc<Type>,
}

/// A fully-typed program plus every side-table downstream consumers care about.
pub struct AnalysedModule {
    pub program: TypedProgram,
    pub diagnostics: Vec<Diagnostic>,
    pub references: ReferenceTracker,
    pub resolved_imports: HashMap<String, ResolvedImports>,
    /// `name → inferred type` display map. LSP completions and record
    /// field-accessor hovers key off this.
    pub name_types: HashMap<String, String>,
    /// Top-level `name → Arc<Type>`. Structured form of `name_types` for
    /// consumers that need `Type` rather than its display string.
    pub name_type_map: HashMap<String, Arc<Type>>,
    pub members: Vec<MemberAccess>,
    pub expression: Option<Box<crate::checker::ExpressionInfo>>,
}

/// Parse, type-check, and lower a single source file. Parse errors come
/// back as diagnostics rather than an `Err` so callers can render
/// everything through the same path.
pub fn analyse_module(source: &str, inputs: ModuleInputs) -> AnalysedModule {
    match Parser::new(source).parse_program() {
        Ok(program) => analyse_parsed(program, inputs),
        Err(parse_errors) => AnalysedModule {
            program: TypedProgram {
                resolution: Default::default(),
                recovery: Vec::new(),
                items: Vec::new(),
                span: crate::lexer::span::Span::new(0, 0, 1, 1),
            },
            diagnostics: diagnostic::from_parse_errors(&parse_errors),
            references: ReferenceTracker::new(),
            resolved_imports: inputs.resolved_imports,
            name_types: HashMap::new(),
            name_type_map: HashMap::new(),
            members: Vec::new(),
            expression: None,
        },
    }
}

/// Start from a parsed `Program`. Callers that need the `Program` for
/// another reason (e.g. feeding it into `resolve_imports` before calling
/// analyse) use this to avoid re-parsing.
pub fn analyse_parsed(
    program: crate::parser::ast::Program,
    inputs: ModuleInputs,
) -> AnalysedModule {
    analyse_at(program, inputs, None)
}

pub(crate) fn analyse_at(
    program: crate::parser::ast::Program,
    inputs: ModuleInputs,
    offset: Option<usize>,
) -> AnalysedModule {
    let _check = crate::timings::CHECK.start();
    let resolved_imports = Arc::new(inputs.resolved_imports);
    let mut checker = Checker::from_context(
        Arc::clone(&resolved_imports),
        inputs.externs.dts_imports,
        inputs.externs.ambient,
    );
    if !inputs.externs.dts_generic_params.is_empty() {
        checker.set_dts_generic_params(inputs.externs.dts_generic_params);
    }
    checker.set_missing_npm_packages(inputs.externs.missing_npm_packages);
    checker.foreign_calls = inputs.externs.foreign_calls;
    checker.foreign_predicates = inputs.externs.foreign_predicates;
    checker.foreign_constructs = inputs.externs.foreign_constructs;
    checker.foreign_query_failed = inputs
        .externs
        .foreign_diagnostics
        .iter()
        .any(|diagnostic| diagnostic.severity == crate::diagnostic::Severity::Error);
    checker.query_offset = offset;
    let (mut diagnostics, name_types, expr_types, invalid_exprs) = checker.check_all(&program);
    diagnostics.extend(inputs.externs.foreign_diagnostics);
    let name_type_map = checker.take_name_type_map();
    let shadowed_keywords = checker.take_shadowed_keyword_exprs();
    let references = std::mem::take(&mut checker.references);
    let expression = checker.expression_info.take();
    // Transfer the answers, then retire scopes and inference tables before
    // allocating the typed tree. Both phases share one immutable import
    // context rather than cloning every transitive declaration.
    drop(checker);
    let resolved_imports =
        Arc::try_unwrap(resolved_imports).expect("checker released its import context");
    let mut members = Vec::new();
    crate::walk::walk_program(&program, &mut |expr| {
        if let crate::parser::ast::ExprKind::Member { object, .. } = &expr.kind
            && let Some(receiver_type) = expr_types.get(&object.id)
            && !receiver_type.is_undetermined()
        {
            members.push(MemberAccess {
                span: expr.span,
                receiver_span: object.span,
                receiver_type: receiver_type.clone(),
            });
        }
    });
    let typed = lower_to_typed(
        program,
        &expr_types,
        &invalid_exprs,
        &shadowed_keywords,
        &resolved_imports,
    );
    AnalysedModule {
        program: typed,
        diagnostics,
        references,
        resolved_imports,
        name_types,
        name_type_map,
        members,
        expression,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analyses_a_trivial_module_without_errors() {
        let m = analyse_module("const _x = 42", ModuleInputs::default());
        let errors: Vec<_> = m
            .diagnostics
            .iter()
            .filter(|d| d.severity == diagnostic::Severity::Error)
            .collect();
        assert!(errors.is_empty(), "expected no errors, got: {:?}", errors);
        assert_eq!(m.program.items.len(), 1);
    }

    #[test]
    fn analyses_surface_parse_errors_as_diagnostics() {
        let m = analyse_module("let =", ModuleInputs::default());
        assert!(!m.diagnostics.is_empty(), "parse error should surface");
        assert!(m.program.items.is_empty());
    }

    #[test]
    fn analyses_populate_reference_tracker() {
        let m = analyse_module(
            r#"
fn greet(n: string): string { n }
const _a = greet("a")
"#,
            ModuleInputs::default(),
        );
        let def = m
            .references
            .definition_for_name("greet")
            .expect("greet definition registered");
        assert_eq!(m.references.find_references(def).len(), 1);
    }
}
