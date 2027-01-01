#![cfg(feature = "native")]

use std::{fs, process::Command};
use tangi_core::build::PackageCompiler;

#[test]
fn optional_import_properties_omit_option_absence_but_preserve_clear() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("foreign.ts"), r#"
export function inspect(value: { label?: string; clear?: string | null }): string {
  if (Object.hasOwn(value, 'label') && typeof value.label !== 'string') throw Error('invalid optional label');
  if (Object.hasOwn(value, 'clear') && value.clear === undefined) throw Error('undefined optional clear must be omitted');
  return JSON.stringify(value);
}
export function restStates(...values: { clear: string | null | undefined }[]): string {
  return values.map(({clear}) => String(clear)).join('|');
}
export function prefixed(prefix?: string, ...values: { clear: string | null | undefined }[]): string {
  return `${prefix ?? "default"}:${restStates(...values)}`;
}
export function required(input: { clear: string | null | undefined }): { clear: string | null | undefined } {
  if (!Object.hasOwn(input, 'clear')) throw Error('required key omitted');
  return input;
}
export function nested(values: Array<{ label?: string }>): string {
  return values.map(value => inspect(value)).join('|');
}
export function read(present: boolean): { label?: string | undefined; clear?: string | null | undefined } {
  return present ? { label: undefined, clear: null } : {};
}
export function flags(value: { enabled?: boolean; count?: number; text?: string }): string {
  return ['enabled', 'count', 'text'].map(key =>
    Object.hasOwn(value, key) ? `${key}:${String(value[key as keyof typeof value])}` : `${key}:omitted`
  ).join('|');
}
export function readFlags(mode: number): { enabled?: boolean | undefined; count?: number | undefined; text?: string | undefined } {
  if (mode === 0) return {};
  if (mode === 1) return { enabled: undefined, count: undefined, text: undefined };
  return { enabled: false, count: 0, text: '' };
}
export const boundaryRecord: Record<string, number> = { count: 0 };
Object.setPrototypeOf(boundaryRecord, { inherited: 7 });
export const nullableRecord: Record<string, number | boolean | string | null | undefined> =
  { absent: undefined, clear: null, enabled: false, count: 0, text: '' };
"#).unwrap();
    let source = r#"
import { inspect, nested, read, required, restStates, prefixed, flags, readFlags, boundaryRecord, nullableRecord } from "./foreign"
type Input = { label: Option<string>, clear: Settable<string> }
struct Label { label: Option<string> }
struct Required { clear: Settable<string> }
struct Flags { enabled: Option<boolean>, count: Option<number>, text: Option<string> }
export fn relayFlags(value: Flags): string { flags(value) }
export fn flagsBack(mode: number): Flags {
  const value = readFlags(mode)
  Flags { enabled: value.enabled, count: value.count, text: value.text }
}
export fn optionalFlagsBack(mode: number) { readFlags(mode) }
export fn recordPresent(key: string): boolean { Record.has(boundaryRecord, key) }
export fn recordLookup(key: string) { Record.get(boundaryRecord, key) }
export fn recordKeys() { Record.keys(boundaryRecord) }
export fn nullablePresent(key: string): boolean { Record.has(nullableRecord, key) }
export fn roundTrip(value: Required): Option<string | null> { required(value).clear }
struct Legacy { clear: Option<string | null> }
export fn legacy(value: Legacy): Option<string | null> { required(value).clear }
export fn mixed(left: Legacy, right: Required): string { restStates(left, right) }
export fn prefix(value: Required): string { prefixed(Some("set"), value) }
export fn empty(): string { prefixed() }
type Output = { label: Option<string>, clear: Option<string | null> }
export fn relay(value: Input): string { inspect(value) }
export fn relayNested(values: Array<Label>): string { nested(values) }
export fn readBack(): Output {
  const value = read(true)
  { label: value.label, clear: value.clear }
}
export fn readMissingBack() { read(false) }
export fn readRequiredBack(): Output {
  const value = read(false)
  { label: value.label, clear: value.clear }
}
"#;
    fs::write(root.join("main.tg"), source).unwrap();
    let compiled = PackageCompiler::new(root.to_owned())
        .in_revision()
        .compile_file(&root.join("main.tg"), source.into());
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
    let mixed = compiled.code.split("export function mixed").nth(1).unwrap();
    insta::assert_snapshot!(
        "rest_argument_conversion",
        mixed.split("\n}").next().unwrap()
    );
    fs::write(root.join("main.ts"), compiled.code).unwrap();
    fs::write(root.join("consumer.ts"), r#"
import { relay, relayNested, readBack, readMissingBack, readRequiredBack, roundTrip, legacy, mixed, relayFlags, flagsBack, optionalFlagsBack, recordPresent, recordLookup, recordKeys, nullablePresent } from './main.ts';
import { prefix, empty } from './main.ts';
function equal(actual: string, expected: string) {
  if (actual !== expected) throw Error(`${actual} !== ${expected}`);
}
equal(relay({ label: undefined, clear: undefined }), '{}');
if (false) {
  // @ts-expect-error null is not absence for a non-nullable label
  relay({ label: null, clear: undefined });
}
equal(relay({ label: undefined, clear: null }), '{"clear":null}');
if (false) {
  // @ts-expect-error The Settable field still requires an explicit key.
  relay({});
  // @ts-expect-error A required nullable field must retain its own key.
  roundTrip({});
}
equal(relay({ label: 'present', clear: 'set' }), '{"label":"present","clear":"set"}');
const input = { label: undefined, clear: undefined };
equal(relay(input), '{}');
if (!Object.hasOwn(input, 'label') || input.label !== undefined || !Object.hasOwn(input, 'clear')) throw Error('mutated input');
equal(mixed({ clear: null }, { clear: null }), 'null|null');
equal(prefix({ clear: null }), 'set:null');
equal(empty(), 'default:');
for (const clear of [undefined, null, '', 'set']) {
  let reads = 0;
  const received = roundTrip({ get clear() { reads++; return clear; } });
  if (reads !== 1 || received !== clear) throw Error('required tri-state field changed');
  if (legacy({}) !== undefined) throw Error('missing Option must be supplied as an own undefined');
  if (legacy({ clear }) !== clear) throw Error('Option payload changed');
}
const returned = readBack();
if (returned.label !== undefined || returned.clear !== null) throw Error('inbound optional states');
const missing: { label?: string | null | undefined; clear?: string | null | undefined } = readMissingBack();
if (Object.hasOwn(missing, 'label') || Object.hasOwn(missing, 'clear') || missing.label !== undefined || missing.clear !== undefined) throw Error('missing optional fields must remain omitted');
const required: { label?: string | undefined; clear?: string | null | undefined } = readRequiredBack();
if (!Object.hasOwn(required, 'label') || !Object.hasOwn(required, 'clear') || required.label !== undefined || required.clear !== undefined) throw Error('explicit structural conversion must construct required fields');
equal(relayNested([{ label: undefined }, { label: 'present' }]), '{}|{"label":"present"}');
equal(relayFlags({ enabled: false, count: 0, text: '' }), 'enabled:false|count:0|text:');
for (const absent of [undefined]) {
  equal(relayFlags({ enabled: absent, count: absent, text: absent }), 'enabled:omitted|count:omitted|text:omitted');
}
for (const mode of [0, 1, 2]) {
  const value = flagsBack(mode);
  for (const key of ['enabled', 'count', 'text'] as const) {
    if (Object.hasOwn(value, key) !== (mode === 2)) throw Error('constructor failed to omit absent options');
  }
  if (mode === 2) {
    if (value.enabled !== false || value.count !== 0 || value.text !== '') throw Error('falsy inbound payload lost');
  } else if (value.enabled !== undefined || value.count !== undefined || value.text !== undefined) {
    throw Error('inbound absence changed');
  }
  const optional = optionalFlagsBack(mode);
  for (const key of ['enabled', 'count', 'text'] as const) {
    // Reading a present undefined must not erase the own key.
    if (Object.hasOwn(optional, key) !== (mode !== 0)) throw Error('optional own key state changed');
  }
}
if (!recordPresent('count') || recordLookup('count') !== 0) throw Error('record falsy payload');
for (const key of ['missing', 'inherited', 'toString', '__proto__']) {
  if (recordPresent(key) || recordLookup(key) !== undefined) throw Error(`record inherited ${key}`);
}
equal(recordKeys().join('|'), 'count');
for (const key of ['absent', 'clear', 'enabled', 'count', 'text']) {
  if (!nullablePresent(key)) throw Error(`present nullable key ${key}`);
}
if (nullablePresent('missing')) throw Error('absent nullable key');
// Strict callers must retain nullable input and required structural keys.
// @ts-expect-error Option<boolean> does not accept a string.
relayFlags({ enabled: '', count: 0, text: '' });
equal(relayFlags({}), 'enabled:omitted|count:omitted|text:omitted');
"#).unwrap();
    let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules/typescript/bin/tsc");
    let checked = Command::new("bun")
        .arg(tsc)
        .args([
            "--strict",
            "--exactOptionalPropertyTypes",
            "--noUncheckedIndexedAccess",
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
fn record_lookup_does_not_change_unrelated_optional_boolean_inference() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("foreign.ts"),
        r#"
export function read(): { enabled?: boolean | undefined } { return { enabled: false }; }
export const numbers: Record<string, number> = { zero: 0 };
"#,
    )
    .unwrap();
    let source = r#"
import { read, numbers } from "./foreign"
struct Flags { enabled: Option<boolean> }
export fn readBack(): Flags {
  const value = read()
  Flags { enabled: value.enabled }
}
export fn lookup(key: string) { Record.get(numbers, key) }
"#;
    fs::write(root.join("main.tg"), source).unwrap();
    let compiled = PackageCompiler::new(root.to_owned())
        .in_revision()
        .compile_file(&root.join("main.tg"), source.into());
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
}

#[test]
fn required_key_array_adaptation_preserves_foreign_mutations_and_access_order() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("foreign.ts"), r#"
export function append(values: { value: number | null | undefined }[]): void {
  for (let index = 0; index < values.length; index++) {
    if (index in values && !Object.hasOwn(values[index], 'value')) throw Error('missing required key');
  }
  values.push({value: 2});
}
export function capture(values: { value: number | null | undefined }[]): { value: number | null | undefined }[] {
  append(values);
  return values;
}
"#).unwrap();
    let source = r#"
import { append, capture } from "./foreign"
struct Entry { value: Option<number | null> }
export fn mutate(values: Array<Entry>) { append(values) }
export fn converted(values: Array<Entry>) { capture(values) }
"#;
    fs::write(root.join("main.tg"), source).unwrap();
    let output = PackageCompiler::new(root.to_owned())
        .in_revision()
        .compile_file(&root.join("main.tg"), source.into());
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    fs::write(root.join("main.ts"), output.code).unwrap();
    fs::write(root.join("consumer.ts"), r#"
import { mutate, converted } from './main.ts';
for (const value of [undefined, null, 0]) {
  const values = [{value}];
  mutate(values);
  if (values.length !== 2 || values[1]?.value !== 2 || values[0]?.value !== value) throw Error('foreign mutation lost');
}
const sparse = new Array(3);
sparse[1] = {value: undefined};
mutate(sparse);
if (sparse.length !== 4 || 0 in sparse || 2 in sparse || sparse[3].value !== 2) throw Error('sparse identity');
const events: string[] = [];
const values = new Array(3);
Object.defineProperty(values, 0, {get() {events.push('first'); return {get value() {events.push('value'); return undefined;}};}});
Object.defineProperty(values, 1, {get() {events.push('second'); return {};}});
const adapted = converted(values);
if (events.join('|') !== 'first|second') throw Error('repeated or reordered element reads: '+events);
if (adapted === values || values.length !== 3 || adapted.length !== 4 || !Object.hasOwn(adapted[1], 'value') || adapted[1].value !== undefined || 2 in adapted) throw Error('required adaptation or sparse semantics');
const canonical = new Array(1);
let reads = 0;
Object.defineProperty(canonical, 0, {get() {reads++; return {value: null};}});
if (converted(canonical) !== canonical || reads !== 2 || canonical.length !== 2) throw Error('accessor identity');
"#).unwrap();
    let run = Command::new("bun")
        .arg("consumer.ts")
        .current_dir(root)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
}
