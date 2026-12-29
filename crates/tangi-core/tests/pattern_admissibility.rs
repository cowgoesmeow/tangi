use tangi_core::analyse::{ModuleInputs, analyse_module};
use tangi_core::diagnostic::Severity;

#[test]
fn rejected_constructors_do_not_cascade_into_literal_errors() {
    for ty in [
        "number",
        "Map<string, number>",
        "Set<number>",
        "Promise<number>",
        "(number) -> boolean",
        "()",
        "Option<boolean>",
    ] {
        let source = format!(
            "enum State {{ Ready(boolean), Empty, }}\nfn inspect(value: {ty}) {{ match value {{ Ready(true) -> 0, _ -> 1 }} }}"
        );
        let analysed = analyse_module(&source, ModuleInputs::default());
        let errors: Vec<_> = analysed
            .diagnostics
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .collect();
        assert_eq!(errors.len(), 1, "{source}: {errors:?}");
        assert!(
            errors[0].message.contains("does not belong to type"),
            "{source}: {errors:?}"
        );
    }
}

#[test]
fn nested_bindings_do_not_add_guard_errors_after_a_constructor_mismatch() {
    for payload in ["Some(flag)", "(flag, _)", "[flag]", "[..flag]"] {
        let source = format!(
            "enum State {{ Ready(boolean), Empty, }}\nfn inspect(value: number) {{ match value {{ Ready({payload}) when flag -> 0, _ -> 1 }} }}"
        );
        let analysed = analyse_module(&source, ModuleInputs::default());
        let errors: Vec<_> = analysed
            .diagnostics
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .collect();
        assert_eq!(errors.len(), 1, "{source}: {errors:?}");
        assert!(errors[0].message.contains("does not belong to type"));
    }
}

#[test]
fn admissibility_pairs_report_the_offending_pattern() {
    for (declarations, ty, legal, illegal, message) in [
        ("", "number", "1", "true", "boolean literal pattern"),
        ("", "number", "1..3", "\"one\"", "string literal pattern"),
        ("", "string", "\"one\"", "1..3", "number range pattern"),
        (
            "",
            "(number, string)",
            "(n, s)",
            "(n, s, extra)",
            "tuple pattern has",
        ),
        (
            "",
            "Array<number>",
            "[n, ..tail]",
            "[true, ..tail]",
            "boolean literal pattern",
        ),
        (
            "type Row = { count: number }",
            "Row",
            "{ count: n }",
            "{ count: true }",
            "boolean literal pattern",
        ),
        (
            "enum State { Ready(number), Empty, }",
            "State",
            "Ready(n)",
            "Other(n)",
            "does not belong to type",
        ),
        (
            "enum State { Ready(number), Empty, }",
            "number",
            "1",
            "Ready(n)",
            "does not belong to type",
        ),
        (
            "enum Inner { Item(number), Missing, }\nenum Outer { Wrap(Inner), Absent, }",
            "Outer",
            "Wrap(Item(n))",
            "Wrap(Item(true))",
            "boolean literal pattern",
        ),
    ] {
        let source = |pattern: &str| {
            format!(
                "{declarations}\nfn inspect(value: {ty}) {{ match value {{ {pattern} -> 0, _ -> 1 }} }}"
            )
        };
        let accepted = source(legal);
        let analysed = analyse_module(&accepted, ModuleInputs::default());
        assert!(
            !analysed
                .diagnostics
                .iter()
                .any(|d| d.severity == Severity::Error),
            "{accepted}: {:?}",
            analysed.diagnostics
        );
        let rejected = source(illegal);
        let analysed = analyse_module(&rejected, ModuleInputs::default());
        let diagnostic = analysed
            .diagnostics
            .iter()
            .find(|d| d.severity == Severity::Error && d.message.contains(message))
            .unwrap_or_else(|| panic!("{rejected}: {:?}", analysed.diagnostics));
        let offending = &rejected[diagnostic.span.start..diagnostic.span.end];
        assert!(
            illegal.contains(offending) && !offending.is_empty(),
            "{illegal}: {diagnostic:?}"
        );
        if illegal.contains("true") {
            assert_eq!(offending, "true");
        } else {
            assert_eq!(offending, illegal);
        }
    }
}

#[test]
fn nested_alias_and_rest_bindings_keep_their_types_in_guards_and_bodies() {
    let source = "type Label = string\nenum Entry { Data { label: Label, values: Array<(number, Label)> }, Empty, }\nfn inspect(value: Entry): number { match value { Data { label: title, values: [(count, text), ..remaining] } when count > 0 -> { const _title: Label = title const _text: Label = text const _remaining: Array<(number, Label)> = remaining count }, _ -> 0 } }";
    let analysed = analyse_module(source, ModuleInputs::default());
    assert!(
        !analysed
            .diagnostics
            .iter()
            .any(|d| d.severity == Severity::Error),
        "{:?}",
        analysed.diagnostics
    );
    for (name, expected) in [
        ("count", "number"),
        ("title", "Label"),
        ("text", "Label"),
        ("remaining", "Array<(number, Label)>"),
    ] {
        assert_eq!(
            analysed.name_types.get(name).map(String::as_str),
            Some(expected),
            "{name}"
        );
    }
}

#[test]
fn guard_checks_the_bound_type_and_requires_boolean() {
    for (guard, legal) in [("count > 0", true), ("count", false)] {
        let source = format!(
            "fn inspect(xs: Array<number>) {{ match xs {{ [count, .._] when {guard} -> count, _ -> 0 }} }}"
        );
        let analysed = analyse_module(&source, ModuleInputs::default());
        let errors: Vec<_> = analysed
            .diagnostics
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .collect();
        if legal {
            assert!(errors.is_empty(), "{errors:?}");
        } else {
            let diagnostic = errors
                .iter()
                .find(|d| d.message.contains("match guard must be boolean"))
                .expect("guard error");
            assert_eq!(&source[diagnostic.span.start..diagnostic.span.end], guard);
        }
    }
}
