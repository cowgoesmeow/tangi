#![cfg(feature = "native")]

use std::{fs, path::Path, process::Command};
use tangi_core::build::{CompiledFile, PackageCompiler};

fn fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("package.json"), "{}").unwrap();
    fs::write(
        dir.path().join("tangi.jsonc"),
        r#"{"environments":{"web":"browser"}}"#,
    )
    .unwrap();
    dir
}

fn compile(root: &Path, source: &str) -> CompiledFile {
    let path = root.join("main.web.tg");
    fs::write(&path, source).unwrap();
    PackageCompiler::new(root.to_owned())
        .in_revision()
        .compile_file(&path, source.into())
}

#[test]
fn sensitive_payloads_warn_at_native_sinks_but_not_shadowed_bindings() {
    let dir = fixture();
    let output = compile(
        dir.path(),
        r#"
type User = { #[sensitive] token: string }
type Local = { json: (User) -> number }
export fn response(user: User): Response { Response.json({ person: user }) }
export fn shadow(Response: Local, user: User): number { Response.json(user) }
"#,
    );
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    let warnings: Vec<_> = output
        .diagnostics
        .iter()
        .filter(|d| d.code.as_deref() == Some("W010"))
        .collect();
    assert_eq!(warnings.len(), 1, "{:?}", output.diagnostics);
    assert_eq!(warnings[0].span.line, 4);
}

#[test]
fn response_json_accepts_quoted_headers_without_adapters() {
    let dir = fixture();
    let root = dir.path();
    let source = r#"
type Event = { text: string }
export fn describe(event: Event): string { event.text }
export fn response(): Response {
    Response.json({ accepted: true, count: 3 }, {
        status: 201,
        headers: { "Content-Type": "application/json", "X-Checkout": "native" },
    })
}
export fn defaultResponse(): Response { Response.json({ accepted: true }) }
export async fn parsed(value: Response): unknown { value.json() |> await }
type JsonFactory = { json: (number) -> number }
export fn shadow(Response: JsonFactory): number { Response.json(7) }
export async fn both(Response: JsonFactory, value: Response): unknown {
    const _id = Response.json(7)
    value.json() |> await
}
"#;
    let compiled = compile(root, source);
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
    fs::write(root.join("main.ts"), compiled.code).unwrap();
    fs::write(root.join("consumer.ts"), r#"
import { response, defaultResponse, parsed, shadow, both } from './main';
const result: Response = response();
if (result.status !== 201) throw Error('status');
if (result.headers.get('Content-Type') !== 'application/json') throw Error('quoted header');
if (result.headers.get('X-Checkout') !== 'native') throw Error('custom header');
if (await result.text() !== '{"accepted":true,"count":3}') throw Error('JSON payload');
if (defaultResponse().status !== 200) throw Error('omitted optional init');
if (JSON.stringify(await parsed(response())) !== '{"accepted":true,"count":3}') throw Error('instance json');
if (JSON.stringify(await both({ json: n => n + 1 }, response())) !== '{"accepted":true,"count":3}') throw Error('instance annotation shadowed');
if (shadow({ json: n => n + 1 }) !== 8) throw Error('lexical constructor shadowing');
"#).unwrap();
    let checked = Command::new("bun")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../node_modules/typescript/bin/tsc"))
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
            "--lib",
            "ES2022,DOM",
        ])
        .arg(root.join("consumer.ts"))
        .output()
        .unwrap();
    assert!(
        checked.status.success(),
        "{}{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
    let ran = Command::new("bun")
        .arg(root.join("consumer.ts"))
        .output()
        .unwrap();
    assert!(
        ran.status.success(),
        "{}{}",
        String::from_utf8_lossy(&ran.stdout),
        String::from_utf8_lossy(&ran.stderr)
    );
}

#[test]
fn response_json_rejects_invalid_status_and_header_values() {
    let dir = fixture();
    for options in [
        r#"{ status: "created" }"#,
        r#"{ headers: { "Content-Type": 42 } }"#,
    ] {
        let source = format!(
            "export fn response(): Response {{ Response.json({{ accepted: true }}, {options}) }}"
        );
        let compiled = compile(dir.path(), &source);
        assert!(
            compiled.has_errors(),
            "invalid native API input accepted: {options}"
        );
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
