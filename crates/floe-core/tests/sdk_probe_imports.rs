#![cfg(feature = "native")]

use floe_core::build::PackageCompiler;
use std::fs;

#[test]
fn imported_users_keep_shapes_at_sdk_boundaries() {
    for binding in ["User", "User as Person"] {
        let local = if binding == "User" { "User" } else { "Person" };
        for (field, valid) in [("string", true), ("number", false)] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            fs::write(root.join("types.fl"), format!("typealias Label = {field}\nexport type User = {{ label: Label }}\n")).unwrap();
            fs::write(root.join("sdk.ts"), "export function label(user: { label: string }): string { return user.label; }").unwrap();
            let source = format!("import {{ {binding} }} from \"./types\"\nimport trusted {{ label }} from \"./sdk\"\nexport fn show(user: {local}): string {{ label(user) }}\n");
            fs::write(root.join("main.fl"), &source).unwrap();
            let compiled = PackageCompiler::new(root.to_owned()).in_revision().compile_file(&root.join("main.fl"), source);
            assert_eq!(!compiled.has_errors(), valid, "{binding}, {field}: {:?}", compiled.diagnostics);
            if !valid {
                assert!(compiled.diagnostics.iter().any(|diagnostic| diagnostic.code.as_deref().is_some_and(|code| code.starts_with("TS"))), "{:?}", compiled.diagnostics);
            }
        }
    }
}

#[test]
fn producer_dependencies_keep_their_scopes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("strings.fl"), "typealias Label = string\nexport type User = { label: Label }\n").unwrap();
    fs::write(root.join("numbers.fl"), "typealias Label = number\nexport type User = { label: Label }\n").unwrap();
    fs::write(root.join("sdk.ts"), "export function text(user: { label: string }): string { return user.label; }\nexport function numeric(user: { label: number }): number { return user.label; }\n").unwrap();
    let source = r#"
import { User } from "./strings"
import { User as NumberUser } from "./numbers"
import trusted { text, numeric } from "./sdk"
typealias Label = boolean
export fn show(user: User): string { text(user) }
export fn count(user: NumberUser): number { numeric(user) }
"#;
    fs::write(root.join("main.fl"), source).unwrap();
    let compiled = PackageCompiler::new(root.to_owned()).in_revision()
        .compile_file(&root.join("main.fl"), source.into());
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
    let invalid = source.replace("text(user)", "numeric(user)")
        .replace("{ text, numeric }", "{ numeric }")
        .replace("show(user: User): string", "show(user: User): number");
    fs::write(root.join("main.fl"), &invalid).unwrap();
    let rejected = PackageCompiler::new(root.to_owned()).in_revision()
        .compile_file(&root.join("main.fl"), invalid);
    assert!(rejected.has_errors(), "{:?}", rejected.diagnostics);
    assert!(rejected.diagnostics.iter().any(|diagnostic|
        diagnostic.code.as_deref() == Some("TS2345")
    ), "{:?}", rejected.diagnostics);
}

#[test]
fn producer_sdk_imports_do_not_duplicate_consumer_bindings() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("node_modules/sdk")).unwrap();
    fs::write(root.join("node_modules/sdk/package.json"), r#"{"name":"sdk","types":"index.d.ts"}"#).unwrap();
    fs::write(root.join("node_modules/sdk/index.d.ts"), "export interface Label { value: string }\nexport declare function text(user: { label: Label }): string;\n").unwrap();
    fs::write(root.join("types.fl"), "import trusted { Label } from \"sdk\"\nexport type User = { label: Label }\n").unwrap();
    let source = "import { User } from \"./types\"\nimport trusted { Label, text } from \"sdk\"\nexport fn show(user: User): string { text(user) }\n";
    fs::write(root.join("main.fl"), source).unwrap();
    let compiled = PackageCompiler::new(root.to_owned()).in_revision()
        .compile_file(&root.join("main.fl"), source.into());
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
}
