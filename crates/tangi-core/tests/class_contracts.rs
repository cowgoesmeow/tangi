#![cfg(feature = "native")]
use std::fs;
use tangi_core::build::PackageCompiler;
use tangi_core::diagnostic::Severity;

#[test]
fn ambient_error_accepts_a_provided_message_without_requiring_some() {
    let root = tempfile::tempdir().unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let source = r#"#[class(Error)]
export struct InvalidBirthdayError { message: string, name: string = "InvalidBirthdayError" }
impl InvalidBirthdayError { fn constructor(message) { super(message) } }"#;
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
    let valid = "import { Base } from \"./foreign\"\n#[class(Base)]\nexport struct Concrete { code: string }\nimpl Concrete { fn constructor(code) { super(code) } export fn read(self): string { self.code } }";
    let diagnostics = compiler.check_file(&path, valid);
    assert!(
        !diagnostics
            .iter()
            .any(|diagnostic| diagnostic.severity == Severity::Error),
        "{diagnostics:?}"
    );
    let missing = "import { Base } from \"./foreign\"\n#[class(Base)]\nexport struct Concrete { code: string }\nimpl Concrete { fn constructor(code) { super(code) } }";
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
