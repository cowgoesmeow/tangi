#![cfg(feature = "native")]

use std::fs;
use tangi_core::build::{CompiledFile, PackageCompiler};

fn compile(value: &str) -> CompiledFile {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("foreign.ts"), r#"
export interface Request { method: 'GET' | 'POST'; headers: { 'Content-Type': string }; retries: number[] }
export function request(value: Request): string { return value.method; }
"#).unwrap();
    let source = format!(
        "import trusted {{ request }} from \"./foreign\"\nexport fn send(): string {{ request({value}) }}"
    );
    fs::write(root.join("main.tg"), &source).unwrap();
    PackageCompiler::new(root.to_owned())
        .in_revision()
        .compile_file(&root.join("main.tg"), source)
}

#[test]
fn literals_receive_imported_parameter_context() {
    let compiled = compile(
        r#"{ method: "POST", headers: { "Content-Type": "application/json" }, retries: [] }"#,
    );
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
}

#[test]
fn contextual_literals_reject_invalid_discriminants_and_nested_values() {
    for value in [
        r#"{ method: "DELETE", headers: { "Content-Type": "application/json" }, retries: [] }"#,
        r#"{ method: "GET", headers: { "Content-Type": 42 }, retries: [] }"#,
        r#"{ method: "GET", headers: { "Content-Type": "application/json" }, retries: ["later"] }"#,
    ] {
        let compiled = compile(value);
        assert!(
            compiled.has_errors(),
            "invalid contextual literal accepted: {value}"
        );
        assert!(
            compiled
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code.as_deref() == Some("E001")
                    || diagnostic
                        .code
                        .as_deref()
                        .is_some_and(|code| code.starts_with("TS"))),
            "{:?}",
            compiled.diagnostics
        );
    }
}
