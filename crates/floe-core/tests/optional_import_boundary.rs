#![cfg(feature = "native")]

use floe_core::build::PackageCompiler;
use std::{fs, process::Command};

#[test]
fn optional_import_properties_omit_option_absence_but_preserve_clear() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("foreign.ts"), r#"
export function inspect(value: { label?: string; clear?: string | null }): string {
  if (Object.hasOwn(value, 'label') && typeof value.label !== 'string') throw Error('invalid optional label');
  return JSON.stringify(value);
}
export function restStates(...values: { clear: string | null | undefined }[]): string {
  return values.map(({clear}) => String(clear)).join('|');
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
"#).unwrap();
    let source = r#"
import trusted { inspect, nested, read, required, restStates } from "./foreign"
typealias Input = { label: Option<string>, clear: Settable<string> }
type Label = { label: Option<string> }
type Required = { clear: Settable<string> }
export fn roundTrip(value: Required): Settable<string> { required(value).clear }
type Legacy = { clear: Option<string> }
export fn legacy(value: Legacy): Settable<string> { required(value).clear }
export fn mixed(left: Legacy, right: Required): string { restStates(left, right) }
export fn relay(value: Input): string { inspect(value) }
export fn relayNested(values: Array<Label>): string { nested(values) }
export fn readBack(): Input {
  const value = read(true)
  { label: value.label, clear: value.clear }
}
export fn readMissingBack() { read(false) }
export fn readRequiredBack(): Input {
  const value = read(false)
  { label: value.label, clear: value.clear }
}
"#;
    fs::write(root.join("main.fl"), source).unwrap();
    let compiled = PackageCompiler::new(root.to_owned())
        .in_revision()
        .compile_file(&root.join("main.fl"), source.into());
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
    fs::write(root.join("main.ts"), compiled.code).unwrap();
    fs::write(root.join("consumer.ts"), r#"
import { relay, relayNested, readBack, readMissingBack, readRequiredBack, roundTrip, legacy, mixed } from './main.ts';
function equal(actual: string, expected: string) {
  if (actual !== expected) throw Error(`${actual} !== ${expected}`);
}
equal(relay({ label: null, clear: undefined }), '{}');
equal(relay({ label: undefined, clear: null }), '{"clear":null}');
equal(relay({ label: 'present', clear: 'set' }), '{"label":"present","clear":"set"}');
const input = { label: null, clear: undefined };
equal(relay(input), '{}');
if (!Object.hasOwn(input, 'label') || input.label !== null || !Object.hasOwn(input, 'clear')) throw Error('mutated input');
equal(mixed({ clear: null }, { clear: null }), 'undefined|null');
for (const clear of [undefined, null, '', 'set']) {
  let reads = 0;
  const received = roundTrip({ get clear() { reads++; return clear; } });
  if (reads !== 1 || received !== clear) throw Error('required tri-state field changed');
  if (legacy({ clear }) !== (clear ?? undefined)) throw Error('Option absence became Clear');
}
const returned = readBack();
if (returned.label !== undefined || returned.clear !== null) throw Error('inbound optional states');
const missing: { label?: string | null | undefined; clear?: string | null | undefined } = readMissingBack();
if (Object.hasOwn(missing, 'label') || Object.hasOwn(missing, 'clear') || missing.label !== undefined || missing.clear !== undefined) throw Error('missing optional fields must remain omitted');
const required: { label: string | null | undefined; clear: string | null | undefined } = readRequiredBack();
if (!Object.hasOwn(required, 'label') || !Object.hasOwn(required, 'clear') || required.label !== undefined || required.clear !== undefined) throw Error('explicit structural conversion must construct required fields');
equal(relayNested([{ label: null }, { label: undefined }, { label: 'present' }]), '{}|{}|{"label":"present"}');
"#).unwrap();
    let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules/typescript/bin/tsc");
    let checked = Command::new("bun")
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
