use super::*;

fn errors(source: &str) -> Vec<Diagnostic> {
    let program = Parser::new(source).parse_program().unwrap();
    Checker::new()
        .check(&program)
        .into_iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .collect()
}

#[test]
fn loop_exits_join_and_target_the_nearest_loop() {
    let source = r#"
export fn choose(flag: boolean): number {
    loop {
        while flag { break }
        for item in [1, 2] { if item == 1 { continue } else { break } }
        if flag { break 1 } else { break 2 }
    }
}
export fn unit(): () { loop { break } }
export fn forever(): never { loop { continue } }
export fn unreachableExit(): never { loop { continue
    break 1 } }
"#;
    let diagnostics = errors(source);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn invalid_loop_control_has_source_diagnostics() {
    for (source, message) in [
        ("break", "enclosing loop"),
        ("continue", "enclosing loop"),
        ("while true { break 1 }", "only `loop`"),
        ("for item in [1] { break item }", "only `loop`"),
        ("while 1 { break }", "while condition must be boolean"),
        ("loop { collect { break 1 }\n break }", "collect boundary"),
        ("while true { collect { continue } }", "collect boundary"),
        ("loop { while true { break 1 } }", "only `loop`"),
        (
            "loop { const callback = () => { break }\n break }",
            "enclosing loop",
        ),
        (
            "loop { fn callback(): () { continue }\n break }",
            "enclosing loop",
        ),
    ] {
        let diagnostics = errors(source);
        assert!(
            diagnostics.iter().any(|d| d.message.contains(message)),
            "{source}: {diagnostics:?}"
        );
    }
}

#[test]
fn incompatible_value_exits_and_contextual_results_are_rejected() {
    for source in [
        "export fn choose(flag: boolean): number { loop { if flag { break 1 } else { break \"wrong\" } } }",
        "export fn choose(flag: boolean): number { loop { if flag { break 1 } else { break } } }",
        "export fn wrong(): string { loop { break 1 } }",
    ] {
        assert!(!errors(source).is_empty(), "accepted {source}");
    }
}
#[test]
fn collect_can_own_inner_loops_without_exposing_outer_loops() {
    let source =
        "export fn value(): Result<number, Array<string>> { collect { loop { break 7 } } }";
    let diagnostics = errors(source);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn loop_break_payload_uses_the_contextual_variant_type() {
    let source = "export fn found(): Option<number> { loop { break None } }";
    let inferred = "export fn found(flag: boolean): Option<number> { const value = loop { if flag { break None } else { break Some(1) } }\n value }";
    let diagnostics = errors(inferred);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let diagnostics = errors(source);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn bare_break_ends_at_a_newline() {
    let program = Parser::new("loop { break\n42 }").parse_program().unwrap();
    let ItemKind::Expr(expr) = &program.items[0].kind else {
        panic!("loop expression")
    };
    let ExprKind::Loop { body } = &expr.kind else {
        panic!("loop")
    };
    let ExprKind::Block(items) = &body.kind else {
        panic!("body")
    };
    assert!(matches!(
        &items[0].kind,
        ItemKind::Expr(Expr {
            kind: ExprKind::Break(None),
            ..
        })
    ));
    assert_eq!(items.len(), 2);
}

#[test]
fn value_breaks_preserve_bare_token_operands() {
    for (operand, expected) in [
        ("9", ExprKind::Number("9".to_owned())),
        ("\"kept\"", ExprKind::String("kept".to_owned())),
        ("true", ExprKind::Bool(true)),
        ("null", ExprKind::Null),
        ("payload", ExprKind::Identifier("payload".to_owned())),
    ] {
        let source = format!("loop {{ break {operand} }}");
        let program = Parser::new(&source).parse_program().unwrap();
        let ItemKind::Expr(expr) = &program.items[0].kind else {
            panic!("loop expression");
        };
        let ExprKind::Loop { body } = &expr.kind else {
            panic!("loop");
        };
        let ExprKind::Block(items) = &body.kind else {
            panic!("loop body");
        };
        let ItemKind::Expr(Expr {
            kind: ExprKind::Break(Some(value)),
            ..
        }) = &items[0].kind
        else {
            panic!("missing break payload: {operand}");
        };
        assert_eq!(value.kind, expected);
    }
}
