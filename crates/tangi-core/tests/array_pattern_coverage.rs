use tangi_core::{checker::Checker, parser::Parser};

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
    let source = "enum State { Ready(Array<number>), Empty, }\nfn f(x: State) { match x { Ready([]) -> 0, Ready([[.._], .._]) -> 1, Empty -> 2 } }";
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

#[test]
fn nested_array_bindings_preserve_element_and_rest_types() {
    use tangi_core::analyse::{ModuleInputs, analyse_module};
    use tangi_core::diagnostic::Severity;

    for (element, expected) in [("number", "number"), ("string", "string")] {
        let source = format!(
            "fn inspect(xs: Array<Array<{element}>>) {{ match xs {{ [[head, ..inner], ..outer] -> {{ const _head: {element} = head const _inner: Array<{element}> = inner const _outer: Array<Array<{element}>> = outer 1 }}, _ -> 0 }} }}"
        );
        let analysed = analyse_module(&source, ModuleInputs::default());
        assert!(
            !analysed
                .diagnostics
                .iter()
                .any(|d| d.severity == Severity::Error),
            "{source}: {:?}",
            analysed.diagnostics
        );
        assert_eq!(
            analysed.name_types.get("head").map(String::as_str),
            Some(expected)
        );
        assert_eq!(analysed.name_types["inner"], format!("Array<{element}>"));
        assert_eq!(
            analysed.name_types["outer"],
            format!("Array<Array<{element}>>")
        );
    }
}
