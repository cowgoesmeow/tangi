#![cfg(feature = "native")]

use std::fs;
use tangi_core::build::{CompiledFile, PackageCompiler};

fn compile(body: &str) -> CompiledFile {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("foreign.ts"), r#"
export interface Ready { items: readonly string[]; point: readonly [string, number]; note?: string | null }
export type Outcome = { __tag: 'Ready'; items: readonly string[]; point: readonly [string, number]; note: string | null | undefined } | { __tag: 'Failed'; message: string };
export function read(): Ready { return { items: ['beans'], point: ['counter', 2] }; }
export function describe(value: Outcome): string {
    return value.__tag === 'Ready' ? `${value.point[0]}:${value.items.length}:${value.note ?? 'none'}` : value.message;
}
"#).unwrap();
    let source = format!(
        r#"
import trusted {{ read, describe }} from "./foreign"
enum Outcome {{
    Ready {{ items: Array<string>, point: (string, number), note: Option<string | null> }},
    Failed {{ message: string }},
}}
{body}
"#
    );
    fs::write(root.join("main.tg"), &source).unwrap();
    let compiled = PackageCompiler::new(root.to_owned())
        .in_revision()
        .compile_file(&root.join("main.tg"), source);
    if !compiled.has_errors() {
        fs::write(root.join("main.ts"), &compiled.code).unwrap();
        let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../node_modules/typescript/bin/tsc");
        let checked = std::process::Command::new("bun")
            .arg(tsc)
            .args([
                "--strict",
                "--exactOptionalPropertyTypes",
                "--noEmit",
                "--skipLibCheck",
                "--target",
                "ES2022",
                "--module",
                "ESNext",
                "--moduleResolution",
                "bundler",
                "--allowImportingTsExtensions",
            ])
            .arg(root.join("main.ts"))
            .output()
            .unwrap();
        assert!(
            checked.status.success(),
            "{}{}",
            String::from_utf8_lossy(&checked.stdout),
            String::from_utf8_lossy(&checked.stderr)
        );
    }
    compiled
}

#[test]
fn composite_imports_preserve_optional_array_tuple_and_nominal_union_payloads() {
    let compiled = compile(
        r#"
export fn ready(): string {
    const result = read()
    const value = Ready(items: result.items, point: result.point, note: result.note)
    describe(value)
}
export fn failed(): string { describe(Failed(message: "missing")) }
export fn index(): Map<string, string> { Array.indexBy(read().items, (s) => s) }
export fn entries(): Map<string, number> { read().items |> Array.toMap((s) => (s, String.length(s))) }
"#,
    );
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
}

#[test]
fn composite_imports_reject_wrong_tuple_elements_and_nullable_payloads() {
    for body in [
        r#"
export fn invalid(): string {
    const result = read()
    const (label, count) = result.point
    describe(Ready(items: result.items, point: (count, label), note: result.note))
}
"#,
        r#"
export fn invalid(): string {
    const result = read()
    const note: string = result.note
    describe(Failed(message: note))
}
"#,
    ] {
        let compiled = compile(body);
        assert!(
            compiled.has_errors(),
            "invalid composite contract accepted: {body}"
        );
        assert!(
            compiled
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code.as_deref() == Some("E001")),
            "{:?}",
            compiled.diagnostics
        );
    }
}
