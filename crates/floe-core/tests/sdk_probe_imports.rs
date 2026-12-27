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
