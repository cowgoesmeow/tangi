use super::{RECORDER, compile, fixture, rejected, run_checked};

#[test]
fn language_reference_preserves_guard_order_and_failure_across_modules() {
    let reference =
        include_str!("../../../../docs/site/src/content/docs/docs/reference/semantics.md");
    let mut examples = reference
        .split("```floe\n")
        .skip(1)
        .map(|block| block.split_once("```").unwrap().0);
    let dir = fixture(&[
        ("reading.fl", examples.next().unwrap()),
        ("main.fl", examples.next().unwrap()),
    ]);
    let root = dir.path();
    compile(root, "reading.fl");
    compile(root, "main.fl");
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
            "main.fl",
            r#"import { person } from "./person"
type Person = { name: string, age: number }
export let direct() -> string = {
    let p = person()
    p.name
}
export let validated() -> Result<number, Error> = {
    let p = parse<Person>(person())?
    Ok(p.age)
}
export let matched() -> number = {
    match parse<Person>(person()) {
        Ok(p) -> p.age,
        Err(_) -> 0,
    }
}
"#,
        ),
    ]);
    compile(dir.path(), "main.fl");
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
            "main.fl",
            r#"import { person } from "./person"
export let name() -> string = {
    match person() {
        Ok(p) -> p.name,
        Err(_) -> "missing",
    }
}
"#,
        ),
    ]);
    let diagnostics = rejected(dir.path(), "main.fl", &["E001", "E001"]);
    assert!(
        diagnostics.contains("does not belong to type"),
        "{diagnostics}"
    );
    assert!(!diagnostics.contains("E025"), "{diagnostics}");
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_floe"))
        .current_dir(dir.path())
        .args(["check", "main.fl"])
        .output()
        .expect("run floe check");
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
            "main.fl",
            r#"import { person } from "./person"
export let name() -> Result<string, Error> = {
    let p = person()?
    Ok(p.name)
}
"#,
        ),
    ]);
    let diagnostics = rejected(dir.path(), "main.fl", &["E005", "E059"]);
    assert!(
        diagnostics.contains("not a `Result` or `Option`"),
        "{diagnostics}"
    );
}

#[test]
fn partial_application_captures_fixed_arguments_once() {
    let dir = fixture(&[
        ("counter.ts", RECORDER),
        (
            "main.fl",
            r#"import trusted { record } from "./counter"
let add(a: number, b: number) -> number = { a + b }
export let run() -> number = {
    let next = add(record(1), _)
    next(record(2)) + next(record(3))
}
"#,
        ),
    ]);
    compile(dir.path(), "main.fl");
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
            "main.fl",
            r#"import trusted { record } from "./counter"
let digits(a: number, b: number, c: number, d: number) -> number = { a * 1000 + b * 100 + c * 10 + d }
export let run(_x: number) -> number = {
    let f = digits(_, _, record(_x), _)
    let g = digits(c: _, a: record(5), d: record(6), b: _)
    f(1, 2, 4) + g(7, 8)
}
export let repeated() -> number = { record(9) |> digits(_, record(0), _, 1) }
"#,
        ),
    ]);
    compile(dir.path(), "main.fl");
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
            "main.fl",
            r#"import trusted { record } from "./counter"
export let last() -> Option<number> = { [record(1), record(2)] |> Array.last }
export let prepend() -> Array<number> = { [record(3)] |> Array.prepend(record(4)) }
export let defaulted() -> number = { Some(record(5)) |> Option.unwrapOr(record(6)) }
"#,
        ),
    ]);
    compile(dir.path(), "main.fl");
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
            "main.fl",
            r#"import trusted { record } from "./counter"
trait Sum {
    let combine(self, first: number, second: number) -> number
}
export let run<R: Sum>(receiver: R) -> number = {
    receiver |> combine(record(1), record(2))
}
"#,
        ),
    ]);
    compile(dir.path(), "main.fl");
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
        "main.fl",
        r#"
export type Item = { price: number }
trait Discount {
    let after(self, amount: number) -> number
}
impl Discount for Item {
    let after(self, amount: number) -> number = { self.price - amount }
}
"#,
    )]);
    compile(dir.path(), "main.fl");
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
        "main.fl",
        r#"type Row = { id: Option<number>, patch: Settable<string> }
export let same(x: Option<number>, y: Option<number>) -> boolean = { x == y }
export let different(x: Option<boolean>, y: Option<boolean>) -> boolean = { x != y }
export let rows(x: Array<Row>, y: Array<Row>) -> boolean = { x == y }
export let contains(xs: Array<Option<number>>, y: Option<number>) -> boolean = { xs |> Array.contains(y) }
"#,
    )]);
    compile(dir.path(), "main.fl");
    let result = run_checked(
        dir.path(),
        r#"import { same, different, rows, contains } from './main';
const a = [{ id: null, patch: undefined }];
console.log(same(null, undefined), same(null, 0), same(0, 0),
  different(undefined, null), different(null, false),
  rows(a, [{patch:undefined, id:undefined}]), rows(a, [{id:null, patch:null}]),
  contains([null], undefined));"#,
    );
    assert_eq!(result.trim(), "true false true false true true false true");
}

#[test]
fn equal_values_ignore_identity_but_not_order_or_numeric_edges() {
    let dir = fixture(&[(
        "main.fl",
        r#"
export let same(a: Array<number>, b: Array<number>) -> boolean = { a == b }
export let different(a: number, b: number) -> boolean = { a != b }
export let divide(a: number, b: number) -> number = { a / b }
"#,
    )]);
    compile(dir.path(), "main.fl");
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
            "main.fl",
            r#"import trusted { record } from "./counter"
export let choose(flag: boolean) -> boolean = { flag && record(1) == 1 }
export let other(flag: boolean) -> boolean = { flag || record(2) == 2 }
export let finish(input: Result<number, string>) -> Result<number, string> = {
    let value = input?
    Ok(record(value))
}
let join(a: number, b: number) -> number = { a * 10 + b }
export let pipe() -> number = { record(3) |> join(record(4)) }
"#,
        ),
    ]);
    compile(dir.path(), "main.fl");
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
            "main.fl",
            r#"import trusted { record } from "./counter"
let join(a: number, b: number) -> number = { a * 10 + b }
export let named() -> number = { join(b: record(1), a: record(2)) }
export let piped() -> number = { record(3) |> join(record(4), _) }
"#,
        ),
    ]);
    compile(dir.path(), "main.fl");
    let result = run_checked(
        dir.path(),
        "import { named, piped } from './main'; import { calls } from './counter'; console.log(JSON.stringify([named(), piped(), calls]));",
    );
    assert_eq!(result.trim(), "[21,43,[1,2,3,4]]");
}

#[test]
fn structural_validation_checks_every_element_and_optional_field() {
    let dir = fixture(&[(
        "main.fl",
        r#"
typealias Row = { id: number, name: Option<string> }
export let rows(raw: unknown) -> Result<Array<Row>, Error> = { parse<Array<Row>>(raw) }
"#,
    )]);
    compile(dir.path(), "main.fl");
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
        "main.fl",
        r#"
type Row = { id: number }
type User = { name: string, rows: Array<Row> }
export let user(raw: unknown) -> Result<User, Error> = { parse<User>(raw) }
"#,
    )]);
    compile(dir.path(), "main.fl");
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
        "main.fl",
        r#"typealias Method = OneOf<"GET", "POST">
export let method(raw: unknown) -> Result<Method, Error> = { parse<Method>(raw) }
"#,
    )]);
    compile(dir.path(), "main.fl");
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
        "main.fl",
        "typealias Handler = (number) -> number\nexport let decode(raw: unknown) -> Result<Handler, Error> = { parse<Handler>(raw) }\n",
    )]);
    rejected(dir.path(), "main.fl", &["E058"]);
}

#[test]
fn invalid_native_operations_are_located_and_publish_nothing() {
    for (source, code, anchor) in [
        (
            "export let bad(x: unknown) -> number = { x }",
            "E001",
            "{ x }",
        ),
        (
            "export let bad(x: number) -> boolean = { x == true }",
            "E008",
            "x == true",
        ),
        (
            "export let bad(x: Result<number, string>) -> number = { x? }",
            "E005",
            "x?",
        ),
        (
            "export let bad<T>(x: unknown) -> Result<T, Error> = { parse<T>(x) }",
            "E058",
            "parse<T>(x)",
        ),
        (
            "export let bad(xs: Array<number>) -> number = { xs.push(1) }",
            "E021",
            "xs.push",
        ),
        (
            "type State = | A | B\nexport let bad(s: State) -> number = { match s { A -> 1 } }",
            "E004",
            "match s",
        ),
    ] {
        let dir = fixture(&[("main.fl", source)]);
        if code == "E021" {
            rejected(dir.path(), "main.fl", &[code, "E059"]);
        } else {
            rejected(dir.path(), "main.fl", &[code]);
        }
        let program = floe_core::parser::Parser::parse(source).expect("valid syntax");
        let diagnostics = floe_core::checker::Checker::new().check(&program);
        let start = source.find(anchor).expect("anchor");
        assert!(
            diagnostics.iter().any(|d| d.code.as_deref() == Some(code)
                && d.span.start < start + anchor.len()
                && d.span.end > start),
            "{source}: {diagnostics:?}"
        );
    }
}
