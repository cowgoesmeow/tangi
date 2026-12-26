//! A single Oxc target for files, watch, plugins and the playground.
//! Lowering owns ABI and evaluation order. Parse the template body once,
//! remap its spans, then bind and print the complete module.
use std::collections::HashMap;
use std::path::Path;

use oxc_allocator::Allocator;
use oxc_ast::{AstBuilder, NONE, ast::ImportOrExportKind};
use oxc_ast_visit::VisitMut;
use oxc_codegen::{Codegen, CodegenOptions};
use oxc_parser::Parser;
use oxc_semantic::SemanticBuilder;
use oxc_span::{SourceType, Span};

use crate::codegen::{self, CodegenOutput};
use crate::diagnostic::Diagnostic;
use crate::lexer::span::Span as Origin;
use crate::parser::ast::TypedProgram;
use crate::pretty::Document;
use crate::resolve::ResolvedImports;

pub(crate) fn generate(
    program: &TypedProgram,
    imports: &HashMap<String, ResolvedImports>,
    path: &Path,
    source: &str,
) -> CodegenOutput {
    codegen::Codegen::with_imports(imports).generate_mapped(program, path, source)
}

// A template can expand one expression into several target nodes. Scope
// markers restore the enclosing origin after each nested expression, even
// when lowering emits operands in a different order than they were written.
struct Origins(Vec<(usize, Origin)>);

impl Origins {
    fn lookup(&self, offset: usize) -> Origin {
        let index = self.0.partition_point(|(start, _)| *start <= offset);
        self.0[index - 1].1
    }
}

impl VisitMut<'_> for Origins {
    fn visit_span(&mut self, span: &mut Span) {
        *span = at(self.lookup(span.start as usize));
    }
}

fn at(origin: Origin) -> Span {
    Span::new(origin.start as u32, origin.end as u32)
}

// Oxc coalesces consecutive references to one source offset across newlines.
// A JS→TS lookup still needs an origin on each generated line of an expansion.
fn continuous_map(
    map: &oxc_sourcemap::SourceMap,
    name: &str,
    source: &str,
) -> oxc_sourcemap::SourceMap {
    let mut builder = oxc_sourcemap::SourceMapBuilder::default();
    let id = builder.set_source_and_content(name, source);
    let mut last = None::<(u32, u32, u32)>;
    for token in map.get_tokens() {
        let line = token.get_dst_line();
        if let Some((previous, row, col)) = last {
            for gap in (previous + 1)..(line + u32::from(token.get_dst_col() > 0)) {
                builder.add_token(gap, 0, row, col, Some(id), None);
            }
        }
        let name_id = token
            .get_name_id()
            .and_then(|id| map.get_name(id))
            .map(|name| builder.add_name(name));
        builder.add_token(
            line,
            token.get_dst_col(),
            token.get_src_line(),
            token.get_src_col(),
            Some(id),
            name_id,
        );
        last = Some((line, token.get_src_line(), token.get_src_col()));
    }
    builder.into_sourcemap()
}

fn scoped_names(mut scopes: oxc_semantic::Scoping) -> oxc_semantic::Scoping {
    let restricted: Vec<_> = scopes
        .symbol_ids()
        .filter(|&id| matches!(scopes.symbol_name(id), "arguments" | "eval"))
        .collect();
    for id in restricted {
        let mut name = format!("${}", scopes.symbol_name(id));
        while scopes.symbol_names().any(|other| other == name) {
            name.insert(0, '$');
        }
        scopes.set_symbol_name(id, name.as_str().into());
    }
    scopes
}

fn module_body<'a>(
    ast: AstBuilder<'a>,
    program: oxc_ast::ast::Program<'a>,
    span: Span,
    import_jsx: bool,
) -> oxc_allocator::Vec<'a, oxc_ast::ast::Statement<'a>> {
    if !import_jsx && program.directives.is_empty() {
        return program.body;
    }
    let mut body = ast
        .vec_with_capacity(program.body.len() + program.directives.len() + usize::from(import_jsx));
    if import_jsx {
        let jsx = ast.import_declaration_specifier_import_specifier(
            span,
            ast.module_export_name_identifier_name(span, "JSX"),
            ast.binding_identifier(span, "JSX"),
            ImportOrExportKind::Value,
        );
        body.push(
            ast.module_declaration_import_declaration(
                span,
                Some(ast.vec1(jsx)),
                ast.string_literal(span, "react", None),
                None,
                NONE,
                ImportOrExportKind::Type,
            )
            .into(),
        );
    }
    // Floe string expressions are never JS directives.
    for directive in program.directives {
        body.push(ast.statement_expression(
            directive.span,
            oxc_ast::ast::Expression::StringLiteral(ast.alloc(directive.expression)),
        ));
    }
    body.extend(program.body);
    body
}

pub(crate) fn emit(
    fragments: impl Iterator<Item = (Origin, Document)>,
    name: &str,
    source: &str,
    has_jsx: bool,
    import_jsx: bool,
    mut diagnostics: Vec<Diagnostic>,
) -> CodegenOutput {
    let arena = Allocator::default();
    let ast = AstBuilder::new(&arena);
    let kind = SourceType::ts().with_jsx(has_jsx);
    let module_span = Origin::new(0, source.len(), 1, 1);
    let mut origins = Origins(vec![(0, module_span)]);
    let mut stack = Vec::new();
    let mut text = String::with_capacity(source.len());
    for (origin, fragment) in fragments {
        origins.0.push((text.len(), origin));
        let mut current = origin;
        fragment.render_mapped(&mut text, |out, mark| {
            current = if let Some(inner) = mark {
                stack.push(current);
                inner
            } else {
                stack.pop().expect("balanced expression origins")
            };
            origins.0.push((out.len(), current));
        });
        text.push('\n');
    }
    let parsed = Parser::new(&arena, &text, kind).parse();
    if let Some(error) = parsed.errors.first() {
        let origin = error
            .labels
            .as_deref()
            .and_then(|labels| labels.first())
            .map_or(module_span, |label| origins.lookup(label.offset()));
        diagnostics
            .push(Diagnostic::error(format!("Oxc target: {error}"), origin).with_code("E059"));
        return CodegenOutput {
            code: String::new(),
            has_jsx,
            diagnostics,
        };
    }
    let mut program = parsed.program;
    origins.visit_program(&mut program);
    let body = module_body(ast, program, at(module_span), import_jsx);
    let target = ast.program(
        at(module_span),
        kind,
        source,
        ast.vec(),
        None,
        ast.vec(),
        body,
    );
    let checked = SemanticBuilder::new()
        .with_check_syntax_error(true)
        .build(&target);
    for error in checked.errors {
        diagnostics
            .push(Diagnostic::error(format!("Oxc target: {error}"), module_span).with_code("E059"));
    }
    let mut code = String::new();
    if !diagnostics
        .iter()
        .any(|d| d.severity == crate::diagnostic::Severity::Error)
    {
        let printed = Codegen::new()
            .with_scoping(Some(scoped_names(checked.semantic.into_scoping())))
            .with_options(CodegenOptions {
                source_map_path: Some(name.into()),
                ..Default::default()
            })
            .build(&target);
        code = printed.code;
        let map = printed.map.expect("source_map_path requests a map");
        code.push_str("//# sourceMappingURL=");
        code.push_str(&continuous_map(&map, name, source).to_data_url());
        code.push('\n');
    }
    CodegenOutput {
        code,
        has_jsx,
        diagnostics,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn continuous_map_preserves_symbol_names_and_expansion_lines() {
        let mut input = oxc_sourcemap::SourceMapBuilder::default();
        let source = input.set_source_and_content("main.fl", "fn original() { 1 }");
        let name = input.add_name("original");
        input.add_token(0, 0, 0, 3, Some(source), Some(name));
        input.add_token(2, 4, 0, 16, Some(source), None);
        let output = super::continuous_map(&input.into_sourcemap(), "main.fl", "fn original() { 1 }");
        let table = output.generate_lookup_table();
        let named = output.lookup_token(&table, 0, 0).unwrap();
        assert_eq!(output.get_name(named.get_name_id().unwrap()).unwrap().as_ref(), "original");
        let expanded = output.lookup_token(&table, 1, 0).unwrap();
        assert_eq!((expanded.get_src_line(), expanded.get_src_col()), (0, 3));
    }
}
