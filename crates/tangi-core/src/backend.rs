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
use crate::lexer::{Lexer, token::TokenKind};
use crate::parser::ast::TypedProgram;
use crate::pretty::Document;
use crate::resolve::ResolvedImports;

pub(crate) fn generate(
    program: &TypedProgram,
    imports: &HashMap<String, ResolvedImports>,
    path: &Path,
    source: &str,
) -> CodegenOutput {
    crate::optimizer::with_source(path, || {
        codegen::Codegen::with_imports(imports).generate_mapped(program, path, source)
    })
}

// A template can expand one expression into several target nodes. Scope
// markers restore the enclosing origin after each nested expression, even
// when lowering emits operands in a different order than they were written.
struct Origins<'a> {
    marks: Vec<(usize, Origin)>,
    has_integers: bool,
    source: &'a str,
    tokens: Vec<Origin>,
}

impl Origins<'_> {
    fn lookup(&self, offset: usize) -> Origin {
        let index = self.marks.partition_point(|(start, _)| *start <= offset);
        self.marks[index - 1].1
    }

    fn identifier(&self, name: &str, generated: Span) -> Span {
        let origin = self.lookup(generated.start as usize);
        let first = self
            .tokens
            .partition_point(|token| token.end <= origin.start);
        self.tokens[first..]
            .iter()
            .take_while(|token| token.start < origin.end)
            .find(|token| self.source.get(token.start..token.end) == Some(name))
            .map_or_else(|| at(origin), |token| at(*token))
    }
}

impl VisitMut<'_> for Origins<'_> {
    fn visit_binding_identifier(&mut self, identifier: &mut oxc_ast::ast::BindingIdentifier<'_>) {
        identifier.span = self.identifier(identifier.name.as_str(), identifier.span);
    }

    fn visit_identifier_name(&mut self, identifier: &mut oxc_ast::ast::IdentifierName<'_>) {
        identifier.span = self.identifier(identifier.name.as_str(), identifier.span);
    }

    fn visit_identifier_reference(
        &mut self,
        identifier: &mut oxc_ast::ast::IdentifierReference<'_>,
    ) {
        identifier.span = self.identifier(identifier.name.as_str(), identifier.span);
    }
    fn visit_numeric_literal(&mut self, literal: &mut oxc_ast::ast::NumericLiteral<'_>) {
        self.has_integers |= readable_integer(literal.value) && literal.value % 1000.0 == 0.0;
        self.visit_span(&mut literal.span);
    }

    fn visit_span(&mut self, span: &mut Span) {
        *span = at(self.lookup(span.start as usize));
    }
}

fn at(origin: Origin) -> Span {
    Span::new(origin.start as u32, origin.end as u32)
}

// Oxc minimizes numbers even in its readable printer. Reparse only modules
// containing eligible integers, and expand numeric AST tokens, never strings,
// comments, identifiers or template text. Values outside JS's safe integer
// range deliberately retain Oxc's precision-preserving representation.
fn readable_integer(value: f64) -> bool {
    (1000.0..=9_007_199_254_740_991.0).contains(&value) && value.fract() == 0.0
}

struct NumberEdit {
    span: Span,
    text: String,
    line: u32,
    end_column: u32,
    extra: u32,
}

#[derive(Default)]
struct ReadableNumbers(Vec<NumberEdit>);

impl VisitMut<'_> for ReadableNumbers {
    fn visit_numeric_literal(&mut self, literal: &mut oxc_ast::ast::NumericLiteral<'_>) {
        if readable_integer(literal.value)
            && literal.raw.is_some_and(|raw| raw.contains(['e', 'E']))
        {
            self.0.push(NumberEdit {
                span: literal.span,
                text: format!("{:.0}", literal.value),
                line: 0,
                end_column: 0,
                extra: 0,
            });
        }
    }
}

fn readable_numbers(code: String, kind: SourceType) -> (String, Vec<NumberEdit>) {
    let arena = Allocator::default();
    let mut parsed = Parser::new(&arena, &code, kind).parse();
    // The input is Oxc's own output, so a parse failure is a backend invariant.
    assert!(parsed.errors.is_empty(), "Oxc emitted invalid target code");
    let mut numbers = ReadableNumbers::default();
    numbers.visit_program(&mut parsed.program);
    let mut edits = numbers.0;
    if edits.is_empty() {
        return (code, edits);
    }
    edits.sort_unstable_by_key(|edit| edit.span.start);
    let mut cursor = 0;
    let mut line = 0;
    let mut column = 0;
    for edit in &mut edits {
        for ch in code[cursor..edit.span.end as usize].chars() {
            if ch == '\n' {
                line += 1;
                column = 0;
            } else {
                column += ch.len_utf16() as u32;
            }
        }
        cursor = edit.span.end as usize;
        // Exponent literals can be followed directly by a member-access dot;
        // decimal integers need a second dot to keep that access valid.
        if code.as_bytes().get(cursor) == Some(&b'.') {
            edit.text.push('.');
        }
        edit.line = line;
        edit.end_column = column;
        edit.extra = edit.text.len() as u32 - (edit.span.end - edit.span.start);
    }
    let mut output = String::with_capacity(
        code.len() + edits.iter().map(|edit| edit.extra as usize).sum::<usize>(),
    );
    cursor = 0;
    for edit in &edits {
        output.push_str(&code[cursor..edit.span.start as usize]);
        output.push_str(&edit.text);
        cursor = edit.span.end as usize;
    }
    output.push_str(&code[cursor..]);
    (output, edits)
}

// Oxc coalesces consecutive references to one source offset across newlines.
// A JS→TS lookup still needs an origin on each generated line of an expansion.
fn continuous_map(
    map: &oxc_sourcemap::SourceMap,
    name: &str,
    source: &str,
    edits: &[NumberEdit],
) -> oxc_sourcemap::SourceMap {
    let mut builder = oxc_sourcemap::SourceMapBuilder::default();
    let id = builder.set_source_and_content(name, source);
    let mut last = None::<(u32, u32, u32)>;
    let mut edits = edits.iter().peekable();
    let mut shift = 0;
    let mut previous_line = 0;
    for token in map.get_tokens() {
        let line = token.get_dst_line();
        if line != previous_line {
            shift = 0;
            previous_line = line;
        }
        while let Some(edit) = edits.peek() {
            if edit.line > line || (edit.line == line && edit.end_column > token.get_dst_col()) {
                break;
            }
            if edit.line == line {
                shift += edit.extra;
            }
            edits.next();
        }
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
            token.get_dst_col() + shift,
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
    // Tangi string expressions are never JS directives.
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
    let mut stack = Vec::new();
    // Index real token endpoints once: CST expression spans can include comments,
    // and Oxc maps closing tokens to span.end.
    let mut lexer = Lexer::new(source);
    let mut tokens = Vec::new();
    loop {
        let token = lexer.next_token();
        if token.kind == TokenKind::Eof {
            break;
        }
        tokens.push(token.span);
    }
    let mut origins = Origins {
        marks: vec![(0, module_span)],
        has_integers: false,
        source,
        tokens,
    };
    let mut text = String::with_capacity(source.len());
    for (origin, fragment) in fragments {
        origins.marks.push((text.len(), origin));
        let mut current = origin;
        let tokens = &origins.tokens;
        fragment.render_mapped(&mut text, |out, mark| {
            current = if let Some(mut inner) = mark {
                // Preserve origins inside a single token (e.g. template
                // interpolations); only strip whole trailing trivia here.
                let next = tokens.partition_point(|token| token.end <= inner.end);
                if tokens
                    .get(next)
                    .is_none_or(|token| token.start >= inner.end)
                {
                    if let Some(token) = tokens[..next]
                        .last()
                        .filter(|token| token.end > inner.start)
                    {
                        inner.end = token.end;
                    }
                } else if let Some(text) = source.get(inner.start..inner.end) {
                    inner.end = inner.start + text.trim_end().len();
                }
                stack.push(current);
                inner
            } else {
                stack.pop().expect("balanced expression origins")
            };
            origins.marks.push((out.len(), current));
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
        let edits;
        (code, edits) = if origins.has_integers {
            readable_numbers(printed.code, kind)
        } else {
            (printed.code, Vec::new())
        };
        let map = printed.map.expect("source_map_path requests a map");
        code.push_str("//# sourceMappingURL=");
        code.push_str(&continuous_map(&map, name, source, &edits).to_data_url());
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
        let source = input.set_source_and_content("main.tg", "fn original() { 1 }");
        let name = input.add_name("original");
        input.add_token(0, 0, 0, 3, Some(source), Some(name));
        input.add_token(2, 4, 0, 16, Some(source), None);
        let output = super::continuous_map(
            &input.into_sourcemap(),
            "main.tg",
            "fn original() { 1 }",
            &[],
        );
        let table = output.generate_lookup_table();
        let named = output.lookup_token(&table, 0, 0).unwrap();
        assert_eq!(
            output
                .get_name(named.get_name_id().unwrap())
                .unwrap()
                .as_ref(),
            "original"
        );
        let expanded = output.lookup_token(&table, 1, 0).unwrap();
        assert_eq!((expanded.get_src_line(), expanded.get_src_col()), (0, 3));
    }

    #[test]
    fn integer_expansion_preserves_member_access_and_utf16_map_columns() {
        let input = "const pair = [\"😀\", 2e3.toString(), 12e3];\nconst next = 7;\n";
        let (code, edits) = super::readable_numbers(input.into(), oxc_span::SourceType::ts());
        assert_eq!(
            code,
            "const pair = [\"😀\", 2000..toString(), 12000];\nconst next = 7;\n"
        );
        let arena = oxc_allocator::Allocator::default();
        assert!(
            oxc_parser::Parser::new(&arena, &code, oxc_span::SourceType::ts())
                .parse()
                .errors
                .is_empty()
        );
        let mut builder = oxc_sourcemap::SourceMapBuilder::default();
        let source = builder.set_source_and_content("main.tg", "original");
        let name = builder.add_name("member");
        let old_column = input[..input.find("toString").unwrap()]
            .encode_utf16()
            .count() as u32;
        builder.add_token(0, old_column, 0, 3, Some(source), Some(name));
        builder.add_token(1, 6, 0, 5, Some(source), None);
        let map = super::continuous_map(&builder.into_sourcemap(), "main.tg", "original", &edits);
        let table = map.generate_lookup_table();
        let new_column = code[..code.find("toString").unwrap()]
            .encode_utf16()
            .count() as u32;
        let token = map.lookup_token(&table, 0, new_column).unwrap();
        assert_eq!(token.get_dst_col(), new_column);
        assert_eq!(token.get_src_col(), 3);
        assert_eq!(
            map.get_name(token.get_name_id().unwrap()).unwrap().as_ref(),
            "member"
        );
        let next = map.lookup_token(&table, 1, 6).unwrap();
        assert_eq!((next.get_dst_col(), next.get_src_col()), (6, 5));
    }
}
