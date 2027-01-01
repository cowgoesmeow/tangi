#![cfg(feature = "native")]

use std::{fs, path::Path, process::Command};
use tangi_core::build::PackageCompiler;

fn compile(root: &Path, source: &str) -> tangi_core::build::CompiledFile {
    let path = root.join("main.tg");
    fs::write(&path, source).unwrap();
    PackageCompiler::new(root.to_owned())
        .in_revision()
        .compile_file(&path, source.into())
}

fn run(root: &Path, code: &str, consumer: &str) {
    fs::write(root.join("main.ts"), code).unwrap();
    fs::write(root.join("consumer.ts"), consumer).unwrap();
    let tsc = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../node_modules/typescript/bin/tsc");
    let checked = Command::new("bun")
        .arg(tsc)
        .args([
            "--noEmit",
            "--strict",
            "--skipLibCheck",
            "--target",
            "ESNext",
            "--module",
            "ESNext",
            "--moduleResolution",
            "bundler",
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
    let executed = Command::new("bun")
        .arg(root.join("consumer.ts"))
        .output()
        .unwrap();
    assert!(
        executed.status.success(),
        "{}{}",
        String::from_utf8_lossy(&executed.stdout),
        String::from_utf8_lossy(&executed.stderr)
    );
}

#[test]
fn beagle_primitive_coercions_are_calls_and_explicit_new_is_boxed() {
    let dir = tempfile::tempdir().unwrap();
    let compiled = compile(
        dir.path(),
        r#"
export fn convert(input: string) {
    { n: Number(input), s: String(input), b: Boolean(input) }
}
export fn boxes(input: string) {
    { n: new Number(input), s: new String(input), b: new Boolean(input) }
}
export fn shadow(Number: (string) -> string): string { Number("local") }
"#,
    );
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
    run(
        dir.path(),
        &compiled.code,
        r#"
import { convert, boxes, shadow } from './main';
const zero = convert('0');
if (zero.n !== 0 || zero.s !== '0' || zero.b !== true) throw Error('primitive coercions became boxes');
const empty = convert('');
if (empty.n !== 0 || empty.s !== '' || empty.b !== false) throw Error('empty coercion changed');
const boxed = boxes('');
if (!(boxed.n instanceof Number) || !(boxed.s instanceof String) || !(boxed.b instanceof Boolean)) throw Error('explicit new lost');
if (boxed.b.valueOf() !== false) throw Error('boxed Boolean payload');
if (shadow(value => value + '!') !== 'local!') throw Error('shadowed Number constructed');
"#,
    );
}

#[test]
fn construct_only_generics_and_nested_overloads_use_actual_signatures() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("sdk.ts"), r#"
export class Box<T> { constructor(public value: T) {} }
export function Factory<T>(value: T): T { return value; }
function choose(tag: 'number', callback: (item: { count: number }) => number): number;
function choose(tag: 'string', callback: (item: { name: string }) => string): string;
function choose(tag: string, callback: (item: any) => any): any {
    return callback(tag === 'number' ? { count: 7 } : { name: 'Ada' });
}
export const sdk = { nested: { choose, map<T, U>(value: T, callback: (value: T) => U): U { return callback(value); } } };
"#).unwrap();
    let compiled = compile(
        dir.path(),
        r#"
import { Box, Factory, sdk } from "./sdk"
export fn implicit() { Box<string>("implicit").value }
export fn explicit() { new Box<string>("explicit").value }
export fn ordinary(): string { Factory<string>("ordinary") }
export fn count(): number { sdk.nested.choose("number", (item) => item.count + 1) }
export fn name(): string { sdk.nested.choose("string", (item) => item.name) }
export fn mapped(): number { sdk.nested.map<string, number>("value", (value) => value.length) }
"#,
    );
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
    run(
        dir.path(),
        &compiled.code,
        r#"
import { implicit, explicit, ordinary, count, name, mapped } from './main';
const a: string = implicit();
const b: string = explicit();
if (a !== 'implicit' || b !== 'explicit' || ordinary() !== 'ordinary') throw Error('call/construct contract');
if (count() !== 8 || name() !== 'Ada' || mapped() !== 5) throw Error('nested contextual overload');
"#,
    );
}

#[test]
fn explicit_new_rejects_call_only_values_and_detached_this_is_not_bound() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("sdk.ts"), r#"
export function Factory(value: string): string { return value; }
export const sdk = { nested: { value: 7, read(this: { value: number }): number { return this.value; } } };
"#).unwrap();
    let invalid_new = compile(
        dir.path(),
        r#"
import { Factory } from "./sdk"
export fn invalid() { new Factory("value") }
"#,
    );
    assert!(invalid_new.has_errors(), "call-only function accepted new");
    let detached = compile(
        dir.path(),
        r#"
import { sdk } from "./sdk"
export fn invalid() {
    const read = sdk.nested.read
    read()
}
"#,
    );
    assert!(
        detached
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message.contains("this")
                || diagnostic.message.contains("receiver")),
        "{:?}",
        detached.diagnostics
    );
    assert!(
        detached.has_errors(),
        "detached explicit-this method accepted a receiverless invocation"
    );
    let extracted = compile(
        dir.path(),
        r#"
import { sdk } from "./sdk"
export fn callback() {
    const read = sdk.nested.read
    read
}
"#,
    );
    assert!(!extracted.has_errors(), "{:?}", extracted.diagnostics);
    assert!(
        extracted
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code.as_deref() == Some("W021")),
        "{:?}",
        extracted.diagnostics
    );
    assert!(
        !extracted.code.contains(".bind("),
        "method extraction must not bind implicitly"
    );
}
