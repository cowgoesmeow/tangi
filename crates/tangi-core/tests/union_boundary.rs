#![cfg(feature = "native")]

use std::{fs, path::Path, process::Command};
use tangi_core::{build::PackageCompiler, diagnostic::Severity};

const SDK: &str = r#"
export type Row = { kind: "ready"; value: string } | { kind: "failed"; error: number };
type Status = "pending" | "active" | "inactive";
export type Member = { status: Status; userId: string };
export type Fields<T> = { [K in keyof T]: T[K] };
export function fields<T>(value: T): Fields<T> { return value; }
export function ready(value: { kind: "ready"; value: string }): string { return value.value; }
export function failed(value: { kind: "failed"; error: number }): number { return value.error; }
export function makeReady(value: string): Row { return { kind: "ready", value }; }
export function makeFailed(error: number): Row { return { kind: "failed", error }; }
// The adapter owns foreign control-flow narrowing, not an assertion or widened payload.
export function label(row: Row): string {
  return row.kind === "ready" ? row.value : `error:${row.error}`;
}
"#;

fn fixture() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("sdk.ts"), SDK).unwrap();
    fs::write(root.path().join("tsconfig.json"), r#"{"compilerOptions":{"strict":true,"exactOptionalPropertyTypes":true,"noUncheckedIndexedAccess":true,"types":[]}}"#).unwrap();
    root
}

fn typescript(root: &Path, source: &str, accepted: bool) {
    fs::write(root.join("probe.ts"), source).unwrap();
    let output = Command::new("bun")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../node_modules/typescript/bin/tsc"))
        .args([
            "--strict",
            "--exactOptionalPropertyTypes",
            "--noUncheckedIndexedAccess",
            "--noEmit",
            "--target",
            "es2022",
            "--module",
            "esnext",
            "--moduleResolution",
            "bundler",
            "--skipLibCheck",
        ])
        .arg(root.join("probe.ts"))
        .output()
        .unwrap();
    let diagnostics = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.status.success(), accepted, "{diagnostics}");
    if !accepted {
        assert!(diagnostics.contains("error TS"), "{diagnostics}");
    }
}

fn tangi(root: &Path, source: &str, accepted: bool) {
    let output = PackageCompiler::new(root.to_owned())
        .in_revision()
        .compile_file(&root.join("main.tg"), source.into());
    assert_eq!(!output.has_errors(), accepted, "{:?}", output.diagnostics);
    if accepted {
        let declarations = tangi_core::interop::native::Project::open(root)
            .unwrap()
            .emit(
                &std::collections::BTreeMap::from([("main.tsx".into(), output.code.clone())]),
                false,
            )
            .unwrap()
            .remove(Path::new("main.d.ts"))
            .unwrap();
        fs::write(root.join("main.d.tg.ts"), declarations).unwrap();
        fs::write(root.join("main.ts"), output.code).unwrap();
    } else {
        let body = source.rfind("export fn ").unwrap();
        let start = body + source[body..].find('{').unwrap() + 1;
        let end = source.rfind('}').unwrap();
        assert!(
            output.diagnostics.iter().any(|d| {
                d.severity == Severity::Error
                    && matches!(
                        d.code.as_deref(),
                        Some("TS2345" | "TS2741" | "E001" | "E008" | "E021")
                    )
                    && d.span.start < d.span.end
                    && (d.span.start as usize) >= start
                    && (d.span.end as usize) <= end
            }),
            "{:?}",
            output.diagnostics
        );
    }
}

fn runtime(root: &Path, source: &str) {
    typescript(root, source, true);
    let output = Command::new("bun")
        .arg(root.join("probe.ts"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn foreign_field_guard_preserves_the_rest_of_a_callback() {
    let root = fixture();
    tangi(
        root.path(),
        r#"
import { Member } from "./sdk"
export fn active(members: Array<Member>): Array<string> {
    Array.filterMap(members, (member) => {
        if member.status != "active" {
            None
        } else {
            const id = member.userId
            Some("active:" + id)
        }
    })
}
export fn activeOrEmpty(members: Option<Array<Member>>): Array<string> {
    const rows = Option.unwrapOr(members, [])
    active(rows)
}
"#,
        true,
    );
    runtime(
        root.path(),
        r#"
import { active, activeOrEmpty } from "./main";
if (activeOrEmpty(undefined).length !== 0) throw Error("missing array");
const result = active([{status: "pending", userId: "a"}, {status: "active", userId: "b"}]);
if (result.length !== 1 || result[0] !== "active:b") throw Error(JSON.stringify(result));
"#,
    );
}

#[test]
fn direct_mapped_arms_preserve_discriminants_and_payloads() {
    let root = fixture();
    tangi(
        root.path(),
        r#"
import { fields, ready, failed } from "./sdk"
type Ready = { kind: "ready", value: string }
type Failed = { kind: "failed", error: number }
export fn text(input: Ready): string {
    const mapped: Ready = fields(input)
    ready(mapped)
}
export fn count(input: Failed): number {
    const mapped: Failed = fields(input)
    failed(mapped)
}
"#,
        true,
    );
    typescript(
        root.path(),
        r#"
import { text, count } from './main.d.tg';
const label: string = text({ kind: 'ready', value: 'ok' });
const total: number = count({ kind: 'failed', error: 3 });
// @ts-expect-error mapped arm payload is numeric
count({ kind: 'failed', error: 'wrong' });
// @ts-expect-error discriminants must not be widened
text({ kind: 'failed', value: 'wrong' });
// @ts-expect-error output remains string
const wrong: number = text({ kind: 'ready', value: 'ok' });
"#,
        true,
    );
    runtime(
        root.path(),
        r#"
import { text, count } from './main';
const textValue: string = text({ kind: 'ready', value: 'payload' });
const errorValue: number = count({ kind: 'failed', error: 17 });
if (textValue !== 'payload' || errorValue !== 17) throw Error('mapped arm payload');
"#,
    );
    for (tg, ts) in [
        (
            "ready(fields({ kind: \"failed\", error: 1 }))",
            "ready(fields({ kind: 'failed', error: 1 }))",
        ),
        (
            "ready(fields({ kind: \"ready\", value: 1 }))",
            "ready(fields({ kind: 'ready', value: 1 }))",
        ),
        (
            "failed(fields({ kind: \"failed\", error: \"wrong\" }))",
            "failed(fields({ kind: 'failed', error: 'wrong' }))",
        ),
    ] {
        tangi(
            root.path(),
            &format!(
                "import {{ fields, {} }} from \"./sdk\"\nexport fn bad() {{ {tg} }}",
                if tg.starts_with("ready") {
                    "ready"
                } else {
                    "failed"
                }
            ),
            false,
        );
        typescript(
            root.path(),
            &format!("import {{ fields, ready, failed }} from './sdk';\n{ts};"),
            false,
        );
    }
}

#[test]
fn opaque_union_calls_use_a_typed_narrowing_adapter() {
    let root = fixture();
    tangi(
        root.path(),
        r#"
import { fields, label, makeReady, makeFailed } from "./sdk"
export fn text(value: string): string { label(fields(makeReady(value))) }
export fn error(value: number): string { label(fields(makeFailed(value))) }
"#,
        true,
    );
    typescript(
        root.path(),
        r#"
import { text, error } from './main.d.tg';
const label: string = text('ok');
const failure: string = error(3);
// @ts-expect-error adapter input retains numeric error
error('wrong');
// @ts-expect-error adapter output is not an untyped payload
const wrong: number = text('ok');
"#,
        true,
    );
    runtime(
        root.path(),
        r#"
import { text, error } from './main';
if (text('hello') !== 'hello' || error(23) !== 'error:23') throw Error('union adapter');
"#,
    );
    for (tg, ts) in [
        (
            "label(fields({ kind: \"ready\", value: 1 }))",
            "label(fields({ kind: 'ready', value: 1 }))",
        ),
        (
            "label(fields({ kind: \"failed\", error: \"wrong\" }))",
            "label(fields({ kind: 'failed', error: 'wrong' }))",
        ),
        (
            "label(fields({ kind: \"other\" }))",
            "label(fields({ kind: 'other' }))",
        ),
    ] {
        tangi(
            root.path(),
            &format!("import {{ fields, label }} from \"./sdk\"\nexport fn bad() {{ {tg} }}"),
            false,
        );
        typescript(
            root.path(),
            &format!("import {{ fields, label }} from './sdk';\n{ts};"),
            false,
        );
    }
}

#[test]
fn direct_foreign_control_flow_narrowing_preserves_payload_relationships() {
    let root = fixture();
    tangi(
        root.path(),
        r#"
import { Row } from "./sdk"
export fn narrowed(value: Row): string {
    if value.kind == "ready" { value.value } else { "failed" }
}
"#,
        true,
    );
    tangi(
        root.path(),
        r#"
import { Row } from "./sdk"
export fn wrong(value: Row): string {
    if value.kind == "ready" { value.error } else { value.value }
}
"#,
        false,
    );
    runtime(
        root.path(),
        r#"
import { type Row, fields, makeReady, makeFailed } from './sdk';
function narrowed(value: Row): string {
  return value.kind === 'ready' ? value.value : 'failed';
}
if (narrowed(fields(makeReady('ok'))) !== 'ok' || narrowed(fields(makeFailed(3))) !== 'failed') throw Error('strict TS narrowing');
"#,
    );
    typescript(
        root.path(),
        r#"
import { type Row } from './sdk';
function wrong(value: Row): string {
  return value.kind === 'ready' ? value.error : value.value;
}
"#,
        false,
    );
}

#[test]
fn native_discriminated_patterns_narrow_both_payload_arms() {
    let root = fixture();
    tangi(
        root.path(),
        r#"
export enum Reply { Ready(string), Failed(number), }
export fn read(value: Reply): string {
    match value {
        Ready(text) -> text,
        Failed(code) -> if code == 0 { "zero" } else { "failed" }
    }
}
export fn success(): string { read(Ready("ok")) }
export fn failure(): string { read(Failed(3)) }
export fn zero(): string { read(Failed(0)) }
"#,
        true,
    );
    runtime(
        root.path(),
        r#"
import { success, failure, zero } from './main';
if (success() !== 'ok' || failure() !== 'failed' || zero() !== 'zero') throw Error('native pattern payloads');
"#,
    );
    typescript(
        root.path(),
        r#"
import { read } from './main.d.tg';
const ok: string = read({ __tag: 'Ready', value: 'yes' });
const failed: string = read({ __tag: 'Failed', value: 3 });
// @ts-expect-error A Ready payload must be text.
read({ __tag: 'Ready', value: 3 });
// @ts-expect-error A Failed payload must be numeric.
read({ __tag: 'Failed', value: 'wrong' });
"#,
        true,
    );
    // Both constructors retain the payload relationship in Tangi and in the
    // emitted strict TypeScript contract, rather than merely retaining a tag.
    for tg in ["Ready(3)", "Failed(\"wrong\")"] {
        tangi(
            root.path(),
            &format!(
                "enum Reply {{ Ready(string), Failed(number), }}\nfn read(value: Reply): string {{ match value {{ Ready(text) -> text, Failed(code) -> \"failed\" }} }}\nexport fn bad() {{ read({tg}) }}"
            ),
            false,
        );
    }
}
