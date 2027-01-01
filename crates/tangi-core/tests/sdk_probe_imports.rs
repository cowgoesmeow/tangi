#![cfg(feature = "native")]

use std::fs;
use tangi_core::build::PackageCompiler;

#[test]
fn foreign_throwers_can_terminate_a_value_branch() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("sdk.ts"),
        "export function invalid(message: string): never { throw new Error(message); }",
    )
    .unwrap();
    let source = r#"import { invalid } from "./sdk"
export fn name(valid: boolean): string {
    if valid { "accepted" } else { invalid("rejected") }
}
"#;
    fs::write(root.join("main.tg"), source).unwrap();
    let compiled = PackageCompiler::new(root.to_owned())
        .in_revision()
        .compile_file(&root.join("main.tg"), source.into());
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
}

#[test]
fn verbatim_modules_keep_foreign_type_aliases_out_of_value_imports() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("tsconfig.json"), r#"{"compilerOptions":{"module":"ESNext","moduleResolution":"bundler","strict":true,"verbatimModuleSyntax":true}}"#).unwrap();
    fs::write(root.join("sdk.ts"), "export type Member = { path: 'a' | 'b' | null }; export function title(s: string): string { return s; }").unwrap();
    let source = r#"import { Member as Candidate, title } from "./sdk.js"
export fn show(member: Candidate): string {
    const value = member.path
    match Option.fromNullable(value) {
        None -> "-",
        Some(path) -> title(path),
    }
}
"#;
    fs::write(root.join("main.tg"), source).unwrap();
    let compiled = PackageCompiler::new(root.to_owned())
        .in_revision()
        .compile_file(&root.join("main.tg"), source.into());
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
}

#[test]
fn imported_users_keep_shapes_at_sdk_boundaries() {
    for binding in ["User", "User as Person"] {
        let local = if binding == "User" { "User" } else { "Person" };
        for (field, valid) in [("string", true), ("number", false)] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            fs::write(
                root.join("types.tg"),
                format!("type Label = {field}\nexport struct User {{ label: Label }}\n"),
            )
            .unwrap();
            fs::write(
                root.join("sdk.ts"),
                "export function label(user: { label: string }): string { return user.label; }",
            )
            .unwrap();
            let source = format!(
                "import {{ {binding} }} from \"./types\"\nimport {{ label }} from \"./sdk\"\nexport fn show(user: {local}): string {{ label(user) }}\n"
            );
            fs::write(root.join("main.tg"), &source).unwrap();
            let compiled = PackageCompiler::new(root.to_owned())
                .in_revision()
                .compile_file(&root.join("main.tg"), source);
            assert_eq!(
                !compiled.has_errors(),
                valid,
                "{binding}, {field}: {:?}",
                compiled.diagnostics
            );
            if !valid {
                assert!(
                    compiled.diagnostics.iter().any(|diagnostic| diagnostic
                        .code
                        .as_deref()
                        .is_some_and(|code| code.starts_with("TS"))),
                    "{:?}",
                    compiled.diagnostics
                );
            }
        }
    }
}

#[test]
fn producer_dependencies_keep_their_scopes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("strings.tg"),
        "type Label = string\nexport struct User { label: Label }\n",
    )
    .unwrap();
    fs::write(
        root.join("numbers.tg"),
        "type Label = number\nexport struct User { label: Label }\n",
    )
    .unwrap();
    fs::write(root.join("sdk.ts"), "export function text(user: { label: string }): string { return user.label; }\nexport function numeric(user: { label: number }): number { return user.label; }\n").unwrap();
    let source = r#"
import { User } from "./strings"
import { User as NumberUser } from "./numbers"
import { text, numeric } from "./sdk"
type Label = boolean
export fn show(user: User): string { text(user) }
export fn count(user: NumberUser): number { numeric(user) }
"#;
    fs::write(root.join("main.tg"), source).unwrap();
    let compiled = PackageCompiler::new(root.to_owned())
        .in_revision()
        .compile_file(&root.join("main.tg"), source.into());
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
    let invalid = source
        .replace("text(user)", "numeric(user)")
        .replace("{ text, numeric }", "{ numeric }")
        .replace("show(user: User): string", "show(user: User): number");
    fs::write(root.join("main.tg"), &invalid).unwrap();
    let rejected = PackageCompiler::new(root.to_owned())
        .in_revision()
        .compile_file(&root.join("main.tg"), invalid);
    assert!(rejected.has_errors(), "{:?}", rejected.diagnostics);
    assert!(
        rejected
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code.as_deref() == Some("TS2345")),
        "{:?}",
        rejected.diagnostics
    );
}

#[test]
fn producer_sdk_imports_do_not_duplicate_consumer_bindings() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("node_modules/sdk")).unwrap();
    fs::write(
        root.join("node_modules/sdk/package.json"),
        r#"{"name":"sdk","types":"index.d.ts"}"#,
    )
    .unwrap();
    fs::write(root.join("node_modules/sdk/index.d.ts"), "export interface Label { value: string }\nexport declare function text(user: { label: Label }): string;\n").unwrap();
    fs::write(
        root.join("types.tg"),
        "import { Label } from \"sdk\"\nexport struct User { label: Label }\n",
    )
    .unwrap();
    let source = "import { User } from \"./types\"\nimport { Label, text } from \"sdk\"\nexport fn show(user: User): string { text(user) }\n";
    fs::write(root.join("main.tg"), source).unwrap();
    let compiled = PackageCompiler::new(root.to_owned())
        .in_revision()
        .compile_file(&root.join("main.tg"), source.into());
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
}

#[test]
fn producer_relative_foreign_aliases_resolve_from_the_producer() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("producer")).unwrap();
    fs::create_dir(root.join("consumer")).unwrap();
    fs::write(
        root.join("producer/models.ts"),
        "export interface Label { value: string }\n",
    )
    .unwrap();
    fs::write(
        root.join("consumer/models.ts"),
        "export interface Label { value: number }\n",
    )
    .unwrap();
    fs::write(root.join("producer/types.tg"), "import { Label as LocalLabel } from \"./models\"\nexport struct User { label: LocalLabel }\n").unwrap();
    fs::write(root.join("consumer/sdk.ts"), "export function text(user: { label: { value: string } }): string { return user.label.value; }\n").unwrap();
    for binding in ["User", "User as Person"] {
        let local = if binding == "User" { "User" } else { "Person" };
        let source = format!(
            "import {{ {binding} }} from \"../producer/types\"\nimport {{ text }} from \"./sdk\"\nexport fn show(user: {local}): string {{ text(user) }}\n"
        );
        fs::write(root.join("consumer/main.tg"), &source).unwrap();
        let compiled = PackageCompiler::new(root.to_owned())
            .in_revision()
            .compile_file(&root.join("consumer/main.tg"), source);
        assert!(
            !compiled.has_errors(),
            "{binding}: {:?}",
            compiled.diagnostics
        );
        assert!(
            !compiled.code.contains(root.to_str().unwrap()),
            "{}",
            compiled.code
        );
    }
    fs::write(root.join("consumer/sdk.ts"), "export function text(user: { label: { value: number } }): string { return String(user.label.value); }\n").unwrap();
    let source = "import { User as Person } from \"../producer/types\"\nimport { text } from \"./sdk\"\nexport fn show(user: Person): string { text(user) }\n";
    fs::write(root.join("consumer/main.tg"), source).unwrap();
    let rejected = PackageCompiler::new(root.to_owned())
        .in_revision()
        .compile_file(&root.join("consumer/main.tg"), source.into());
    assert!(
        rejected
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code.as_deref() == Some("TS2345")),
        "{:?}",
        rejected.diagnostics
    );
}

#[test]
fn imported_callback_unions_keep_exported_type_precedence() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for (tangi, typescript) in [
        ("(() -> string) | number", "(() => string) | number"),
        (
            "Settable<() -> string>",
            "(() => string) | null | undefined",
        ),
        (
            "Array<(() -> string) | number>",
            "Array<(() => string) | number>",
        ),
        (
            "Intersect<(() -> string) | number, { tag: string }>",
            "((() => string) | number) & { tag: string }",
        ),
    ] {
        fs::write(
            root.join("types.tg"),
            format!("export struct User {{ value: {tangi} }}\n"),
        )
        .unwrap();
        fs::write(root.join("sdk.ts"), format!("export function inspect(user: {{ value: {typescript} }}): string {{ return String(user.value); }}\n")).unwrap();
        let source = "import { User } from \"./types\"\nimport { inspect } from \"./sdk\"\nexport fn show(user: User): string { inspect(user) }\n";
        fs::write(root.join("main.tg"), source).unwrap();
        let compiled = PackageCompiler::new(root.to_owned())
            .in_revision()
            .compile_file(&root.join("main.tg"), source.into());
        assert!(
            !compiled.has_errors(),
            "{tangi}: {:?}",
            compiled.diagnostics
        );
        fs::write(root.join("sdk.ts"), "export function inspect(user: { value: boolean }): string { return String(user.value); }\n").unwrap();
        let rejected = PackageCompiler::new(root.to_owned())
            .in_revision()
            .compile_file(&root.join("main.tg"), source.into());
        assert!(
            rejected
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code.as_deref() == Some("TS2345")),
            "{tangi}: {:?}",
            rejected.diagnostics
        );
    }
}

#[test]
fn foreign_record_fields_cannot_satisfy_unverified_local_contracts() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("models.ts"),
        "export interface Label { value: string }\n",
    )
    .unwrap();
    fs::write(
        root.join("types.tg"),
        "import { Label } from \"./models\"\nexport struct User { label: Label }\n",
    )
    .unwrap();
    for body in [
        "fn local(user: { label: () -> string }): string { user.label() }\nexport fn show(user: User): string { local(user) }\n",
        "export fn show(user: User): { label: () -> string } { user }\n",
    ] {
        let source = format!("import {{ User }} from \"./types\"\n{body}");
        fs::write(root.join("main.tg"), &source).unwrap();
        let rejected = PackageCompiler::new(root.to_owned())
            .in_revision()
            .compile_file(&root.join("main.tg"), source);
        assert!(rejected.has_errors(), "{body}: {:?}", rejected.diagnostics);
        assert!(
            rejected
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code.as_deref() == Some("E001")),
            "{body}: {:?}",
            rejected.diagnostics
        );
    }
}

#[test]
fn producer_relative_dependencies_preserve_filename_suffixes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("models.ts"),
        "export interface Label { value: number }\n",
    )
    .unwrap();
    fs::write(
        root.join("models.generated.ts"),
        "export interface Label { value: string }\n",
    )
    .unwrap();
    fs::write(root.join("types.tg"), "import { Label as LocalLabel } from \"./models.generated\"\nexport struct User { label: LocalLabel }\n").unwrap();
    fs::write(root.join("sdk.ts"), "export function text(user: { label: { value: string } }): string { return user.label.value; }\n").unwrap();
    let source = "import { User as Person } from \"./types\"\nimport { text } from \"./sdk\"\nexport fn show(user: Person): string { text(user) }\n";
    fs::write(root.join("main.tg"), source).unwrap();
    let compiled = PackageCompiler::new(root.to_owned())
        .in_revision()
        .compile_file(&root.join("main.tg"), source.into());
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
}

#[test]
fn barrels_forward_producer_relative_dependencies() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("producer")).unwrap();
    fs::write(
        root.join("producer/models.ts"),
        "export interface Label { value: string }\n",
    )
    .unwrap();
    fs::write(root.join("producer/types.tg"), "import { Label as LocalLabel } from \"./models\"\nexport struct User { label: LocalLabel }\n").unwrap();
    fs::write(
        root.join("barrel.tg"),
        "export { User as Forwarded } from \"./producer/types\"\n",
    )
    .unwrap();
    fs::write(
        root.join("outer.tg"),
        "export { Forwarded as ExportedUser } from \"./barrel\"\n",
    )
    .unwrap();
    fs::write(root.join("sdk.ts"), "export function text(user: { label: { value: string } }): string { return user.label.value; }\n").unwrap();
    let source = "import { ExportedUser as Person } from \"./outer\"\nimport { text } from \"./sdk\"\nexport fn show(user: Person): string { text(user) }\n";
    fs::write(root.join("main.tg"), source).unwrap();
    let compiled = PackageCompiler::new(root.to_owned())
        .in_revision()
        .compile_file(&root.join("main.tg"), source.into());
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
    fs::write(root.join("sdk.ts"), "export function text(user: { label: { value: number } }): string { return String(user.label.value); }\n").unwrap();
    let rejected = PackageCompiler::new(root.to_owned())
        .in_revision()
        .compile_file(&root.join("main.tg"), source.into());
    assert!(
        rejected
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code.as_deref() == Some("TS2345")),
        "{:?}",
        rejected.diagnostics
    );
}

#[test]
fn verified_sdk_members_keep_imported_foreign_field_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("models.ts"),
        "export interface Label { value: string }\n",
    )
    .unwrap();
    fs::write(
        root.join("types.tg"),
        "import { Label } from \"./models\"\nexport struct User { label: Label }\n",
    )
    .unwrap();
    fs::write(root.join("sdk.ts"), "export const sdk = { inspect(user: { label: { value: string } }): string { return user.label.value; } };\n").unwrap();
    let source = "import { User } from \"./types\"\nimport { sdk } from \"./sdk\"\nexport fn show(user: User): string { sdk.inspect(user) }\n";
    fs::write(root.join("main.tg"), source).unwrap();
    let compiled = PackageCompiler::new(root.to_owned())
        .in_revision()
        .compile_file(&root.join("main.tg"), source.into());
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
    fs::write(root.join("sdk.ts"), "export const sdk = { inspect(user: { label: { value: number } }): string { return String(user.label.value); } };\n").unwrap();
    let rejected = PackageCompiler::new(root.to_owned())
        .in_revision()
        .compile_file(&root.join("main.tg"), source.into());
    assert!(
        rejected
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code.as_deref() == Some("TS2345")),
        "{:?}",
        rejected.diagnostics
    );
}

#[test]
fn barrels_keep_distinct_producer_foreign_namespaces() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for (producer, value) in [("a", "string"), ("b", "number")] {
        fs::create_dir(root.join(producer)).unwrap();
        fs::write(
            root.join(producer).join("models.ts"),
            format!("export interface Label {{ value: {value} }}\n"),
        )
        .unwrap();
        fs::write(
            root.join(producer).join("types.tg"),
            "import { Label } from \"./models\"\nexport struct User { label: Label }\n",
        )
        .unwrap();
    }
    fs::write(root.join("barrel.tg"), "export { User as TextUser } from \"./a/types\"\nexport { User as NumberUser } from \"./b/types\"\n").unwrap();
    fs::write(
        root.join("outer.tg"),
        "export { TextUser as Text, NumberUser as Numeric } from \"./barrel\"\n",
    )
    .unwrap();
    fs::write(root.join("sdk.ts"), "export function text(user: { label: { value: string } }): string { return user.label.value; }\nexport function numeric(user: { label: { value: number } }): number { return user.label.value; }\n").unwrap();
    let source = "import { Text as TextUser, Numeric as NumberUser } from \"./outer\"\nimport { text, numeric } from \"./sdk\"\nexport fn show(user: TextUser): string { text(user) }\nexport fn count(user: NumberUser): number { numeric(user) }\n";
    fs::write(root.join("main.tg"), source).unwrap();
    let compiled = PackageCompiler::new(root.to_owned())
        .in_revision()
        .compile_file(&root.join("main.tg"), source.into());
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
    let invalid = source
        .replace("text(user)", "numeric(user)")
        .replace("{ text, numeric }", "{ numeric }")
        .replace(
            "show(user: TextUser): string",
            "show(user: TextUser): number",
        );
    fs::write(root.join("main.tg"), &invalid).unwrap();
    let rejected = PackageCompiler::new(root.to_owned())
        .in_revision()
        .compile_file(&root.join("main.tg"), invalid);
    assert!(
        rejected
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code.as_deref() == Some("TS2345")),
        "{:?}",
        rejected.diagnostics
    );
}
