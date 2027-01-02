#![cfg(feature = "native")]

use std::fs;
use tangi_core::build::PackageCompiler;

fn compile(root: &std::path::Path, source: &str) -> tangi_core::build::CompiledFile {
    let path = root.join("main.tg");
    fs::write(&path, source).unwrap();
    PackageCompiler::new(root.to_owned())
        .in_revision()
        .compile_file(&path, source.to_owned())
}

fn run(source: &str, assertions: &str) {
    let dir = tempfile::tempdir().unwrap();
    let result = compile(dir.path(), source);
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
    fs::write(dir.path().join("main.ts"), &result.code).unwrap();
    let runner = dir.path().join("run.ts");
    fs::write(&runner, assertions).unwrap();
    let output = std::process::Command::new("bun")
        .arg(runner)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
        result.code
    );
}

#[test]
fn native_mutations_return_native_values_and_persistent_updates_do_not_alias() {
    run(
        r#"
export fn setValue(xs: Map<string, number>) { Map.set(xs, "a", 2) }
export fn withValue(xs: Map<string, number>) { Map.with(xs, "a", 3) }
export fn withoutValue(xs: Map<string, number>) { Map.without(xs, "a") }
export fn deleteValue(xs: Map<string, number>): boolean { Map.delete(xs, "a") }
export fn addValue(xs: Set<number>) { xs |> Set.add(2) }
export fn withItem(xs: Set<number>) { xs |> Set.with(3) }
export fn withoutItem(xs: Set<number>) { xs |> Set.without(1) }
export fn pushValue(xs: Array<number>): number { xs |> Array.push(2) }
export fn popValue(xs: Array<number>): Option<number> { Array.pop(xs) }
export fn sortValues(xs: Array<number>) { Array.sort(xs) }
export fn reverseValues(xs: Array<number>) { xs |> Array.reverse }
export fn extractedAdd(xs: Set<number>) { xs.add }
export fn extractedPush(xs: Array<number>) { xs.push }
"#,
        r#"
import * as api from './main.ts';
const map = new Map([['a', 1]]);
if (api.setValue(map) !== map || map.get('a') !== 2) throw Error('Map.set identity');
const updated = api.withValue(map);
if (updated === map || updated.get('a') !== 3 || map.get('a') !== 2) throw Error('Map.with alias');
if (api.withoutValue(map).has('a') || !map.has('a')) throw Error('Map.without alias');
if (!api.deleteValue(map) || api.deleteValue(map)) throw Error('Map.delete boolean');
const set = new Set([1]);
if (api.addValue(set) !== set || !set.has(2)) throw Error('Set.add identity');
if (!api.withItem(set).has(3) || set.has(3)) throw Error('Set.with alias');
if (api.withoutItem(set).has(1) || !set.has(1)) throw Error('Set.without alias');
const add = api.extractedAdd(set);
if (add !== set.add) throw Error('Set.add was rebound');
let addLostReceiver = false;
try { add(4); } catch (error) { if (!(error instanceof TypeError)) throw error; addLostReceiver = true; }
if (!addLostReceiver || set.has(4)) throw Error('Set.add retained an implicit receiver');
if (add.call(set, 4) !== set || !set.has(4)) throw Error('explicit Set.add receiver');
const array = [2, 10];
if (api.pushValue(array) !== 3 || api.popValue(array) !== 2) throw Error('Array push/pop');
if (api.sortValues(array) !== array || array.join() !== '10,2') throw Error('native sort');
if (api.reverseValues(array) !== array || array.join() !== '2,10') throw Error('native reverse');
const push = api.extractedPush(array);
if (push !== array.push) throw Error('Array.push was rebound');
let pushLostReceiver = false;
try { push(5); } catch (error) { if (!(error instanceof TypeError)) throw error; pushLostReceiver = true; }
if (!pushLostReceiver || array.length !== 2) throw Error('Array.push retained an implicit receiver');
if (push.call(array, 5) !== 3 || array[2] !== 5) throw Error('explicit Array.push receiver');
"#,
    );
}

#[test]
fn iteration_is_live_and_spread_is_an_explicit_snapshot() {
    run(
        r#"
export fn live(xs: Map<string, number>): Array<string> {
    const seen: Array<string> = []
    for (key, value) in xs {
        seen.push(`${key}:${value}`)
        if key == "a" { Map.set(xs, "b", 2) } else { xs }
    }
    seen
}
export fn snapshot(xs: Map<string, number>): Array<string> {
    const entries = [...xs]
    const seen: Array<string> = []
    for (key, value) in entries {
        seen.push(`${key}:${value}`)
        Map.set(xs, "c", 3)
    }
    seen
}
export fn setItems(xs: Set<number>): Array<number> {
    const seen: Array<number> = []
    for item in xs { seen.push(item) }
    seen
}
export fn iteratorItems(xs: Map<string, number>): Array<string> {
    const seen: Array<string> = []
    for key in xs.keys() { seen.push(key) }
    seen
}
"#,
        r#"
import { live, snapshot, setItems, iteratorItems } from './main.ts';
const map = new Map([['a', 1]]);
if (live(map).join() !== 'a:1,b:2') throw Error('map iteration was snapshotted');
if (snapshot(map).join() !== 'a:1,b:2' || !map.has('c')) throw Error('explicit snapshot was live');
if (setItems(new Set([2, 1])).join() !== '2,1') throw Error('set iteration order');
if (iteratorItems(map).join() !== 'a,b,c') throw Error('native iterator');
"#,
    );
}

#[test]
fn async_iteration_awaits_values_and_preserves_rejection_identity() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("source.ts"),
        r#"
export async function* values(): AsyncGenerator<number> { yield 1; yield 2; }
export const failure = new Error('iterator rejection');
export async function* rejected(): AsyncGenerator<number> { yield 1; throw failure; }
"#,
    )
    .unwrap();
    let result = compile(
        dir.path(),
        r#"
import { values, rejected } from "./source"
export fn collect(): Promise<Array<number>> {
    const seen: Array<number> = []
    for await item in values() { seen.push(item) }
    seen
}
export fn reject(): Promise<Array<number>> {
    const seen: Array<number> = []
    for await item in rejected() { seen.push(item) }
    seen
}
"#,
    );
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
    fs::write(dir.path().join("main.ts"), result.code).unwrap();
    fs::write(dir.path().join("run.ts"), r#"
import { collect, reject } from './main.ts';
import { failure } from './source.ts';
if ((await collect()).join() !== '1,2') throw Error('async iteration');
try { await reject(); throw Error('lost rejection'); } catch (error) { if (error !== failure) throw error; }
"#).unwrap();
    let output = std::process::Command::new("bun")
        .arg(dir.path().join("run.ts"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn readonly_receivers_reject_native_mutations_in_direct_and_pipe_forms() {
    for source in [
        "export fn f(xs: ReadonlyMap<string, number>) { Map.set(xs, \"a\", 1) }",
        "export fn f(xs: ReadonlySet<number>) { xs |> Set.add(1) }",
        "export fn f(xs: ReadonlyArray<number>) { Array.reverse(xs) }",
        "export fn f(xs: ReadonlyMap<string, number>) { xs.getOrInsertComputed(\"a\", (key) => 1) }",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let result = compile(dir.path(), source);
        assert!(result.has_errors(), "accepted readonly mutation: {source}");
        assert!(
            result
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.message.contains("readonly")),
            "{:?}",
            result.diagnostics
        );
    }
}

#[test]
fn constructing_a_dual_signature_global_survives_symbol_imports() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("consumer.ts"),
        "export function store(value: Date) { return value.getTime(); }",
    )
    .unwrap();
    let result = compile(
        dir.path(),
        r#"
import { store } from "./consumer"
export fn branch(flag: boolean): Date {
    if flag {
        const stamp = Option.unwrapOrElse(None, () => new Date())
        stamp
    } else {
        const stamp = new Date(0)
        stamp
    }
}
export fn persist(input: Option<number>): number {
    const stamp = new Date()
    store(Option.unwrapOrElse(None, () => stamp))
}
"#,
    );
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
    assert!(result.code.contains("new Date()"));
}

#[test]
fn date_now_is_milliseconds_and_foreign_constructors_remain_objects() {
    run(
        r#"
export fn now(): number { Date.now() }
export fn emptyDate() { new Date() }
export fn epochDate() { new Date(0) }
export fn textDate() { new Date("2024-01-02T00:00:00.000Z") }
export fn civilDate() { new Date(2024, 0, 2) }
"#,
        r#"
import { now, emptyDate, epochDate, textDate, civilDate } from './main.ts';
const before = Date.now(); const timestamp = now();
if (typeof timestamp !== 'number' || timestamp < before || timestamp > Date.now()) throw Error('Date.now milliseconds');
if (!(emptyDate() instanceof Date) || epochDate().getTime() !== 0) throw Error('Date constructors');
if (textDate().toISOString() !== '2024-01-02T00:00:00.000Z' || civilDate().getFullYear() !== 2024) throw Error('Date overloads');
"#,
    );
}

#[test]
fn computed_insertion_uses_the_host_implementation_without_a_polyfill() {
    run(
        r#"
export fn computed(xs: Map<string, number>, compute: (string) -> number): number {
    Map.getOrInsertComputed(xs, "a", compute)
}
export fn nativeComputed(xs: Map<string, number>, compute: (string) -> number): number {
    xs.getOrInsertComputed("a", compute)
}
"#,
        r#"
import { computed, nativeComputed } from './main.ts';
if (typeof Map.prototype.getOrInsertComputed === 'function') {
    for (const insert of [computed, nativeComputed]) {
        const map = new Map(); let calls = 0;
        if (insert(map, key => { calls++; if (key !== 'a') throw Error('wrong key'); return 3; }) !== 3) throw Error('insertion result');
        if (map.get('a') !== 3 || insert(map, () => { throw Error('computed existing key'); }) !== 3 || calls !== 1) throw Error('computed existing key');
        const failure = Error('compute failure'); const empty = new Map();
        try { insert(empty, () => { throw failure; }); throw Error('missing throw'); }
        catch (error) { if (error !== failure || empty.has('a')) throw error; }
    }
}
"#,
    );
}

#[test]
fn propagation_inside_a_live_loop_exits_the_enclosing_function() {
    run(
        r#"
export fn collect(xs: Array<Result<number, string>>): Result<Array<number>, string> {
    const seen: Array<number> = []
    for item in xs { seen.push(item?) }
    Ok(seen)
}
"#,
        r#"
import { collect } from './main.ts';
const failure = { ok: false, error: 'stop' };
const values = [{ ok: true, value: 1 }, failure];
Object.defineProperty(values, 2, { get() { throw Error('continued after failure'); } });
if (collect(values) !== failure) throw Error('loop propagation identity');
const result = collect([{ ok: true, value: 1 }, { ok: true, value: 2 }]);
if (!result.ok || result.value.join() !== '1,2') throw Error('successful loop');
"#,
    );
}

#[test]
fn platform_namespaces_and_generic_constructors_use_declared_target_surfaces() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("tsconfig.json"), r#"{"compilerOptions":{"target":"ESNext","lib":["ESNext"],"strict":true},"include":["*.ts","*.tg"]}"#).unwrap();
    fs::write(
        dir.path().join("platform.ts"),
        r#"
export const available = true;
declare global {
    namespace Temporal {
        class PlainDate {
            constructor(year: number, month: number, day: number);
            static from(value: string): PlainDate;
            readonly year: number;
        }
    }
}
export class Box<T> { constructor(public value: T) {} }
"#,
    )
    .unwrap();
    let result = compile(
        dir.path(),
        r#"
import { available, Box } from "./platform"
export fn date() { Temporal.PlainDate.from("2024-01-02") }
export fn constructedDate() { new Temporal.PlainDate(2024, 1, 2) }
export fn generic(): string { new Box<string>("value").value }
export fn targetAvailable(): boolean { available }
"#,
    );
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
    let invalid = compile(
        dir.path(),
        r#"
import { available } from "./platform"
export fn date() { Temporal.PlainDate.from(123) }
export fn targetAvailable(): boolean { available }
"#,
    );
    assert!(
        invalid.has_errors(),
        "accepted an invalid platform overload"
    );
}

#[test]
fn array_mutator_optional_and_rest_arguments_keep_native_results() {
    run(
        r#"
export fn append(xs: Array<number>): number { xs.push(3, 4) }
export fn emptyAppend(xs: Array<number>): number { xs.push() }
export fn prepend(xs: Array<number>): number { xs.unshift(0, 1) }
export fn splice(xs: Array<number>): Array<number> { xs.splice(1, 2, 8, 9) }
export fn tail(xs: Array<number>): Array<number> { xs.splice(1) }
export fn fill(xs: Array<number>): Array<number> { xs.fill(7, 1) }
export fn copy(xs: Array<number>): Array<number> { xs.copyWithin(1, 2) }
"#,
        r#"
import * as api from './main.ts';
const values = [1, 2];
if (api.emptyAppend(values) !== 2 || api.append(values) !== 4 || values.join() !== '1,2,3,4') throw Error('push rest');
if (api.prepend(values) !== 6 || values.join() !== '0,1,1,2,3,4') throw Error('unshift rest');
if (api.splice(values).join() !== '1,1' || values.join() !== '0,8,9,2,3,4') throw Error('splice rest');
if (api.tail(values).join() !== '8,9,2,3,4' || values.join() !== '0') throw Error('splice optional');
const filled = [1, 2, 3];
if (api.fill(filled) !== filled || filled.join() !== '1,7,7') throw Error('fill identity');
const copied = [1, 2, 3, 4];
if (api.copy(copied) !== copied || copied.join() !== '1,3,4,4') throw Error('copyWithin identity');
"#,
    );
}

#[test]
fn async_iteration_of_sync_iterables_awaits_each_payload() {
    run(
        r#"
export fn collect(xs: Array<Promise<number>>): Promise<Array<number>> {
    const seen: Array<number> = []
    for await item in xs { seen.push(item) }
    seen
}
"#,
        r#"
import { collect } from './main.ts';
if ((await collect([Promise.resolve(2), Promise.resolve(1)])).join() !== '2,1') throw Error('awaited sync iterable payloads');
const failure = Error('rejected payload');
try { await collect([Promise.reject(failure)]); throw Error('lost payload rejection'); }
catch (error) { if (error !== failure) throw error; }
"#,
    );
}

#[test]
fn temporal_requires_a_target_that_declares_it() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("tsconfig.json"),
        r#"{"compilerOptions":{"target":"ES2023","lib":["ES2023"],"types":[]},"include":["*.tg"]}"#,
    )
    .unwrap();
    let result = compile(
        dir.path(),
        "export fn date() { Temporal.Now.plainDateISO() }",
    );
    assert!(
        result.has_errors(),
        "accepted an unavailable Temporal target"
    );
}

#[test]
fn foreign_structural_iterables_keep_the_native_element_type() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("sequence.ts"),
        r#"
export class Sequence {
    *[Symbol.iterator](): Generator<number> { yield 2; yield 4; }
}
export const sequence = new Sequence();
export class NotIterable { value = 1; }
"#,
    )
    .unwrap();
    let result = compile(
        dir.path(),
        r#"
import { sequence, Sequence } from "./sequence"
export fn values(): Array<number> {
    const seen: Array<number> = []
    for item in sequence { seen.push(item) }
    seen
}
export fn parameter(source: Sequence): Array<number> {
    const seen: Array<number> = []
    for item in source { seen.push(item) }
    seen
}
"#,
    );
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
    fs::write(dir.path().join("main.ts"), result.code).unwrap();
    fs::write(dir.path().join("run.ts"), r#"
import { values, parameter } from './main.ts';
import { sequence } from './sequence.ts';
if (values().join() !== '2,4' || parameter(sequence).join() !== '2,4') throw Error('foreign iterable element type');
"#).unwrap();
    let output = std::process::Command::new("bun")
        .arg(dir.path().join("run.ts"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let invalid = compile(
        dir.path(),
        r#"
import { NotIterable } from "./sequence"
export fn values(source: NotIterable) { for item in source { item } }
"#,
    );
    assert!(
        invalid.has_errors(),
        "accepted a foreign non-iterable object"
    );
}

#[test]
fn foreign_readonly_map_names_do_not_acquire_native_map_identity() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("maps.ts"),
        r#"
export const mutable = new Map<string, number>();
export const readonlyMap: ReadonlyMap<string, number> = mutable;
"#,
    )
    .unwrap();
    for body in [
        "export fn value() { Map.get(readonlyMap, \"key\") }",
        "export fn value() { Map.has(readonlyMap, \"key\") }",
        "export fn value() { readonlyMap |> Map.get(\"key\") }",
        "export fn value() { readonlyMap |> Map.has(\"key\") }",
    ] {
        let source = format!("import {{ readonlyMap }} from \"./maps\"\n{body}");
        let result = compile(dir.path(), &source);
        assert!(
            result.has_errors(),
            "accepted a foreign ReadonlyMap as a native Map: {body}"
        );
    }
    let result = compile(
        dir.path(),
        r#"
import { mutable, readonlyMap } from "./maps"
export fn mutableValue(): Option<number> { Map.get(mutable, "key") }
export fn nativeReadonlyValue(xs: ReadonlyMap<string, number>): Option<number> { Map.get(xs, "key") }
export fn foreignMethod(): Option<number> { readonlyMap.get("key") }
"#,
    );
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
}

#[test]
fn indexed_foreign_elements_keep_their_own_method_authority() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("mapper.ts"),
        r#"
export interface Mapper {
    map<T extends "number" | "string">(key: T): T extends "number" ? number : string;
}
"#,
    )
    .unwrap();
    let source = r#"
import { Mapper } from "./mapper"
export fn select(items: Array<Mapper>): Option<number> { Some((items[0]?).map("number")) }
"#;
    let good = compile(dir.path(), source);
    assert!(!good.has_errors(), "{:?}", good.diagnostics);
    let bad = compile(
        dir.path(),
        &source.replace("map(\"number\")", "map(\"string\")"),
    );
    assert!(
        bad.has_errors(),
        "an indexed SDK map is not the native Array.map: {:?}",
        bad.diagnostics
    );
}
