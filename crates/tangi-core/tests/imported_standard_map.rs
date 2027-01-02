#![cfg(feature = "native")]

use std::fs;
use tangi_core::build::PackageCompiler;

fn fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("states.ts"),
        r#"
export const states: Map<string, string> = new Map([["ready", "yes"]]);
export const inferred = new Map([["ready", 1]]);
type Alias<K, V> = Map<K, V>;
export const aliased: Alias<string, boolean> = new Map();
export const readonly: ReadonlyMap<string, string> = states;
export const fake = { get: (key: string) => key, has: (key: string) => true };
"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("shadow.ts"),
        r#"
interface Map<K, V> { get(key: K): V; has(key: K): boolean }
export declare const shadow: Map<string, string>;
"#,
    )
    .unwrap();
    dir
}

fn compile(root: &std::path::Path, imports: &str, body: &str) -> tangi_core::build::CompiledFile {
    let source = format!("{imports}\n{body}\n");
    let path = root.join("main.tg");
    fs::write(&path, &source).unwrap();
    PackageCompiler::new(root.to_owned())
        .in_revision()
        .compile_file(&path, source)
}

#[test]
fn imported_pipes_preserve_await_context_and_literal_types() {
    let dir = fixture();
    fs::write(
        dir.path().join("calls.ts"),
        r#"
export function add(a: number, b: number): number { return a + b; }
export function choose(mode: "read" | "write"): string { return mode; }
"#,
    )
    .unwrap();
    let result = compile(
        dir.path(),
        r#"import { add, choose } from "./calls""#,
        r#"
export async fn run(p: Promise<number>): number { 1 |> add(p |> await) }
export async fn ordered(p: Promise<number>): number { add(1, 2) |> add(p |> await) }
export fn mode(): string { "read" |> choose() }
"#,
    );
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
    assert_typescript(&dir, &result);
    assert_runtime(
        &dir,
        r#"
import { run, ordered, mode } from './main.ts';
if (await ordered(Promise.resolve(2)) !== 5) throw Error('await inside capture');
if (await run(Promise.resolve(2)) !== 3 || mode() !== 'read') throw Error('imported pipe');
"#,
    );
}

#[test]
fn search_captures_a_live_needle_before_reading_the_first_element() {
    let dir = fixture();
    fs::write(
        dir.path().join("search.ts"),
        r#"
export let needle = 1;
export const data: number[] = [];
Object.defineProperty(data, 0, { get() { needle = 2; return 1; } });
export function reset() { needle = 1; }
"#,
    )
    .unwrap();
    let result = compile(
        dir.path(),
        r#"import { data, needle } from "./search""#,
        r#"
export fn position(): Option<number> { Array.indexOf(data, needle) }
export fn present(): boolean { data |> Array.contains(needle) }
"#,
    );
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
    assert_typescript(&dir, &result);
    assert_runtime(
        &dir,
        r#"
import { position, present } from './main.ts';
import { reset } from './search.ts';
if (position() !== 0) throw Error('late index needle');
reset();
if (!present()) throw Error('late membership needle');
"#,
    );
}

#[test]
fn imported_records_only_expose_own_entries() {
    let dir = fixture();
    fs::write(
        dir.path().join("prices.ts"),
        r#"export let prices: Record<string, number> = { free: 0, constructor: 7 };
export function change(): string { prices = { free: 2 }; return 'free'; }"#,
    )
    .unwrap();
    let result = compile(
        dir.path(),
        r#"import { prices, change } from "./prices""#,
        r#"
export fn price(key: string): Option<number> { prices |> Record.get(key) }
export fn present(key: string): boolean { Record.has(prices, key) }
export fn beforeChange(): Option<number> { Record.get(prices, change()) }
"#,
    );
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
    assert_typescript(&dir, &result);
    assert_runtime(
        &dir,
        r#"
import { price, present, beforeChange } from './main.ts';
for (const key of ['toString', 'valueOf', 'missing']) {
  if (present(key) || price(key) !== undefined) throw Error(key);
}
if (!present('free') || price('free') !== 0 || price('constructor') !== 7) throw Error('own key');
if (beforeChange() !== 0 || price('free') !== 2) throw Error('evaluation order');
"#,
    );
}

#[test]
fn imported_standard_maps_keep_key_value_identity_and_typescript_methods() {
    let dir = fixture();
    let result = compile(
        dir.path(),
        "import { states, inferred, aliased } from \"./states\"",
        r#"
export fn lookup(key: string): Option<string> { Map.get(states, key) }
export fn present(key: string): boolean { Map.has(states, key) }
export fn numeric(key: string): Option<number> { Map.get(inferred, key) }
export fn alias(key: string): Option<boolean> { Map.get(aliased, key) }
export fn method(key: string): Option<string> { states.get(key) }
export fn methodHas(key: string): boolean { states.has(key) }
export fn update(key: string, value: string): Map<string, string> { Map.set(states, key, value) }
export fn keys(): Array<string> { Map.keys(states) }
 "#,
    );
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
    assert_typescript(&dir, &result);
}

fn assert_typescript(dir: &tempfile::TempDir, result: &tangi_core::build::CompiledFile) {
    fs::write(dir.path().join("main.ts"), &result.code).unwrap();
    let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules/typescript/bin/tsc");
    let checked = std::process::Command::new("bun")
        .arg(tsc)
        .args([
            "--noEmit",
            "--strict",
            "--target",
            "ES2022",
            "--module",
            "ESNext",
            "--moduleResolution",
            "bundler",
            "--skipLibCheck",
        ])
        .arg(dir.path().join("main.ts"))
        .output()
        .unwrap();
    assert!(
        checked.status.success(),
        "{}{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
}

#[test]
fn imported_maps_reject_wrong_keys_values_and_mutable_map_impostors() {
    let dir = fixture();
    for (name, body) in [
        (
            "states",
            "export fn wrongKey(): Option<string> { Map.get(states, 1) }",
        ),
        (
            "states",
            "export fn wrongValue(): Option<number> { Map.get(states, \"ready\") }",
        ),
        (
            "states",
            "export fn wrongSet() { Map.set(states, \"ready\", 1) }",
        ),
        (
            "readonly",
            "export fn readOnly(): boolean { Map.has(readonly, \"ready\") }",
        ),
        (
            "fake",
            "export fn structural(): boolean { Map.has(fake, \"ready\") }",
        ),
        (
            "shadow",
            "export fn shadowed(): boolean { Map.has(shadow, \"ready\") }",
        ),
    ] {
        let module = if name == "shadow" { "shadow" } else { "states" };
        let result = compile(
            dir.path(),
            &format!("import {{ {name} }} from \"./{module}\""),
            body,
        );
        assert!(result.has_errors(), "accepted {body}");
    }
}

#[test]
fn imported_literal_maps_accept_evidence_without_widening_arbitrary_strings() {
    let dir = fixture();
    fs::write(
        dir.path().join("literal.ts"),
        r#"
export const states = new Map<"ready" | "pending", "yes" | "no">();
"#,
    )
    .unwrap();
    let imports = "import { states } from \"./literal\"";
    let result = compile(
        dir.path(),
        imports,
        r#"
export fn direct(): boolean { Map.has(states, "ready") }
export fn piped(): boolean { states |> Map.has("pending") }
export fn lookup() { Map.get(states, "ready") }
export fn update() { Map.set(states, "ready", "yes") }
export fn updatePiped() { states |> Map.set("pending", "no") }
export fn pipedKey(): boolean { "ready" |> Map.has(states, _) }
export fn pipedValue() { "yes" |> Map.set(states, "ready", _) }
"#,
    );
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
    assert_typescript(&dir, &result);
    for body in [
        "export fn wrong(): boolean { Map.has(states, \"missing\") }",
        "export fn wrong(): boolean { states |> Map.has(\"missing\") }",
        "export fn wide(key: string): boolean { Map.has(states, key) }",
        "export fn wide(key: string): boolean { states |> Map.has(key) }",
        "export fn wrong() { Map.set(states, \"ready\", \"maybe\") }",
        "export fn wrong() { states |> Map.set(\"ready\", \"maybe\") }",
        "export fn wrong(): boolean { \"missing\" |> Map.has(states, _) }",
        "export fn wide(key: string): boolean { key |> Map.has(states, _) }",
        "export fn wrong() { \"maybe\" |> Map.set(states, \"ready\", _) }",
        "export fn wide(value: string) { Map.set(states, \"ready\", value) }",
    ] {
        let result = compile(dir.path(), imports, body);
        assert!(result.has_errors(), "accepted {body}");
    }
}

#[test]
fn local_map_aliases_keep_native_member_signatures() {
    let dir = fixture();
    let imports = "import { states } from \"./states\"";
    let result = compile(
        dir.path(),
        imports,
        r#"
const local = states
export fn lookup(key: string): Option<string> { local.get(key) }
export fn present(key: string): boolean { local.has(key) }
export fn size(): number { local.size }
export fn update(key: string, value: string): Map<string, string> { local.set(key, value) }
export fn remove(key: string): boolean { local.delete(key) }
export fn clear() { local.clear() }
export fn visit(callback: (string, string, Map<string, string>) -> ()) { local.forEach(callback) }
export fn visitWithThis(callback: (string, string, Map<string, string>) -> (), context: string) { local.forEach(callback, context) }
"#,
    );
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
    assert_typescript(&dir, &result);
    for body in [
        "const local = states\nexport fn wrongKey(): Option<string> { local.get(1) }",
        "const local = states\nexport fn wrongResult(): Option<number> { local.get(\"ready\") }",
        "const local = states\nexport fn wrongSet() { local.set(\"ready\", 1) }",
    ] {
        let result = compile(dir.path(), imports, body);
        assert!(result.has_errors(), "accepted {body}");
    }
}

#[test]
fn nullable_map_arguments_do_not_acquire_lossy_tangi_map_identity() {
    let dir = fixture();
    for (key, value, body) in [
        (
            "string | null",
            "number",
            "export fn lookup(key: Option<string>): boolean { Map.has(states, key) }",
        ),
        (
            "string | undefined",
            "number",
            "export fn lookup(key: Option<string>): boolean { states |> Map.has(key) }",
        ),
        (
            "string | null | undefined",
            "number",
            "export fn lookup(key: Option<string>): boolean { Map.has(states, key) }",
        ),
        (
            "string",
            "string | null",
            "export fn update(value: Option<string>) { Map.set(states, \"ready\", value) }",
        ),
        (
            "string",
            "string | null | undefined",
            "export fn update(value: Option<string>) { states |> Map.set(\"ready\", value) }",
        ),
    ] {
        // A type alias must not turn the conservative structural fallback into
        // an opaque foreign value that stdlib validation accepts.
        fs::write(dir.path().join("nullable.ts"), format!(
            "type NullableMap = Map<{key}, {value}>;\nexport const states: NullableMap = new Map();"
        )).unwrap();
        let result = compile(dir.path(), "import { states } from \"./nullable\"", body);
        assert!(result.has_errors(), "accepted Map<{key}, {value}>: {body}");
    }
}

#[test]
fn imported_maps_do_not_match_plain_records_or_different_merge_values() {
    let dir = fixture();
    for (imports, body) in [
        (
            "import { states } from \"./states\"",
            "export fn wrong(): Option<string> { Record.get(states, \"ready\") }",
        ),
        (
            "import { states, inferred } from \"./states\"",
            "export fn wrong(): Map<string, string> { Map.merge(states, inferred) }",
        ),
    ] {
        let result = compile(dir.path(), imports, body);
        assert!(result.has_errors(), "accepted {body}");
    }
}

#[test]
fn singleton_literal_maps_support_direct_piped_and_native_calls() {
    let dir = fixture();
    fs::write(
        dir.path().join("singleton.ts"),
        "export const states = new Map<\"ready\", \"yes\">();",
    )
    .unwrap();
    let imports = "import { states } from \"./singleton\"";
    let result = compile(
        dir.path(),
        imports,
        r#"
const local = states
export fn direct(): boolean { Map.has(states, "ready") }
export fn piped(): boolean { states |> Map.has("ready") }
export fn hole(): boolean { "ready" |> Map.has(states, _) }
export fn update() { Map.set(states, "ready", "yes") }
export fn pipedValue() { "yes" |> Map.set(states, "ready", _) }
export fn nativeGet() { local.get("ready") }
export fn nativeSet() { local.set("ready", "yes") }
"#,
    );
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
    assert_typescript(&dir, &result);
    for body in [
        "export fn wrong(): boolean { Map.has(states, \"pending\") }",
        "export fn wide(key: string): boolean { states |> Map.has(key) }",
        "export fn wrong() { Map.set(states, \"ready\", \"no\") }",
        "const local = states\nexport fn wrong() { local.set(\"ready\", \"no\") }",
        "const local = states\nexport fn wide(key: string) { local.get(key) }",
    ] {
        let result = compile(dir.path(), imports, body);
        assert!(result.has_errors(), "accepted {body}");
    }
}

#[test]
fn mutable_maps_are_invariant_through_function_and_pipe_aliases() {
    let dir = fixture();
    fs::write(
        dir.path().join("variance.ts"),
        r#"
export const narrow = new Map<"ready" | "pending", number>();
export const wide = new Map<string, number>();
export const narrowValues = new Map<string, "yes" | "no">();
"#,
    )
    .unwrap();
    for (imports, body) in [
        (
            "import { narrow, wide } from \"./variance\"",
            "export fn wrong() { wide |> Map.merge(narrow, _) }",
        ),
        (
            "import { narrow, wide } from \"./variance\"",
            "export fn wrong() { narrow |> Map.merge(wide) }",
        ),
        (
            "import { narrowValues } from \"./variance\"",
            "fn mutate(map: Map<string, string>) { map.set(\"ready\", \"maybe\") }\nexport fn wrong() { mutate(narrowValues) }",
        ),
        (
            "import { narrowValues } from \"./variance\"",
            "fn mutate(map: Map<string, string>) { map.set(\"ready\", \"maybe\") }\nexport fn wrong() { narrowValues |> mutate }",
        ),
        (
            "import { narrowValues } from \"./variance\"",
            "export fn wrong() { const local: Map<string, string> = narrowValues\nlocal.set(\"ready\", \"maybe\") }",
        ),
        (
            "import { narrow } from \"./variance\"",
            "fn mutate(map: Map<string, number>) { map.set(\"missing\", 1) }\nexport fn wrong() { mutate(narrow) }",
        ),
    ] {
        let result = compile(dir.path(), imports, body);
        assert!(
            result
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code.as_deref() == Some("E001")),
            "expected a type mismatch for {body}: {:?}",
            result.diagnostics
        );
    }
    let result = compile(
        dir.path(),
        "import { narrowValues } from \"./variance\"",
        r#"
export fn unchanged(map: Map<string, string>): Map<string, string> { map }
export fn get(): Option<string> { Map.get(narrowValues, "ready") }
export fn update() { Map.set(narrowValues, "ready", "yes") }
export fn native() { const local = narrowValues
local.set("ready", "no") }
"#,
    );
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
    assert_typescript(&dir, &result);
}

#[test]
fn extracted_native_map_methods_remain_unbound_and_evaluate_receiver_once() {
    let dir = fixture();
    fs::write(
        dir.path().join("factory.ts"),
        r#"
let calls = 0;
const map = new Map<string, string>([["ready", "factory"]]);
export function next(): Map<string, string> { calls++; return map; }
export function count(): number { return calls; }
"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("fake.ts"),
        r#"
interface Map<K, V> { get(key: K): V }
export const fakeGet = (key: string) => key;
export function fake(): Map<string, string> { return { get: fakeGet }; }
"#,
    )
    .unwrap();
    let result = compile(
        dir.path(),
        "import { next } from \"./factory\"\nimport { fake } from \"./fake\"",
        r#"
export fn getter(map: Map<string, string>) { map.get }
export fn setter(map: Map<string, string>) { map.set }
export fn has(map: Map<string, string>) { map.has }
export fn remove(map: Map<string, string>) { map.delete }
export fn clear(map: Map<string, string>) { map.clear }
export fn factoryGetter() { next().get }
export fn structuralGetter() { fake().get }
export fn direct(map: Map<string, string>): Option<string> { map.get("ready") }
"#,
    );
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
    assert_typescript(&dir, &result);
    assert_runtime(
        &dir,
        r#"
import { getter, setter, has, remove, clear, factoryGetter, structuralGetter, direct } from "./main.ts";
import { count } from "./factory.ts";
import { fakeGet } from "./fake.ts";
const map = new Map([["ready", "yes"]]);
const get = getter(map);
if (get !== Map.prototype.get || setter(map) !== Map.prototype.set || has(map) !== Map.prototype.has) throw Error("extracted identity");
let unbound = false;
try { get("ready"); } catch (error) { unbound = error instanceof TypeError; }
if (!unbound) throw Error("extracted get must not be automatically bound");
if (get.call(map, "ready") !== "yes" || direct(map) !== "yes") throw Error("explicit receiver");
if (!has(map).call(map, "ready")) throw Error("has");
if (setter(map).call(map, "ready", "changed") !== map || get.call(map, "ready") !== "changed") throw Error("set");
if (!remove(map).call(map, "ready")) throw Error("delete");
setter(map).call(map, "other", "value");
clear(map).call(map);
if (map.size !== 0) throw Error("clear");
const factoryGet = factoryGetter();
if (count() !== 1 || factoryGet !== Map.prototype.get || factoryGet.call(new Map([["ready", "other"]]), "ready") !== "other" || count() !== 1) throw Error("receiver evaluation");
if (structuralGetter() !== fakeGet) throw Error("structural function identity");
"#,
    );
}

#[test]
fn literal_map_partial_applications_keep_strict_typescript_hole_types() {
    let dir = fixture();
    fs::write(
        dir.path().join("partial.ts"),
        r#"
export const states = new Map<"ready" | "pending", number>([["ready", 1]]);
export const singleton = new Map<"ready", "yes">();
"#,
    )
    .unwrap();
    let result = compile(
        dir.path(),
        "import { states, singleton } from \"./partial\"",
        r#"
export fn present() { Map.has(states, _) }
export fn get() { Map.get(states, _) }
export fn set() { Map.set(singleton, _, _) }
"#,
    );
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
    assert_typescript(&dir, &result);
    assert_runtime(
        &dir,
        r#"
import { present, get, set } from "./main.ts";
if (!present()("ready") || present()("pending")) throw Error("partial has");
if (get()("ready") !== 1 || get()("pending") !== undefined) throw Error("partial get");
const result = set()("ready", "yes");
if (result.get("ready") !== "yes") throw Error("partial set");
"#,
    );
}

fn assert_runtime(dir: &tempfile::TempDir, source: &str) {
    let path = dir.path().join("runtime.js");
    fs::write(&path, source).unwrap();
    let executed = std::process::Command::new("bun")
        .arg(path)
        .output()
        .unwrap();
    assert!(
        executed.status.success(),
        "{}{}\nGenerated TypeScript:\n{}",
        String::from_utf8_lossy(&executed.stdout),
        String::from_utf8_lossy(&executed.stderr),
        fs::read_to_string(dir.path().join("main.ts")).unwrap()
    );
}
