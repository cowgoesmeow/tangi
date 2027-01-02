#![cfg(feature = "native")]

use std::{fs, path::Path, process::Command};
use tangi_core::build::PackageCompiler;

const FOREIGN: &str = r#"
export function optional(): { label?: string } { return {}; }
export function values(): readonly number[] { return [0, 4]; }
export function pair(): readonly [string, number] { return ['zero', 0]; }
export function mutableValues(): number[] { return Array.from(values()); }
export function mutablePair(): [string, number] {
  const [label, count] = pair();
  return [label, count];
}
export function sum(values: readonly number[]): number { return values.reduce((a, b) => a + b, 0); }
export function first(values: readonly [string, number]): string { return values[0]; }
export const dictionary: { [key: string]: number } = { zero: 0 };
export const mixed: { [key: string]: number; named: number } = { named: 1 };
export const readonlyDictionary: { readonly [key: string]: number } = { zero: 0 };
export type Counts = { [key: string]: number };
export interface Scores { readonly [key: string]: number }
export const counts: Counts = { zero: 0 };
export const scores: Scores = { zero: 0 };
type Labels = { label: string } & { [key: string]: string };
export function submit(input: Labels): string { return input.label; }
export function submitLabel(label: string, extra: string): string {
  return submit({ label, extra });
}
interface Detail { n: number }
export type Session = { detail: Detail; ids: readonly number[] } & { note?: string };
const singleton: Session = { detail: { n: 1 }, ids: [7] };
export function current(): Session { return singleton; }
export function isCurrent(value: Session): boolean { return value === singleton; }
export function read(input: { readonly [key: string]: number }): number { return input.zero ?? -1; }
export function readText(input: { readonly [key: string]: string }): string { return input.zero ?? ''; }
export const numeric: { [key: number]: number } = { 0: 0 };
// A typed adapter, not a cast: copy only own keys and preserve missing lookups.
export function dictionaryAdapter(): Record<string, number> {
  const result: Record<string, number> = {};
  for (const key of Object.keys(dictionary)) {
    const value = dictionary[key];
    if (value !== undefined) result[key] = value;
  }
  return result;
}
"#;

fn compile(root: &Path, source: &str) -> tangi_core::build::CompiledFile {
    let path = root.join("main.tg");
    fs::write(&path, source).unwrap();
    PackageCompiler::new(root.to_owned())
        .in_revision()
        .compile_file(&path, source.into())
}

fn strict_and_runtime(root: &Path, consumer: &str) {
    fs::write(root.join("consumer.ts"), consumer).unwrap();
    let declarations = tangi_core::interop::native::Project::open(root)
        .unwrap()
        .emit(
            &std::collections::BTreeMap::from([(
                "main.tsx".into(),
                fs::read_to_string(root.join("main.ts")).unwrap(),
            )]),
            false,
        )
        .unwrap()
        .remove(Path::new("main.d.ts"))
        .unwrap();
    fs::write(root.join("main.d.tg.ts"), declarations).unwrap();
    fs::write(
        root.join("declaration-consumer.ts"),
        consumer.replace("'./main.ts'", "'./main.d.tg'"),
    )
    .unwrap();
    let tsc = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../node_modules/typescript/bin/tsc");
    let output = Command::new("bun")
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
        .arg(root.join("declaration-consumer.ts"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let output = Command::new("bun")
        .arg(root.join("consumer.ts"))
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
fn null_is_a_payload_and_not_a_missing_value() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let compiled = compile(
        root,
        r#"
export fn describe(value: Option<number | null>): string {
    match value {
        None -> "missing",
        Some(null) -> "cleared",
        Some(n) -> `value: ${n}`,
    }
}
export fn price(value: number | null): number {
    if value == null { 0 } else { value + 1 }
}
export fn fallback(value: Option<number | null>): number | null {
    Option.unwrapOr(value, 42)
}
type Nil = null
export fn nil(raw: unknown): Result<Nil | null, Error> { parse<Nil | null>(raw) }
export fn empty(x: Option<number>): boolean { Option.toNullable(x) == null }
export fn mapped(x: Option<number | null>): ((number | null) -> number) -> Option<number> { Option.map(x, _) }
export fn present(): Option<number | null> { Some(null) }
export fn equal(a: Option<number | null>, b: Option<number | null>): boolean { a == b }
"#,
    );
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
    fs::write(root.join("main.ts"), compiled.code).unwrap();
    strict_and_runtime(
        root,
        r#"
import { nil, empty, mapped, describe, price, fallback, present, equal } from './main.ts';
if (!nil(null).ok || nil(1).ok) throw Error('alias');
if (empty(0) || empty(5) || !empty(undefined)) throw Error('conversion grouping');
if (mapped(null)(n => n ?? 1) !== 1 || mapped(undefined)(() => 3) !== undefined) throw Error('partial');
if (describe(null) !== 'cleared' || describe(undefined) !== 'missing' || describe(0) !== 'value: 0') throw Error('pattern');
if (price(null) !== 0 || price(5) !== 6) throw Error('narrowing');
if (fallback(null) !== null || fallback(undefined) !== 42 || present() !== null) throw Error('erasure');
if (equal(null, undefined) || !equal(null, null)) throw Error('equality');
if (false) {
  // @ts-expect-error a required nullable number is not optional
  price(undefined);
  // @ts-expect-error a nullable Option cannot discard its null payload
  const absentOnly: number | undefined = present();
}
"#,
    );
}

#[test]
fn optional_and_readonly_shapes_preserve_strict_consumer_contracts() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("foreign.ts"), FOREIGN).unwrap();
    let compiled = compile(
        root,
        r#"
import { optional, values, pair, sum, first, dictionaryAdapter, mutableValues, mutablePair } from "./foreign"
export fn label() { optional().label }
export fn numbers() { values() }
export fn tuple() { pair() }
export fn copiedNumbers(): Array<number> { mutableValues() }
export fn copiedTuple() { mutablePair() }
export fn total(): number { sum([0, 4]) }
export fn name(): string { first(("zero", 0)) }
export fn lookup(key: string) { Record.get(dictionaryAdapter(), key) }
"#,
    );
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
    fs::write(root.join("main.ts"), compiled.code).unwrap();
    strict_and_runtime(
        root,
        r#"
import { label, numbers, tuple, total, name, lookup, copiedNumbers, copiedTuple } from './main.ts';
import { optional, dictionary, sum, first } from './foreign.ts';
const missing: string | null | undefined = label();
const array: readonly number[] = numbers();
const pair: readonly [string, number] = tuple();
if (missing !== undefined || array[0] !== 0 || pair[0] !== 'zero' || pair[1] !== 0 || total() !== 4 || name() !== 'zero') throw Error('direct shapes changed');
if (lookup('zero') !== 0 || lookup('missing') !== undefined || lookup('toString') !== undefined) throw Error('adapter missing or own-key semantics');
const copied = copiedNumbers();
copied.push(9);
const copiedPair = copiedTuple();
copiedPair[1] = 9;
if (copied[2] !== 9 || copiedPair[1] !== 9 || numbers()[1] !== 4 || tuple()[1] !== 0) throw Error('copy adapter changed source');
if (false) {
  // @ts-expect-error Missing optional properties cannot be assumed present.
  const required: string = label();
  // @ts-expect-error Optional TS reads carry undefined too.
  const foreignRequired: string = optional().label;
  // @ts-expect-error Unchecked array access carries undefined.
  const item: number = array[20];
  // @ts-expect-error Unchecked dictionary access carries undefined.
  const entry: number = dictionary['missing'];
  // @ts-expect-error The adapter lookup is an Option, not a guaranteed value.
  const adapted: number = lookup('missing');
  // @ts-expect-error Imported readonly arrays remain readonly to TS consumers.
  numbers().push(5);
  // @ts-expect-error Imported readonly tuples remain readonly to TS consumers.
  tuple()[1] = 2;
  // @ts-expect-error Fixed tuples cannot be indexed beyond their arity.
  pair[2];
  // @ts-expect-error Arrays passed to readonly inputs still require numeric elements.
  sum(['wrong']);
  // @ts-expect-error Tuple argument order is checked.
  first([0, 'wrong']);
}
"#,
    );
}

#[test]
fn unsafe_missing_property_and_shape_assumptions_are_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("foreign.ts"), FOREIGN).unwrap();
    for source in [
        "import { optional } from \"./foreign\"\nexport fn bad(): string { optional().label }",
        "import { optional } from \"./foreign\"\nexport fn bad() { optional().missing }",
        "import { sum } from \"./foreign\"\nexport fn bad() { sum([\"wrong\"]) }",
        "import { first } from \"./foreign\"\nexport fn bad() { first((0, \"wrong\")) }",
        "import { dictionaryAdapter } from \"./foreign\"\nexport fn bad(key: string): number { Record.get(dictionaryAdapter(), key) }",
        "import { dictionary } from \"./foreign\"\nexport fn bad(key: string): number { Record.get(dictionary, key) }",
        "import { mixed } from \"./foreign\"\nexport fn bad(key: string) { Record.get(mixed, key) }",
        "import { dictionary, readText } from \"./foreign\"\nexport fn bad() { readText(dictionary) }",
        "import { counts, readText } from \"./foreign\"\nexport fn bad() { readText(counts) }",
        "import { numeric } from \"./foreign\"\nexport fn bad(key: string) { Record.get(numeric, key) }",
        "import { submitLabel } from \"./foreign\"\nconst send = submitLabel\nexport fn bad() { send(\"only one\") }",
        "import { submitLabel } from \"./foreign\"\nconst send = submitLabel\nexport fn bad() { send(1, \"extra\") }",
        "import { submitLabel } from \"./foreign\"\nconst send = submitLabel\nexport fn bad() { send(\"ok\", 1) }",
    ] {
        let compiled = compile(root, source);
        assert!(compiled.has_errors(), "accepted unsafe source: {source}");
    }
}

#[test]
fn pure_string_index_signatures_support_checked_record_lookup_directly() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("foreign.ts"), FOREIGN).unwrap();
    let compiled = compile(
        root,
        r#"
import { dictionary, readonlyDictionary, read, counts, scores, submitLabel } from "./foreign"
const send = submitLabel
export fn openLabel(): string { send("ok", "extra") }
export fn named(): number { read(counts) + read(scores) }
export fn forwarded(): number { read(dictionary) }
export fn readonlyLookup(key: string) { Record.get(readonlyDictionary, key) }
export fn lookup(key: string) { Record.get(dictionary, key) }
export fn present(key: string): boolean { Record.has(dictionary, key) }
"#,
    );
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
    fs::write(root.join("main.ts"), compiled.code).unwrap();
    strict_and_runtime(
        root,
        r#"
import { lookup, present, forwarded, readonlyLookup, named, openLabel } from './main.ts';
import { submit } from './foreign.ts';
if (openLabel() !== submit({ label: 'ok', extra: 'extra' })) throw Error('indexed adapter changed label');
if (named() !== 0) throw Error('named dictionaries lost a value');
import { read, readText, dictionary } from './foreign.ts';
if (forwarded() !== read(dictionary) || forwarded() !== 0) throw Error('readonly reader lost a value');
if (readonlyLookup('zero') !== 0 || readonlyLookup('missing') !== undefined) throw Error('readonly lookup');
if (lookup('zero') !== 0 || !present('zero')) throw Error('falsy entry lost');
for (const key of ['missing', 'toString', '__proto__']) {
  if (lookup(key) !== undefined || present(key)) throw Error('missing entry assumed present');
}
if (false) {
  // @ts-expect-error An index signature does not make the required label optional.
  submit({ extra: 'valid' });
  // @ts-expect-error An explicit label must still be a string.
  submit({ label: 1, extra: 'valid' });
  // @ts-expect-error Extra keys must satisfy the string index.
  submit({ label: 'valid', extra: 1 });
  // @ts-expect-error Readonly access does not relax the element type.
  readText(dictionary);
  // @ts-expect-error Checked index lookup still carries absence.
  const required: number = lookup('missing');
}
"#,
    );
}

#[test]
fn aliased_intersections_preserve_sdk_identity_and_private_member_types() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("foreign.ts"), FOREIGN).unwrap();
    let compiled = compile(
        root,
        r#"
import { current, isCurrent } from "./foreign"
const load = current
const same = isCurrent
export fn session() { load() }
export fn retained(): boolean { same(load()) }
"#,
    );
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
    fs::write(root.join("main.ts"), compiled.code).unwrap();
    strict_and_runtime(
        root,
        r#"
import { session, retained } from './main.ts';
import { current } from './foreign.ts';
const n: number = session().detail.n;
if (!retained() || session() !== current() || n !== 1) throw Error('SDK identity changed');
if (false) {
  // @ts-expect-error The SDK returns a readonly collection.
  session().ids.push(2);
  // @ts-expect-error A private member type must not widen to any.
  const text: string = session().detail.n;
}
"#,
    );
}

#[test]
fn readonly_catalogs_flow_to_readonly_array_views_without_losing_field_checks() {
    let dir = tempfile::tempdir().unwrap();
    let source = r#"
type Station = { name: string, route: string }
const stations = readonly [{ name: "Alpha", route: "/alpha" }, { name: "Beta", route: "/beta" }]
export fn candidates(): ReadonlyArray<Station> { stations }
export fn view(input: ReadonlyArray<Readonly<Station>>): ReadonlyArray<Station> { input }
"#;
    let good = compile(dir.path(), source);
    assert!(!good.has_errors(), "{:?}", good.diagnostics);
    let mutable = compile(
        dir.path(),
        &source.replace(
            "candidates(): ReadonlyArray<Station>",
            "candidates(): Array<Station>",
        ),
    );
    assert!(
        mutable.has_errors(),
        "a readonly catalog must not become a mutable array"
    );
    let wrong = compile(dir.path(), &source.replace("route: \"/alpha\"", "route: 1"));
    assert!(
        wrong.has_errors(),
        "a readonly view must still verify every field type"
    );
}

#[test]
fn foreign_record_lookups_require_the_original_pure_string_index_contract() {
    let dir = tempfile::tempdir().unwrap();
    for (annotation, accepted) in [
        ("{ [key: string]: number }", true),
        ("{ readonly [key: string]: number }", true),
        ("{ [key: number]: number }", false),
        ("{ [key: string]: number; named: number }", false),
    ] {
        fs::write(dir.path().join("foreign.ts"),
            format!("export declare const dictionary: {annotation};\nexport type Dictionary = {annotation};")).unwrap();
        for expression in [
            "Record.get(dictionary, key)",
            "dictionary |> Record.get(key)",
        ] {
            let source = format!(
                "import {{ dictionary }} from \"./foreign\"\nexport fn lookup(key: string) {{ {expression} }}"
            );
            let compiled = compile(dir.path(), &source);
            assert_eq!(
                !compiled.has_errors(),
                accepted,
                "{annotation}: {:?}",
                compiled.diagnostics
            );
            if !accepted {
                assert!(
                    compiled
                        .diagnostics
                        .iter()
                        .any(|diagnostic| diagnostic.message.contains("Record")),
                    "{:?}",
                    compiled.diagnostics
                );
            }
        }
        let source = "import { Dictionary } from \"./foreign\"\nexport fn lookup(dictionary: Dictionary, key: string) { Record.get(dictionary, key) }";
        let compiled = compile(dir.path(), source);
        assert_eq!(
            !compiled.has_errors(),
            accepted,
            "{annotation}: {:?}",
            compiled.diagnostics
        );
    }
}
