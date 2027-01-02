#![cfg(feature = "native")]
use std::fs;
use tangi_core::build::PackageCompiler;
use tangi_core::diagnostic::Severity;

#[test]
fn defaulted_field_parameters_keep_explicit_unknown_record_payloads() {
    let root = tempfile::tempdir().unwrap();
    fs::write(
        root.path().join("failure.tg"),
        r#"
#[class(Error)]
export struct PayloadFailure {
    readonly code: string,
    details: Option<Record<string, unknown>>,
}
impl PayloadFailure {
    fn constructor(self.code, message: string, self.details = None) {
        super(message)
    }
}
"#,
    )
    .unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let path = root.path().join("consumer.tg");
    let valid = r#"import { PayloadFailure } from "./failure"
export fn literal(): PayloadFailure {
    PayloadFailure("E_IO", "failed", details: Some({ attempt: 2, active: true }))
}
export fn record(details: Record<string, unknown>): PayloadFailure {
    PayloadFailure("E_IO", "failed", details: Some(details))
}
export fn omitted(): PayloadFailure { PayloadFailure("E_IO", "failed") }
"#;
    let diagnostics = compiler.check_file(&path, valid);
    assert!(
        diagnostics
            .iter()
            .all(|diagnostic| diagnostic.severity != Severity::Error),
        "{diagnostics:?}"
    );
    let invalid = valid.replace("Some({ attempt: 2, active: true })", "Some(123)");
    let diagnostics = compiler.check_file(&path, &invalid);
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.severity == Severity::Error),
        "{diagnostics:?}"
    );
}

#[test]
fn imported_throwing_classes_keep_literal_contracts_and_inherited_members() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("tsconfig.json"),
        r#"{"compilerOptions":{"target":"ESNext","lib":["ESNext","DOM"],"strict":true,"noUncheckedIndexedAccess":true}}"#).unwrap();
    fs::write(
        root.path().join("failure.tg"),
        r#"
#[class(Error)]
export struct StateFailure { readonly code: 201 | 202 | 203 | 204 | 400 | 404 | 500 }
impl StateFailure {
    fn constructor(self.code, message: string) {
        super(message)
        self.name = "StateFailure"
    }
}
"#,
    )
    .unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let path = root.path().join("consumer.tg");
    let valid = r#"import { StateFailure } from "./failure"
export fn reject(enabled: boolean): number {
    if enabled { throw StateFailure(404, "rejected") } else { 1 }
}
export const matcher = RegExp("code")
"#;
    let diagnostics = compiler.check_file(&path, valid);
    assert!(
        diagnostics
            .iter()
            .all(|diagnostic| diagnostic.severity != Severity::Error),
        "{diagnostics:?}"
    );
    let diagnostics = compiler.check_file(
        &path,
        &valid.replace("StateFailure(404", "StateFailure(501"),
    );
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.severity == Severity::Error),
        "{diagnostics:?}"
    );
}

#[test]
fn readonly_literal_field_parameters_keep_values_and_error_subtyping_across_imports() {
    let root = tempfile::tempdir().unwrap();
    fs::write(
        root.path().join("signal.tg"),
        r#"
#[class(Error)]
export struct SignalError { readonly status: 201 | 409 }
impl SignalError {
    fn constructor(self.status, message: string = "signal", options: Option<ErrorOptions> = None) {
        super(message, options)
    }
}
"#,
    )
    .unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let path = root.path().join("consumer.tg");
    let valid = r#"import { SignalError } from "./signal"
export fn created(): SignalError { SignalError(201) }
export fn erased(): Error { SignalError(status: 409, message: "conflict") }
"#;
    let diagnostics = compiler.check_file(&path, valid);
    assert!(
        diagnostics
            .iter()
            .all(|diagnostic| diagnostic.severity != Severity::Error),
        "{diagnostics:?}"
    );
    let diagnostics = compiler.check_file(
        &path,
        &valid.replace("SignalError(201)", "SignalError(500)"),
    );
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.severity == Severity::Error),
        "{diagnostics:?}"
    );
}

#[test]
fn ambient_error_accepts_a_provided_message_without_requiring_some() {
    let root = tempfile::tempdir().unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let source = r#"#[class(Error)]
export struct InvalidBirthdayError { message: string, name: string = "InvalidBirthdayError" }
impl InvalidBirthdayError { fn constructor(self.message) { super(message) } }"#;
    for (field, accepted) in [("string", true), ("number", false)] {
        let input = source.replace("message: string", &format!("message: {field}"));
        let diagnostics = compiler.check_file(&root.path().join("domain.tg"), &input);
        assert_eq!(
            !diagnostics.iter().any(|d| d.severity == Severity::Error),
            accepted,
            "{diagnostics:?}"
        );
    }
}

#[test]
fn check_rejects_missing_foreign_abstract_members_and_wrong_super_arguments() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path();
    fs::write(
        root.join("foreign.d.ts"),
        "export abstract class Base { constructor(code: string); abstract read(): string; }",
    )
    .unwrap();
    let compiler = PackageCompiler::new(root.to_owned()).in_revision();
    let path = root.join("main.tg");
    let valid = "import { Base } from \"./foreign\"\n#[class(Base)]\nexport struct Concrete { code: string }\nimpl Concrete { fn constructor(self.code) { super(code) } export fn read(self): string { self.code } }";
    let diagnostics = compiler.check_file(&path, valid);
    assert!(
        !diagnostics
            .iter()
            .any(|diagnostic| diagnostic.severity == Severity::Error),
        "{diagnostics:?}"
    );
    let missing = "import { Base } from \"./foreign\"\n#[class(Base)]\nexport struct Concrete { code: string }\nimpl Concrete { fn constructor(self.code) { super(code) } }";
    let diagnostics = compiler.check_file(&path, missing);
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.severity == Severity::Error
                && diagnostic.message.contains("read")
                && diagnostic.message.contains("abstract")),
        "{diagnostics:?}"
    );
    let wrong = valid
        .replace("code: string", "code: number")
        .replace("{ self.code }", "{ \"read\" }");
    let diagnostics = compiler.check_file(&path, &wrong);
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.severity == Severity::Error
                && diagnostic.message.contains("number")
                && diagnostic.message.contains("string")),
        "{diagnostics:?}"
    );
    let arity = valid.replace("super(code)", "super(code, code)");
    let diagnostics = compiler.check_file(&path, &arity);
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.severity == Severity::Error
                && (diagnostic.message.contains("arguments")
                    || diagnostic.message.contains("argument"))),
        "{diagnostics:?}"
    );
}

#[test]
fn positional_class_calls_survive_import_aliases_and_reexports() {
    let root = tempfile::tempdir().unwrap();
    fs::write(
        root.path().join("fault.tg"),
        r#"
#[class(Error)]
export struct Fault { readonly code: string }
impl Fault {
    fn constructor(self.code, message: string, options: Option<ErrorOptions> = None) {
        super(message, options)
    }
}
"#,
    )
    .unwrap();
    fs::write(
        root.path().join("public.tg"),
        "export { Fault } from \"./fault\"\n",
    )
    .unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let path = root.path().join("consumer.tg");
    let valid = r#"import { Fault as RenamedFault } from "./public"
export fn failure(): RenamedFault { RenamedFault("E_IO", "read failed") }
export fn throwFailure() { throw RenamedFault(message: "read failed", code: "E_IO") }
export const pattern = RegExp("code")
"#;
    let diagnostics = compiler.check_file(&path, valid);
    assert!(
        diagnostics
            .iter()
            .all(|diagnostic| diagnostic.severity != Severity::Error),
        "{diagnostics:?}"
    );
    let invalid = valid.replace("\"E_IO\", \"read failed\"", "123, \"read failed\"");
    let diagnostics = compiler.check_file(&path, &invalid);
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.severity == Severity::Error
                && diagnostic.message.contains("string")),
        "{diagnostics:?}"
    );
}

#[test]
fn foreign_constructor_inheritance_keeps_written_overloads() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("foreign.d.ts"),
        "export class Base { constructor(value: string); constructor(value: number, radix: number); readonly value: string; }").unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let path = root.path().join("consumer.tg");
    let valid = r#"import { Base } from "./foreign"
#[class(Base)]
export struct Derived {}
export fn text(): Derived { Derived("value") }
export fn numeric(): Derived { Derived(123, 10) }
"#;
    let diagnostics = compiler.check_file(&path, valid);
    assert!(
        diagnostics
            .iter()
            .all(|diagnostic| diagnostic.severity != Severity::Error),
        "{diagnostics:?}"
    );
    let invalid = valid.replace("Derived(123, 10)", "Derived(123)");
    let diagnostics = compiler.check_file(&path, &invalid);
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.severity == Severity::Error),
        "{diagnostics:?}"
    );
}

#[test]
fn missing_member_repairs_add_real_required_runtime_fields_without_placeholders() {
    let source = "type Readable = { read: () -> string }\n#[class]\n#[satisfies(Readable)]\nexport struct Document { title: string = \"document\" }";
    let program = tangi_core::parser::Parser::new(source)
        .parse_program()
        .unwrap();
    let diagnostic = tangi_core::checker::Checker::new()
        .check(&program)
        .into_iter()
        .find(|diagnostic| diagnostic.message.contains("missing runtime member"))
        .unwrap();
    let message = format!(
        "{}\nhelp: {}",
        diagnostic.message,
        diagnostic.help.as_deref().unwrap()
    );
    let suggestion = tangi_core::suggestions::suggest(source, diagnostic.span, &message, &[])
        .expect("required runtime field fix");
    let edit = suggestion.edit.unwrap();
    let mut fixed = source.to_owned();
    fixed.replace_range(edit.start..edit.end, &edit.replacement);
    let program = tangi_core::parser::Parser::new(&fixed)
        .parse_program()
        .unwrap();
    let diagnostics = tangi_core::checker::Checker::new().check(&program);
    assert!(
        !diagnostics
            .iter()
            .any(|diagnostic| diagnostic.severity == Severity::Error),
        "{fixed}\n{diagnostics:?}"
    );
    assert!(tangi_core::suggestions::suggest(&fixed, diagnostic.span, &message, &[]).is_none());
    let temporary = tempfile::tempdir().unwrap();
    let diagnostics = PackageCompiler::new(temporary.path().to_owned())
        .in_revision()
        .check_file(
            &temporary.path().join("main.tg"),
            &format!("{fixed}\nexport const invalid = Document {{}}"),
        );
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.severity == Severity::Error
                && diagnostic.message.contains("read")),
        "a runtime implementation must still be provided: {diagnostics:?}"
    );
}
