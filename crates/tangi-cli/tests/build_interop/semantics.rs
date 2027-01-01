use super::{RECORDER, compile, fixture, rejected, run_checked};

#[test]
fn language_reference_preserves_guard_order_and_failure_across_modules() {
    let reference =
        include_str!("../../../../docs/site/src/content/docs/docs/reference/semantics.md");
    let mut examples = reference
        .split("```tangi\n")
        .skip(1)
        .map(|block| block.split_once("```").unwrap().0);
    let dir = fixture(&[
        ("reading.tg", examples.next().unwrap()),
        ("main.tg", examples.next().unwrap()),
    ]);
    let root = dir.path();
    compile(root, "reading.tg");
    compile(root, "main.tg");
    let result = run_checked(
        root,
        r#"import { report, missing } from "./main";
const absent: ReturnType<typeof report> = missing();
const show = (r: typeof absent): number | string => r.ok ? r.value : r.error;
console.log(JSON.stringify([report(3, -1), report(1, -1), absent].map(show)));"#,
    );
    assert_eq!(result.trim(), r#"[4,"nonpositive","missing"]"#);
}

#[test]
fn relative_typescript_values_are_direct_and_validate_explicitly() {
    let dir = fixture(&[
        (
            "person.ts",
            "export interface Person { name: string; age: number }\nexport function person(): Person { return { name: 'Ada', age: 37 }; }\n",
        ),
        (
            "main.tg",
            r#"import { person } from "./person"
struct Person { name: string, age: number }
export fn direct(): string {
    const p = person()
    p.name
}
export fn validated(): Result<number, Error> {
    const p = parse<Person>(person())?
    Ok(p.age)
}
export fn matched(): number {
    match parse<Person>(person()) {
        Ok(p) -> p.age,
        Err(_) -> 0,
    }
}
"#,
        ),
    ]);
    compile(dir.path(), "main.tg");
    let result = run_checked(
        dir.path(),
        "import {direct, validated, matched} from './main'; console.log(JSON.stringify([direct(), validated(), matched()]));",
    );
    assert_eq!(result.trim(), r#"["Ada",{"ok":true,"value":37},37]"#);
}

#[test]
fn relative_typescript_result_patterns_fail_before_emission() {
    let dir = fixture(&[
        (
            "person.ts",
            "export interface Person { name: string }\nexport function person(): Person { return { name: 'Ada' }; }\n",
        ),
        (
            "main.tg",
            r#"import { person } from "./person"
export fn name(): string {
    match person() {
        Ok(p) -> p.name,
        Err(_) -> "missing",
    }
}
"#,
        ),
    ]);
    let diagnostics = rejected(dir.path(), "main.tg", &["E001", "E001"]);
    assert!(
        diagnostics.contains("does not belong to type"),
        "{diagnostics}"
    );
    assert!(!diagnostics.contains("E025"), "{diagnostics}");
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(dir.path())
        .args(["check", "main.tg"])
        .output()
        .expect("run tangi check");
    assert!(!output.status.success(), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("does not belong to type"), "{stderr}");
}

#[test]
fn relative_typescript_values_cannot_use_try() {
    let dir = fixture(&[
        (
            "person.ts",
            "export interface Person { name: string }\nexport function person(): Person { return { name: 'Ada' }; }\n",
        ),
        (
            "main.tg",
            r#"import { person } from "./person"
export fn name(): Result<string, Error> {
    const p = person()?
    Ok(p.name)
}
"#,
        ),
    ]);
    let diagnostics = rejected(dir.path(), "main.tg", &["E005"]);
    assert!(
        diagnostics.contains("not a `Result` or `Option`"),
        "{diagnostics}"
    );
}

#[test]
fn partial_application_contextualizes_captured_callbacks() {
    let dir = fixture(&[(
        "main.tg",
        r#"
fn adjust(value: number, factor: number, transform: (number) -> number): number {
    transform(value) * factor
}
struct Person { name: string }
fn apply<T>(seed: T, value: T, f: (T) -> T): T { f(value) }
fn optional(n: Option<number>, f: (Option<number>) -> number): number { f(n) }
fn read(person: Person, f: (Person) -> string): string { f(person) }
export fn retain<Item>(seed: Item): Item {
    const same = apply(seed, _, (n) => n)
    same(seed)
}
fn inc(n: number): number { n + 1 }
fn get<T>(seed: T, f: (T) -> string, n: number): string { f(seed) }
export const named = get(Person { name: "Lin" }, .name, _)
export const action = apply(inc, _, (f) => f)
export const next = apply(1, _, (n) => n + 1)
export const label = read(_, .name)
export const zero = optional(_, (n) => n |> Option.unwrapOr(0))
export const tripleNext = adjust(transform: (n) => n + 1, factor: 3, value: _)
export const both = adjust(_, _, (n) => n - 1)
export fn run(): number { tripleNext(1) + tripleNext(2) }
"#,
    )]);
    compile(dir.path(), "main.tg");
    let result = run_checked(
        dir.path(),
        r#"import {run, both, next, label, zero, named, action, retain} from './main';
const x: number = both(5, 2);
console.log(run(), x, next(4), label({name:'Ada'}), zero(undefined), named(0), action(n => n * 2)(3), retain('generic'));"#,
    );
    assert_eq!(result.trim(), "15 8 5 Ada 0 Lin 6 generic");
}

#[test]
fn partial_application_captures_fixed_arguments_once() {
    let dir = fixture(&[
        ("counter.ts", RECORDER),
        (
            "main.tg",
            r#"import { record } from "./counter"
fn add(a: number, b: number): number { a + b }
export fn run(): number {
    const next = add(record(1), _)
    next(record(2)) + next(record(3))
}
"#,
        ),
    ]);
    compile(dir.path(), "main.tg");
    let result = run_checked(
        dir.path(),
        "import {run} from './main'; import {calls} from './counter'; console.log(JSON.stringify([run(), calls]));",
    );
    assert_eq!(result.trim(), "[7,[1,2,3]]");
}

#[test]
fn captured_values_and_multiple_holes_do_not_alias_user_names() {
    let dir = fixture(&[
        ("counter.ts", RECORDER),
        (
            "main.tg",
            r#"import { record } from "./counter"
fn digits(a: number, b: number, c: number, d: number): number { a * 1000 + b * 100 + c * 10 + d }
export fn run(_x: number): number {
    const f = digits(_, _, record(_x), _)
    const g = digits(c: _, a: record(5), d: record(6), b: _)
    f(1, 2, 4) + g(7, 8)
}
export fn repeated(): number { record(9) |> digits(_, record(0), _, 1) }
"#,
        ),
    ]);
    compile(dir.path(), "main.tg");
    let result = run_checked(
        dir.path(),
        "import {run, repeated} from './main'; import {calls} from './counter'; console.log(JSON.stringify([run(3), repeated(), calls]));",
    );
    assert_eq!(result.trim(), "[7110,9091,[3,5,6,9,0]]");
}

#[test]
fn intrinsic_expansion_evaluates_operands_once_in_source_order() {
    let dir = fixture(&[
        ("counter.ts", RECORDER),
        (
            "main.tg",
            r#"import { record } from "./counter"
export fn last(): Option<number> { [record(1), record(2)] |> Array.last }
export fn prepend(): Array<number> { [record(3)] |> Array.prepend(record(4)) }
export fn defaulted(): number { Some(record(5)) |> Option.unwrapOr(record(6)) }
"#,
        ),
    ]);
    compile(dir.path(), "main.tg");
    let result = run_checked(
        dir.path(),
        "import {last, prepend, defaulted} from './main'; import {calls} from './counter'; console.log(JSON.stringify([last(), prepend(), defaulted(), calls]));",
    );
    assert_eq!(result.trim(), "[2,[4,3],5,[1,2,3,4,5,6]]");
}

#[test]
fn selected_trait_call_preserves_the_receiver_and_argument_order() {
    let dir = fixture(&[
        ("counter.ts", RECORDER),
        (
            "main.tg",
            r#"import { record } from "./counter"
trait Sum {
    fn combine(self, first: number, second: number): number
}
export fn run<R: Sum>(receiver: R): number {
    receiver |> combine(record(1), record(2))
}
"#,
        ),
    ]);
    compile(dir.path(), "main.tg");
    let result = run_checked(
        dir.path(),
        r#"
import {run} from './main';
import {calls} from './counter';
const receiver = { n: 10, combine(a: number, b: number) { return this.n * a + b; } };
console.log(JSON.stringify([run(receiver), calls]));
"#,
    );
    assert_eq!(result.trim(), "[12,[1,2]]");
}

#[test]
fn trait_factories_keep_the_data_and_bound_methods() {
    let dir = fixture(&[(
        "main.tg",
        r#"
export struct Item { price: number }
trait Discount {
    fn after(self, amount: number): number
}
impl Discount for Item {
    fn after(self, amount: number): number { self.price - amount }
}
"#,
    )]);
    compile(dir.path(), "main.tg");
    let output = run_checked(
        dir.path(),
        r#"
import { Item__make } from './main';
const item = Item__make({price: 9});
const after: (amount: number) => number = item.after;
console.log(item.price, after(4));"#,
    );
    assert_eq!(output.trim(), "9 5");
}
#[test]
fn option_equality_compares_absence_not_foreign_sentinels() {
    let dir = fixture(&[(
        "main.tg",
        r#"struct Row { id: Option<number | null>, patch: Settable<string> }
export fn same(x: Option<number | null>, y: Option<number | null>): boolean { x == y }
export fn different(x: Option<boolean | null>, y: Option<boolean | null>): boolean { x != y }
export fn rows(x: Array<Row>, y: Array<Row>): boolean { x == y }
export fn contains(xs: Array<Option<number | null>>, y: Option<number | null>): boolean { xs |> Array.contains(y) }
"#,
    )]);
    compile(dir.path(), "main.tg");
    let result = run_checked(
        dir.path(),
        r#"import { same, different, rows, contains } from './main';
const a = [{ id: null, patch: undefined }];
console.log(same(null, undefined), same(null, 0), same(0, 0),
  different(undefined, null), different(null, false),
  rows(a, [{patch:undefined, id:undefined}]), rows(a, [{id:null, patch:null}]),
  contains([null], undefined));"#,
    );
    assert_eq!(
        result.trim(),
        "false false true true true false false false"
    );
}

#[test]
fn explicit_array_equality_preserves_order_and_numeric_edges() {
    let dir = fixture(&[(
        "main.tg",
        r#"
export fn same(a: Array<number>, b: Array<number>): boolean { a.eq(b) }
export fn different(a: number, b: number): boolean { a != b }
export fn divide(a: number, b: number): number { a / b }
"#,
    )]);
    compile(dir.path(), "main.tg");
    let result = run_checked(
        dir.path(),
        r#"
import { same, different, divide } from './main';
console.log(JSON.stringify([same([1,2], [1,2]), same([1,2], [2,1]), same([], [0]),
  different(NaN, NaN), different(-0, 0), same([NaN], [NaN]), divide(1,2),
  divide(1,-0) === -Infinity, Number.isNaN(divide(0,0))]));
"#,
    );
    assert_eq!(
        result.trim(),
        "[true,false,false,true,false,false,0.5,true,true]"
    );
}

#[test]
fn only_selected_expressions_run_and_result_failure_returns_early() {
    let dir = fixture(&[
        ("counter.ts", RECORDER),
        (
            "main.tg",
            r#"import { record } from "./counter"
export fn choose(flag: boolean): boolean { flag && record(1) == 1 }
export fn other(flag: boolean): boolean { flag || record(2) == 2 }
export fn finish(input: Result<number, string>): Result<number, string> {
    const value = input?
    Ok(record(value))
}
fn join(a: number, b: number): number { a * 10 + b }
export fn pipe(): number { record(3) |> join(record(4)) }
"#,
        ),
    ]);
    compile(dir.path(), "main.tg");
    let result = run_checked(
        dir.path(),
        r#"
import { choose, other, finish, pipe } from './main';
import { calls } from './counter';
console.log(JSON.stringify([choose(false), other(true), choose(true), other(false),
  finish({ok:false,error:'stop'}), finish({ok:true,value:5}), pipe(), calls]));
"#,
    );
    assert_eq!(
        result.trim(),
        r#"[false,true,true,true,{"ok":false,"error":"stop"},{"ok":true,"value":5},34,[1,2,5,3,4]]"#
    );
}

#[test]
fn source_order_precedes_named_and_placeholder_argument_permutation() {
    let dir = fixture(&[
        ("counter.ts", RECORDER),
        (
            "main.tg",
            r#"import { record } from "./counter"
fn join(a: number, b: number): number { a * 10 + b }
export fn named(): number { join(b: record(1), a: record(2)) }
export fn piped(): number { record(3) |> join(record(4), _) }
"#,
        ),
    ]);
    compile(dir.path(), "main.tg");
    let result = run_checked(
        dir.path(),
        "import { named, piped } from './main'; import { calls } from './counter'; console.log(JSON.stringify([named(), piped(), calls]));",
    );
    assert_eq!(result.trim(), "[21,43,[1,2,3,4]]");
}

#[test]
fn evaluation_audit_keeps_inference_separate_from_runtime_order() {
    let dir = fixture(&[
        ("counter.ts", RECORDER),
        (
            "main.tg",
            r#"import { record } from "./counter"
enum Event { Received(number), Empty, }
fn compose<A, B>(consume: (B) -> number, produce: (A) -> B, input: A): number {
    consume(produce(input))
}
fn join(a: number, b: number): number { a * 10 + b }
export fn run(): Array<number> {
    const positive = Array.count(_, (n) => n > 0)
    const captured = join(b: record(1), a: _)
    const inferred = compose(
        (text) => {
            record(3)
            String.length(text)
        },
        (n) => {
            record(2)
            Number.toString(n)
        },
        record(4),
    )
    const matched = match Received(record(5)) {
        Received(n) when record(6) == 0 -> record(99),
        Received(n) when n == 5 -> record(n + 2),
        _ -> record(98),
    }
    const narrowed = match Some(record(8)) {
        Some(n) -> n + 1,
        None -> record(97),
    }
    const result = [positive([-1, 0, 2]), captured(record(9)), captured(record(10)),
                    inferred, matched, narrowed]
    result
}
"#,
        ),
    ]);
    compile(dir.path(), "main.tg");
    let expected = "[[1,91,101,1,7,9],[1,4,2,3,5,6,7,8,9,10]]";
    let driver = r#"import { run } from './main'; import { calls } from './counter';
console.log(JSON.stringify([run(), calls]));"#;
    assert_eq!(run_checked(dir.path(), driver).trim(), expected);
    let bun = super::success(
        std::process::Command::new("bun")
            .current_dir(dir.path())
            .arg("dist/driver.js")
            .output()
            .expect("Bun runtime"),
    );
    assert_eq!(bun.trim(), expected);
}

#[test]
fn structural_validation_checks_every_element_and_optional_field() {
    let dir = fixture(&[(
        "main.tg",
        r#"
type Row = { id: number, name: Option<string> }
export fn rows(raw: unknown): Result<Array<Row>, Error> { parse<Array<Row>>(raw) }
"#,
    )]);
    compile(dir.path(), "main.tg");
    let result = run_checked(
        dir.path(),
        r#"
import { rows } from './main';
const inputs: unknown[] = [[{id:0},{id:1,name:'ok',extra:true}], [], [{id:1,name:42}], [{id:0},{}], null, [{}]];
console.log(JSON.stringify(inputs.map(v => { const r = rows(v); return r.ok ? 'ok' : r.error instanceof Error; })));
"#,
    );
    assert_eq!(result.trim(), r#"["ok","ok",true,true,true,true]"#);
}

#[test]
fn nominal_validation_checks_nested_fields_and_cycles() {
    let dir = fixture(&[(
        "main.tg",
        r#"
struct Row { id: number }
struct User { name: string, rows: Array<Row> }
export fn user(raw: unknown): Result<User, Error> { parse<User>(raw) }
"#,
    )]);
    compile(dir.path(), "main.tg");
    let result = run_checked(
        dir.path(),
        r#"
import { user } from './main';
const row = {id:0};
const loop: Record<string,unknown> = { name:'cycle', id:0 }; loop.rows = [loop];
const users = [{name:'a',rows:[row,row]}, {}, {name:7,rows:[]}, {name:'a',rows:[{id:'bad'}]},
  loop, null, {name:'a',rows:[Object.create(row)]}, {name:'a',rows:Array(1)}];
console.log(JSON.stringify(users.map(x => user(x).ok)));
"#,
    );
    assert_eq!(
        result.trim(),
        "[true,false,false,false,false,false,false,false]"
    );
}

#[test]
fn literal_validation_requires_exact_membership() {
    let dir = fixture(&[(
        "main.tg",
        r#"type Method = "GET" | "POST"
export fn method(raw: unknown): Result<Method, Error> { parse<Method>(raw) }
"#,
    )]);
    compile(dir.path(), "main.tg");
    let result = run_checked(
        dir.path(),
        r#"import { method } from './main';
console.log(JSON.stringify(['GET','POST','PATCH',{}].map(x => method(x).ok)));"#,
    );
    assert_eq!(result.trim(), "[true,true,false,false]");
}

#[test]
fn validation_cannot_prove_a_function_signature() {
    let dir = fixture(&[(
        "main.tg",
        "type Handler = (number) -> number\nexport fn decode(raw: unknown): Result<Handler, Error> { parse<Handler>(raw) }\n",
    )]);
    rejected(dir.path(), "main.tg", &["E058"]);
}

#[test]
fn invalid_native_operations_are_located_and_publish_nothing() {
    for (source, code, anchor) in [
        ("export fn bad(x: unknown): number { x }", "E001", "{ x }"),
        (
            "export fn bad(x: number): boolean { x == true }",
            "E008",
            "x == true",
        ),
        (
            "export fn bad(x: Result<number, string>): number { x? }",
            "E005",
            "x?",
        ),
        (
            "export fn bad<T>(x: unknown): Result<T, Error> { parse<T>(x) }",
            "E058",
            "parse<T>(x)",
        ),
        (
            "export fn bad(xs: Readonly<Array<number>>): number { xs.push(1) }",
            "E060",
            "xs.push",
        ),
        (
            "enum State { A, B, }\nexport fn bad(s: State): number { match s { A -> 1 } }",
            "E004",
            "match s",
        ),
    ] {
        let dir = fixture(&[("main.tg", source)]);
        rejected(dir.path(), "main.tg", &[code]);
        let program = tangi_core::parser::Parser::parse(source).expect("valid syntax");
        let diagnostics = tangi_core::checker::Checker::new().check(&program);
        let start = source.find(anchor).expect("anchor");
        assert!(
            diagnostics.iter().any(|d| d.code.as_deref() == Some(code)
                && d.span.start < start + anchor.len()
                && d.span.end > start),
            "{source}: {diagnostics:?}"
        );
    }
}

#[test]
fn integrated_semantics_survive_formatting_and_both_runtimes() {
    integrated_semantics(false);
}

#[test]
#[ignore = "requires TANGI_PLAYWRIGHT_PROJECT and installed Chromium"]
fn integrated_semantics_in_chromium() {
    integrated_semantics(true);
}

fn integrated_semantics(browser: bool) {
    use std::{fs, process::Command};

    let dir = fixture(&[
        ("counter.ts", RECORDER),
        (
            "model.tg",
            r#"#[opaque] export enum Token { Token(number), }
export fn token(value: number): Token { Token(value) }
export fn read(value: Token): number { match value { Token(n) -> n } }
export enum Chain<T> { End, Link(T, Chain<T>), }
export fn first<T>(value: Chain<T>, fallback: T): T {
    match value { Link(item, _) -> item, End -> fallback }
}
"#,
        ),
        (
            "main.tg",
            r#"import { record } from "./counter"
import { token, read, first, Chain } from "./model"
struct Row { value: number, label: string }
fn positive(value: number): Result<number, string> {
    match value {
        n when n > 0 -> Ok(record(n)),
        _ -> Err("stop"),
    }
}
export async fn run(value: number): Result<number, string> {
    const checked = positive(value)?
    const original = Row { value: read(token(checked)), label: "original" }
    const changed = Row { ...original, value: original.value + 1 }
    let total = 0
    const add = (n: number) => { total = total + n }
    add(first(Link(changed.value, End), 0))
    const result = record(total) |> Promise.resolve |> await
    Ok(result + original.value)
}
"#,
        ),
    ]);
    let root = dir.path();
    for file in ["model.tg", "main.tg"] {
        super::success(
            Command::new(env!("CARGO_BIN_EXE_tangi"))
                .current_dir(root)
                .args(["fmt", file])
                .output()
                .unwrap(),
        );
        let once = fs::read_to_string(root.join(file)).unwrap();
        super::success(
            Command::new(env!("CARGO_BIN_EXE_tangi"))
                .current_dir(root)
                .args(["fmt", file])
                .output()
                .unwrap(),
        );
        assert_eq!(fs::read_to_string(root.join(file)).unwrap(), once);
        if browser {
            let grammar = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../editors/tree-sitter-tangi");
            super::success(
                Command::new("tree-sitter")
                    .current_dir(root)
                    .arg("parse")
                    .arg("--grammar-path")
                    .arg(grammar)
                    .args(["--quiet", file])
                    .output()
                    .expect("editor grammar parser"),
            );
        }
        compile(root, file);
    }
    let driver = r#"import { run } from "./main";
import { calls } from "./counter";
async function main() {
    const failed = await run(0);
    const passed = await run(3);
    console.log(JSON.stringify([failed, passed, calls]));
}
void main();
"#;
    let expected = r#"[{"ok":false,"error":"stop"},{"ok":true,"value":7},[3,4]]"#;
    assert_eq!(run_checked(root, driver).trim(), expected);
    let bun = super::success(
        Command::new("bun")
            .current_dir(root)
            .arg("dist/driver.js")
            .output()
            .expect("Bun runtime"),
    );
    assert_eq!(bun.trim(), expected);
    for file in ["model.ts", "main.ts"] {
        fs::remove_file(root.join(file)).unwrap();
    }
    fs::write(root.join("package.json"), r#"{"type":"module"}"#).unwrap();
    super::success(
        Command::new(env!("CARGO_BIN_EXE_tangi"))
            .current_dir(root)
            .args([
                "build",
                "main.tg",
                "--emit",
                "js",
                "--dependencies",
                "emit",
                "--out-dir",
                "esm",
            ])
            .output()
            .unwrap(),
    );
    fs::write(
        root.join("esm/driver.js"),
        driver
            .replace("\"./main\"", "\"./main.js\"")
            .replace("\"./counter\"", "\"./counter.js\""),
    )
    .unwrap();
    for runtime in ["node", "bun"] {
        let actual = super::success(
            Command::new(runtime)
                .current_dir(root)
                .arg("esm/driver.js")
                .output()
                .unwrap(),
        );
        assert_eq!(actual.trim(), expected, "{runtime} emitted ESM");
    }
    if browser {
        let project =
            std::env::var("TANGI_PLAYWRIGHT_PROJECT").expect("set TANGI_PLAYWRIGHT_PROJECT");
        fs::write(root.join("browser.cjs"), r#"const { chromium } = require(process.argv[2] + '/node_modules/playwright');
const http = require('node:http');
const fs = require('node:fs');
const assert = require('node:assert/strict');
(async () => {
  const modules = new Map(['driver.js', 'main.js', 'model.js', 'counter.js']
    .map(name => ['/' + name, fs.readFileSync(__dirname + '/esm/' + name)]));
  const server = http.createServer((req, res) => {
    const body = modules.get(req.url);
    if (!body) { res.writeHead(404); res.end(); return; }
    res.setHeader('Content-Type', 'text/javascript');
    res.end(body);
  });
  let browser;
  try {
    server.listen(0, '127.0.0.1');
    await new Promise(resolve => server.once('listening', resolve));
    const origin = 'http://127.0.0.1:' + server.address().port;
    for (const path of ['/missing.js', '/../package.json', '/%2e%2e/package.json', '/main.js?query']) {
      const status = await new Promise((resolve, reject) => {
        http.get(origin + path, response => { response.resume(); resolve(response.statusCode); }).on('error', reject);
      });
      assert.equal(status, 404, path);
    }
    browser = await chromium.launch({headless:true,
      ...(process.argv[3] ? {executablePath: process.argv[3]} : {})});
    const page = await browser.newPage();
    const output = page.waitForEvent('console', {timeout: 10000});
    await page.goto(origin + '/driver.js');
    await page.evaluate(url => import(url), origin + '/driver.js');
    console.log((await output).text());
  } finally {
    try { if (browser) await browser.close(); }
    finally {
      server.closeAllConnections();
      await new Promise(resolve => server.close(resolve));
    }
  }
})().catch(error => { console.error(error); process.exitCode = 1; });
"#).unwrap();
        let actual = super::success(
            Command::new("node")
                .current_dir(root)
                .args(["browser.cjs", &project])
                .output()
                .unwrap(),
        );
        assert_eq!(actual.trim(), expected, "Chromium emitted ESM");
        let failure = Command::new("node")
            .current_dir(root)
            .args([
                "-e",
                r#"const assert = require('node:assert/strict');
const { spawnSync } = require('node:child_process');
const result = spawnSync(process.execPath, ['browser.cjs', process.argv[1], process.argv[2]],
  {encoding:'utf8', timeout:15000});
assert.equal(result.error, undefined, String(result.error));
assert.equal(result.status, 1, result.stderr);
assert.match(result.stderr, /executable doesn't exist/);
"#,
                &project,
                root.join("missing-chromium").to_str().unwrap(),
            ])
            .output()
            .unwrap();
        super::success(failure);
    }
}

#[test]
fn opaque_construction_stays_private_across_modules() {
    for (name, import) in [("Token", "Token"), ("Secret", "Token as Secret")] {
        let source = format!(
            "import {{ {import} }} from \"./model\"\nexport fn forge(): {name} {{ {name}(1) }}\n"
        );
        let dir = fixture(&[
            (
                "model.tg",
                "#[opaque] export enum Token { Token(number), }\nexport fn token(n: number): Token { Token(n) }\n",
            ),
            ("main.tg", &source),
        ]);
        compile(dir.path(), "model.tg");
        let error = rejected(dir.path(), "main.tg", &["E003"]);
        assert!(error.contains("main.tg:2:"), "{error}");
    }
}
