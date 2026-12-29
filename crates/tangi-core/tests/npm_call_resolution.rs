#![cfg(feature = "native")]

use std::{collections::HashMap, fs, path::PathBuf};
use tangi_core::{
    interop::{TsType, tsrs::TsrsResolver},
    parser::Parser,
};

fn resolve(root: &std::path::Path, source: &str) -> tangi_core::interop::tsrs::TsrsResult {
    let program = Parser::new(source).parse_program().unwrap();
    TsrsResolver::new(root).resolve_imports(&program, &HashMap::new(), root, &Default::default())
}

fn check(root: &std::path::Path, source: &str) -> tangi_core::analyse::AnalysedModule {
    let result = resolve(root, source);
    tangi_core::analyse::analyse_module(
        source,
        tangi_core::analyse::ModuleInputs {
            externs: tangi_core::analyse::ExternTypes {
                dts_imports: result.exports,
                foreign_calls: result.calls,
                foreign_diagnostics: result.diagnostics,
                ..Default::default()
            },
            ..Default::default()
        },
    )
}

#[test]
fn exact_optional_bound_writes_preserve_required_and_nullable_fields() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true,"exactOptionalPropertyTypes":true,"types":[]}}"#,
    )
    .unwrap();
    fs::write(dir.path().join("sdk.ts"), r#"
export function send(input: { label?: string; clear?: string | null; key: number | undefined }): boolean { return 'key' in input; }
export function consume(value: boolean): boolean { return value; }
"#).unwrap();
    for (field, valid) in [
        ("Option<string>", true),
        ("Option<number>", false),
        ("Option<string | null>", false),
    ] {
        for (parameters, expression) in [
            ("input: Input", "send(input)"),
            ("input: Input", "send((input))"),
            ("wrapper: Wrapper", "send(wrapper.input)"),
            ("input: Input", "consume(send(input))"),
            ("wrapper: Wrapper", "consume(send((wrapper.input)))"),
            ("input: Input", "consume(send(input) && send((input)))"),
        ] {
            let imports = if expression.contains("consume") {
                "send, consume"
            } else {
                "send"
            };
            let wrapper = if parameters.contains("Wrapper") {
                "struct Wrapper { input: Input }"
            } else {
                ""
            };
            let source = format!(
                r#"import trusted {{ {imports} }} from "./sdk"
struct Input {{ label: {field}, clear: Settable<string>, key: Option<number> }}
{wrapper}
export fn pass({parameters}): boolean {{ {expression} }}"#
            );
            let result = check(dir.path(), &source);
            assert_eq!(
                result.diagnostics.is_empty(),
                valid,
                "{field}, {expression}: {:?}",
                result.diagnostics
            );
        }
    }
}

#[test]
fn rest_overloads_preserve_literal_dispatch_in_strict_typescript() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("sdk.ts"),
        r#"export function pick(tag: "a", ...xs: number[]): number;
export function pick(tag: "b", ...xs: number[]): string;
export function pick(tag: "a" | "b", ...xs: number[]): number | string {
    return tag === "a" ? xs.length : String(xs.length);
}"#,
    )
    .unwrap();
    let source = r#"import trusted { pick } from "./sdk"
export fn count(): number { pick("a", 1, 2) }
export fn text(): string { pick("b", 1, 2) }
export fn emptyCount(): number { pick("a") }
export fn emptyText(): string { pick("b") }
"#;
    let path = dir.path().join("forward.tg");
    fs::write(&path, source).unwrap();
    let compiled = tangi_core::build::PackageCompiler::new(dir.path().to_owned())
        .in_revision()
        .compile_file(&path, source.into());
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
    fs::write(dir.path().join("forward.ts"), compiled.code).unwrap();
    fs::write(
        dir.path().join("consumer.ts"),
        r#"import { count, text, emptyCount, emptyText } from "./forward";
const n: number = count();
const s: string = text();
const emptyN: number = emptyCount();
const emptyS: string = emptyText();
// @ts-expect-error overload result must remain numeric
const wrongNumber: string = count();
// @ts-expect-error overload result must remain textual
const wrongString: number = text();
void [n, s, emptyN, emptyS, wrongNumber, wrongString];"#,
    )
    .unwrap();
    check_strict_result_consumer(dir.path());
}

#[test]
fn rest_calls_use_their_own_signature_in_both_orders() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("sdk.ts"),
        "export function sum(...values: number[]): number { return values.reduce((a, b) => a + b, 0); }\nexport function prefixed(label: string, ...values: number[]): number { return values.length; }",
    )
    .unwrap();
    for calls in [
        "export const zero: number = sum()\nexport const two: number = sum(1, 2)",
        "export const two: number = sum(1, 2)\nexport const zero: number = sum()",
        "export const zero: number = prefixed(\"x\")\nexport const two: number = prefixed(\"x\", 1, 2)",
        "export const two: number = prefixed(\"x\", 1, 2)\nexport const zero: number = prefixed(\"x\")",
    ] {
        let name = if calls.contains("prefixed") {
            "prefixed"
        } else {
            "sum"
        };
        let source = format!("import trusted {{ {name} }} from \"./sdk\"\n{calls}\n");
        let analysed = check(dir.path(), &source);
        assert!(
            analysed.diagnostics.is_empty(),
            "{source}: {:?}",
            analysed.diagnostics
        );
    }
    for call in [
        "sum(\"wrong\")",
        "prefixed()",
        "prefixed(1)",
        "prefixed(\"x\", \"wrong\")",
    ] {
        let name = if call.starts_with("prefixed") {
            "prefixed"
        } else {
            "sum"
        };
        let source =
            format!("import trusted {{ {name} }} from \"./sdk\"\nexport const bad = {call}\n");
        assert!(
            !check(dir.path(), &source).diagnostics.is_empty(),
            "{source}"
        );
    }
}

#[test]
fn shared_unit_variants_keep_both_qualified_owners() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true,"target":"ES2022","types":[]}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("sdk.ts"),
        r#"export function first(value: { __tag: "All" } | { __tag: "One" }): boolean { return true; }
export function second(value: { __tag: "All" } | { __tag: "Two" }): boolean { return true; }"#,
    )
    .unwrap();
    let source = r#"import trusted { first, second } from "./sdk"
enum First { All, One, }
enum Second { All, Two, }
export fn both(): boolean { first(First.All) && second(Second.All) }
export fn unique(): boolean { first(One) && second(Two) }
"#;
    let analysed = check(dir.path(), source);
    assert!(
        analysed.diagnostics.is_empty(),
        "{:?}",
        analysed.diagnostics
    );
    let path = dir.path().join("forward.tg");
    fs::write(&path, source).unwrap();
    let compiled = tangi_core::build::PackageCompiler::new(dir.path().to_owned())
        .in_revision()
        .compile_file(&path, source.into());
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
    fs::write(dir.path().join("forward.ts"), compiled.code).unwrap();
    fs::write(
        dir.path().join("consumer.ts"),
        r#"import { both, unique } from "./forward"; both(); unique();"#,
    )
    .unwrap();
    check_strict_result_consumer(dir.path());
    for bad in [
        source.replace("first(First.All)", "first(Two)"),
        source.replace("second(Second.All)", "second(One)"),
        source.replace("first(First.All)", "first(All)"),
    ] {
        assert!(
            !check(dir.path(), &bad).diagnostics.is_empty(),
            "accepted {bad}"
        );
    }
}

#[test]
fn generic_union_foreign_probes_preserve_tagged_payloads() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true,"target":"ES2022","types":[]}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("counter.ts"),
        r#"export function tick(): number { return 1; }
export function accept(value: { __tag: "Ready"; value: number } | { __tag: "Missing" }): boolean { return true; }
export function fields(value: { __tag: "Pair"; _0: number; _1: string } | { __tag: "Named"; count: number }): boolean { return true; }
export function flag(value: { __tag: "All" } | { __tag: "None" }): boolean { return true; }
export function nullable(value: { __tag: "Ready"; value: number | null | undefined } | { __tag: "Missing" }): boolean { return true; }
export const api = { accept, nullable, flag };"#,
    )
    .unwrap();
    let source = r#"import trusted { tick, accept, fields, flag, nullable, api } from "./counter"
export enum Reply<T> { Ready(T), Missing, }
enum Details<T> { Pair(T, string), Named { count: T }, }
enum Filter { All, None, }
export fn run(): Reply<number> { Ready(tick()) }
export fn forward(value: Reply<number>): boolean { accept(value) }
export fn detail(value: Details<number>): boolean { fields(value) }
export fn qualified(): boolean { flag(Filter.All) }
export fn bare(): boolean { flag(All) }
export fn member(value: Reply<number>): boolean { api.accept(value) }
export fn optional(value: Reply<Option<number>>): boolean { nullable(value) }
export fn optionalMember(value: Reply<Option<number | null>>): boolean { api.nullable(value) }
export fn memberBare(): boolean { api.flag(All) }
export fn memberQualified(): boolean { api.flag(Filter.All) }
"#;
    let resolved = resolve(dir.path(), source);
    assert!(!resolved.calls.is_empty(), "{:?}", resolved.diagnostics);
    let original = r#"import { tick } from "./counter.ts"
export enum Reply<T> { Ready(T), Missing, }
export fn run(): Reply<number> { Ready(tick()) }"#;
    let original = resolve(dir.path(), original);
    assert!(
        original.diagnostics.is_empty(),
        "{:?}",
        original.diagnostics
    );
    let analysed = check(dir.path(), source);
    assert!(
        analysed.diagnostics.is_empty(),
        "{:?}",
        analysed.diagnostics
    );
    let path = dir.path().join("forward.tg");
    fs::write(&path, source).unwrap();
    let compiled = tangi_core::build::PackageCompiler::new(dir.path().to_owned())
        .in_revision()
        .compile_file(&path, source.into());
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
    fs::write(dir.path().join("forward.ts"), compiled.code).unwrap();
    fs::write(
        dir.path().join("consumer.ts"),
        r#"import { run, forward, detail, qualified, bare, member, optional, optionalMember, memberBare, memberQualified, type Reply } from "./forward";
const reply: Reply<number> = run();
if (reply.__tag === "Ready") { const value: number = reply.value; }
forward({ __tag: "Ready", value: 1 });
forward({ __tag: "Missing" });
detail({ __tag: "Pair", _0: 1, _1: "two" });
detail({ __tag: "Named", count: 1 });
qualified();
bare();
member({ __tag: "Ready", value: 1 });
optional({ __tag: "Ready", value: undefined });
optionalMember({ __tag: "Ready", value: null });
memberBare();
memberQualified();
// @ts-expect-error member payload stays numeric
member({ __tag: "Ready", value: "wrong" });
// @ts-expect-error generic payload stays numeric
forward({ __tag: "Ready", value: "wrong" });
// @ts-expect-error positional payloads retain their positions
detail({ __tag: "Pair", _0: "wrong", _1: 1 });
// @ts-expect-error named payload remains required
detail({ __tag: "Named" });
// @ts-expect-error missing variants do not carry ready payloads
forward({ __tag: "Missing", value: 1 });"#,
    )
    .unwrap();
    check_strict_result_consumer(dir.path());
    for bad in [
        source.replace("value: Reply<number>", "value: Reply<string>"),
        source.replace("value: Details<number>", "value: Details<string>"),
        source.replace("Ready(tick())", "Ready(\"wrong\")"),
        source.replace("Filter.All", "Filter.Unknown"),
        source.replace("api.accept(value)", "api.accept(\"wrong\")"),
        source.replace("flag(All)", "flag(\"All\")"),
    ] {
        let analysed = check(dir.path(), &bad);
        assert!(!analysed.diagnostics.is_empty(), "accepted {bad}");
    }
    for bad in [
        source.replace("value: Reply<number>", "value: Reply<Option<number>>"),
        source.replace("value: Reply<number>", "value: Reply<Settable<number>>"),
        source.replace("api.nullable(value)", "api.accept(value)"),
    ] {
        let result = resolve(dir.path(), &bad);
        assert!(
            !check(dir.path(), &bad).diagnostics.is_empty(),
            "accepted {bad}"
        );
        assert!(
            result
                .diagnostics
                .iter()
                .any(|d| d.code.as_deref() == Some("TS2345")),
            "nullable tagged payload must fail native assignability: {:?}",
            result.diagnostics
        );
    }
    for contract in [
        r#"{ __tag: "Ready"; value: string } | { __tag: "Missing" }"#,
        r#"{ __tag: "Ready"; value: number; extra: boolean } | { __tag: "Missing" }"#,
        r#"{ __tag: "Wrong"; value: number } | { __tag: "Missing" }"#,
    ] {
        fs::write(
            dir.path().join("counter.ts"),
            format!("export function accept(value: {contract}): boolean {{ return true; }}"),
        )
        .unwrap();
        let bad = r#"import trusted { accept } from "./counter"
enum Reply<T> { Ready(T), Missing, }
export fn forward(value: Reply<number>): boolean { accept(value) }"#;
        let result = resolve(dir.path(), bad);
        assert!(
            result
                .diagnostics
                .iter()
                .any(|d| d.code.as_deref() == Some("TS2345")),
            "accepted incompatible tagged contract {contract}: {:?}",
            result.diagnostics
        );
    }
}

#[test]
fn modern_result_forwarding_preserves_native_and_emitted_contracts() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true,"target":"ES2022","lib":["ES2022"],"exactOptionalPropertyTypes":true,"noUncheckedIndexedAccess":true,"types":[]}}"#,
    )
    .unwrap();
    let sdk = dir.path().join("sdk.d.ts");
    fs::write(
        &sdk,
        r#"export function consume(value: { ok: true; value: number } | { ok: false; error: Error }): boolean;
export function tagged(value: { ok: true; value: number } | { ok: false }): boolean;
export function opaqueResult(): { ok: true; value: number } | { ok: false; error: unknown };
export function metadata(): { cause?: unknown };"#,
    )
    .unwrap();
    let source = r#"import trusted { consume, tagged } from "./sdk"
export fn forward(result: Result<number, Error>): boolean {
    consume(result) && tagged(result)
}
"#;
    let analysed = check(dir.path(), source);
    assert!(
        analysed.diagnostics.is_empty(),
        "{:?}",
        analysed.diagnostics
    );
    let path = dir.path().join("forward.tg");
    fs::write(&path, source).unwrap();
    let compiled = tangi_core::build::PackageCompiler::new(dir.path().to_owned())
        .in_revision()
        .compile_file(&path, source.into());
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
    fs::write(dir.path().join("forward.ts"), compiled.code).unwrap();
    fs::write(
        dir.path().join("consumer.ts"),
        r#"import { forward } from "./forward";
forward({ ok: true, value: 42 });
forward({ ok: false, error: new Error("failed", { cause: { code: 1 } }) });
// @ts-expect-error success payload must remain numeric
forward({ ok: true, value: "wrong" });
// @ts-expect-error failure payload must remain Error
forward({ ok: false, error: "wrong" });"#,
    )
    .unwrap();
    check_strict_result_consumer(dir.path());
    for bad in [
        source.replace("Result<number, Error>", "Result<string, Error>"),
        source.replace("Result<number, Error>", "Result<number, string>"),
        r#"import trusted { opaqueResult } from "./sdk"
export fn escape(): Result<number, Error> { opaqueResult() }"#
            .into(),
        r#"import trusted { metadata } from "./sdk"
export fn escape(): string { metadata().cause }"#
            .into(),
    ] {
        let analysed = check(dir.path(), &bad);
        assert!(!analysed.diagnostics.is_empty(), "accepted {bad}");
    }
    for contract in [
        "{ ok: true; value: string } | { ok: false }",
        "{ ok: true; value: number } | { ok: false; error: string }",
        "{ ok: true; value: number } | { ok: false; error: Error & { cause: string } }",
        "{ ok: true; value: number } | { ok: true; error: Error }",
        "{ ok: true; value: number } | { ok: false; reason: string }",
    ] {
        fs::write(
            &sdk,
            format!(
                "export function consume(value: {contract}): boolean;\n\
                 export function tagged(value: {contract}): boolean;"
            ),
        )
        .unwrap();
        let result = resolve(dir.path(), source);
        assert!(
            result
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code.as_deref() == Some("TS2345")),
            "malformed contract accepted: {contract}: {:?}",
            result.diagnostics
        );
    }
}

#[test]
fn result_forwarding_keeps_nullable_errors_and_structural_tags() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true,"target":"ES2022","types":[]}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("sdk.d.ts"),
        r#"export function strings(value: { ok: true; value: number } | { ok: false; error: string }): boolean;
export function tagged(value: { ok: true; value: number } | { ok: false }): boolean;
export function makeFailure(): { ok: false };
export function nestedFailure(): { failure: { ok: false } };
export function makeResult(): { ok: true; value: number } | { ok: false; error: string };
export function nestedResult(): { result: { ok: true; value: number } | { ok: false; error: string } };"#,
    )
    .unwrap();
    let source = r#"import trusted { strings, tagged, makeFailure, nestedFailure, makeResult, nestedResult } from "./sdk"
export fn forward(result: Result<number, string>): boolean { strings(result) }
export fn literal(): boolean { tagged({ ok: false }) }
export fn bound(): boolean {
    const failure = makeFailure()
    tagged(failure)
}
export fn nested(): boolean {
    const envelope = nestedFailure()
    tagged(envelope.failure) && tagged(makeFailure())
}
export fn nestedResults(): boolean {
    tagged(makeResult()) && tagged(nestedResult().result)
}
"#;
    let path = dir.path().join("forward.tg");
    fs::write(&path, source).unwrap();
    let compiled = tangi_core::build::PackageCompiler::new(dir.path().to_owned())
        .in_revision()
        .compile_file(&path, source.into());
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
    fs::write(dir.path().join("forward.ts"), compiled.code).unwrap();
    fs::write(
        dir.path().join("consumer.ts"),
        r#"import { forward, literal, bound, nested, nestedResults } from "./forward";
forward({ ok: false, error: "failed" });
literal();
bound();
nested();
nestedResults();
declare const nullable: { ok: true; value: number } | { ok: false; error: string | null | undefined };
// @ts-expect-error null/undefined errors cannot be forwarded unchanged
forward(nullable);"#,
    )
    .unwrap();
    check_strict_result_consumer(dir.path());
    for payload in ["Settable<string>", "Option<string>"] {
        let bad = source.replace(
            "Result<number, string>",
            &format!("Result<number, {payload}>"),
        );
        let analysed = check(dir.path(), &bad);
        assert!(!analysed.diagnostics.is_empty(), "accepted {bad}");
        let compiled = tangi_core::build::PackageCompiler::new(dir.path().to_owned())
            .in_revision()
            .compile_file(&path, bad);
        assert!(compiled.has_errors(), "compiled nullable failure payload");
    }
}

#[test]
fn result_wire_contracts_and_ordinary_tagged_nullable_fields_remain_concrete() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true,"target":"ES2022","types":[]}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("sdk.d.ts"),
        r#"export function consume(value: { ok: true; value: number } | { ok: false; error: Error }): string | null;
export function tagged(value: { ok: true; value: number } | { ok: false }): string | null;
export function makeTagged(): { ok: false; message: string | null };
export function acceptTagged(value: { ok: boolean; message: string | null }): boolean;
interface SdkFailure extends Error {}
export interface PublicFailure extends Error {}
export function privateFailure(value: { ok: true; value: number } | { ok: false; error: SdkFailure }): string | null;
export function publicFailure(value: { ok: true; value: number } | { ok: false; error: PublicFailure }): string | null;"#,
    )
    .unwrap();
    let source = r#"import trusted { consume, tagged, makeTagged, acceptTagged, privateFailure, publicFailure } from "./sdk"
export fn nullable(result: Result<number, Error>): string | null { consume(result) }
export fn tagOnly(result: Result<number, Error>): string | null { tagged(result) }
export fn privateError(result: Result<number, Error>): string | null { privateFailure(result) }
export fn publicError(result: Result<number, Error>): string | null { publicFailure(result) }
export fn ordinary(): boolean {
    const record = makeTagged()
    acceptTagged(record)
}
"#;
    let path = dir.path().join("forward.tg");
    fs::write(&path, source).unwrap();
    let compiled = tangi_core::build::PackageCompiler::new(dir.path().to_owned())
        .in_revision()
        .compile_file(&path, source.into());
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
    fs::write(dir.path().join("forward.ts"), compiled.code).unwrap();
    fs::write(
        dir.path().join("consumer.ts"),
        r#"import { nullable, tagOnly, ordinary, privateError, publicError } from "./forward";
const result = { ok: false as const, error: new Error("failed", { cause: 1 }) };
const value: string | null = nullable(result);
const tagged: string | null = tagOnly(result);
const privateValue: string | null = privateError(result);
const publicValue: string | null = publicError(result);
ordinary();
// @ts-expect-error forwarding must retain the concrete Error payload
nullable({ ok: false, error: "wrong" });"#,
    )
    .unwrap();
    check_strict_result_consumer(dir.path());
}

fn check_strict_result_consumer(root: &std::path::Path) {
    let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules/typescript/bin/tsc");
    let output = std::process::Command::new("bun")
        .arg(tsc)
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
        ])
        .arg(root.join("consumer.ts"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn bare_builtin_annotations_keep_unknown_defaults_in_native_probes() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true,"types":[]}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("sdk.d.ts"),
        r#"export function lookup(): string | undefined;
export function update(): string | null | undefined;
export function result(): { ok: true; value: number } | { ok: false; error: string };"#,
    )
    .unwrap();
    let source = r#"import trusted { lookup, result } from "./sdk"
export fn optional(): Option {
    const value: Option = lookup()
    value
}
export fn guarded(): Result {
    const value: Result = result()
    value
}
"#;
    // Unknown defaults describe these bindings but must not weaken the
    // initializer evidence or turn into unresolved TypeScript identifiers.
    let analysed = check(dir.path(), source);
    assert!(
        analysed.diagnostics.is_empty(),
        "{:?}",
        analysed.diagnostics
    );
    let settable = r#"import trusted { update } from "./sdk"
export fn settable(): Settable {
    const value: Settable = update()
    value
}
"#;
    let projected = resolve(dir.path(), settable);
    assert!(
        projected.diagnostics.is_empty(),
        "{:?}",
        projected.diagnostics
    );
    let bad = source.replace("const value: Result", "const value: Result<string, string>");
    let analysed = check(dir.path(), &bad);
    assert!(
        analysed.diagnostics.iter().any(|diagnostic| {
            diagnostic.message.contains("number") && diagnostic.message.contains("string")
        }),
        "{:?}",
        analysed.diagnostics
    );
}

#[test]
fn annotated_foreign_bindings_preserve_wrapping_records_and_inline_unions() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true,"target":"ES2020","lib":["ES2020"],"types":[]}}"#,
    )
    .unwrap();
    let package = dir.path().join("node_modules/sdk");
    fs::create_dir_all(&package).unwrap();
    fs::write(
        package.join("package.json"),
        r#"{"name":"sdk","types":"index.d.ts"}"#,
    )
    .unwrap();
    fs::write(
        package.join("index.d.ts"),
        r#"export function fetchCount(): number;
export function load(): { name: string; count: number };
export function status(): "ready" | "failed";
export function escaped(): { kind: "quote\"slash\\line\n"; name: string };
export function consume(value: { ok: true; value: number } | { ok: false; error: Error }): boolean;
export function accept(value: { kind: "quote\"slash\\line\n"; name: string }): boolean;"#,
    )
    .unwrap();
    let source = r#"import { fetchCount, trusted consume, trusted load, trusted status, trusted escaped, trusted accept } from "sdk"
type Row = { name: string, count: number }
type Escaped = { kind: "quote\"slash\\line\n", name: string }
export fn count(): Result<number, Error> {
    const result: Result<number, Error> = fetchCount()
    result
}
export fn propagated(): Result<number, Error> {
    const value: number = fetchCount()?
    Ok(value + 1)
}
export fn forwarded(): boolean {
    const result: Result<number, Error> = fetchCount()
    consume(result)
}
export fn name(): string {
    const row: Row = load()
    row.name
}
export fn state(): OneOf<"ready", "failed"> {
    const value: OneOf<"ready", "failed"> = status()
    value
}
export fn tagged(): boolean {
    const value: Escaped = escaped()
    accept(value)
}
"#;
    let analysed = check(dir.path(), source);
    assert!(
        analysed.diagnostics.is_empty(),
        "{:?}",
        analysed.diagnostics
    );
    // Compile the actual escaped alias and its boundary use, not merely the
    // probe. Keep unrelated automatic catch emission out of this fixture.
    let escaped_source = r#"import trusted { escaped, accept } from "sdk"
type Escaped = { kind: "quote\"slash\\line\n", name: string }
export fn tagged(): boolean {
    const value: Escaped = escaped()
    accept(value)
}
"#;
    let path = dir.path().join("escaped.tg");
    fs::write(&path, escaped_source).unwrap();
    let compiled = tangi_core::build::PackageCompiler::new(dir.path().to_owned())
        .in_revision()
        .compile_file(&path, escaped_source.into());
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
    fs::write(dir.path().join("escaped.ts"), compiled.code).unwrap();
    let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules/typescript/bin/tsc");
    let consumer = std::process::Command::new("bun")
        .arg(tsc)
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
        .arg(dir.path().join("escaped.ts"))
        .output()
        .unwrap();
    assert!(
        consumer.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&consumer.stdout),
        String::from_utf8_lossy(&consumer.stderr)
    );
    for bad in [
        source.replace(
            "const result: Result<number, Error>",
            "const result: Result<string, Error>",
        ),
        source.replace("count: number }", "count: string }"),
        source.replace(
            "const value: OneOf<\"ready\", \"failed\">",
            "const value: OneOf<\"other\", \"failed\">",
        ),
        source.replace("kind: \"quote\\\"slash\\\\line\\n\"", "kind: \"wrong\""),
    ] {
        let analysed = check(dir.path(), &bad);
        assert!(
            !analysed.diagnostics.is_empty(),
            "invalid annotation accepted: {bad}"
        );
    }
    fs::write(
        dir.path().join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true,"types":[]}}"#,
    )
    .unwrap();
    fs::write(
        package.join("index.d.ts"),
        r#"export function fetchCount(): number;
export function consume(value: { ok: true; value: number } | { ok: false }): boolean;"#,
    )
    .unwrap();
    let default_libs = r#"import { fetchCount, trusted consume } from "sdk"
export fn forwarded(): boolean {
    const result: Result<number, Error> = fetchCount()
    consume(result)
}
"#;
    let analysed = resolve(dir.path(), default_libs);
    assert!(
        analysed.diagnostics.is_empty(),
        "{:?}",
        analysed.diagnostics
    );
    fs::write(
        package.join("index.d.ts"),
        r#"export function fetchCount(): number;
export function consume(value: { ok: true; value: string } | { ok: false }): boolean;"#,
    )
    .unwrap();
    let analysed = resolve(dir.path(), default_libs);
    assert!(
        analysed.diagnostics.iter().any(|diagnostic| {
            diagnostic.code.as_deref() == Some("TS2345")
                && diagnostic.message.contains("number")
                && diagnostic.message.contains("string")
        }),
        "{:?}",
        analysed.diagnostics
    );
}

#[test]
fn annotated_bindings_retain_advanced_native_inference() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true,"exactOptionalPropertyTypes":true,"noUncheckedIndexedAccess":true,"types":[]}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("sdk.d.ts"),
        r#"
export type Row = { kind: "ready"; value: string } | { kind: "failed"; error: number };
export type Fields<T> = { [K in keyof T]: T[K] };
export type Payload<T> = T extends { value: infer V } ? V : number;
export function identity<T>(value: T): T;
export function fields<T>(value: T): Fields<T>;
export function payload<T extends Row>(value: T): Payload<T>;
export function select(value: string): { text: string };
export function select(value: number): { count: number };
export function accept(value: { kind: "ready"; value: string }): boolean;
"#,
    )
    .unwrap();
    let source = r#"import trusted { identity, fields, payload, select, accept } from "./sdk"
type Ready = { kind: "ready", value: string }
export fn text(input: Ready): string {
    const row: Ready = identity(input)
    const mapped: Ready = fields(row)
    const value: string = payload(mapped)
    const selected = select(value)
    selected.text
}
export fn count(input: number): number {
    const value: number = identity(input)
    const selected = select(value)
    selected.count
}
export fn ready(input: Ready): boolean {
    const value: Ready = fields(input)
    accept(value)
}
"#;
    let analysed = check(dir.path(), source);
    assert!(
        analysed.diagnostics.is_empty(),
        "{:?}",
        analysed.diagnostics
    );
    let path = dir.path().join("main.tg");
    fs::write(&path, source).unwrap();
    let compiled = tangi_core::build::PackageCompiler::new(dir.path().to_owned())
        .in_revision()
        .compile_file(&path, source.into());
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
    fs::write(dir.path().join("main.ts"), compiled.code).unwrap();
    fs::write(
        dir.path().join("consumer.ts"),
        r#"
import { text, count, ready } from "./main";
const label: string = text({ kind: "ready", value: "Tangi" });
const total: number = count(42);
const accepted: boolean = ready({ kind: "ready", value: "Tangi" });
// @ts-expect-error The exported input keeps its literal discriminator.
text({ kind: "failed", value: "Tangi" });
// @ts-expect-error Generic inference must not leak any into declarations.
const wrong: number = text({ kind: "ready", value: "Tangi" });
// @ts-expect-error The overload's numeric input remains numeric.
count("42");
void [label, total, accepted];
"#,
    )
    .unwrap();
    let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules/typescript/bin/tsc");
    let consumer = std::process::Command::new("bun")
        .arg(tsc)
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
        .arg(dir.path().join("consumer.ts"))
        .output()
        .unwrap();
    assert!(
        consumer.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&consumer.stdout),
        String::from_utf8_lossy(&consumer.stderr)
    );
    // Both branches must retain their literal payload tag, including after a
    // mapped return and an explicitly annotated intermediate binding.
    let failed = source
        .replace("select, accept", "select")
        .replace(
            "kind: \"ready\", value: string",
            "kind: \"failed\", error: number",
        )
        .replace(
            "export fn text(input: Ready): string",
            "export fn text(input: Ready): number",
        )
        .replace(
            "const value: string = payload(mapped)",
            "const value: number = payload(mapped)",
        )
        .replace("selected.text", "selected.count")
        .replace("    accept(value)", "    true");
    let analysed = check(dir.path(), &failed);
    assert!(
        analysed.diagnostics.is_empty(),
        "{:?}",
        analysed.diagnostics
    );
    for bad in [
        source.replace("const value: string", "const value: number"),
        source.replace("selected.text", "selected.count"),
        source.replace(
            "kind: \"ready\", value: string",
            "kind: \"failed\", value: string",
        ),
    ] {
        let analysed = check(dir.path(), &bad);
        assert!(
            !analysed.diagnostics.is_empty(),
            "invalid consumer accepted: {bad}"
        );
    }
}

#[test]
fn contextual_primitive_fields_use_native_member_evidence() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("tsconfig.json"),
        r#"{"compilerOptions":{"module":"NodeNext","moduleResolution":"NodeNext","strict":true,"types":[]}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("sdk.d.ts"),
        "export function transform<T>(callback: (value: string) => T): T;",
    )
    .unwrap();
    let source = r#"import trusted { transform } from "./sdk"
export fn count(): number { transform((value) => value.length) }
"#;
    let analysed = check(dir.path(), source);
    assert!(
        analysed.diagnostics.is_empty(),
        "{:?}",
        analysed.diagnostics
    );
    let wrong = source.replace("value.length", "value.missing");
    let analysed = check(dir.path(), &wrong);
    assert!(
        analysed
            .diagnostics
            .iter()
            .any(|d| d.code.as_deref() == Some("TS2339") && d.message.contains("missing")),
        "{:?}",
        analysed.diagnostics
    );
    let wrong_return = source.replace("count(): number", "count(): string");
    let analysed = check(dir.path(), &wrong_return);
    assert!(
        analysed
            .diagnostics
            .iter()
            .any(|d| d.message.contains("number") && d.message.contains("string")),
        "{:?}",
        analysed.diagnostics
    );
    let ordinary = check(
        dir.path(),
        "export fn count(value: string): number { value.length }",
    );
    assert!(
        ordinary.diagnostics.is_empty(),
        "{:?}",
        ordinary.diagnostics
    );
    let missing = check(
        dir.path(),
        "export fn count(value: string): number { value.missing }",
    );
    assert!(
        missing
            .diagnostics
            .iter()
            .any(|d| d.code.as_deref() == Some("E021")),
        "{:?}",
        missing.diagnostics
    );
}

#[test]
fn uppercase_imported_function_members_use_construct_return_type() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true,"types":[]}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("sdk.d.ts"),
        "export function Factory(): { name: string };",
    )
    .unwrap();
    let source = r#"import trusted { Factory } from "./sdk"
export fn name(): string { Factory().name }
"#;
    let analysed = check(dir.path(), source);
    assert!(
        analysed.diagnostics.is_empty(),
        "{:?}",
        analysed.diagnostics
    );
    let wrong_return = source.replace("name(): string", "name(): number");
    let analysed = check(dir.path(), &wrong_return);
    assert!(
        analysed
            .diagnostics
            .iter()
            .any(|d| d.message.contains("number") && d.message.contains("string")),
        "{:?}",
        analysed.diagnostics
    );
    let missing = source.replace("Factory().name", "Factory().missing");
    let analysed = check(dir.path(), &missing);
    assert!(
        analysed
            .diagnostics
            .iter()
            .any(|d| d.message.contains("missing")),
        "{:?}",
        analysed.diagnostics
    );
}

#[test]
fn contextual_callback_returns_preserve_discriminants() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("sdk.d.ts"),
        "export function choose<T extends {kind: 'ready' | 'failed'}>(build: () => T): T;
         export function select(build: () => {kind: 'ready'}): number;
         export function select(build: () => {kind: 'failed'}): string;
         export function expectReady(value: {kind: 'ready'}): boolean;
         export function expectFailed(value: {kind: 'failed'}): boolean;",
    )
    .unwrap();
    let source = r#"import trusted { choose, select, expectReady } from "./sdk"
fn inferred() { expectReady(choose(() => { kind: "ready" })) }
fn selected() { select(() => { kind: "ready" }) }
"#;
    for (kind, expected) in [("ready", "number"), ("failed", "string")] {
        let variant = source.replace(
            "select(() => { kind: \"ready\"",
            &format!("select(() => {{ kind: \"{kind}\""),
        );
        let result = resolve(dir.path(), &variant);
        assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
        // Only select returns a primitive other than boolean.
        assert!(result.calls.values().any(|ty| matches!(ty, TsType::Function { return_type, .. } if **return_type == TsType::Primitive(expected.into()))), "{:?}", result.calls);
    }
    // The exact discriminator is required by expectReady: a widened `string`
    // or the whole constraint union would fail TypeScript assignability.
    let bad = source.replace("kind: \"ready\"", "kind: \"other\"");
    assert!(!resolve(dir.path(), &bad).diagnostics.is_empty());
    let wrong_discriminant = source.replace("expectReady", "expectFailed");
    let result = resolve(dir.path(), &wrong_discriminant);
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.code.as_deref() == Some("TS2345")
                && d.message.contains("{ kind: \"ready\"; }")),
        "must infer the exact ready discriminant, not string or its constraint: {:?}",
        result.diagnostics
    );
}

#[test]
fn callback_optional_and_rest_inputs_project_contextual_elements() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true,"types":[]}}"#,
    )
    .unwrap();
    fs::write(dir.path().join("sdk.d.ts"), "export function optional(cb: (value?: number) => number): number;\nexport function rest(cb: (...values: number[]) => number): number;\nexport function mixed(cb: (first?: number, ...others: number[]) => number): number;").unwrap();
    let source = r#"import trusted { optional, rest, mixed } from "./sdk"
export fn first() { optional((value) => 0) }
export fn second() { rest((value) => value * 2) }
export fn third() { rest((left, right) => left + right) }
export fn fourth() { mixed((first, second, third) => second * 2 + third) }
"#;
    let result = resolve(dir.path(), source);
    assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
    let input = |name: &str| {
        let export = result.exports["./sdk"]
            .iter()
            .find(|e| e.name == name)
            .unwrap();
        let TsType::Function { params, .. } = &export.ts_type else {
            panic!("{export:?}")
        };
        let TsType::Function { params, .. } = &params[0].ty else {
            panic!("{export:?}")
        };
        params[0].ty.clone()
    };
    assert!(
        matches!(input("optional"), TsType::Union(parts) if parts.contains(&TsType::Undefined))
    );
    assert_eq!(input("rest"), TsType::Primitive("number".into()));
    assert!(matches!(input("mixed"), TsType::Union(parts) if parts.contains(&TsType::Undefined)));
    let analysed = check(dir.path(), source);
    assert!(
        analysed.diagnostics.is_empty(),
        "{:?}",
        analysed.diagnostics
    );
    let bad = source.replace("(value) =>", "(value: string) =>");
    let result = resolve(dir.path(), &bad);
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.code.as_deref() == Some("TS2345")),
        "{:?}",
        result.diagnostics
    );
}

#[test]
fn guarded_bindings_and_nested_nullable_calls_keep_boundary_contracts() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true,"exactOptionalPropertyTypes":true,"noUncheckedIndexedAccess":true,"types":[]}}"#,
    ).unwrap();
    let package = dir.path().join("node_modules/sdk");
    fs::create_dir_all(&package).unwrap();
    fs::write(
        package.join("package.json"),
        r#"{"name":"sdk","types":"index.d.ts"}"#,
    )
    .unwrap();
    fs::write(
        package.join("index.d.ts"),
        r#"export function read(): number;
export function consume(value: { ok: true; value: number } | { ok: false; error: Error }): boolean;
export function nullable(value: string | null): string | null;
export function lengthOf(value: string | null): number;"#,
    )
    .unwrap();
    for annotation in ["", ": Result<number, Error>"] {
        let source = format!(
            r#"import {{ read }} from "sdk"
import trusted {{ consume }} from "sdk"
export fn run(): boolean {{
    const value{annotation} = read()
    consume(value)
}}"#
        );
        let analysed = check(dir.path(), &source);
        assert!(
            analysed.diagnostics.is_empty(),
            "{:?}",
            analysed.diagnostics
        );
        let bad = check(dir.path(), &source.replace("consume(value)", "consume(1)"));
        assert!(
            !bad.diagnostics.is_empty(),
            "raw numbers cannot satisfy Result"
        );
    }
    for body in [
        "lengthOf(nullable(null))",
        "const value = nullable(null)\n lengthOf(value)",
    ] {
        let source = format!(
            r#"import trusted {{ nullable, lengthOf }} from "sdk"
export fn run(): number {{ {body} }}"#
        );
        let analysed = check(dir.path(), &source);
        assert!(
            analysed.diagnostics.is_empty(),
            "{body}: {:?}",
            analysed.diagnostics
        );
        let bad = check(
            dir.path(),
            &source.replace("nullable(null)", "nullable(123)"),
        );
        assert!(
            !bad.diagnostics.is_empty(),
            "invalid nested input must fail"
        );
        let absent = check(
            dir.path(),
            &source.replace("nullable(null)", "nullable(None)"),
        );
        assert!(
            !absent.diagnostics.is_empty(),
            "None must not be retried as null"
        );
        fs::write(
            package.join("index.d.ts"),
            r#"export function nullable(value: string | null): string | null;
export function lengthOf(value: string): number;"#,
        )
        .unwrap();
        let strict = check(dir.path(), &source);
        assert!(
            !strict.diagnostics.is_empty(),
            "nullable return cannot satisfy string"
        );
        fs::write(
            package.join("index.d.ts"),
            r#"export function nullable(value: string | null): string | null;
export function lengthOf(value: string | null): number;"#,
        )
        .unwrap();
    }
}

#[test]
fn nested_nullable_calls_preserve_overloads_and_strict_jsx() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true,"jsx":"preserve","types":[]}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("sdk.ts"),
        r#"
declare global { namespace JSX { interface ElementChildrenAttribute { children: {}; } } }
export function read(): string | null { return null; }
export function pick(value: string): number;
export function pick(value: string | null): boolean;
export function pick(value: string | null): number | boolean { return true; }
export function Panel(props: { title: string; children?: string }) { return null; }
"#,
    )
    .unwrap();
    let source = r#"import trusted { read, pick } from "./sdk"
export fn run(): boolean { pick(read()) }"#;
    let good = check(dir.path(), source);
    assert!(good.diagnostics.is_empty(), "{:?}", good.diagnostics);
    let bad = check(
        dir.path(),
        &source.replace("run(): boolean", "run(): number"),
    );
    assert!(
        !bad.diagnostics.is_empty(),
        "nullable overload returns boolean"
    );
    for element in [
        "<Panel title={None} />",
        "<Panel title={read()} />",
        "<Panel title=\"ok\">{read()}</Panel>",
    ] {
        let source = format!(
            r#"import trusted {{ Panel, read }} from "./sdk"
fn run() {{ {element} }}"#
        );
        let result = resolve(dir.path(), &source);
        assert!(
            result
                .diagnostics
                .iter()
                .any(|d| d.code.as_deref() == Some("TS2322")),
            "{element}: {:?}",
            result.diagnostics
        );
    }
}

#[test]
fn nested_none_and_null_select_their_explicit_overloads() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true,"types":[]}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("sdk.d.ts"),
        r#"
export function pick(value: string): number;
export function pick(value: string | undefined): boolean;
export function nullOnly(value: string): number;
export function nullOnly(value: string | null): boolean;
export function expectBoolean(value: boolean): boolean;
export function textOnly(value: string): boolean;
"#,
    )
    .unwrap();
    for call in ["pick(None)", "nullOnly(null)"] {
        let name = call.split('(').next().unwrap();
        let source = format!(
            r#"import trusted {{ {name}, expectBoolean }} from "./sdk"
export fn run(): boolean {{ expectBoolean({call}) }}"#
        );
        let analysed = check(dir.path(), &source);
        assert!(
            analysed.diagnostics.is_empty(),
            "{call}: {:?}",
            analysed.diagnostics
        );
        let bad = check(
            dir.path(),
            &source.replace("run(): boolean", "run(): number"),
        );
        assert!(
            !bad.diagnostics.is_empty(),
            "selected overload must remain boolean"
        );
    }
    let absent = check(
        dir.path(),
        r#"import trusted { nullOnly, expectBoolean } from "./sdk"
export fn run(): boolean { expectBoolean(nullOnly(None)) }"#,
    );
    assert!(
        !absent.diagnostics.is_empty(),
        "None cannot select a null-only overload"
    );
    let bad = check(
        dir.path(),
        r#"import trusted { textOnly } from "./sdk"
export fn run(): boolean { textOnly(None) }"#,
    );
    assert!(!bad.diagnostics.is_empty(), "None cannot satisfy string");
}

#[test]
fn explicit_null_arguments_preserve_nested_and_undefined_overloads() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true,"types":[]}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("sdk.d.ts"),
        r#"
export function pair(a: string | null, b: string | null): boolean;
export function mixed(a: string, b: string | null): number;
export function mixed(a: string | undefined, b: string | null): boolean;
export function nullable(a: string | null, b: string | null): string | null;
export function strict(a: string | null, b: string): boolean;
"#,
    )
    .unwrap();
    for (imports, body) in [
        ("pair", "pair(null, null)"),
        ("mixed", "mixed(None, null)"),
        ("pair, nullable", "pair(nullable(null, null), null)"),
        ("pair, nullable", "pair(null, nullable(null, null))"),
    ] {
        let source = format!(
            r#"import trusted {{ {imports} }} from "./sdk"
export fn run(): boolean {{ {body} }}"#
        );
        let analysed = check(dir.path(), &source);
        assert!(
            analysed.diagnostics.is_empty(),
            "{body}: {:?}",
            analysed.diagnostics
        );
        let bad = check(
            dir.path(),
            &source.replace("run(): boolean", "run(): number"),
        );
        assert!(!bad.diagnostics.is_empty(), "{body} must return boolean");
    }
    for body in [
        "strict(null, None)",
        "strict(nullable(null, null), None)",
        "pair(None, null)",
        "pair(null, None)",
    ] {
        let imports = if body.contains("nullable") {
            "strict, nullable"
        } else if body.starts_with("pair") {
            "pair"
        } else {
            "strict"
        };
        let source = format!(
            r#"import trusted {{ {imports} }} from "./sdk"
export fn run(): boolean {{ {body} }}"#
        );
        let analysed = check(dir.path(), &source);
        assert!(
            analysed
                .diagnostics
                .iter()
                .any(|d| matches!(d.code.as_deref(), Some("TS2345" | "E001"))),
            "{body}: {:?}",
            analysed.diagnostics
        );
    }
}

#[test]
fn explicit_null_arguments_preserve_bound_nullable_values() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true,"types":[]}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("sdk.d.ts"),
        r#"
export function read(): string | null;
export function pair(a: string | null, b: string | null): boolean;
export function maybe(a: string | null): string | null;
export function strict(a: string | null, b: string): boolean;
"#,
    )
    .unwrap();
    for (imports, body) in [
        ("pair", "pair(x, null)"),
        ("pair", "pair(null, x)"),
        ("pair, maybe", "pair(x, maybe(null))"),
        ("pair, maybe", "pair(maybe(null), x)"),
        ("pair, maybe", "pair(maybe(x), null)"),
        ("pair, maybe", "pair(null, maybe(x))"),
    ] {
        let source = format!(
            r#"import trusted {{ read, {imports} }} from "./sdk"
export fn run(): boolean {{
    const x: string | null = read()
    {body}
}}"#
        );
        let analysed = check(dir.path(), &source);
        assert!(
            analysed.diagnostics.is_empty(),
            "{body}: {:?}",
            analysed.diagnostics
        );
    }
    let source = r#"import trusted { read, strict } from "./sdk"
export fn run(): boolean {
    const x: string | null = read()
    strict(x, None)
}"#;
    let bad = check(dir.path(), source);
    assert!(
        bad.diagnostics
            .iter()
            .any(|d| matches!(d.code.as_deref(), Some("TS2345" | "E001"))),
        "{:?}",
        bad.diagnostics
    );
}

#[test]
fn exact_optional_literal_none_uses_key_omission() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true,"exactOptionalPropertyTypes":true,"types":[]}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("sdk.d.ts"),
        r#"export function inspect(value: { label?: string }): boolean;
export function mixed(value: { label?: string; required: string | undefined }): boolean;
export function nullable(value: { label?: string; required: string | null }): boolean;
export function nested(value: { inner: { label?: string } }): boolean;
export function array(value: { label?: string }[]): boolean;
export function strict(value: { label: string }): boolean;
export function optionalOverload(value: { label?: string }): boolean;
export function optionalOverload(value: { label?: number }): boolean;
export function requiredOverload(value: { label: string }): boolean;
export function requiredOverload(value: { label: number }): boolean;
export function pick(value: { label?: string }): number;
export function pick(value: { label: string | undefined }): boolean;"#,
    )
    .unwrap();
    for (name, value, result) in [
        ("inspect", "{ label: None }", "boolean"),
        ("inspect", "({ label: None })", "boolean"),
        ("inspect", "{ label: (None) }", "boolean"),
        ("nested", "({ inner: ({ label: ((None)) }) })", "boolean"),
        ("mixed", "{ label: None, required: None }", "boolean"),
        ("nullable", "{ label: None, required: null }", "boolean"),
        ("nested", "{ inner: { label: None } }", "boolean"),
        ("array", "[{ label: None }, { label: None }]", "boolean"),
        ("pick", "{ label: None }", "boolean"),
        ("optionalOverload", "{ label: None }", "boolean"),
    ] {
        let source = format!(
            r#"import trusted {{ {name} }} from "./sdk"
export fn run(): {result} {{ {name}({value}) }}"#
        );
        let analysed = check(dir.path(), &source);
        assert!(
            analysed.diagnostics.is_empty(),
            "{name}: {:?}",
            analysed.diagnostics
        );
        let path = dir.path().join("forward.tg");
        let compiled = tangi_core::build::PackageCompiler::new(dir.path().to_owned())
            .in_revision()
            .compile_file(&path, source);
        assert!(!compiled.has_errors(), "{name}: {:?}", compiled.diagnostics);
        fs::write(dir.path().join("forward.ts"), compiled.code).unwrap();
        fs::write(
            dir.path().join("consumer.ts"),
            r#"import { run } from "./forward"; const result: boolean = run();"#,
        )
        .unwrap();
        check_strict_result_consumer(dir.path());
    }
    let absent = check(
        dir.path(),
        r#"import trusted { nullable } from "./sdk"
export fn run(): boolean { nullable({ label: None, required: None }) }"#,
    );
    assert!(
        !absent.diagnostics.is_empty(),
        "required nullable field rejects None"
    );
    for name in ["strict", "requiredOverload"] {
        let source = format!(
            r#"import trusted {{ {name} }} from "./sdk"
export fn run(): boolean {{ {name}({{ label: None }}) }}"#
        );
        let bad = check(dir.path(), &source);
        assert!(
            !bad.diagnostics.is_empty(),
            "required string/number must reject None"
        );
    }
}

#[test]
fn structural_null_arguments_preserve_present_fields_and_elements() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true,"types":[]}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("sdk.d.ts"),
        r#"
export function save(input: { value: string | null }): boolean;
export function saveMany(input: { first: string | null; second: string | null }): boolean;
export function saveArray(input: (string | null)[]): boolean;
export function saveObjects(input: { value: string | null }[]): boolean;
export function saveNested(input: { values: (string | null)[] }): boolean;
export function strict(input: { value: string }): boolean;
export function strictArray(input: string[]): boolean;
export function strictObjects(input: { value: string }[]): boolean;
"#,
    )
    .unwrap();
    for (name, value) in [
        ("save", "{ value: null }"),
        ("saveMany", "{ first: null, second: null }"),
        ("saveArray", "[null, null]"),
        ("saveObjects", "[{ value: null }, { value: null }]"),
        ("saveNested", "{ values: [null, null] }"),
    ] {
        let source = format!(
            r#"import trusted {{ {name} }} from "./sdk"
export fn run(): boolean {{ {name}({value}) }}"#
        );
        let analysed = check(dir.path(), &source);
        assert!(
            analysed.diagnostics.is_empty(),
            "{name}: {:?}",
            analysed.diagnostics
        );
        for invalid in [value.replace("null", "None"), value.replace("null", "123")] {
            let bad = check(dir.path(), &source.replace(value, &invalid));
            assert!(
                !bad.diagnostics.is_empty(),
                "{name} must reject {invalid}: {:?}",
                bad.diagnostics
            );
        }
    }
    for (name, value) in [
        ("strict", "{ value: None }"),
        ("strictArray", "[None, None]"),
        ("strictObjects", "[{ value: None }]"),
    ] {
        let source = format!(
            r#"import trusted {{ {name} }} from "./sdk"
export fn run(): boolean {{ {name}({value}) }}"#
        );
        let analysed = check(dir.path(), &source);
        assert!(
            !analysed.diagnostics.is_empty(),
            "{name} cannot accept None"
        );
    }
}

#[test]
#[ignore = "requires experiments/tsrs-interop installed npm dependencies"]
fn installed_npm_inference_and_mismatch_origins() {
    let experiment = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../experiments/tsrs-interop")
        .canonicalize()
        .unwrap();
    assert!(
        experiment.join("node_modules/zod").exists(),
        "run bun install --frozen-lockfile in experiments/tsrs-interop"
    );
    let dir = tempfile::tempdir_in(&experiment).unwrap();
    fs::write(dir.path().join("tsconfig.json"), r#"{"compilerOptions":{"strict":true,"types":[],"module":"NodeNext","moduleResolution":"NodeNext","skipLibCheck":true}}"#).unwrap();
    let source = r#"import trusted { z } from "zod"
import trusted { format, getUnixTime } from "date-fns"
fn count() { z.string().transform((value) => value.length).parse("hello") }
fn label() { z.number().transform((value) => "ready").parse(42) }
fn formatted() { format(0, "yyyy") }
fn seconds() { getUnixTime(0) }
fn scalarLiteral() { z.literal("ready").parse("ready") }
fn arrayLiteral() { z.literal(["ready", "failed"]).parse("failed") }
"#;
    let result = resolve(dir.path(), source);
    assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
    for (name, expected) in [("format", "string"), ("getUnixTime", "number")] {
        let export = result.exports["date-fns"]
            .iter()
            .find(|e| e.name == name)
            .unwrap();
        assert!(
            matches!(&export.ts_type, TsType::Function { return_type, .. } if **return_type == TsType::Primitive(expected.into())),
            "{export:?}"
        );
    }
    for expected in ["string", "number"] {
        assert!(
            result.calls.values().any(|ty| matches!(ty,
            TsType::Object(fields) if fields.iter().any(|field|
                field.name == "parse" && matches!(&field.ty,
                    TsType::Function { return_type, .. }
                        if **return_type == TsType::Primitive(expected.into()))))),
            "schema parse must infer {expected}: {:?}",
            result.calls
        );
    }
    let bad = r#"import trusted { format } from "date-fns"
fn bad() { format(0, { invalid: "𐐀" }) }
"#;
    let result = resolve(dir.path(), bad);
    let error = result
        .diagnostics
        .iter()
        .find(|d| d.code.as_deref() == Some("TS2345"))
        .expect("argument mismatch");
    assert!(error.message.contains("string"), "{}", error.message);
    assert_eq!(error.span.start as usize, bad.find("{ invalid").unwrap());
    let bad_callback = r#"import trusted { z } from "zod"
fn bad() { z.string().transform((value) => value.missing).parse("hello") }
"#;
    let result = resolve(dir.path(), bad_callback);
    let error = result
        .diagnostics
        .iter()
        .find(|d| d.code.as_deref() == Some("TS2339"))
        .expect("contextual callback mismatch");
    assert!(error.message.contains("string"), "{}", error.message);
    assert_eq!(
        error.span.start as usize,
        bad_callback.find("value.missing").unwrap()
    );
    let bad_overload = r#"import trusted { z } from "zod"
fn bad() { z.literal({ invalid: true }) }
"#;
    let result = resolve(dir.path(), bad_overload);
    let error = result
        .diagnostics
        .iter()
        .find(|d| d.code.as_deref() == Some("TS2769"))
        .expect("no matching npm overload");
    assert!(error.message.contains("overload"), "{}", error.message);
    assert!(
        result.calls.is_empty(),
        "failed overloads must not supply fallback types"
    );
    let consumer = r#"import trusted { z } from "zod"
export fn scalar(): string { z.literal("ready").parse("ready") }
export fn alternatives(): string { z.literal(["ready", "failed"]).parse("failed") }
export fn transformed(): number { z.number().transform((value) => value + 1).parse(42) }
export fn count(): number { z.string().transform((value) => value.length).parse("hello") }
"#;
    let analysed = check(dir.path(), consumer);
    assert!(
        analysed.diagnostics.is_empty(),
        "{:?}",
        analysed.diagnostics
    );
    let incompatible = consumer.replace("alternatives(): string", "alternatives(): number");
    let analysed = check(dir.path(), &incompatible);
    assert!(
        analysed
            .diagnostics
            .iter()
            .any(|d| d.message.contains("number")
                && d.message.contains("ready")
                && d.message.contains("failed")),
        "{:?}",
        analysed.diagnostics
    );
}

#[test]
fn symbol_imports_report_open_tuple_guidance_only_for_affected_exports() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("sdk.ts"),
        "export declare const rest: [string, ...number[]];\n\
         export declare const optional: [string, number?];\n\
         export declare const nested: Map<string, [string, ...number[]]>;\n\
         export declare const fixed: readonly [string, number];\n\
         export declare const safe: number;",
    )
    .unwrap();
    fs::write(
        dir.path().join("other.ts"),
        "export declare function pair(): [string, number];\n\
         export declare function record(): { label: string };",
    )
    .unwrap();
    for name in ["rest", "optional", "nested"] {
        let source = format!(
            "import trusted {{ safe }} from \"./sdk\"\n\
             import trusted {{ {name} as value }} from \"./sdk\"\n\
             import trusted {{ pair, record }} from \"./other\"\n\
             const (left, right) = pair()\n\
             const {{ label }} = record()\n\
             export const good = safe\nexport const bad = value\n"
        );
        let result = resolve(dir.path(), &source);
        assert_eq!(
            result.diagnostics.len(),
            1,
            "{name}: {:?}",
            result.diagnostics
        );
        let diagnostic = &result.diagnostics[0];
        assert_eq!(diagnostic.code.as_deref(), Some("E059"));
        assert!(diagnostic.message.contains("typed TypeScript wrapper"));
        assert_eq!(diagnostic.span.start, source.find(name).unwrap());
        assert!(result.calls.is_empty(), "expected symbol-mode resolution");
    }
    let source = "import trusted { safe, fixed } from \"./sdk\"\nexport const good = safe\nexport const pair = fixed\n";
    let result = resolve(dir.path(), source);
    assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
    assert_eq!(
        result.exports["./sdk"]
            .iter()
            .find(|e| e.name == "fixed")
            .unwrap()
            .ts_type,
        TsType::Tuple(vec![
            TsType::Primitive("string".into()),
            TsType::Primitive("number".into()),
        ])
    );
}

#[test]
fn generated_member_probes_preserve_open_tuple_diagnostics() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("sdk.ts"),
        "export declare const sdk: { (): void; rest: [string, ...number[]]; fixed: readonly [string, number] };",
    )
    .unwrap();
    let bad = "import trusted { sdk } from \"./sdk\"\nexport const bad = sdk.rest\n";
    let result = resolve(dir.path(), bad);
    assert_eq!(result.diagnostics.len(), 1, "{:?}", result.diagnostics);
    let diagnostic = &result.diagnostics[0];
    assert_eq!(diagnostic.code.as_deref(), Some("E059"));
    assert!(diagnostic.message.contains("typed TypeScript wrapper"));
    assert_eq!(diagnostic.span.start, bad.find("sdk").unwrap());
    let good = "import trusted { sdk } from \"./sdk\"\nexport const good = sdk.fixed\n";
    let result = resolve(dir.path(), good);
    assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
    let analysed = check(dir.path(), good);
    assert!(
        analysed.diagnostics.is_empty(),
        "{:?}",
        analysed.diagnostics
    );
}

#[test]
fn plain_object_tuple_diagnostics_follow_demanded_members() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("sdk.ts"),
        "export declare const sdk: { fixed: readonly [string, number]; rest: [string, ...number[]] };",
    )
    .unwrap();
    let good = "import trusted { sdk } from \"./sdk\"\nexport const good = sdk.fixed\n";
    let analysed = check(dir.path(), good);
    assert!(
        analysed.diagnostics.is_empty(),
        "{:?}",
        analysed.diagnostics
    );
    let path = dir.path().join("forward.tg");
    fs::write(&path, good).unwrap();
    let compiled = tangi_core::build::PackageCompiler::new(dir.path().to_owned())
        .in_revision()
        .compile_file(&path, good.into());
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
    fs::write(dir.path().join("forward.ts"), compiled.code).unwrap();
    fs::write(
        dir.path().join("consumer.ts"),
        "import { good } from './forward'; const pair: readonly [string, number] = good; void pair;",
    )
    .unwrap();
    check_strict_result_consumer(dir.path());
    for expression in ["sdk.rest", "sdk"] {
        let source = format!(
            "import trusted {{ sdk }} from \"./sdk\"\n\
             const selected = sdk.fixed\n\
             export const bad = {expression}\n"
        );
        let result = resolve(dir.path(), &source);
        assert_eq!(
            result.diagnostics.len(),
            1,
            "{expression}: {:?}",
            result.diagnostics
        );
        assert_eq!(result.diagnostics[0].code.as_deref(), Some("E059"));
        assert!(
            result.diagnostics[0]
                .message
                .contains("typed TypeScript wrapper")
        );
    }
}

#[test]
fn private_record_intersections_preserve_every_parameter_field() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("sdk.d.ts"),
        "type Label = { label: string };\n\
         type Count = { count: number };\n\
         export type Combined = Label & Count;\n\
         type Labels = Label & { [key: string]: string };\n\
         export declare function submit(value: Labels): string;\n\
         export declare function combined(value: Combined): Combined;\n",
    )
    .unwrap();
    let accepted = "import trusted { combined, submit } from \"./sdk\"\n\
                    const send = submit\n\
                    export fn openLabels(): string { send({ label: \"ok\", extra: \"valid\" }) }\n\
                    combined({ label: \"packed\", count: 42 })\n";
    let analysed = check(dir.path(), accepted);
    assert!(
        analysed.diagnostics.is_empty(),
        "{:?}",
        analysed.diagnostics
    );
    for argument in [
        "{ label: \"missing count\" }",
        "{ count: 42 }",
        "{ label: \"wrong count\", count: \"42\" }",
    ] {
        let source =
            format!("import trusted {{ combined }} from \"./sdk\"\ncombined({argument})\n");
        let analysed = check(dir.path(), &source);
        let start = source.find(argument).unwrap();
        assert!(
            analysed.diagnostics.iter().any(|diagnostic| {
                diagnostic.code.as_deref() == Some("E001")
                    && diagnostic.span.start == start
                    && diagnostic.span.end == start + argument.len()
            }),
            "{source}: {:?}",
            analysed.diagnostics
        );
    }
}

#[test]
fn exact_optional_nested_writes_evaluate_arguments_once() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true,"exactOptionalPropertyTypes":true,"types":[]}}"#,
    )
    .unwrap();
    fs::write(dir.path().join("sdk.ts"), r#"
export const calls = { send: 0, consume: 0 };
export function send(input: { label?: string; key: number | undefined }): boolean {
  calls.send++;
  if (Object.hasOwn(input, 'label') || !Object.hasOwn(input, 'key')) throw Error('wrong key presence');
  return true;
}
export function consume(value: boolean): boolean { calls.consume++; return value; }
"#).unwrap();
    let source = r#"
import trusted { send, consume } from "./sdk"
struct Input { label: Option<string>, key: Option<number> }
struct Wrapper { input: Input }
export fn pass(wrapper: Wrapper): boolean { consume(send((wrapper.input))) }
"#;
    let compiled = tangi_core::build::PackageCompiler::new(dir.path().to_owned())
        .in_revision()
        .compile_file(&dir.path().join("main.tg"), source.into());
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
    fs::write(dir.path().join("main.ts"), compiled.code).unwrap();
    fs::write(dir.path().join("consumer.ts"), r#"
import { pass } from './main';
import { calls } from './sdk';
let reads = 0, fields = 0;
const result = pass({ get input() {
  reads++;
  return { get label() { fields++; return undefined; }, get key() { fields++; return undefined; } };
} });
if (!result || reads !== 1 || fields !== 2 || calls.send !== 1 || calls.consume !== 1) throw Error('repeated evaluation');
"#).unwrap();
    let run = std::process::Command::new("bun")
        .arg(dir.path().join("consumer.ts"))
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
}

#[test]
fn exact_optional_literal_omission_preserves_contextual_callback_typing() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true,"exactOptionalPropertyTypes":true,"types":[]}}"#,
    )
    .unwrap();
    fs::write(dir.path().join("sdk.ts"), "export function send(input: { label?: string; cb: (n: number) => number }): number { return input.cb(3); }").unwrap();
    let source = r#"
import trusted { send } from "./sdk"
export fn run(): number { send({ label: None, cb: (n) => n + 1 }) }
export fn grouped(): number { send(({ label: None, cb: (n) => n + 2 })) }
"#;
    let compiled = tangi_core::build::PackageCompiler::new(dir.path().to_owned())
        .in_revision()
        .compile_file(&dir.path().join("main.tg"), source.into());
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
    fs::write(dir.path().join("main.ts"), compiled.code).unwrap();
    fs::write(
        dir.path().join("consumer.ts"),
        r#"
import { run, grouped } from './main';
const first: number = run();
const second: number = grouped();
if (first !== 4 || second !== 5) throw Error('callback result');
"#,
    )
    .unwrap();
    check_strict_result_consumer(dir.path());
    let run = std::process::Command::new("bun")
        .arg(dir.path().join("consumer.ts"))
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
}

#[test]
fn generic_state_returns_preserve_local_named_record_payloads() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("sdk.ts"), "export declare function useState<S>(initial: S | (() => S)): [S, (next: S | ((previous: S) => S)) => void];\ntype Todo = { value: number }; export declare function foreignTodo(): Array<Todo>;").unwrap();
    fs::write(
        dir.path().join("types.tg"),
        "export struct Todo { id: string, text: string, done: boolean }",
    )
    .unwrap();
    fs::write(
        dir.path().join("types.ts"),
        "export type Todo = { id: string; text: string; done: boolean };",
    )
    .unwrap();
    for declaration in [
        "struct Todo { id: string, text: string, done: boolean }",
        "import { Todo } from \"./types\"",
    ] {
        let source = format!(
            r#"
import trusted {{ useState }} from "./sdk"
{declaration}
export fn snapshot(): Array<Todo> {{
    const (todos, _setTodos) = useState<Array<Todo>>([])
    todos
}}
"#
        );
        let invalid = source.replace(
            "export fn snapshot(): Array<Todo>",
            "struct Other { value: number }\nexport fn snapshot(): Array<Other>",
        );
        let compiled = tangi_core::build::PackageCompiler::new(dir.path().to_owned())
            .in_revision()
            .compile_file(&dir.path().join("main.tg"), source);
        assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
        let invalid = tangi_core::build::PackageCompiler::new(dir.path().to_owned())
            .in_revision()
            .compile_file(&dir.path().join("invalid.tg"), invalid);
        assert!(
            invalid
                .diagnostics
                .iter()
                .any(|d| d.code.as_deref() == Some("E001")),
            "{:?}",
            invalid.diagnostics
        );
        let foreign = format!(
            "import trusted {{ foreignTodo }} from \"./sdk\"\n{declaration}\nexport fn foreign(): Array<Todo> {{ foreignTodo() }}"
        );
        let foreign = tangi_core::build::PackageCompiler::new(dir.path().to_owned())
            .in_revision()
            .compile_file(&dir.path().join("foreign.tg"), foreign);
        assert!(
            foreign
                .diagnostics
                .iter()
                .any(|d| d.code.as_deref() == Some("E001")),
            "{:?}",
            foreign.diagnostics
        );
        fs::write(dir.path().join("main.ts"), compiled.code).unwrap();
        fs::write(
            dir.path().join("consumer.ts"),
            r#"
import { snapshot } from './main';
const todos: Array<{ id: string; text: string; done: boolean }> = snapshot();
// @ts-expect-error a preserved Todo payload cannot become an unrelated record
const unrelated: Array<{ value: number }> = snapshot();
void unrelated;
void todos;
"#,
        )
        .unwrap();
        check_strict_result_consumer(dir.path());
    }
}

#[test]
fn required_nullable_native_fields_accept_structural_record_width() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("sdk.ts"), r#"
interface Recursive { value: number | null; next(): Recursive }
export function recursive(): Recursive { return { value: null, next() { return this; } }; }
export function field(input: { value: number | null }): number { return input.value === null ? 42 : input.value; }
"#).unwrap();
    let source = r#"
import trusted { recursive, field } from "./sdk"
const node = recursive()
export fn result(): number { field(node) }
"#;
    let compiled = tangi_core::build::PackageCompiler::new(dir.path().to_owned())
        .in_revision()
        .compile_file(&dir.path().join("main.tg"), source.into());
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
    fs::write(dir.path().join("main.ts"), compiled.code).unwrap();
    fs::write(
        dir.path().join("consumer.ts"),
        r#"
import { result } from './main';
const value: number = result();
if (value !== 42) throw Error('required null changed');
"#,
    )
    .unwrap();
    check_strict_result_consumer(dir.path());
    let run = std::process::Command::new("bun")
        .arg(dir.path().join("consumer.ts"))
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
}
