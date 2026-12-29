#![cfg(feature = "native")]

use std::{fs, process::Command};
use tangi_core::build::PackageCompiler;

fn run(sdk: &str, source: &str, driver: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("tsconfig.json"), r#"{"compilerOptions":{"strict":true,"exactOptionalPropertyTypes":true,"target":"ES2022","types":[]}}"#).unwrap();
    fs::write(dir.path().join("sdk.ts"), sdk).unwrap();
    let path = dir.path().join("forward.tg");
    fs::write(&path, source).unwrap();
    let compiled = PackageCompiler::new(dir.path().to_owned())
        .in_revision()
        .compile_file(&path, source.into());
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
    fs::write(dir.path().join("forward.ts"), &compiled.code).unwrap();
    fs::write(dir.path().join("consumer.ts"), driver).unwrap();
    let compiler = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules/typescript/bin/tsc");
    let checked = Command::new("bun")
        .arg(compiler)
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
        ])
        .arg(dir.path().join("consumer.ts"))
        .output()
        .unwrap();
    assert!(
        checked.status.success(),
        "{}{}\n{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr),
        compiled.code
    );
    let result = Command::new("bun")
        .arg(dir.path().join("consumer.ts"))
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&result.stderr),
        compiled.code
    );
    compiled.code
}

#[test]
fn nested_outbound_getters_finish_before_siblings_and_extra_keys() {
    run(
        r#"
export function inspect(value: { child: { label?: string }; next: number }): string {
  return value.child.label ?? 'omitted';
}
"#,
        r#"
import trusted { inspect } from "./sdk"
type Input = { child: { label: Option<string> }, next: number }
export fn forward(globalThis: number, input: Input): string {
    const bound = input
    if globalThis == 1 { inspect(bound) } else { "unused" }
}
"#,
        r#"
import { forward } from './forward';
const trace: string[] = [];
const failure = Error('label');
let state = 'before';
const input = {
  get child() {
    trace.push('child');
    return { get label() { trace.push('label'); if (state === 'fail') throw failure; return state; } };
  },
  get next() { trace.push('next'); state = 'after'; return 5; },
  get extra() { trace.push('extra'); return 0; },
};
if (forward(1, input) !== 'before' || trace.join() !== 'child,label,next,extra') throw Error(trace.join());
trace.length = 0;
state = 'fail';
try { forward(1, input); throw Error('missing exception'); }
catch (error) { if (error !== failure || trace.join() !== 'child,label') throw error; }
"#,
    );
}

#[test]
fn nullable_containers_callbacks_and_generics_keep_identity() {
    let code = run(
        r#"
export function array(value: Array<number | null>): Array<number | null> { return value; }
export function tuple(value: readonly [number | null, string | undefined]): typeof value { return value; }
export function object(value: { value: number | null }): { value: number | null } { return value; }
export function generic<T>(value: T): T { return value; }
export function callback(value: (n: number | null) => number | null): typeof value { return value; }
"#,
        r#"
import trusted { array, tuple, object, generic, callback } from "./sdk"
struct Payload { value: number | null }
export fn passArray(value: Array<number | null>) { array(value) }
export fn passTuple(value: (number | null, Option<string>)) { tuple(value) }
export fn passObject(value: Payload) { object(value) }
export fn passGeneric<T>(value: T): T { generic<T>(value) }
export fn passCallback(value: (number | null) -> (number | null)) { callback(value) }
"#,
        r#"
import { passArray, passTuple, passObject, passGeneric, passCallback } from './forward';
const array = [null, 1];
const tuple: [number | null, string | undefined] = [null, undefined];
const object = { value: null };
const callback = (n: number | null) => n;
if (passArray(array) !== array || passTuple(tuple) !== tuple || passObject(object) !== object) throw Error('container identity');
if (passGeneric(object) !== object || passCallback(callback) !== callback || passCallback(callback)(null) !== null) throw Error('generic or callback identity');
"#,
    );
    assert!(
        !code.contains("$tuple") && !code.contains("$object") && !code.contains(".map($item"),
        "{code}"
    );
}

#[test]
fn necessary_optional_adapters_keep_receivers_omission_and_promises() {
    let code = run(
        r#"
export const settled = Promise.resolve<number | null>(null);
export const api = {
  base: 7,
  optional(first?: number | null, second?: number): number {
    if (this !== api) throw Error('receiver');
    if (first === undefined && second === undefined && arguments.length !== 0) throw Error('omission');
    if (second === 4 && (arguments.length !== 2 || first !== undefined)) throw Error('position');
    return this.base + arguments.length;
  },
  later(value?: number): Promise<number | null> {
    if (this !== api || arguments.length !== 0) throw Error('promise receiver or omission');
    return settled;
  }
};
export function patch(value: { value?: number | null }): { value?: number | null } {
  if (Object.hasOwn(value, 'value') && value.value === undefined) throw Error('outbound omission');
  return value;
}
export const returned = { value: undefined, get unrelated(): never { throw Error('unused getter'); } };
export function read(): { value?: number | null } { return returned as unknown as { value?: number | null }; }
export let reads = 0;
export function nested(): Array<{ value?: number | null } | null> {
  return [null, {}, { get value() { reads++; return null; } }];
}
"#,
        r#"
import trusted { api, patch, read, nested } from "./sdk"
export fn optional(first: Option<number | null>, second: Option<number>) { api.optional(first, second) }
export fn later(value: Option<number>) { api.later(value) }
struct Patch { value: Settable<number> }
export fn patchValue(value: Patch) { patch(value) }
export fn readValue() { read() }
export fn nestedRead() { nested() }
"#,
        r#"
import { optional, later, patchValue, readValue, nestedRead } from './forward';
import { settled, reads, returned } from './sdk';
if (optional(undefined, undefined) !== 7 || optional(undefined, 4) !== 9 || optional(null, undefined) !== 8) throw Error('optional arguments');
if (later(undefined) !== settled || await later(undefined) !== null) throw Error('promise identity or payload');
if (Object.hasOwn(patchValue({ value: undefined }), 'value') || patchValue({ value: null }).value !== null || patchValue({ value: 0 }).value !== 0) throw Error('optional writes');
const result = readValue();
if (!Object.is(result, returned)) throw Error('inbound object identity');
if (!Object.hasOwn(result, 'value') || result.value !== undefined) throw Error('explicit own undefined');
const nested = nestedRead();
if (Number(reads) !== 0) throw Error('eager nested getter');
if (nested[0] !== null || Object.hasOwn(nested[1]!, 'value') || nested[2]?.value !== null || reads !== 1) throw Error('nested nullable conversion');
"#,
    );
    assert!(!code.contains(".then($value => $value)"), "{code}");
}
