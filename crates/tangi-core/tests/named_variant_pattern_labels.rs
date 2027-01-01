use tangi_core::{checker::Checker, parser::Parser};

#[test]
fn named_variant_labels_are_checked_before_binding_values() {
    for (pattern, expected) in [
        (
            "Ready { availble: count, label: text }",
            Some("unknown field `availble`"),
        ),
        (
            "Ready { available: count, available: other }",
            Some("duplicate field `available`"),
        ),
        ("Ready { label: text, available: count }", None),
    ] {
        let source = format!(
            "enum State {{ Ready {{ available: number, label: string }}, Empty, }}\ntype Alias = State\nexport fn f(x: Alias): number {{ match x {{ {pattern} -> 1, Empty -> 0 }} }}"
        );
        let program = Parser::new(&source).parse_program().expect("valid syntax");
        let diagnostics = Checker::new().check(&program);
        if let Some(expected) = expected {
            let diagnostic = diagnostics
                .iter()
                .find(|d| d.message.contains(expected))
                .expect("label diagnostic");
            if pattern.contains("availble") {
                assert!(
                    diagnostic
                        .help
                        .as_deref()
                        .is_some_and(|h| h.contains("available")),
                    "{diagnostic:?}"
                );
            }
        } else {
            assert!(diagnostics.is_empty(), "{diagnostics:?}");
        }
    }
}
