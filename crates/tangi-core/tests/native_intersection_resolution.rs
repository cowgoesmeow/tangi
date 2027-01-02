use tangi_core::{checker::Checker, diagnostic::Severity, parser::Parser};

fn errors(source: &str) -> Vec<String> {
    let program = Parser::new(source).parse_program().expect(source);
    Checker::new()
        .check(&program)
        .into_iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .map(|diagnostic| diagnostic.message)
        .collect()
}

#[test]
fn compatible_intersections_keep_the_stricter_requirement_in_either_order() {
    for requirements in ["Wide & Narrow", "Narrow & Wide"] {
        let source = format!(
            "type Wide = {{ state: string }}\ntype Narrow = {{ state: \"accepted\" }}\ntype Joined = {requirements}\nexport fn state(value: Joined): \"accepted\" {{ value.state }}"
        );
        let diagnostics = errors(&source);
        assert!(diagnostics.is_empty(), "{source}: {diagnostics:?}");
    }
}

#[test]
fn contradictory_required_intersection_fields_are_diagnostic() {
    let source = "type Left = { id: string }\ntype Right = { id: number }\ntype Joined = Left & Right\nexport fn pass(value: Joined): Joined { value }";
    assert!(
        errors(source)
            .iter()
            .any(|message| message
                .contains("contradictory intersection requirements for field `id`"))
    );
}

#[test]
fn nested_intersections_combine_requirements_without_losing_members() {
    let source = "type Left = { data: { id: string } }\ntype Right = { data: { completed: boolean } }\ntype Joined = Left & Right\nexport fn id(value: Joined): string { value.data.id }\nexport fn completed(value: Joined): boolean { value.data.completed }";
    let diagnostics = errors(source);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn r1_control_alias_literal_union_remains_comparable() {
    let source = "type State = \"accepted\" | \"rejected\"\ntype Result = { state: State }\nexport fn accepted(value: Result): boolean { value.state == \"accepted\" }";
    let diagnostics = errors(source);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn generic_intersection_aliases_wait_for_actual_arguments() {
    let declarations = "type Template<T> = { id: T } & { id: string }\n";
    let valid =
        format!("{declarations}export fn id(value: Template<string>): string {{ value.id }}");
    let diagnostics = errors(&valid);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let invalid =
        format!("{declarations}export fn id(value: Template<number>): number {{ value.id }}");
    assert!(
        errors(&invalid)
            .iter()
            .any(|message| message.contains("contradictory intersection requirements"))
    );
}

#[test]
fn intersection_requirements_share_union_members_and_required_presence() {
    for (left, right, result) in [
        ("Option<string>", "string", "string"),
        ("string", "Option<string>", "string"),
        ("Option<string>", "Option<number>", "Option<never>"),
        ("string | null", "number | null", "null"),
        ("unknown", "string", "string"),
    ] {
        let source = format!(
            "type Left = {{ id: {left} }}\ntype Right = {{ id: {right} }}\ntype Joined = Left & Right\nexport fn id(value: Joined): {result} {{ value.id }}"
        );
        let diagnostics = errors(&source);
        assert!(diagnostics.is_empty(), "{source}\n{diagnostics:?}");
    }
}

#[test]
fn intersection_readonly_requirements_cannot_be_erased_by_operand_order() {
    for joined in ["Readonly<Left> & Right", "Right & Readonly<Left>"] {
        let source = format!(
            "type Left = {{ id: string }}\ntype Right = {{ completed: boolean }}\ntype Joined = {joined}\nexport fn change(value: Joined) {{ value.id = \"changed\" }}"
        );
        assert!(
            errors(&source)
                .iter()
                .any(|message| message.to_lowercase().contains("readonly")),
            "{source}"
        );
    }
}

#[test]
fn named_record_union_intersections_retain_common_requirements() {
    let declarations = r#"
type Choice = { kind: "text", text: string } | { kind: "count", count: number }
type Envelope = Choice & { trace: Option<string> }
type Forwarded = Envelope
"#;
    let source = format!(
        "{declarations}\nexport fn trace(value: Forwarded): Option<string> {{ value.trace }}"
    );
    let diagnostics = errors(&source);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let invalid =
        format!("{declarations}\nexport const invalid: Forwarded = {{ kind: \"text\", text: 3 }}");
    assert!(
        !errors(&invalid).is_empty(),
        "union intersection erased a branch requirement"
    );
}

#[test]
fn named_literal_union_aliases_are_transparent_in_comparisons_and_calls() {
    let source = r#"
type State = "open" | "closed"
type Forwarded = State
type Entry = { state: Forwarded }
fn identity(value: State): Forwarded { value }
export fn open(value: Entry): boolean { identity(value.state) == "open" }
"#;
    let diagnostics = errors(source);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn nested_typeof_alias_utilities_wait_for_checked_values() {
    let declarations = r#"
const catalog = readonly [{ key: "first", order: 1 }, { key: "second", order: 2 }]
type Entries = typeof catalog
type Entry = Type.Element<Entries>
type Key = Entry["key"]
"#;
    let source = format!(
        "{declarations}\nexport fn key(value: Key): Key {{ value }}\nexport const selected: Key = \"first\""
    );
    let diagnostics = errors(&source);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let invalid = format!("{declarations}\nexport const selected: Key = \"missing\"");
    assert!(
        !errors(&invalid).is_empty(),
        "typeof alias lost its exact literal keys"
    );
}

#[test]
fn grouped_native_struct_unions_distribute_common_record_requirements() {
    let declarations = r#"
struct Label { label: string }
struct Count { count: number }
type Grouped = (Label | Count) & { enabled: boolean }
"#;
    let valid = format!(
        r#"{declarations}
export fn enabled(value: Grouped): boolean {{ value.enabled }}
export fn label(value: Label): Grouped {{ {{ ...value, enabled: true }} }}
export fn count(value: Count): Grouped {{ {{ ...value, enabled: false }} }}
"#
    );
    let diagnostics = errors(&valid);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let invalid =
        format!("{declarations}\nexport fn incomplete(value: Label): Grouped {{ value }}");
    assert!(
        !errors(&invalid).is_empty(),
        "distribution must retain the common required field"
    );
}

#[test]
fn nested_native_aliases_shadow_builtin_generic_type_names() {
    for name in ["Result", "Option"] {
        let declarations = format!(
            "type {name}<T> = {{ state: T }}\nstruct Envelope {{ value: {name}<string> }}\n"
        );
        let valid = format!(
            "{declarations}export fn state(envelope: Envelope): string {{ envelope.value.state }}"
        );
        let diagnostics = errors(&valid);
        assert!(diagnostics.is_empty(), "{valid}\n{diagnostics:?}");
        let invalid = format!(
            "{declarations}export fn wrong(envelope: Envelope): number {{ envelope.value.state }}"
        );
        assert!(
            !errors(&invalid).is_empty(),
            "native alias payload must not become an unknown builtin payload"
        );
    }
    let builtin = "export fn value(result: Result<string, string>): string { match result { Ok(value) -> value, Err(_) -> \"\" } }";
    let diagnostics = errors(builtin);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn generic_alias_erasure_checks_actual_substitutions_not_free_parameters() {
    let template = "type Payload<T> = { value: Option<T | null> }\n";
    let diagnostics = errors(template);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    for application in [
        "export fn identity<T>(value: Payload<T>): Payload<T> { value }",
        "export fn identity(value: Payload<()>): Payload<()> { value }",
    ] {
        let diagnostics = errors(&format!("{template}{application}"));
        assert!(
            diagnostics
                .iter()
                .any(|message| message.contains("cannot distinguish a present value from absence")),
            "accepted an unconstrained or undefined-bearing application: {diagnostics:?}"
        );
    }
    let diagnostics = errors("type Unsafe<T> = { value: Option<T | ()> }");
    assert!(
        diagnostics
            .iter()
            .any(|message| message.contains("cannot distinguish a present value from absence")),
        "an intrinsically ambiguous payload must fail even before application"
    );
}
