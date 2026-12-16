//! A single Oxc target for files, watch, plugins and the playground.
//! Lowering owns the ABI and evaluation order. Instantiate its TS/TSX item
//! templates in one arena, then bind and print the assembled module once.
use std::collections::HashMap;
use std::path::Path;

use oxc_allocator::Allocator;
use oxc_ast::AstBuilder;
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
struct Origins(Vec<(usize, Span)>);

impl VisitMut<'_> for Origins {
    fn visit_span(&mut self, span: &mut Span) {
        let index = self
            .0
            .partition_point(|(offset, _)| *offset <= span.start as usize);
        *span = self.0[index - 1].1;
    }
}

fn at(origin: Origin) -> Span {
    Span::new(origin.start as u32, origin.end as u32)
}

// Oxc coalesces consecutive references to one source offset across newlines.
// A JS→TS lookup still needs an origin on each generated line of an expansion.
fn continuous_map(map: &oxc_sourcemap::SourceMap, name: &str, source: &str) -> String {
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
        builder.add_token(
            line,
            token.get_dst_col(),
            token.get_src_line(),
            token.get_src_col(),
            Some(id),
            None,
        );
        last = Some((line, token.get_src_line(), token.get_src_col()));
    }
    builder.into_sourcemap().to_data_url()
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

pub(crate) fn emit(
    fragments: impl Iterator<Item = (Origin, Document)>,
    name: &str,
    source: &str,
    has_jsx: bool,
    mut diagnostics: Vec<Diagnostic>,
) -> CodegenOutput {
    let arena = Allocator::default();
    let ast = AstBuilder::new(&arena);
    let kind = SourceType::ts().with_jsx(has_jsx);
    let mut body = ast.vec_with_capacity(fragments.size_hint().0);
    let mut origins = Origins(Vec::new());
    let mut stack = Vec::new();
    let mut text = String::new();
    let mut module_span = Origin::new(0, source.len(), 1, 1);
    for (origin, fragment) in fragments {
        text.clear();
        origins.0.clear();
        origins.0.push((0, at(origin)));
        let mut current = at(origin);
        fragment.render_mapped(&mut text, |out, mark| {
            current = if let Some(inner) = mark {
                stack.push(current);
                at(inner)
            } else {
                stack.pop().expect("balanced expression origins")
            };
            origins.0.push((out.len(), current));
        });
        if text.trim().is_empty() {
            continue;
        }
        if body.is_empty() {
            module_span = origin;
        }
        let parsed = Parser::new(&arena, arena.alloc_str(&text), kind).parse();
        if let Some(error) = parsed.errors.first() {
            diagnostics
                .push(Diagnostic::error(format!("Oxc target: {error}"), origin).with_code("E059"));
            continue;
        }
        let mut item = parsed.program;
        origins.visit_program(&mut item);
        for directive in item.directives {
            body.push(ast.statement_expression(
                directive.span,
                oxc_ast::ast::Expression::StringLiteral(ast.alloc(directive.expression)),
            ));
        }
        body.extend(item.body);
    }
    let target = ast.program(
        Span::new(0, source.len() as u32),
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
        code.push_str(&continuous_map(&map, name, source));
        code.push('\n');
    }
    CodegenOutput {
        code,
        has_jsx,
        dts: String::new(),
        diagnostics,
    }
}
