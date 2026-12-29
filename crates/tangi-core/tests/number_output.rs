use std::path::Path;

use oxc_ast_visit::VisitMut;
use tangi_core::checker::{self, Checker};
use tangi_core::codegen::Codegen;
use tangi_core::parser::Parser;

fn compile(source: &str) -> String {
    let program = Parser::new(source)
        .parse_program()
        .expect("valid Tangi source");
    let (_, expr_types, _, shadowed) = Checker::new().check_full(&program);
    let typed = checker::lower_to_typed(
        program,
        &expr_types,
        &Default::default(),
        &shadowed,
        &Default::default(),
    );
    let output = Codegen::new().generate_mapped(&typed, Path::new("numbers.tg"), source);
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    output.code
}

#[derive(Default)]
struct Numbers(Vec<f64>);

impl VisitMut<'_> for Numbers {
    fn visit_numeric_literal(&mut self, literal: &mut oxc_ast::ast::NumericLiteral<'_>) {
        self.0.push(literal.value);
    }
}

fn numbers(code: &str) -> Vec<f64> {
    let arena = oxc_allocator::Allocator::default();
    let mut parsed = oxc_parser::Parser::new(&arena, code, oxc_span::SourceType::ts()).parse();
    assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
    let mut numbers = Numbers::default();
    numbers.visit_program(&mut parsed.program);
    numbers.0
}

#[test]
fn safe_integers_remain_readable_without_changing_values_or_grouping() {
    let code = compile(
        "export const values = [1000, 2000, 12000, 1000000, 9007199254740000]\n\
         export const grouped = (2000 + 3000) * 4000",
    );
    for literal in ["1000", "2000", "12000", "1000000", "9007199254740000"] {
        assert!(
            code.split_whitespace()
                .any(|token| token.trim_end_matches(',') == literal),
            "{code}"
        );
    }
    assert!(code.contains("(2000 + 3000) * 4000"), "{code}");
    assert_eq!(
        numbers(&code),
        vec![
            1000.0,
            2000.0,
            12000.0,
            1000000.0,
            9007199254740000.0,
            2000.0,
            3000.0,
            4000.0
        ],
    );
}

#[test]
fn decimal_precision_and_literal_text_are_not_rewritten() {
    let code = compile(
        "export const values = [2000, 0.000001, 1.2345678901234567, 9007199254740991, 9007199254740992]\n\
         export const text = \"2e3 and 12e3\"",
    );
    assert!(code.contains("\"2e3 and 12e3\""), "{code}");
    assert_eq!(
        numbers(&code),
        vec![
            2000.0,
            0.000001,
            1.2345678901234567,
            9007199254740991.0,
            9007199254740992.0
        ],
    );
}
