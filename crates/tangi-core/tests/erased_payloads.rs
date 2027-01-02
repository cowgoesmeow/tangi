use tangi_core::{checker::Checker, diagnostic::Severity, parser::Parser};

fn assert_checked(source: &str, collision: bool) {
    let program = Parser::new(source).parse_program().expect(source);
    let diagnostics = Checker::new().check(&program);
    if collision {
        assert!(
            diagnostics.iter().any(|diagnostic| {
                diagnostic.severity == Severity::Error
                    && diagnostic
                        .message
                        .contains("cannot distinguish a present value from absence")
            }),
            "accepted ambiguous representation: {source}\n{diagnostics:?}"
        );
    } else {
        assert!(
            diagnostics
                .iter()
                .all(|diagnostic| diagnostic.severity != Severity::Error),
            "rejected distinct representation: {source}\n{diagnostics:?}"
        );
    }
}

#[test]
fn branch_aliases_distinguish_absent_constructor_slots_from_unknown_values() {
    assert_checked(
        r#"
fn choose(flag: boolean) {
    const ready = Ok(1)
    const failure = Err("bad")
    if flag { ready } else { failure }
}
export fn run(): Result<number, string> { choose(true) }
"#,
        false,
    );
    assert_checked(
        r#"
fn bad(x: unknown, flag: boolean): Option<null> {
    const ready = Ok(x)
    const result = if flag { ready } else { Ok(null) }
    match result { Ok(value) -> Some(value), Err(_) -> None }
}
"#,
        true,
    );
}

#[test]
fn branch_array_elements_retain_unknown_even_beside_null() {
    for value in [
        "if flag { x } else { [null] }",
        "if flag { [null] } else { x }",
        "match flag { true -> x, false -> [null] }",
    ] {
        assert_checked(
            &format!(
                "fn bad(x: Array<unknown>, flag: boolean): Option<null> {{
    const xs = {value}
    xs[0]
}}"
            ),
            true,
        );
    }
}

#[test]
fn unknown_branches_cannot_be_erased_to_present_null() {
    for value in [
        "if flag { x } else { null }",
        "if flag { null } else { x }",
        "match flag { true -> x, false -> null }",
    ] {
        assert_checked(
            &format!("fn bad(x: unknown, flag: boolean): Option<null> {{ Some({value}) }}"),
            true,
        );
    }
}

#[test]
fn generic_union_annotations_validate_specialized_erased_fields() {
    for (field, argument) in [
        ("Settable<T>", "null"),
        ("Settable<T>", "number | null"),
        ("Option<T>", "()"),
        ("Option<T>", "Option<number>"),
        ("Array<{ value: Settable<T> }>", "null"),
        ("() -> Option<T>", "()"),
    ] {
        assert_checked(
            &format!(
                "enum Patch<T> {{ Change({field}), Skip, }}\nexport fn pass(x: Patch<{argument}>): Patch<{argument}> {{ x }}"
            ),
            true,
        );
    }
}

#[test]
fn specialization_follows_nested_generic_aliases_and_unions() {
    for argument in ["null", "number | null"] {
        assert_checked(
            &format!(
                "type Payload<T> = Settable<T>\nenum Inner<T> {{ Change(Payload<T>), Skip, }}\nenum Outer<T> {{ Wrap(Inner<T>), Empty, }}\nexport fn pass(x: Outer<{argument}>): Outer<{argument}> {{ x }}"
            ),
            true,
        );
    }
    assert_checked(
        "enum Node<T> { Next(Node<T>), Leaf(Settable<T>), }\nexport fn pass(x: Node<null>): Node<null> { x }",
        true,
    );
}

#[test]
fn safe_generic_union_specializations_remain_valid() {
    for (field, argument) in [
        ("Settable<T>", "number"),
        ("Option<T>", "null"),
        ("Option<T>", "number | null"),
        ("Settable<{ value: T }>", "null"),
        ("Option<{ value: T }>", "()"),
    ] {
        assert_checked(
            &format!(
                "enum Patch<T> {{ Change({field}), Skip, }}\nexport fn pass(x: Patch<{argument}>): Patch<{argument}> {{ x }}"
            ),
            false,
        );
    }
    assert_checked(
        "enum Node<T> { Next(Node<T>), Leaf(Option<T>), }\nexport fn pass(x: Node<null>): Node<null> { x }",
        false,
    );
}

#[test]
fn opaque_alias_representations_cannot_hide_erased_collisions() {
    for (base, wrapper) in [
        ("null", "Settable"),
        ("number | null", "Settable"),
        ("()", "Option"),
        ("Option<number>", "Option"),
        ("Settable<number>", "Option"),
    ] {
        assert_checked(
            &format!(
                "#[opaque] brand Hidden = {base}\nexport fn pass(x: {wrapper}<Hidden>): {wrapper}<Hidden> {{ x }}"
            ),
            true,
        );
    }
    assert_checked(
        "#[opaque] brand Empty = null\nconst empty: Empty = Empty(null)\nexport const bad = Value(empty)",
        true,
    );
    assert_checked(
        "#[opaque] brand Missing = ()\nconst missing: Missing = ()\nexport const bad = Some(missing)",
        true,
    );
    assert_checked(
        "#[opaque] brand Hidden<T> = T\nexport fn pass(x: Settable<Hidden<null>>): Settable<Hidden<null>> { x }",
        true,
    );
    assert_checked(
        "#[opaque] brand Hidden<T> = T\nexport fn pass(x: Option<Hidden<()>>): Option<Hidden<()>> { x }",
        true,
    );
    assert_checked(
        "#[opaque] brand Empty = null\n#[opaque] brand Hidden = Empty\nenum Patch<T> { Change(Settable<T>), Skip, }\nexport fn pass(x: Patch<Hidden>): Patch<Hidden> { x }",
        true,
    );
}

#[test]
fn opaque_aliases_preserve_safe_erased_payloads() {
    for (base, wrapper) in [
        ("null", "Option"),
        ("number | null", "Option"),
        ("number", "Settable"),
        ("{ value: null }", "Settable"),
        ("{ value: () }", "Option"),
    ] {
        assert_checked(
            &format!(
                "#[opaque] brand Hidden = {base}\nexport fn pass(x: {wrapper}<Hidden>): {wrapper}<Hidden> {{ x }}"
            ),
            false,
        );
    }
    assert_checked(
        "#[opaque] brand Hidden<T> = T\nexport fn pass(x: Option<Hidden<null>>): Option<Hidden<null>> { x }",
        false,
    );
    assert_checked(
        "#[opaque] struct Hidden<T> { value: T }\nexport fn pass(x: Settable<Hidden<null>>): Settable<Hidden<null>> { x }",
        false,
    );
    assert_checked(
        "#[opaque] brand Empty = null\nconst empty: Empty = Empty(null)\nexport const present = Some(empty)",
        false,
    );
}

#[test]
fn generic_erasure_requires_a_proven_distinct_representation() {
    for wrapper in ["Option", "Settable"] {
        assert_checked(
            &format!(
                "enum Patch<T> {{ Change({wrapper}<T>), Skip, }}\nexport fn pass<T>(x: Patch<T>): Patch<T> {{ x }}"
            ),
            true,
        );
        assert_checked(
            &format!(
                "enum Patch<T> {{ Change({wrapper}<Array<T>>), Skip, }}\nexport fn pass<T>(x: Patch<T>): Patch<T> {{ x }}"
            ),
            false,
        );
    }
}

#[test]
fn opaque_generic_alias_applications_validate_their_erased_fields() {
    for (wrapper, argument, collision) in [
        ("Settable", "null", true),
        ("Settable", "number", false),
        ("Option", "()", true),
        ("Option", "null", false),
    ] {
        assert_checked(
            &format!(
                "#[opaque] brand Hidden<T> = {wrapper}<T>\nexport fn pass(x: Hidden<{argument}>): Hidden<{argument}> {{ x }}"
            ),
            collision,
        );
    }
}

#[test]
fn repeated_alias_applications_are_not_recursive_back_edges() {
    for (wrapper, argument, collision) in [
        ("Settable", "null", true),
        ("Settable", "number", false),
        ("Option", "()", true),
        ("Option", "null", false),
    ] {
        assert_checked(
            &format!(
                "#[opaque] brand Hidden<T> = T\nexport fn pass(x: {wrapper}<Hidden<Hidden<{argument}>>>): {wrapper}<Hidden<Hidden<{argument}>>> {{ x }}"
            ),
            collision,
        );
        assert_checked(
            &format!(
                "#[opaque] brand Hidden<T> = T\nenum Patch<T> {{ Change({wrapper}<T>), Skip, }}\nexport fn pass(x: Patch<Hidden<Hidden<{argument}>>>): Patch<Hidden<Hidden<{argument}>>> {{ x }}"
            ),
            collision,
        );
    }
    assert_checked(
        "enum Node<T> { Leaf(Option<T>), Next(Node<Option<T>>), }\nexport fn pass(x: Node<number>): Node<number> { x }",
        true,
    );
}

#[test]
fn readonly_wrappers_cannot_hide_ambiguous_absence() {
    for payload in [
        "Readonly<Option<number>>",
        "Readonly<unknown>",
        "Readonly<()>",
    ] {
        assert_checked(
            &format!("export fn pass(value: Option<{payload}>): Option<{payload}> {{ value }}"),
            true,
        );
    }
    assert_checked(
        "export fn pass(value: Option<Readonly<{ value: unknown }>>): Option<Readonly<{ value: unknown }>> { value }",
        false,
    );
}

#[test]
fn generic_absence_proofs_follow_structural_constraints() {
    assert_checked(
        "export fn keep<T: string>(value: T): Option<T> { Some(value) }",
        false,
    );
    assert_checked(
        "type Patch<P> = { path: Option<P | null> }\nexport fn patch<P: string>(value: P | null): Patch<P> { { path: Some(value) } }",
        false,
    );
    assert_checked(
        "export fn keep<T: { id: string }>(value: T): Option<T> { Some(value) }",
        false,
    );
    assert_checked(
        "export fn keep<T: unknown>(value: T): Option<T> { Some(value) }",
        true,
    );
    assert_checked(
        "export fn keep<T: Option<string>>(value: T): Option<T> { Some(value) }",
        true,
    );
    assert_checked(
        "export fn keep<T: string | null>(value: T): Option<T> { Some(value) }",
        false,
    );
    assert_checked(
        "export fn keep<T: string | null>(value: T): Settable<T> { Set(value) }",
        true,
    );
}

#[test]
fn inferred_union_constructors_validate_every_specialized_variant() {
    for (wrapper, value, collision) in [
        ("Settable", "null", true),
        ("Settable", "1", false),
        ("Option", "()", true),
        ("Option", "null", false),
        ("Settable", "{ value: null }", false),
    ] {
        assert_checked(
            &format!(
                "enum Patch<T> {{ Raw(T), Change({wrapper}<T>), }}\nexport const inferred = Raw({value})"
            ),
            collision,
        );
    }
    assert_checked(
        "#[opaque] brand Empty = null\nconst empty: Empty = Empty(null)\nenum Patch<T> { Raw(T), Change(Settable<T>), }\nexport const inferred = Raw(empty)",
        true,
    );
}

#[test]
fn expanding_recursive_generics_without_erased_fields_remain_valid() {
    for source in [
        "enum Node<T> { Leaf(T), Next(Node<Array<T>>), }\nexport fn pass(x: Node<number>): Node<number> { x }",
        "enum Node<T> { Leaf(T), Next(Node<(T, T)>), }\nexport fn pass(x: Node<number>): Node<number> { x }",
        "enum Node<T> { Leaf(T), Next(Node<Array<T>>), }\nexport const inferred = Leaf(1)",
        "enum Left<T> { End(T), ToRight(Right<Array<T>>), }\nenum Right<T> { Back(Left<Array<T>>), }\nexport fn pass(x: Left<number>): Left<number> { x }",
        "enum Node<T> { Leaf(T), Next(Node<Array<T>>), }\nenum Wrapped<T> { Tree(Node<T>), Extra(Option<T>), }\nexport fn pass(x: Wrapped<number>): Wrapped<number> { x }",
    ] {
        assert_checked(source, false);
    }
}

#[test]
fn recursive_erasure_validation_tracks_representation_not_argument_growth() {
    for source in [
        "enum Node<T> { Leaf(Option<number>), Next(Node<Array<T>>), }\nexport fn pass(x: Node<number>): Node<number> { x }",
        "enum Node<T> { Leaf(Option<number>), Next(Node<(T, T)>), }\nexport fn pass(x: Node<number>): Node<number> { x }",
        "enum Node<T> { Leaf(Option<number>), Next(Node<Array<T>>), }\nexport fn pass<T>(x: Node<T>): Node<T> { x }",
        "enum Node<T> { Leaf(Option<T>), Next(Node<Array<T>>), }\nexport fn pass(x: Node<null>): Node<null> { x }",
        "enum Node<A, B> { Leaf(Option<A>), Next(Node<A, Array<B>>), }\nexport fn pass(x: Node<number, null>): Node<number, null> { x }",
        "#[opaque] struct Hidden<T> { value: T }\nenum Node<T> { Leaf(Settable<Hidden<T>>), Next(Node<Array<T>>), }\nexport fn pass(x: Node<number>): Node<number> { x }",
    ] {
        assert_checked(source, false);
    }
    for source in [
        "enum Node<T> { Constant(Option<number>), Next(Node<Option<T>>), Leaf(Option<T>), }\nexport fn pass(x: Node<number>): Node<number> { x }",
        "enum Node<A, B> { Leaf(Settable<A>), Next(Node<B, A>), }\nexport fn pass(x: Node<number, null>): Node<number, null> { x }",
        "enum Node<T> { Leaf(Settable<T>), Next(Node<number | null>), }\nexport fn pass(x: Node<number>): Node<number> { x }",
    ] {
        assert_checked(source, true);
    }
}
