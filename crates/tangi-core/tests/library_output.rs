use std::process::Command;
use tangi_core::checker::{self, Checker};
use tangi_core::codegen::Codegen;
use tangi_core::diagnostic::Severity;
use tangi_core::parser::Parser;

fn strict_run(source: &str, driver: &str) {
    let program = Parser::new(source).parse_program().expect("source parses");
    let (diagnostics, types, invalid, shadowed) = Checker::new().check_full(&program);
    assert!(
        diagnostics.iter().all(|d| d.severity != Severity::Error),
        "{diagnostics:?}"
    );
    let typed = checker::lower_to_typed(program, &types, &invalid, &shadowed, &Default::default());
    let emitted = Codegen::new().preview_lowering(&typed);
    assert!(emitted.diagnostics.is_empty(), "{:?}", emitted.diagnostics);
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("library.ts");
    std::fs::write(&file, format!("{}\nfunction assert(value: boolean): void {{ if (!value) throw Error('assertion failed'); }}\n{driver}", emitted.code)).unwrap();
    let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules/typescript/bin/tsc");
    let checked = Command::new("bun")
        .arg(tsc)
        .args([
            "--strict",
            "--skipLibCheck",
            "--target",
            "ES2023",
            "--module",
            "commonjs",
            "--outDir",
        ])
        .arg(dir.path().join("js"))
        .arg(file)
        .output()
        .expect("TypeScript is required");
    assert!(
        checked.status.success(),
        "{}{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
    let output = Command::new("node")
        .arg(dir.path().join("js/library.js"))
        .output()
        .expect("Node is required");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn count_preserves_reduce_traversal_and_unary_callback() {
    strict_run(
        r#"
export fn count(xs: Array<number>, predicate: (number) -> boolean): number { Array.count(xs, predicate) }
type Predicate = (number) -> boolean
export fn made(xs: () -> Array<number>, predicate: () -> Predicate): number { xs() |> Array.count(predicate()) }
export fn countIgnored(xs: Array<number>): number { Array.count(xs, () => true) }
export fn countNullable(xs: Array<number | null>): number { Array.count(xs, () => true) }
export fn countOptional(xs: Array<Option<number>>): number { Array.count(xs, () => true) }
"#,
        r#"
const xs = [1, , 3];
assert(countIgnored([1, 2]) === 2);
assert(countNullable([null, 0, 3]) === 3);
assert(countOptional([undefined, 0, 3]) === 3);
let iteratorCalls = 0;
xs[Symbol.iterator] = function* () { iteratorCalls++; yield 99; return undefined; };
const seen: number[] = [];
assert(count(xs as number[], function(value) {
    assert(arguments.length === 1);
    seen.push(value);
    xs.push(7);
    return value > 1;
}) === 1);
assert(seen.join(',') === '1,3' && iteratorCalls === 0);
let order = '';
assert(made(() => { order += 'a'; return []; }, () => { order += 'f'; return () => { throw Error('empty'); }; }) === 0);
assert(order === 'af');
const failure = {};
let caught: unknown;
try { count([1], () => { throw failure; }); } catch (error) { caught = error; }
assert(caught === failure);
"#,
    );
}

#[test]
fn inspection_preserves_identity_absence_and_exceptions() {
    strict_run(
        r#"
struct Payload { value: number }
export fn optional(value: Option<Payload>, inspect: (Payload) -> ()): Option<Payload> { Option.inspect(value, inspect) }
export fn success(value: Result<Payload, string>, inspect: (Payload) -> ()): Result<Payload, string> { Result.inspect(value, inspect) }
export fn failure(value: Result<Payload, string>, inspect: (string) -> ()): Result<Payload, string> { Result.inspectErr(value, inspect) }
export fn fallback(value: Result<number, string>, fallback: (string) -> number): number { Result.unwrapOrElse(value, fallback) }
type Inspector = (Payload) -> ()
export fn produced(value: () -> Option<Payload>, inspect: () -> Inspector): Option<Payload> { Option.inspect(value(), inspect()) }
"#,
        r#"
const payload = { value: 3 };
let calls = 0;
assert(optional(payload, value => { assert(value === payload); calls++; }) === payload);
assert(optional(undefined, () => { throw Error('absent'); }) === undefined);
let order = '';
assert(produced(() => { order += 'v'; return undefined; }, () => { order += 'f'; return () => { throw Error('absent'); }; }) === undefined);
assert(order === 'vf');
order = '';
assert(produced(() => { order += 'v'; return payload; }, () => { order += 'f'; return value => { assert(value === payload); order += 'i'; }; }) === payload);
assert(order === 'vfi');
const good = { ok: true as const, value: payload };
const bad = { ok: false as const, error: 'bad' };
assert(success(good, value => { assert(value === payload); calls++; }) === good);
assert(success(bad, () => { throw Error('error inspected as success'); }) === bad);
assert(failure(good, () => { throw Error('success inspected as error'); }) === good);
assert(failure(bad, function(error) { assert(error === 'bad' && arguments.length === 1); calls++; }) === bad);
assert(calls === 3);
let reads = 0;
const getter = { get ok(): true { reads++; return true; }, value: payload };
assert(success(getter, () => {}) === getter && reads === 1);
const thrown = {};
for (const run of [() => optional(payload, () => { throw thrown; }), () => success(good, () => { throw thrown; }), () => failure(bad, () => { throw thrown; })]) {
    let caught: unknown;
    try { run(); } catch (error) { caught = error; }
    assert(caught === thrown);
}
assert(fallback({ ok: true, value: 0 }, () => { throw Error('fallback'); }) === 0);
assert(fallback({ ok: false, error: 'bad' }, function(error) { assert(arguments.length === 1); return error.length; }) === 3);
"#,
    );
}
