use tangi_core::{
    analyse::{ModuleInputs, analyse_module},
    diagnostic::Severity,
    parser::{Parser, ast::ItemKind},
};

fn errors(source: &str) -> Vec<String> {
    analyse_module(source, ModuleInputs::default())
        .diagnostics
        .into_iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .map(|diagnostic| diagnostic.message)
        .collect()
}

#[test]
fn forwarding_overloads_cannot_change_a_shared_calls_named_positions() {
    let source = r#"
fn pick(flag: true, left: string, right: string): string;
fn pick(flag: false, right: string, left: string): string;
fn pick(flag, first, second) { if flag { first } else { second } }
fn wrap(flag: true): string;
fn wrap(flag: false): string;
fn wrap(flag) { pick(flag, left: "L", right: "R") }
"#;
    let messages = errors(source);
    assert!(
        messages
            .iter()
            .any(|m| m.contains("ambiguous named overload argument positions")),
        "{messages:?}"
    );
    let stable = source.replace(
        "false, right: string, left: string",
        "false, left: string, right: string",
    );
    assert!(errors(&stable).is_empty(), "{:?}", errors(&stable));
}

#[test]
fn ordinary_receiver_does_not_inherit_free_overload_contracts() {
    let messages = errors(
        r#"
struct Box { value: number }
impl Box { fn read(self): number { self.value } }
fn read(value: true): number;
fn read(value: false): number;
fn read(value) { if value { 1 } else { 0 } }
fn inspect(box: Box): number { box.read() }
"#,
    );
    assert!(messages.is_empty(), "{messages:?}");
}

#[test]
fn written_signatures_are_grouped_without_exposing_a_second_body() {
    let source = "export fn choose(value: true): number;\nexport fn choose(value: false): string;\nexport fn choose(value) { match value { true -> 1, false -> \"no\" } }";
    let program = Parser::new(source).parse_program().unwrap();
    let [item] = program.items.as_slice() else {
        panic!("expected one callable declaration")
    };
    let ItemKind::Function(function) = &item.kind else {
        panic!("expected a function")
    };
    assert_eq!(function.overload_signatures.len(), 2);
    assert!(
        function
            .overload_signatures
            .iter()
            .all(|signature| signature.signature_only)
    );
    assert!(!function.signature_only);
    assert!(errors(source).is_empty());
}

#[test]
fn r1_control_rejects_uncorrelated_identity_even_when_the_return_union_matches() {
    let source = "fn swap(value: string): number;\nfn swap(value: number): string;\nfn swap(value) { value }";
    assert!(
        !errors(source).is_empty(),
        "a broad union check must not prove each written result"
    );
}

#[test]
fn correlated_match_and_ordinary_conditions_check_each_written_result() {
    for body in [
        "match kind { \"text\" -> value.length, \"count\" -> value + 1 }",
        "if kind == \"text\" { value.length } else { value + 1 }",
    ] {
        let source = format!(
            "fn size(kind: \"text\", value: string): number;\nfn size(kind: \"count\", value: number): number;\nfn size(kind, value) {{ {body} }}\nconst a: number = size(\"text\", \"hello\")\nconst b: number = size(value: 3, kind: \"count\")"
        );
        assert!(errors(&source).is_empty(), "{:?}", errors(&source));
        let invalid = format!("{source}\nconst wrong = size(\"text\", 3)");
        assert!(!errors(&invalid).is_empty());
    }
}

#[test]
fn finite_union_calls_require_every_argument_tuple_to_be_covered() {
    let declarations = "fn convert(value: string): number;\nfn convert(value: number): string;\nfn convert(value) { if value is string { value.length } else { \"number\" } }";
    let valid = format!(
        "{declarations}\nfn use(value: string | number): number | string {{ convert(value) }}"
    );
    assert!(errors(&valid).is_empty(), "{:?}", errors(&valid));
    let invalid = format!("{declarations}\nfn use(value: string | boolean) {{ convert(value) }}");
    assert!(!errors(&invalid).is_empty());
}

#[test]
fn declaration_boundaries_and_legacy_attributes_are_rejected() {
    for source in [
        "fn missing(value: string): number;",
        "export fn mixed(value: string): number; fn mixed(value) { 1 }",
        "fn separated(value: string): number; const interruption = 1; fn separated(value) { 1 }",
        "#[overload]\nfn old(value: boolean) { match value { true -> 1, false -> 2 } }",
        "fn duplicate(value: string): number; fn duplicate(other: string): number; fn duplicate(value) { 1 }",
    ] {
        assert!(
            !errors(source).is_empty(),
            "accepted invalid overload source: {source}"
        );
    }
}

#[test]
fn written_signatures_preserve_selected_contracts_for_editors() {
    let checked = analyse_module(
        "fn choose(value: true): number; fn choose(value: false): string; fn choose(value) { match value { true -> 1, false -> \"no\" } }\nconst answer: number = choose(true)",
        ModuleInputs::default(),
    );
    let calls = &checked.program.resolution.overload_calls;
    let selected = calls
        .values()
        .flat_map(|call| &call.candidates)
        .find(|candidate| candidate.selected)
        .expect("selected public contract");
    assert!(
        selected.signature.contains("value: true"),
        "{}",
        selected.signature
    );
    assert!(selected.rejection.is_none());
}

#[test]
fn a_partial_literal_pattern_does_not_cover_the_entire_written_union() {
    let source = r#"
fn choose(value: "first" | "second"): number;
fn choose(value) { match value { "first" -> 1 } }
"#;
    assert!(
        !errors(source).is_empty(),
        "a possible arm is not an exhaustive arm"
    );
}

#[test]
fn callback_values_keep_public_signatures_through_aliases_returns_and_annotations() {
    let source = r#"
fn convert(value: string): number;
fn convert(value: number): string;
fn convert(value) { if value is string { value.length } else { "number" } }
fn apply(operation: (string) -> number): number { operation("hello") }
const selected: (string) -> number = convert
const answer: number = apply(convert)
const alias = convert
const text: string = alias(2)
fn forward() { convert }
const count: number = forward()("hello")
type Reader = ((string) -> number) & ((number) -> string)
const reader: Reader = convert
const length: number = reader("hello")
"#;
    let diagnostics = errors(source);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    for rejected in [
        "\nconst wrong: (string) -> string = convert",
        "\nconst wrong = selected(2)",
        "\nconst wrong = alias(true)",
        "\nconst wrong: string = forward()(\"hello\")",
    ] {
        assert!(
            !errors(&format!("{source}{rejected}")).is_empty(),
            "{rejected}"
        );
    }
}

#[test]
fn failed_contextual_callback_candidates_do_not_poison_a_later_valid_contract() {
    let source = r#"
fn accept(operation: (number) -> number): number;
fn accept(operation: (string) -> number): number;
fn accept(operation) { 1 }
const selected: number = accept((value) => value.length)
"#;
    let diagnostics = errors(source);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn repeated_trait_signatures_check_implementations_and_select_generic_bound_calls() {
    let source = r#"
trait Reader {
    fn read(self, value: true): number;
    fn read(self, value: false): string;
}
struct Store {}
impl Reader for Store {
    fn read(self, value: true): number;
    fn read(self, value: false): string;
    fn read(self, value) { match value { true -> 1, false -> "no" } }
}
fn through<R: Reader>(reader: R): number { reader |> read(true) }
fn direct(reader: Store): string { reader |> read(false) }
"#;
    let diagnostics = errors(source);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let missing = source.replace("    fn read(self, value: false): string;\n    fn read(self, value) { match value { true -> 1, false -> \"no\" } }",
        "    fn read(self, value: false): number;\n    fn read(self, value) { 1 }");
    assert!(
        !errors(&missing).is_empty(),
        "every declaration-only trait contract must be implemented"
    );
}

#[cfg(feature = "native")]
#[test]
fn overload_values_trait_factories_and_class_methods_validate_as_generated_typescript() {
    let root = tempfile::tempdir().unwrap();
    let source = r#"
export fn convert(value: string): number;
export fn convert(value: number): string;
export fn convert(value) { if value is string { value.length } else { "number" } }
export const alias = convert
export fn forward() { convert }
trait Reader {
    fn read(self, value: true): number;
    fn read(self, value: false): string;
}
export struct Store {}
impl Reader for Store {
    fn read(self, value: true): number;
    fn read(self, value: false): string;
    fn read(self, value) { match value { true -> 1, false -> "no" } }
}
#[class]
export struct Selector {}
impl Selector {
    export fn pick(self, value: true): number;
    export fn pick(self, value: false): string;
    export fn pick(self, value) { match value { true -> 1, false -> "no" } }
}
export fn useReader(reader: Store): number { reader |> read(true) }
export fn useSelector(selector: Selector): string { selector.pick(false) }
"#;
    let output = tangi_core::build::PackageCompiler::new(root.path().to_owned())
        .in_revision()
        .compile_file(&root.path().join("overloads.tg"), source.into());
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
}
