use tangi_core::{
    analyse::{ModuleInputs, analyse_module},
    checker::return_fix_semantics,
    diagnostic::Severity,
    lint, suggestions,
};

fn analyse(source: &str) -> tangi_core::analyse::AnalysedModule {
    analyse_module(source, ModuleInputs::default())
}

fn correction(source: &str) -> suggestions::Suggestion {
    let checked = analyse(source);
    assert!(
        !checked
            .diagnostics
            .iter()
            .any(|d| d.severity == Severity::Error),
        "{:?}",
        checked.diagnostics
    );
    let diagnostic = checked
        .diagnostics
        .iter()
        .find(|d| d.code.as_deref() == Some("W012"))
        .expect("public return warning");
    let message = format!(
        "{}\nhelp: {}",
        diagnostic.message,
        diagnostic.help.as_deref().unwrap()
    );
    suggestions::suggest(source, diagnostic.span, &message, &[]).unwrap()
}

#[test]
fn public_return_edit_preserves_checked_calls_and_is_idempotent() {
    let source = "// λ keep\nexport fn increment(value: number /*keep*/ ) { value + 1 }\nconst result = increment(2)\n";
    let suggestion = correction(source);
    let fixed = suggestions::apply(source, &[suggestion.edit.unwrap()]).unwrap();
    assert_eq!(fixed, source.replace("/*keep*/ )", "/*keep*/ ): number"));
    let before = analyse(source);
    let after = analyse(&fixed);
    assert_eq!(
        return_fix_semantics(&before.program),
        return_fix_semantics(&after.program)
    );
    assert!(
        !after
            .diagnostics
            .iter()
            .any(|d| d.code.as_deref() == Some("W012"))
    );
}

#[test]
fn async_payload_and_lexically_bound_generic_types_are_written_in_tangi_syntax() {
    for (source, expected) in [
        (
            "export async fn increment(value: number) { value + 1 }",
            "): number {",
        ),
        ("export fn identity<T>(value: T) { value }", "): T {"),
        (
            "export fn values(value: number) { [value] }",
            "): Array<number> {",
        ),
    ] {
        let edit = correction(source).edit.expect(source);
        let fixed = suggestions::apply(source, &[edit]).unwrap();
        assert!(fixed.contains(expected), "{fixed}");
        let checked = analyse(&fixed);
        assert!(
            !checked
                .diagnostics
                .iter()
                .any(|d| d.severity == Severity::Error),
            "{:?}",
            checked.diagnostics
        );
    }
}

#[test]
fn inferred_polymorphism_and_anonymous_records_remain_diagnostic_only() {
    for source in [
        "export fn identity(value) { value }",
        "export fn anonymous(value: number) { { value: value } }",
    ] {
        let suggestion = correction(source);
        assert!(suggestion.edit.is_none(), "{source}");
        assert!(suggestion.reason.as_deref().unwrap().contains("withheld"));
    }
}

#[test]
fn named_default_exports_warn_but_private_and_internal_functions_do_not() {
    let checked = analyse(
        "fn local(value: number) { value + 1 }\ninternal fn packageOnly(value: number) { value + 1 }\nfn entry(value: number) { value + 1 }\nexport default entry\n",
    );
    let warnings: Vec<_> = checked
        .diagnostics
        .iter()
        .filter(|d| d.code.as_deref() == Some("W012"))
        .collect();
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].message.contains("`entry`"));
}

#[test]
fn contextual_contracts_and_finite_overloads_do_not_get_detached_annotations() {
    for source in [
        "type Handler = (number) -> number\n#[satisfies(Handler)]\nexport fn handle(value) { value + 1 }",
        "export fn choose(value: true): number;\nexport fn choose(value: false): string;\nexport fn choose(value: boolean) { match value { true -> 1, false -> \"no\" } }",
    ] {
        let checked = analyse(source);
        assert!(
            !checked
                .diagnostics
                .iter()
                .any(|d| d.severity == Severity::Error),
            "{:?}",
            checked.diagnostics
        );
        assert!(
            !checked
                .diagnostics
                .iter()
                .any(|d| d.code.as_deref() == Some("W012"))
        );
    }
}

#[test]
fn shared_policy_obeys_project_file_and_local_precedence_without_hiding_errors() {
    let source = "// tangi-lint-file: missing-public-return=allow\n// tangi-lint-next-line: missing-public-return=deny\nexport fn first(value: number) { value + 1 }\nexport fn second(value: number) { value + 2 }\nconst bad = absent\n";
    let mut diagnostics = analyse(source).diagnostics;
    let project = lint::parse(Some(&serde_json::json!({"missing-public-return": "warn", "sensitive-logging": "allow", "known-unhandled-exception": "deny"}))).unwrap();
    lint::apply(source, &mut diagnostics, Some(&project));
    let returns: Vec<_> = diagnostics
        .iter()
        .filter(|d| d.code.as_deref() == Some("W012"))
        .collect();
    assert_eq!(returns.len(), 1);
    assert_eq!(returns[0].severity, Severity::Error);
    assert!(
        diagnostics
            .iter()
            .any(|d| d.message.contains("absent") && d.severity == Severity::Error)
    );
    assert!(lint::parse(Some(&serde_json::json!({"typo-rule": "allow"}))).is_err());
    assert!(lint::parse(Some(&serde_json::json!({"W012": "ignore"}))).is_err());
}

#[test]
fn strings_cannot_suppress_lints_and_invalid_directives_are_reported() {
    let source = "const text = \"// tangi-lint-file: missing-public-return=allow\"\nexport fn value(value: number) { value + 1 }\n// tangi-lint-file: missing-public-return=ignore\n";
    let mut diagnostics = analyse(source).diagnostics;
    lint::apply(source, &mut diagnostics, None);
    assert!(
        diagnostics
            .iter()
            .any(|d| d.code.as_deref() == Some("W012"))
    );
    assert!(
        diagnostics
            .iter()
            .any(|d| d.message.contains("invalid lint directive"))
    );
}

#[test]
fn context_typed_class_members_are_exempt_but_extra_public_methods_are_not() {
    let source = r#"
type Contract = { run: (number) -> number }
#[class]
#[satisfies(Contract)]
export struct Service {}
export impl Service {
    fn run(self, value) { value + 1 }
    fn extra(self, value: number) { value + 2 }
}
"#;
    let checked = analyse(source);
    assert!(
        !checked
            .diagnostics
            .iter()
            .any(|d| d.severity == Severity::Error),
        "{:?}",
        checked.diagnostics
    );
    let warnings: Vec<_> = checked
        .diagnostics
        .iter()
        .filter(|d| d.code.as_deref() == Some("W012"))
        .collect();
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].message.contains("`extra`"));
    let message = format!(
        "{}\nhelp: {}",
        warnings[0].message,
        warnings[0].help.as_deref().unwrap()
    );
    let edit = suggestions::suggest(source, warnings[0].span, &message, &[])
        .unwrap()
        .edit
        .unwrap();
    let fixed = suggestions::apply(source, &[edit]).unwrap();
    assert!(fixed.contains("fn run(self, value) {"));
    assert!(fixed.contains("fn extra(self, value: number): number {"));
}

#[test]
fn only_public_impl_methods_warn() {
    let checked = analyse(
        r#"
export struct Counter { value: number }
impl Counter { fn privateValue(self) { self.value + 1 } }
export impl Counter {
    fn publicValue(self) { self.value + 2 }
    internal fn packageValue(self) { self.value + 3 }
}
"#,
    );
    assert!(
        !checked
            .diagnostics
            .iter()
            .any(|d| d.severity == Severity::Error),
        "{:?}",
        checked.diagnostics
    );
    let warnings: Vec<_> = checked
        .diagnostics
        .iter()
        .filter(|d| d.code.as_deref() == Some("W012"))
        .collect();
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].message.contains("`publicValue`"));
}
