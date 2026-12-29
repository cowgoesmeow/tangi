#![cfg(feature = "native")]
use std::fs;
use tangi_core::build::PackageCompiler;

const DOMAIN: &str = r#"
export struct User { name: string }
internal struct Row { label: string }
internal const suffix = "!"
internal const { value: secret } = { value: 42 }
internal fn normalize(label: string): string { label }
export impl User {
    fn display(self): string { self.name }
    internal fn fromRow(row: Row): User { User { name: normalize(row.label) } }
}
internal impl User {
    export fn new(name: string): User { User { name } }
    fn tag(self): string { self.name + suffix }
}
impl User {
    fn secret(self): string { self.name }
}
"#;

#[test]
fn package_methods_obey_owner_and_overrides_across_nested_manifests() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), "{}").unwrap();
    fs::create_dir(root.join("client")).unwrap();
    fs::write(root.join("domain.tg"), DOMAIN).unwrap();
    let path = root.join("client/main.tg");
    let allowed = r#"import { User, Row, suffix, normalize } from "../domain"
export fn run(): string {
    const row = Row { label: normalize("Ada") }
    User.fromRow(row).tag() + User.new(suffix).display()
}"#;
    let public = r#"import { User } from "../domain"
export fn run(): string { User.new("Ada").display() }"#;
    let compiler = PackageCompiler::new(root.to_owned());
    let formatted = tangi_core::formatter::format(DOMAIN).unwrap();
    assert_eq!(
        tangi_core::formatter::format(&formatted).unwrap(),
        formatted
    );
    let producer = compiler.compile_file(&root.join("domain.tg"), formatted);
    assert!(!producer.has_errors(), "{:?}", producer.diagnostics);
    let alias = compiler.compile_file(
        &path,
        r#"import { secret } from "../domain"
const _local = secret"#
            .into(),
    );
    assert!(!alias.has_errors(), "{:?}", alias.diagnostics);
    let same = compiler.compile_file(&path, allowed.into());
    assert!(!same.has_errors(), "{:?}", same.diagnostics);
    assert!(
        compiler
            .compile_file(&path, public.replace("display()", "secret()"))
            .has_errors()
    );
    fs::write(root.join("client/package.json"), "{}").unwrap();
    let compiler = PackageCompiler::new(root.join("client"));
    let external = compiler.compile_file(&path, public.into());
    assert!(!external.has_errors(), "{:?}", external.diagnostics);
    for rejected in [
        allowed.to_string(),
        public.replace("display()", "tag()"),
        public.replace("User.new(\"Ada\")", "User.fromRow({ label: \"Ada\" })"),
    ] {
        let output = compiler.compile_file(&path, rejected);
        assert!(output.has_errors(), "{}", output.code);
    }
}

#[test]
fn public_signatures_and_reexports_cannot_leak_package_contracts() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("domain.tg"), DOMAIN).unwrap();
    let compiler = PackageCompiler::new(root.to_owned());
    for source in [
        "internal struct Row { label: string }\nexport fn leak(rows: Array<Row>): number { 1 }",
        "internal struct Row { label: string }\nimpl Array<Row> { export fn size(self): number { 1 } }",
        "internal struct Row { label: string }\nimpl (Row, number) { export fn size(self): number { 1 } }",
        "internal struct Row { label: string }\nimpl Array<Row> { export fn leak(self, row: Row): Row { row } }",
        "internal struct Row { label: string }\nexport type Payload = { row: Row }",
        "internal struct Row { label: string }\nexport impl Row { fn labelOf(self): string { self.label } }",
        "struct Row { label: string }\ninternal impl Row { fn labelOf(self): string { self.label } }",
        r#"export { normalize as clean } from "./domain""#,
        r#"export { secret } from "./domain""#,
        "internal struct Row { label: string }\ntype Wrapper = { row: Row }\nexport fn leak(value: Wrapper): string { value.row.label }",
        "internal struct Row { label: string }\nfn leak(row: Row): string { row.label }\nexport default leak",
        "internal const value = 42\nexport default value",
        "import { Row as Input } from \"./domain\"\nexport fn leak(row: Input): string { row.label }",
    ] {
        let result = compiler.compile_file(&root.join("index.tg"), source.into());
        assert!(
            result
                .diagnostics
                .iter()
                .any(|d| d.message.contains("internal binding")
                    || d.message.contains("more visible")),
            "{source}: {:?}",
            result.diagnostics
        );
    }
}

#[test]
fn receiver_parameter_shadows_an_alias_with_a_hidden_dependency() {
    let tmp = tempfile::tempdir().unwrap();
    let source = r#"internal struct Row { label: string }
type Wrapper = { row: Row }
export struct Box<Wrapper> { value: Wrapper }
export impl Box<Wrapper> { fn get(self): Wrapper { self.value } }"#;
    let output = PackageCompiler::new(tmp.path().to_owned())
        .compile_file(&tmp.path().join("box.tg"), source.into());
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
}
