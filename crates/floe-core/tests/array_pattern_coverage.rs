use floe_core::{checker::Checker, parser::Parser};

#[test]
fn array_coverage_checks_lengths_elements_and_guards() {
    for (arms, valid) in [
        ("[] -> 0, [a, b, ..rest] -> 1", false),
        ("[] -> 0, [0, .._] -> 1", false),
        ("[] -> 0, [_] -> 1", false),
        ("[] -> 0, [_, .._] when false -> 1", false),
        ("[..rest] when false -> 1", false),
        ("[] -> 0, [_, .._] -> 1", true),
        ("[] -> 0, [_] -> 1, [_, _, .._] -> 2", true),
        ("[..rest] -> 1", true),
        ("_ -> 1", true),
    ] {
        let source = format!("fn f(xs: Array<number>) {{ match xs {{ {arms} }} }}");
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
    for (arms, valid) in [
        ("[] -> 0, [true, .._] -> 1, [false, .._] -> 2", true),
        ("[] -> 0, [true, .._] -> 1", false),
        ("[] -> 0, [true] -> 1, [false] -> 2, [_, _, .._] -> 3", true),
    ] {
        let source = format!("fn f(xs: Array<boolean>) {{ match xs {{ {arms} }} }}");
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
fn nested_array_patterns_do_not_match_scalar_elements() {
    let source = "type State = Ready(Array<number>) | Empty\nfn f(x: State) { match x { Ready([]) -> 0, Ready([[.._], .._]) -> 1, Empty -> 2 } }";
    let program = Parser::new(source).parse_program().expect("valid syntax");
    let diagnostics = Checker::new().check(&program);
    assert!(
        diagnostics.iter().any(|d| d
            .message
            .contains("array pattern used on non-array type `number`")),
        "{diagnostics:?}"
    );
    assert!(
        diagnostics
            .iter()
            .any(|d| d.message.contains("non-exhaustive")),
        "{diagnostics:?}"
    );
}
