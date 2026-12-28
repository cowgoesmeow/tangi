//! Strict consumer and runtime regressions for JavaScript library boundaries.
use floe_core::{checker::{self, Checker}, codegen::Codegen, diagnostic::Severity, parser::Parser};
use std::process::Command;

fn emit(source: &str) -> String {
    let program = Parser::new(source).parse_program().expect("parse");
    let (diagnostics, types, invalid, shadowed) = Checker::new().check_full(&program);
    assert!(diagnostics.iter().all(|d| d.severity != Severity::Error), "{diagnostics:?}");
    let typed = checker::lower_to_typed(program, &types, &invalid, &shadowed, &Default::default());
    let result = Codegen::new().preview_lowering(&typed);
    assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
    result.code
}

fn strict_run(source: &str, driver: &str) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("boundary.ts");
    let code = emit(source);
    std::fs::write(&file, format!("{code}\nfunction assert(value: boolean): void {{ if (!value) throw Error('assertion failed'); }}\nfunction equal(a: unknown, b: unknown): void {{ assert(JSON.stringify(a) === JSON.stringify(b)); }}\n{driver}")).unwrap();
    let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../node_modules/typescript/bin/tsc");
    let checked = Command::new("bun").arg(tsc).args(["--strict", "--declaration", "--skipLibCheck", "--target", "ES2023", "--module", "commonjs", "--outDir"]).arg(dir.path().join("js")).arg(&file).output().expect("TypeScript required");
    assert!(checked.status.success(), "{}{}", String::from_utf8_lossy(&checked.stdout), String::from_utf8_lossy(&checked.stderr));
    let executed = Command::new("node").arg(dir.path().join("js/boundary.js")).output().expect("Node required");
    assert!(executed.status.success(), "{}", String::from_utf8_lossy(&executed.stderr));
}

#[test]
fn stdlib_callback_values_match_lambda_local_and_factory() {
    strict_run(r#"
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
"#, r#"
for (const map of [direct, piped, partial, lambda, local]) equal(map([' a ', '', ' b']), ['a', '', 'b']);
for (const map of [factory, factoryPipe, factoryPartial]) {
    let factories = 0, calls = 0;
    equal(map([' a ', 'b '], () => { factories++; return value => { calls++; return value.trim(); }; }), ['a', 'b']);
    assert(factories === 1 && calls === 2);
    map([], () => { factories++; return value => { calls++; return value; }; });
    assert(factories === 2 && calls === 2);
}
equal(shadow({ trim: value => value + '!' }, ['a']), ['a!']);
"#);
}

#[test]
fn regexp_captures_preserve_unmatched_empty_and_global_state() {
    strict_run(r#"
export fn direct(re: RegExp, text: string): Option<Array<Option<string>>> { RegExp.exec(re, text) }
export fn piped(re: RegExp, text: string): Option<Array<Option<string>>> { re |> RegExp.exec(text) }
export fn inferred(re: RegExp, text: string) { RegExp.exec(re, text) }
"#, r#"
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
"#);
}

#[test]
fn json_stringify_preserves_absence_native_exceptions_and_entries() {
    strict_run(r#"
export fn direct(value: unknown): Option<string> { JSON.stringify(value) }
export fn piped(value: unknown): Option<string> { value |> JSON.stringify }
export fn inferred(value: unknown) { JSON.stringify(value) }
export fn none(): Option<string> { JSON.stringify(None) }
export fn zero(): Option<string> { JSON.stringify(Some(0)) }
export fn functionValue(): Option<string> { JSON.stringify(() => 1) }
export fn objectValue(): Option<string> { JSON.stringify({ absent: None, present: Some(0) }) }
export fn arrayValue(): Option<string> { JSON.stringify([None, Some(0)]) }
"#, r#"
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
"#);
}

#[test]
fn result_sparse_visits_and_termination_are_consistent() {
    strict_run(r#"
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
"#, r#"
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
"#);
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
        assert!(diagnostics.iter().any(|d| d.severity == Severity::Error && d.message.contains("cannot distinguish")), "{source}: {diagnostics:?}");
    }
}

#[test]
fn option_flatmap_null_and_membership_remain_representable() {
    strict_run(r#"
export fn chain(value: Option<number>, next: (number) -> Option<number>): Option<number> { Option.flatMap(value, next) }
export fn nullValue(): Option<string | null> { Some(null) }
export fn nullMap(next: (string | null) -> number): Option<number> { Option.map(nullValue(), next) }
export fn mapHas(xs: Map<string, Option<number>>, key: string): boolean { Map.has(xs, key) }
export fn recordHas(xs: Record<string, Option<number>>, key: string): boolean { Record.has(xs, key) }
export fn mapGet(xs: Map<string, number>, key: string): Option<number> { Map.get(xs, key) }
export fn recordGet(xs: Record<string, number>, key: string): Option<number> { Record.get(xs, key) }
"#, r#"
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
"#);
}
