//! Strict consumer and runtime regressions for JavaScript library boundaries.
use std::process::Command;
use tangi_core::{
    checker::{self, Checker},
    codegen::Codegen,
    diagnostic::Severity,
    parser::Parser,
};

fn emit(source: &str) -> String {
    let program = Parser::new(source).parse_program().expect("parse");
    let (diagnostics, types, invalid, shadowed) = Checker::new().check_full(&program);
    assert!(
        diagnostics.iter().all(|d| d.severity != Severity::Error),
        "{diagnostics:?}"
    );
    let typed = checker::lower_to_typed(program, &types, &invalid, &shadowed, &Default::default());
    let result = Codegen::new().preview_lowering(&typed);
    assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
    result.code
}

fn strict_run(source: &str, driver: &str) {
    strict_run_with_options(source, driver, &[]);
}

fn strict_run_with_options(source: &str, driver: &str, options: &[&str]) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("boundary.ts");
    let code = emit(source);
    std::fs::write(&file, format!("{code}\nfunction assert(value: boolean): void {{ if (!value) throw Error('assertion failed'); }}\nfunction equal(a: unknown, b: unknown): void {{ assert(JSON.stringify(a) === JSON.stringify(b)); }}\n{driver}")).unwrap();
    let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules/typescript/bin/tsc");
    let checked = Command::new("bun")
        .arg(tsc)
        .args([
            "--strict",
            "--declaration",
            "--skipLibCheck",
            "--target",
            "ES2023",
            "--module",
            "commonjs",
            "--outDir",
        ])
        .arg(dir.path().join("js"))
        .args(options)
        .arg(&file)
        .output()
        .expect("TypeScript required");
    assert!(
        checked.status.success(),
        "{}{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
    let executed = Command::new("node")
        .arg(dir.path().join("js/boundary.js"))
        .output()
        .expect("Node required");
    assert!(
        executed.status.success(),
        "{}",
        String::from_utf8_lossy(&executed.stderr)
    );
}

#[test]
fn stdlib_callback_values_match_lambda_local_and_factory() {
    strict_run(
        r#"
fn trim(value: string): string { String.trim(value) }
export fn direct(xs: Array<string>): Array<string> { Array.map(xs, String.trim) }
export fn piped(xs: Array<string>): Array<string> { xs |> Array.map(String.trim) }
export fn partial(xs: Array<string>): Array<string> {
    const apply = Array.map(_, String.trim)
    apply(xs)
}
export fn lambda(xs: Array<string>): Array<string> { Array.map(xs, (value) => String.trim(value)) }
export fn local(xs: Array<string>): Array<string> { Array.map(xs, trim) }
export fn factory(xs: Array<string>, make: () -> ((string) -> string)): Array<string> { Array.map(xs, make()) }
export fn factoryPipe(xs: Array<string>, make: () -> ((string) -> string)): Array<string> { xs |> Array.map(make()) }
export fn factoryPartial(xs: Array<string>, make: () -> ((string) -> string)): Array<string> {
    const apply = Array.map(_, make())
    const _empty = apply([])
    apply(xs)
}
type Trimmer = { trim: (string) -> string }
export fn shadow(String: Trimmer, xs: Array<string>): Array<string> { Array.map(xs, String.trim) }
"#,
        r#"
for (const map of [direct, piped, partial, lambda, local]) equal(map([' a ', '', ' b']), ['a', '', 'b']);
for (const map of [factory, factoryPipe, factoryPartial]) {
    let factories = 0, calls = 0;
    equal(map([' a ', 'b '], () => { factories++; return value => { calls++; return value.trim(); }; }), ['a', 'b']);
    assert(factories === 1 && calls === 2);
    map([], () => { factories++; return value => { calls++; return value; }; });
    assert(factories === 2 && calls === 2);
}
equal(shadow({ trim: value => value + '!' }, ['a']), ['a!']);
"#,
    );
}

#[test]
fn regexp_captures_preserve_unmatched_empty_and_global_state() {
    strict_run(
        r#"
export fn direct(re: RegExp, text: string): Option<Array<Option<string>>> { RegExp.exec(re, text) }
export fn piped(re: RegExp, text: string): Option<Array<Option<string>>> { re |> RegExp.exec(text) }
export fn inferred(re: RegExp, text: string) { RegExp.exec(re, text) }
"#,
        r#"
const strict: (re: RegExp, text: string) => (string | undefined)[] | undefined = inferred;
const optionalSlots = inferred(/(a)?b/, 'b');
if (optionalSlots) {
    // @ts-expect-error unmatched capture slots are not unconditional strings
    const invalid: string = optionalSlots[1];
}
for (const exec of [direct, piped, strict]) {
    const unmatched = exec(/(a)?b/, 'b');
    assert(unmatched !== undefined && unmatched.length === 2);
    assert(unmatched![0] === 'b' && unmatched![1] === undefined && 1 in unmatched!);
    const empty = exec(/(a*)b/, 'b');
    assert(empty !== undefined && empty[1] === '');
    assert(exec(/(a)?b/, 'x') === undefined);
    const global = /(a)?b/g;
    assert(exec(global, 'b ab')![1] === undefined && global.lastIndex === 1);
    assert(exec(global, 'b ab')![1] === 'a' && global.lastIndex === 4);
    assert(exec(global, 'b ab') === undefined && global.lastIndex === 0);
}
"#,
    );
}

#[test]
fn json_stringify_preserves_absence_native_exceptions_and_entries() {
    strict_run(
        r#"
export fn direct(value: unknown): Option<string> { JSON.stringify(value) }
export fn piped(value: unknown): Option<string> { value |> JSON.stringify }
export fn inferred(value: unknown) { JSON.stringify(value) }
export fn none(): Option<string> { JSON.stringify(None) }
export fn zero(): Option<string> { JSON.stringify(Some(0)) }
export fn functionValue(): Option<string> { JSON.stringify(() => 1) }
export fn objectValue(): Option<string> { JSON.stringify({ absent: None, present: Some(0) }) }
export fn arrayValue(): Option<string> { JSON.stringify([None, Some(0)]) }
"#,
        r#"
const strict: (value: unknown) => string | undefined = inferred;
// @ts-expect-error native stringify can return undefined
const invalid: string = inferred(undefined);
assert(none() === undefined && zero() === '0' && functionValue() === undefined);
assert(objectValue() === '{"present":0}' && arrayValue() === '[null,0]');
for (const stringify of [direct, piped, strict]) {
    assert(stringify(undefined) === undefined);
    assert(stringify(() => 1) === undefined);
    assert(stringify(null) === 'null');
    const sparse = new Array(3); sparse[1] = 0;
    assert(stringify(sparse) === '[null,0,null]');
    const circular: { self?: unknown } = {}; circular.self = circular;
    for (const invalid of [circular, 1n, { toJSON() { throw Error('hook'); } }]) {
        let threw = false;
        try { stringify(invalid); } catch { threw = true; }
        assert(threw);
    }
}
"#,
    );
}

#[test]
fn result_sparse_visits_and_termination_are_consistent() {
    strict_run_with_options(
        r#"
export fn all(xs: Array<Result<number, string>>) { Result.all(xs) }
export fn allPipe(xs: Array<Result<number, string>>) { xs |> Result.all }
export fn firstOk(xs: Array<Result<number, string>>) { Result.any(xs) }
export fn anyPipe(xs: Array<Result<number, string>>) { xs |> Result.any }
export fn values(xs: Array<Result<number, string>>) { Result.values(xs) }
export fn valuesPipe(xs: Array<Result<number, string>>) { xs |> Result.values }
export fn partition(xs: Array<Result<number, string>>) { Result.partition(xs) }
export fn partitionPipe(xs: Array<Result<number, string>>) { xs |> Result.partition }
export fn collect(xs: Array<Result<number, string>>) { Result.collect(xs) }
export fn collectPipe(xs: Array<Result<number, string>>) { xs |> Result.collect }
"#,
        r#"
type R = { ok: true; value: number } | { ok: false; error: string };
const cases: [(xs: R[]) => unknown, unknown, number[]][] = [
    [all, {ok:false,error:'first'}, [1]], [allPipe, {ok:false,error:'first'}, [1]],
    [firstOk, {ok:true,value:0}, [1,2]], [anyPipe, {ok:true,value:0}, [1,2]],
    [values, [0], [1,2,4]], [valuesPipe, [0], [1,2,4]],
    [partition, [[0],['first','last']], [1,2,4]], [partitionPipe, [[0],['first','last']], [1,2,4]],
    [collect, {ok:false,error:['first','last']}, [1,2,4]], [collectPipe, {ok:false,error:['first','last']}, [1,2,4]],
];
for (const [operation, expected, visits] of cases) {
    const seen: number[] = [];
    const xs: R[] = new Array(5);
    const prototype = Object.create(Array.prototype);
    Object.defineProperty(prototype, 2, { get() { seen.push(2); return {ok:true,value:0}; } });
    Object.setPrototypeOf(xs, prototype);
    Object.defineProperty(xs, 1, { get() { seen.push(1); return {ok:false,error:'first'}; } });
    Object.defineProperty(xs, 4, { get() { seen.push(4); return {ok:false,error:'last'}; } });
    equal(operation(xs), expected);
    equal(seen, visits);
    assert(!(0 in xs) && !(3 in xs));
}
const holes: R[] = new Array(3);
equal(all(holes), {ok:true,value:[]});
equal(firstOk(holes), {ok:false,error:[]});
equal(values(holes), []);
equal(partition(holes), [[],[]]);
equal(collect(holes), {ok:true,value:[]});
for (const operation of [all, allPipe, collect, collectPipe]) {
    const sparse: R[] = new Array(4); sparse[1] = {ok:true,value:0}; sparse[3] = {ok:true,value:2};
    equal(operation(sparse), {ok:true,value:[0,2]});
}
"#,
        &["--noUncheckedIndexedAccess"],
    );
}

#[test]
fn nested_options_are_rejected_instead_of_erasing_present_absence() {
    for source in [
        "const nested: Option<Option<number>> = None",
        "const nested = Some(None)",
        "const nested = Some(Some(1))",
        "const nested = Option.map(Some(1), (n) => Some(n))",
        "const nested = Option.flatMap(Some(1), (n) => Some(Some(n)))",
        "fn lookup(xs: Map<string, Option<number>>) { Map.get(xs, \"key\") }",
        "fn lookup(xs: Record<string, Option<number>>) { Record.get(xs, \"key\") }",
    ] {
        let program = Parser::new(source).parse_program().expect("parse");
        let (diagnostics, _, _, _) = Checker::new().check_full(&program);
        assert!(
            diagnostics
                .iter()
                .any(|d| d.severity == Severity::Error && d.message.contains("cannot distinguish")),
            "{source}: {diagnostics:?}"
        );
    }
}

#[test]
fn option_flatmap_null_and_membership_remain_representable() {
    strict_run(
        r#"
export fn chain(value: Option<number>, next: (number) -> Option<number>): Option<number> { Option.flatMap(value, next) }
export fn nullValue(): Option<string | null> { Some(null) }
export fn nullMap(next: (string | null) -> number): Option<number> { Option.map(nullValue(), next) }
export fn mapHas(xs: Map<string, Option<number>>, key: string): boolean { Map.has(xs, key) }
export fn recordHas(xs: Record<string, Option<number>>, key: string): boolean { Record.has(xs, key) }
export fn mapGet(xs: Map<string, number>, key: string): Option<number> { Map.get(xs, key) }
export fn recordGet(xs: Record<string, number>, key: string): Option<number> { Record.get(xs, key) }
"#,
        r#"
let calls = 0;
const next = (value: number) => { calls++; return value === 0 ? undefined : value * 2; };
assert(chain(undefined, next) === undefined && calls === 0);
assert(chain(0, next) === undefined && calls === 1);
assert(chain(2, next) === 4 && calls === 2);
assert(nullValue() === null);
assert(nullMap(value => { assert(value === null); return 0; }) === 0);
const map = new Map<string, number>([['stored', undefined as never]]);
assert(mapHas(map, 'stored') && !mapHas(map, 'missing'));
assert(mapGet(map, 'stored') === undefined && mapGet(map, 'missing') === undefined);
const record: Record<string, number> = { stored: undefined as never };
assert(recordHas(record, 'stored') && !recordHas(record, 'missing'));
assert(recordGet(record, 'stored') === undefined && recordGet(record, 'missing') === undefined);
"#,
    );
}

#[test]
fn await_intrinsic_is_rejected_as_a_callback_even_inside_async_functions() {
    for source in [
        "export fn bad(xs: Array<Promise<number>>) { Array.map(xs, Promise.await) }",
        "export async fn bad(xs: Array<Promise<number>>) { xs |> Array.map(Promise.await) }",
        "export async fn bad(xs: Array<Promise<number>>) { const apply = Array.map(_, Promise.await)\n apply(xs) }",
    ] {
        let program = Parser::new(source).parse_program().expect("parse");
        let (diagnostics, _, _, _) = Checker::new().check_full(&program);
        assert!(
            diagnostics.iter().any(|d| d.severity == Severity::Error
                && d.message.contains("cannot be used as a callback")),
            "{source}: {diagnostics:?}"
        );
    }
}

#[test]
fn variadic_callbacks_forward_contextual_values_once() {
    strict_run(
        r#"
export fn inspect(value: Option<number>) { Option.inspect(value, Console.log) }
export fn mapped(xs: Array<number>) { Array.map(xs, Console.log) }
export fn piped(xs: Array<number>) { xs |> Array.map(Console.log) }
export fn partial(xs: Array<number>) {
    const apply = Array.map(_, Console.log)
    apply(xs)
}
export fn generic<T>(value: T) { Pipe.tap(value, Console.log) }
"#,
        r#"
const original = console.log;
const calls: unknown[][] = [];
console.log = (...args: unknown[]) => { calls.push(args); };
try {
    assert(inspect(42) === 42);
    assert(inspect(undefined) === undefined);
    mapped([0, 1]); piped([2]); partial([3]);
    const value = { name: 'kept' };
    assert(generic(value) === value);
    equal(calls, [[42], [0], [1], [2], [3], [value]]);
} finally {
    console.log = original;
}
"#,
    );
}

#[test]
fn dictionary_callbacks_preserve_generic_and_readonly_payload_types() {
    strict_run(
        r#"
export fn keys(xs: Array<Record<string, number>>): Array<Array<string>> { Array.map(xs, Record.keys) }
export fn values<T>(xs: Array<Record<string, T>>): Array<Array<T>> { xs |> Array.map(Record.values) }
export fn readonlyKeys<T>(xs: Array<Readonly<Record<string, T>>>): Array<Array<string>> { Array.map(xs, Record.keys) }
export fn readonlyValues<T>(xs: Array<Readonly<Record<string, T>>>): Array<Array<T>> { Array.map(xs, Record.values) }
export fn partialKeys(xs: Array<Record<string, number>>): Array<Array<string>> {
    const apply = Array.map(_, Record.keys)
    apply(xs)
}
"#,
        r#"
const frozen = Object.freeze({ first: 0, second: 2 });
equal(keys([frozen]), [['first', 'second']]);
equal(partialKeys([frozen]), [['first', 'second']]);
equal(readonlyKeys([frozen]), [['first', 'second']]);
const objects = Object.freeze({ first: { id: 1 }, second: { id: 2 } });
const direct: { id: number }[][] = values([objects]);
const readonly: { id: number }[][] = readonlyValues([objects]);
assert(direct[0][0] === objects.first && readonly[0][1] === objects.second);
"#,
    );
}

#[test]
fn json_parse_generic_contract_requires_explicit_unknown_for_validation() {
    strict_run(
        r#"
export fn piped(text: string) { text |> JSON.parse<unknown>() }
export fn partial(text: string) {
    const parse = JSON.parse<unknown>(_)
    parse(text)
}
struct Payload { name: string }
export fn decode(text: string) { JSON.parse<unknown>(text) }
export fn unchecked(text: string) { JSON.parse<Payload>(text) }
export fn generic<T>(text: string) { JSON.parse<T>(text) }
export fn excluded(text: string) { JSON.parse<Exclude<string, number>>(text) }
export fn parsedMany(xs: Array<string>) { Array.map(xs, JSON.parse) }
"#,
        r#"
function hasName(value: unknown): value is { name: string } {
    return typeof value === 'object' && value !== null && 'name' in value && typeof value.name === 'string';
}
const narrowed = excluded('"ok"');
if (narrowed.ok) {
    const text: string = narrowed.value;
    // @ts-expect-error the utility removes the number alternative
    const invalid: number = narrowed.value;
    assert(text === 'ok');
}
const parsed = decode('{"name":"Ada"}');
assert(parsed.ok);
if (parsed.ok) {
    // @ts-expect-error parsing into unknown does not permit unchecked property access
    const invalid: string = parsed.value.name;
    assert(hasName(parsed.value));
    if (hasName(parsed.value)) {
        const name: string = parsed.value.name;
        assert(name === 'Ada');
    }
}
const incomplete = decode('{}');
assert(incomplete.ok && !hasName(incomplete.value));
assert(!decode('{').ok);
const assumed = unchecked('{}');
assert(assumed.ok && assumed.value.name === undefined);
const selected = generic<{ count: number }>('{}');
if (selected.ok) {
    const count: number = selected.value.count;
    // @ts-expect-error the selected domain type is preserved on an inferred export
    const invalid: boolean = selected.value.count;
}
for (const parse of [piped, partial]) {
    const value = parse('{"name":"Ada"}');
    if (value.ok) {
        // @ts-expect-error piped and partial calls preserve explicit unknown too
        const invalid: string = value.value.name;
        assert(hasName(value.value));
    }
}
assert(selected.ok && selected.value.count === undefined);
const many: ({ ok: true; value: unknown } | { ok: false; error: { message: string } })[] = parsedMany(['{}', '{']);
assert(many[0].ok && !many[1].ok);
"#,
    );
}

#[test]
fn callback_specialization_rejects_erased_nested_options() {
    for expression in [
        "Array.filterMap(xs, Array.head)",
        "xs |> Array.filterMap(Array.head)",
        "Array.filterMap(xs, (items) => Array.head(items))",
        "{ const apply = Array.filterMap(_, Array.head)\n apply(xs) }",
    ] {
        let source = format!("export fn bad(xs: Array<Array<Option<number>>>) {{ {expression} }}");
        let program = Parser::new(&source).parse_program().expect("parse");
        let (diagnostics, _, _, _) = Checker::new().check_full(&program);
        assert!(
            diagnostics
                .iter()
                .any(|d| d.severity == Severity::Error && d.message.contains("cannot distinguish")),
            "{source}: {diagnostics:?}"
        );
    }
}

#[test]
fn inferred_callback_exports_preserve_optional_results() {
    strict_run(
        r#"
export fn heads(xs: Array<Array<number>>) { Array.map(xs, Array.head) }
export fn piped(xs: Array<Array<number>>) { xs |> Array.map(Array.head) }
export fn partial(xs: Array<Array<number>>) {
    const apply = Array.map(_, Array.head)
    apply(xs)
}
"#,
        r#"
for (const head of [heads, piped, partial]) {
    const values: (number | undefined)[] = head([[], [0]]);
    // @ts-expect-error an empty inner array contributes undefined
    const invalid: number[] = head([[]]);
    assert(values[0] === undefined && values[1] === 0);
}
"#,
    );
}

#[test]
fn lifted_combinators_sequence_effects_and_preserve_skipped_tracks() {
    strict_run(
        r#"
export fn run(r: Result<number, string>, step: (number) -> Promise<number>, next: (number) -> number): Promise<Result<number, string>> {
    r.map(step).map(next).map(step)
}
export fn pipeline(r: Result<number, string>, step: (number) -> Promise<number>): Promise<Result<number, string>> {
    r |> Result.map(step) |> Result.map((n) => n + 1) |> Result.map(step)
}
export fn recover(r: Promise<Result<number, string>>, fix: (string) -> Promise<Result<number, string>>): Promise<Result<number, string>> {
    r |> Result.orElse(fix)
}
export fn change(r: Result<number, string>, f: (string) -> Promise<number>): Promise<Result<number, number>> { Result.mapErr(r, f) }
export fn bind(r: Result<number, string>, f: (number) -> Promise<Result<number, string>>): Promise<Result<number, string>> { r.flatMap(f) }
export fn option(o: Option<number>, f: (number) -> Promise<number>, g: () -> Promise<Option<number>>): Promise<Option<number>> {
    Option.map(o, f).orElse(g)
}
"#,
        r#"
(async () => {
    const events: number[] = [];
    const step = async (x: number) => { events.push(x); return x + 1; };
    const next = (x: number) => { events.push(-x); return x + 1; };
    const failed = {ok: false, error: 'bad'} as const;
    const ok = {ok: true, value: 1} as const;
    const skipped = run(failed, step, next);
    assert(skipped instanceof Promise && await skipped === failed);
    equal(events, []);
    equal(await run(ok, step, next), {ok: true, value: 4});
    equal(events, [1,-2,3]);
    equal(await pipeline(ok, step), {ok: true, value: 4});
    equal(await recover(Promise.resolve(failed), async () => ok), ok);
    equal(await change(failed, async e => e.length), {ok: false, error: 3});
    equal(await bind(ok, async () => failed), failed);
    equal(await option(undefined, step, async () => 10), 10);
    equal(await option(1, step, async () => { throw Error('skipped'); }), 2);
    const rejection = Error('rejected');
    await run(ok, async () => { throw rejection; }, next).then(() => assert(false), e => assert(e === rejection));
})();
"#,
    );
}

#[test]
fn propagation_stops_at_the_first_failure_and_explicit_functions_scope_returns() {
    strict_run(
        r#"
export fn run(first: Result<number, string>, next: (number) -> Promise<Option<number>>, finish: (number) -> Result<number, number>) {
    const n = first?
    const m = next(n).await |> Option.toResult("missing")?
    Ok(finish(m)? + 1)
}
export fn local(r: Result<number, string>): number {
    const inner = (() => { Ok(r? + 1) })()
    inner |> Result.unwrapOr(99)
}
export fn sync(r: Result<number, string>): Result<number, string> { Ok(r? + 1) }
"#,
        r#"
(async () => {
    const err = {ok: false, error: 'stop'} as const;
    const ok = {ok: true, value: 1} as const;
    const never = (): never => { throw Error('unreachable'); };
    const typed: Promise<{ok: true; value: number} | {ok: false; error: number | string}> = run(err, never, never);
    assert(await typed === err);
    equal(await run(ok, async () => undefined, never), {ok:false, error:'missing'});
    equal(await run(ok, async n => n+1, n => ({ok:false, error:n})), {ok:false,error:2});
    equal(await run(ok, async n => n+1, n => ({ok:true, value:n})), {ok:true,value:3});
    equal(sync(ok), {ok:true, value:2});
    equal(local(err), 99);
})();
"#,
    );
}

#[test]
fn discarded_arguments_preserve_positions_and_arity() {
    strict_run(
        r#"
export fn parseText(text: string): Result<unknown, string> {
    JSON.parse<unknown>(text) |> Result.mapErr((_) => "Malformed JSON.")
}
export fn last(xs: Array<number>): number { xs |> Array.reduce((_, item) => item, 0) }
export fn ignore(xs: Array<number>): number { xs |> Array.reduce((_, _) => 123, 0) }
"#,
        r#"
equal(parseText("!"), {ok:false, error:"Malformed JSON."});
equal(parseText("0"), {ok:true, value:0});
equal(last([1, 2, 3]), 3);
equal(ignore([1, 2, 3]), 123);
"#,
    );
}

#[test]
fn with_error_evaluates_replacement_once_and_preserves_success() {
    strict_run(
        r#"
export fn convert(r: Result<number, string>, replacement: () -> number): Result<number, number> {
    r |> Result.withError(replacement())
}
export fn parseValue(text: string): Result<unknown, string> {
    JSON.parse<unknown>(text) |> Result.withError("Malformed JSON.")
}
"#,
        r#"
let calls = 0;
const ok = {ok:true, value:0} as const;
assert(convert(ok, () => ++calls) === ok);
equal(convert({ok:false, error:'bad'}, () => ++calls), {ok:false, error:2});
equal(parseValue('!'), {ok:false, error:'Malformed JSON.'});
"#,
    );
}

#[test]
fn map_builders_use_last_value_and_original_insertion_order() {
    strict_run(
        r#"
export fn entries(xs: Array<number>): Map<number, number> { xs |> Array.toMap((n) => (n % 2, n * 10)) }
export fn index(xs: Array<number>, key: (number) -> string): Map<string, number> { Array.indexBy(xs, key) }
"#,
        r#"
equal([...entries([3,2,1])], [[1,10],[0,20]]);
equal([...entries([])], []);
const seen: number[] = [];
equal([...index([1,2,3], x => { seen.push(x); return String(x % 2); })], [['1',3],['0',2]]);
equal(seen, [1,2,3]);
"#,
    );
}

#[test]
fn awaited_maps_preserve_each_continuation_and_short_circuit() {
    let source = r#"
export async fn run(r: Result<number, string>, first: (number) -> Promise<number>, next: (number) -> number, last: (number) -> Promise<Result<number, string>>): Result<number, string> {
    const n = r |> Result.map(first) |> Result.map(next) |> Result.flatMap(last) |> await?
    Ok(n + 1)
}
"#;
    strict_run(
        source,
        r#"
(async () => {
    const ok = {ok: true, value: 1} as const;
    const err = {ok:false, error:'stop'} as const;
    const never = (): never => { throw Error('unreachable'); };
    assert(await run(err, never, never, never) === err);
    assert(await run(ok, async n => n, n => n, async () => err) === err);
    equal(await run(ok, async n => n+1, n => n*2, async value => ({ok:true, value})), {ok:true, value:5});
    let changed = false;
    const result = await run(ok, async n => n, n => {
        queueMicrotask(() => { changed = true; });
        return n;
    }, async n => ({ok:true, value: changed ? n : 0}));
    equal(result, {ok:true, value:2});
})();
"#,
    );
}

#[test]
fn forward_calls_keep_generic_defaults_and_recursive_signatures() {
    strict_run(
        r#"
export fn preview(n: number): number { quote(identity(n)) }
fn quote(n: number, extra: number = 2): number { n + extra }
fn identity<T>(n: T): T { n }
export fn even(n: number): boolean { if n == 0 { true } else { odd(n - 1) } }
fn odd(n: number): boolean { if n == 0 { false } else { even(n - 1) } }
"#,
        "equal(preview(4), 6); equal(even(12), true); equal(even(3), false);",
    );
}

#[test]
fn generic_presence_preserves_even_an_explicit_undefined() {
    strict_run(
        r#"
export enum Maybe<T> { Present(T), Missing }
export fn wrap<T>(x: T): Maybe<T> { Present(x) }
export fn isPresent<T>(x: Maybe<T>): boolean {
    match x { Present(_) -> true, Missing -> false }
}
export fn missing(): Maybe<number> { Missing }
"#,
        "assert(isPresent(wrap(undefined))); assert(isPresent(wrap(null))); assert(!isPresent(missing()));",
    );
}

#[test]
fn nested_lift_specializes_each_callback_against_its_input() {
    strict_run(
        r#"
fn identity<T>(value: T): T { value }
export fn nested(input: Result<Array<number>, string>, load: (number) -> Promise<number>): Promise<Result<number, string>> {
    input
        |> Result.map((items) => items |> Array.map((item) => item + 1) |> Array.length)
        |> Result.map(identity)
        |> Result.map(load)
        |> Result.map((n) => n * 2)
}
export fn sync(input: Result<string, string>): Result<string, string> { input.map(identity) }
"#,
        r#"
void (async () => {
    equal(await nested({ok:true, value:[0,1]}, async n => n + 4), {ok:true, value:12});
    equal(sync({ok:true, value:'A'}), {ok:true, value:'A'});
})();
"#,
    );
}

#[test]
fn optional_match_narrows_the_immutable_subject_only_on_present_paths() {
    strict_run(
        r#"
export fn scale(value: Option<number | null>): number {
    match value {
        None -> -1,
        Some(null) -> 0,
        Some(_) -> value * 2,
    }
}
export fn label(value: Option<string>): string {
    match value { Some(_) when value == "" -> "empty", Some(_) -> value, None -> "missing" }
}
"#,
        r#"
equal(scale(null), 0); equal(scale(undefined), -1); equal(scale(4), 8);
equal(label(''), 'empty'); equal(label('abc'), 'abc'); equal(label(undefined), 'missing');
"#,
    );
}

#[test]
fn explicit_await_uses_the_function_promise_boundary() {
    let source = r#"
export fn fetchOrder(order: Promise<Result<number, string>>) {
    Ok(order.await? + 1)
}
export fn withDefault(order: Promise<Result<number, string>>, prepare: () -> number, n: number = prepare()) {
    Ok(order.await? + n)
}
export fn callback() { (order: Promise<Result<number, string>>) => Ok(order.await? + 1) }
export struct Loader { order: Promise<Result<number, string>> }
export impl Loader { fn load(self) { Ok(self.order.await? + 1) } }
"#;
    let output = emit(source);
    assert!(output.contains("async function fetchOrder("), "{output}");
    assert!(output.contains("async function withDefault("), "{output}");
    assert!(!output.contains("await (async"), "{output}");
    strict_run(
        source,
        r#"
(async () => {
const order = Promise.resolve({ok: true as const, value: 1});
let caught = false;
try { await withDefault(order, () => { throw Error('prepare'); }); } catch { caught = true; }
assert(caught);
equal(await fetchOrder(order), {ok:true, value:2});
equal(await callback()(order), {ok:true, value:2});
equal(await Loader.load({order}), {ok:true, value:2});
})();
"#,
    );
}

#[test]
fn explicit_await_binds_the_full_lifted_expression_and_preserves_pipe_effects() {
    strict_run(
        r#"
fn plus(a: number, b: number): number { a + b }
export fn piped(r: Promise<Result<number, string>>) { Ok(1 |> plus(r.await?)) }
export fn pipedAwait(r: Promise<Result<number, string>>) {
    const n = r |> await?
    Ok(n + 1)
}
export fn mapped(r: Result<number, string>, next: (number) -> Promise<number>) {
    Ok(r.map(next).await? + 1)
}
export fn optional(r: Option<number>, next: (number) -> Promise<number>) {
    Some(r.map(next).await? + 1)
}
export fn skipped(o: Option<number>, step: (number) -> Promise<number>, Promise: number) { o.map(step) }
export fn shadowed(r: Result<number, string>, step: (number) -> Promise<number>, Promise: number, globalThis: number) { r.map(step) }
"#,
        r#"
(async () => {
    const failed = {ok: false, error: 'bad'} as const;
    const initial = {ok: true, value: 1} as const;
    const next = async (x: number) => x + 1;
    const later: Promise<{ok:false, error:string} | {ok:true, value:number}> = piped(Promise.resolve(failed));
    assert(await later === failed);
    equal(await piped(Promise.resolve(initial)), {ok: true, value: 2});
    equal(await mapped(initial, next), {ok: true, value: 3});
    assert(await mapped(failed, next) === failed);
    equal(await optional(0, next), 2);
    equal(await pipedAwait(Promise.resolve(initial)), {ok: true, value: 2});
    equal(await optional(undefined, next), undefined);
    assert(await skipped(undefined, next, 1) === undefined);
    assert(await shadowed(failed, next, 1, 2) === failed);
})();
"#,
    );
    for (input, output) in [
        ("Promise<Result<number, string>>", "Result<number, string>"),
        ("Result<number, string>", "Result<number, number>"),
    ] {
        let source = format!(
            "fn plus(x: number, y: number): number {{ x + y }}
export fn invalid(r: {input}): {output} {{ Ok(1 |> plus(r?)) }}"
        );
        let program = Parser::new(&source).parse_program().expect("parse");
        let (diagnostics, ..) = Checker::new().check_full(&program);
        assert!(
            diagnostics
                .iter()
                .any(|d| d.severity == Severity::Error && d.code.as_deref() == Some("E005")),
            "{diagnostics:?}"
        );
    }
}
