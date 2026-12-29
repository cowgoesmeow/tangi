use tangi_core::{checker::Checker, parser::Parser};

#[test]
fn unconditional_array_length_coverage_skips_constrained_products() {
    for (tail, valid) in [("[_, .._] -> 2", true), ("[_, .._] when false -> 2", false)] {
        let source = format!(
            "export fn f(xs: Array<boolean>) {{ match xs {{ [] -> 0, [true, true, true, true, true, true, true, true] -> 1, {tail} }} }}"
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

#[test]
fn budgeted_nested_array_accepts_only_an_unconditional_rest() {
    for (tail, valid) in [
        ("([.._], _)", true),
        ("([.._], true)", false),
        ("([], _)", false),
    ] {
        let source = format!(
            "export fn f(x: (Array<boolean>, boolean)) {{ match x {{ ([true,true,true,true,true,true,true,true], true) -> 1, {tail} -> 0 }} }}"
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

#[test]
fn nested_array_coverage_preserves_sibling_constraints() {
    let source = "export fn f(xs: (Array<boolean>, boolean)) { match xs { ([], _) -> 0, ([true, .._], true) -> 1, ([false, .._], true) -> 2, ([_, .._], false) -> 3 } }";
    let program = Parser::new(source).parse_program().expect("valid syntax");
    let diagnostics = Checker::new().check(&program);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rest_only_coverage_does_not_expand_a_large_exact_pattern() {
    let elements = vec!["true"; 4096].join(", ");
    let source = format!(
        "export fn f(xs: Array<boolean>) {{ match xs {{ [{elements}] -> 0, [.._] -> 1 }} }}"
    );
    let program = Parser::new(&source).parse_program().expect("valid syntax");
    let diagnostics = Checker::new().check(&program);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}
