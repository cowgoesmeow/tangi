use floe_core::{checker::Checker, parser::Parser};

#[test]
fn unconditional_array_length_coverage_skips_constrained_products() {
    for (tail, valid) in [("[_, .._] -> 2", true), ("[_, .._] when false -> 2", false)] {
        let source = format!(
            "fn f(xs: Array<boolean>) {{ match xs {{ [] -> 0, [true, true, true, true, true, true, true, true] -> 1, {tail} }} }}"
        );
        let program = Parser::new(&source).parse_program().expect("valid syntax");
        let diagnostics = Checker::new().check(&program);
        assert_eq!(
            !diagnostics
                .iter()
                .any(|d| d.message.contains("non-exhaustive")),
            valid,
            "{source}: {diagnostics:?}"
        );
    }
}
