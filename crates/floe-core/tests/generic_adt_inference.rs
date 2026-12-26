#![cfg(feature = "native")]

use floe_core::build::PackageCompiler;

#[test]
fn generic_adt_payloads_and_expected_results_agree() {
    let root = tempfile::tempdir().unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let source = r#"
export type Reply<T> = Ready(T) | Missing
export type Pair<T> = Both(T, T) | Empty
export type Nested<T> = NestedValue(Option<Reply<T>>) | NoNested
export fn ready(value: string): Reply<string> { Ready(value) }
export type Mapper<T> = MapReply((T) -> Reply<T>) | NoMapper
export fn callback(): Mapper<string> { MapReply((value) => Ready(value)) }
export fn generic<T>(value: T): Reply<T> { Ready(value) }
export fn named(): Reply<string> { Ready("named") }
export fn missing(): Reply<string> { Missing }
export fn nested(value: string): Nested<string> { NestedValue(Some(Ready(value))) }
export fn inferred() { Both("first", "second") }
export fn echo(value: Reply<string>): Reply<string> { value }
export fn absent(): Nested<string> { NestedValue(None) }
export fn unrelated(): Reply<string> {
    const n = Ready(42)
    Ready("ok")
}
export fn nestedMissing(): Nested<string> { NestedValue(Some(Missing)) }
"#;
    let output = compiler.compile_file(&root.path().join("positive.fl"), source.into());
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    std::fs::write(root.path().join("positive.ts"), output.code).unwrap();
    std::fs::write(root.path().join("driver.ts"), r#"
import { ready, missing, nested, inferred, callback, generic, echo, absent, unrelated, nestedMissing, type Reply } from './positive.ts';
const result: Reply<string> = ready('hello');
if (result.__tag !== 'Ready' || result.value !== 'hello') throw Error('payload');
if (missing().__tag !== 'Missing') throw Error('missing');
const wrapped = nested('nested');
if (wrapped.__tag !== 'NestedValue' || wrapped.value?.__tag !== 'Ready' || wrapped.value.value !== 'nested') throw Error('nested');
const pair = inferred();
if (pair.__tag !== 'Both' || pair._0 !== 'first' || pair._1 !== 'second') throw Error('pair');
const mapper = callback();
if (mapper.__tag !== 'MapReply') throw Error('callback tag');
const mapped: Reply<string> = mapper.value('mapped');
if (mapped.__tag !== 'Ready' || mapped.value !== 'mapped') throw Error('callback');
const genericResult: Reply<number> = generic(42);
if (genericResult.__tag !== 'Ready' || genericResult.value !== 42) throw Error('generic');
if (echo(result) !== result) throw Error('identity');
const empty = absent();
if (empty.__tag !== 'NestedValue' || empty.value != null) throw Error('absence');
const local = unrelated();
if (local.__tag !== 'Ready' || local.value !== 'ok') throw Error('local context');
const nestedUnit = nestedMissing();
if (nestedUnit.__tag !== 'NestedValue' || nestedUnit.value?.__tag !== 'Missing') throw Error('nested unit');
"#).unwrap();
    let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules/typescript/bin/tsc");
    let checked = std::process::Command::new("node")
        .arg(tsc)
        .args([
            "--strict",
            "--noEmit",
            "--skipLibCheck",
            "--target",
            "esnext",
            "--module",
            "esnext",
            "--moduleResolution",
            "bundler",
            "--allowImportingTsExtensions",
        ])
        .arg(root.path().join("driver.ts"))
        .output()
        .unwrap();
    assert!(
        checked.status.success(),
        "{}{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
    let run = std::process::Command::new("bun")
        .arg(root.path().join("driver.ts"))
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
}

#[test]
fn generic_adt_rejects_conflicting_substitutions() {
    let root = tempfile::tempdir().unwrap();
    for (name, body) in [
        ("expected", "fn bad(): Reply<string> { Ready(42) }"),
        ("payload", "fn bad() { Both(42, \"wrong\") }"),
        ("nested", "fn bad(): Reply<string> { Ready(Some(42)) }"),
        ("variable_call", "fn bad(x: Reply<string>) { x(42) }"),
        ("return", "fn bad(x: Reply<number>): Reply<string> { x }"),
        (
            "assignment",
            "fn bad(x: Reply<number>) { const wrong: Reply<string> = x\nwrong }",
        ),
        (
            "argument",
            "fn consume(x: Reply<string>): Reply<string> { x }\nfn bad(x: Reply<number>) { consume(x) }",
        ),
    ] {
        let source = format!(
            "type Reply<T> = Ready(T) | Missing\ntype Pair<T> = Both(T, T) | Empty\n{body}"
        );
        let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
        let output = compiler.compile_file(&root.path().join(format!("{name}.fl")), source);
        assert!(output.has_errors(), "{name} accepted inconsistent payloads");
    }
}
