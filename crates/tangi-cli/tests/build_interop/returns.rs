use super::{RECORDER, compile, fixture, rejected, run_checked};

#[test]
fn literal_union_returns_survive_exports_imports_and_declarations() {
    let dir = fixture(&[
        (
            "keys.tg",
            r#"
export type Field = OneOf<"img_url", "background_img_url">
export type Key = OneOf<"imgUrl", "backgroundImgUrl">
export fn imageKey(field: Field): Key {
    match field {
        "img_url" -> "imgUrl",
        "background_img_url" -> "backgroundImgUrl",
    }
}
export fn inferred(flag: boolean) {
    if flag { "imgUrl" } else { "backgroundImgUrl" }
}
export fn widened(flag: boolean, value: string) {
    if flag { "imgUrl" } else { value }
}
export fn ordinary() { "ordinary" }
export fn nested(a: boolean, b: boolean) {
    if a {
        if b { "imgUrl" } else { "backgroundImgUrl" }
    } else {
        if b { "backgroundImgUrl" } else { "imgUrl" }
    }
}
"#,
        ),
        (
            "main.tg",
            r#"
import { Field, Key, imageKey, inferred } from "./keys"
export fn imported(field: Field): Key { imageKey(field) }
export fn importedInferred(flag: boolean): Key { inferred(flag) }
export fn importedLiteral(): Key { imageKey("img_url") }
"#,
        ),
    ]);
    compile(dir.path(), "keys.tg");
    compile(dir.path(), "main.tg");
    let actual = run_checked(
        dir.path(),
        r#"
import { imageKey, inferred, ordinary, widened, nested } from './keys';
import type { Field, Key } from './keys';
import { imported, importedInferred } from './main';
const fields: Field[] = ['img_url', 'background_img_url'];
const keys: Key[] = fields.map(imageKey);
const a: Key = inferred(true);
const b: Key = imported(fields[1]);
const nestedKey: Key = nested(false, true);
const c: Key = importedInferred(false);
// @ts-expect-error ordinary functions still widen to string
const narrow: 'ordinary' = ordinary();
// @ts-expect-error a dynamic string branch widens the result
const dynamic: Key = widened(false, 'custom');
if (false) {
    // @ts-expect-error invalid input literal
    imageKey('wrong');
}
console.log(JSON.stringify([keys, a, b, c]));
"#,
    );
    assert_eq!(
        actual.trim(),
        r#"[["imgUrl","backgroundImgUrl"],"imgUrl","backgroundImgUrl","backgroundImgUrl"]"#
    );
    let output = std::process::Command::new("node")
        .current_dir(dir.path())
        .arg(super::modules().join("typescript/bin/tsc"))
        .args([
            "--strict",
            "--declaration",
            "--emitDeclarationOnly",
            "--target",
            "es2022",
            "--module",
            "node16",
            "--outDir",
            "types",
            "keys.ts",
            "main.ts",
        ])
        .output()
        .unwrap();
    super::success(output);
    std::fs::copy(
        dir.path().join("driver.ts"),
        dir.path().join("types/driver.ts"),
    )
    .unwrap();
    super::success(super::typecheck(&dir.path().join("types"), "driver.ts"));
}

#[test]
fn literal_union_review_async_wrappers_concat_partial_and_pipes() {
    let dir = fixture(&[
        (
            "keys.tg",
            r#"
export type Key = OneOf<"a", "b">
export fn choose(flag: boolean) { if flag { "a" } else { "b" } }
export async fn later(flag: boolean) { if flag { "a" } else { "b" } }
export fn select(key: Key, flag: boolean): Key { if flag { key } else { "b" } }
export fn rewrite(flag: boolean): string {
    let key = if flag { "a" } else { "b" }
    key = "a"
    key = "other"
    let selected = choose(flag)
    selected = "changed"
    let exact: Key = "a"
    exact = "b"
    key + exact + selected
}
export fn concat(flag: boolean) {
    const key = if flag { "a" } else { "b" }
    key + key
}
"#,
        ),
        (
            "left.tg",
            r#"
import { choose, later } from "./keys"
export fn wrapped(flag: boolean) { choose(flag) }
export fn wrappedAsync(flag: boolean) { later(flag) }
export fn awaited(flag: boolean) { later(flag) |> await }
"#,
        ),
        (
            "right.tg",
            r#"
import { choose } from "./keys"
export fn other(flag: boolean) { choose(flag) }
"#,
        ),
        (
            "main.tg",
            r#"
import { Key, select, later } from "./keys"
import { wrapped, wrappedAsync, awaited } from "./left"
import { other } from "./right"
fn single(key: Key): Key { key }
export fn result(flag: boolean): Key { wrapped(flag) }
export fn resultOther(flag: boolean): Key { other(flag) }
export fn promise(flag: boolean) { wrappedAsync(flag) }
export fn asyncDirect(flag: boolean): Promise<Key> { later(flag) |> await }
export fn inferredAwait(flag: boolean): Promise<Key> { awaited(flag) |> await }
export fn partial(): Key {
    const applied = select("a", _)
    applied(true)
}
export fn piped(): Key { "a" |> select(true) }
export fn pipedHole(): Key { "a" |> select(_, true) }
export fn bare(): Key { "a" |> single }
"#,
        ),
    ]);
    for file in ["keys.tg", "left.tg", "right.tg", "main.tg"] {
        compile(dir.path(), file);
    }
    let actual = run_checked(
        dir.path(),
        r#"
import { result, resultOther, promise, asyncDirect, inferredAwait, partial, piped, pipedHole, bare } from './main';
import { concat, rewrite } from './keys';
if (rewrite(false) !== 'otherbchanged') throw Error('mutation');
type Key = 'a' | 'b';
const a: Key = result(true);
const b: Key = resultOther(false);
const pending: Promise<Key> = promise(true);
const direct: Promise<Key> = asyncDirect(false);
const awaited: Promise<Key> = inferredAwait(true);
// @ts-expect-error async selectors must not be synchronous
const sync: Key = promise(true);
// @ts-expect-error concatenation is not a literal-key union
const narrow: Key = concat(true);
Promise.all([pending, direct, awaited]).then(values =>
    console.log(JSON.stringify([a, b, values, partial(), piped(), pipedHole(), bare(), concat(true)])));
"#,
    );
    assert_eq!(
        actual.trim(),
        r#"["a","b",["a","b","a"],"a","a","a","a","aa"]"#
    );
    let output = std::process::Command::new("node")
        .current_dir(dir.path())
        .arg(super::modules().join("typescript/bin/tsc"))
        .args([
            "--strict",
            "--declaration",
            "--emitDeclarationOnly",
            "--target",
            "es2022",
            "--module",
            "node16",
            "--outDir",
            "types",
            "main.ts",
        ])
        .output()
        .unwrap();
    super::success(output);
    std::fs::copy(
        dir.path().join("driver.ts"),
        dir.path().join("types/driver.ts"),
    )
    .unwrap();
    super::success(super::typecheck(&dir.path().join("types"), "driver.ts"));
}

#[test]
fn nested_result_returns_stop_at_the_first_failure_in_source_order() {
    let dir = fixture(&[
        ("counter.ts", RECORDER),
        (
            "main.tg",
            r#"import trusted { record } from "./counter"
fn join(a: number, b: number, c: number): number { a + b + c }
export fn invoke(input: Result<number, string>): Result<number, string> {
    Ok(join(record(1), input?, record(2)))
}
export fn binary(first: Result<number, string>, second: Result<number, string>): Result<number, string> {
    Ok(record(3) + first? + record(4) + second? + record(5))
}
export fn nested(input: Result<Result<number, string>, string>): Result<number, string> {
    Ok((input?)? + record(6))
}
"#,
        ),
    ]);
    compile(dir.path(), "main.tg");
    let actual = run_checked(
        dir.path(),
        r#"
import { invoke, binary, nested } from './main';
import { calls } from './counter';
function check(value: boolean) { if (!value) throw new Error('early return contract'); }
const failure = {ok:false as const, error:'stop'};
const ok = {ok:true as const, value:10};
check(invoke(failure) === failure);
check(calls.join() === '1'); calls.length = 0;
const complete = invoke(ok); check(complete.ok && complete.value === 13);
check(calls.join() === '1,2'); calls.length = 0;
check(binary(failure, ok) === failure);
check(calls.join() === '3'); calls.length = 0;
check(binary(ok, failure) === failure);
check(calls.join() === '3,4'); calls.length = 0;
check(nested(failure) === failure);
check(nested({ok:true,value:failure}) === failure);
check(calls.length === 0);
const twice = nested({ok:true,value:ok}); check(twice.ok && twice.value === 16);
check(calls.join() === '6');
console.log('nested returns');
"#,
    );
    assert_eq!(actual.trim(), "nested returns");
}

#[test]
fn lazy_match_and_boolean_paths_do_not_run_unselected_unwraps() {
    let dir = fixture(&[
        ("counter.ts", RECORDER),
        (
            "main.tg",
            r#"import trusted { record } from "./counter"
export fn choose(flag: boolean, input: Result<number, string>): Result<number, string> {
    match flag {
        true -> Ok(input? + record(10)),
        false -> Ok(record(20))
    }
}
export fn andThen(flag: boolean, input: Result<number, string>): Result<boolean, string> {
    Ok(flag && input? > 0 && record(30) > 0)
}
export fn orElse(flag: boolean, input: Result<number, string>): Result<boolean, string> {
    Ok(flag || input? > 0 || record(40) > 0)
}
"#,
        ),
    ]);
    compile(dir.path(), "main.tg");
    let actual = run_checked(
        dir.path(),
        r#"
import { choose, andThen, orElse } from './main';
import { calls } from './counter';
function check(value: boolean) { if (!value) throw new Error('lazy return contract'); }
const failure = {ok:false as const,error:'stop'};
const selected = choose(false, failure); check(selected.ok && selected.value === 20);
check(calls.join() === '20'); calls.length = 0;
check(choose(true, failure) === failure);
const a = andThen(false, failure); check(a.ok && a.value === false);
const b = orElse(true, failure); check(b.ok && b.value === true);
check(calls.length === 0);
check(andThen(true, failure) === failure); check(orElse(false, failure) === failure);
check(calls.length === 0);
const c = andThen(true, {ok:true,value:1}); check(c.ok && c.value === true);
const d = orElse(false, {ok:true,value:0}); check(d.ok && d.value === true);
check(calls.join() === '30,40');
console.log('lazy returns');
"#,
    );
    assert_eq!(actual.trim(), "lazy returns");
}

#[test]
fn option_returns_accept_falsy_payloads_and_canonicalize_absence() {
    let dir = fixture(&[
        ("counter.ts", RECORDER),
        (
            "main.tg",
            r#"import trusted { record } from "./counter"
export fn option(input: Option<number>): Option<number> { Some(record(1) + input? + record(2)) }
export fn boolean(input: Option<boolean>): Option<boolean> { Some(input?) }
"#,
        ),
    ]);
    compile(dir.path(), "main.tg");
    let actual = run_checked(
        dir.path(),
        r#"
import { option, boolean } from './main';
import { calls } from './counter';
function check(value: boolean) { if (!value) throw new Error('option return contract'); }
check(option(undefined) === undefined); check(boolean(undefined) === undefined);
check(calls.join() === '1'); calls.length = 0;
check(option(0) === 3); check(boolean(false) === false);
check(boolean(undefined) === undefined); check(calls.join() === '1,2');
console.log('option returns');
"#,
    );
    assert_eq!(actual.trim(), "option returns");
}

#[test]
fn asynchronous_nested_returns_keep_await_in_the_enclosing_async_function() {
    let dir = fixture(&[
        ("counter.ts", RECORDER),
        (
            "main.tg",
            r#"import trusted { record } from "./counter"
export async fn nested(input: Promise<Result<number, string>>): Result<number, string> {
    Ok(record(1) + (input |> await)? + record(2))
}
export async fn lazy(flag: boolean, input: Promise<Result<number, string>>): Result<number, string> {
    match flag {
        true -> Ok((input |> await)? + record(3)),
        false -> Ok(record(4))
    }
}
export async fn option(input: Promise<Option<number>>): Option<number> {
    Some((input |> await)? + record(5))
}
export async fn shortCircuit(flag: boolean, input: Promise<Result<number, string>>): Result<boolean, string> {
    Ok(flag && (input |> await)? > 0 && record(6) > 0)
}
"#,
        ),
    ]);
    compile(dir.path(), "main.tg");
    let actual = run_checked(
        dir.path(),
        r#"
import { nested, lazy, option, shortCircuit } from './main';
import { calls } from './counter';
function check(value: boolean) { if (!value) throw new Error('async return contract'); }
async function main() {
    const failure = {ok:false as const,error:'stop'};
    check(await nested(Promise.resolve(failure)) === failure);
    check(calls.join() === '1'); calls.length = 0;
    const value = await nested(Promise.resolve({ok:true,value:10}));
    check(value.ok && value.value === 13); check(calls.join() === '1,2'); calls.length = 0;
    check(await lazy(true, Promise.resolve(failure)) === failure);
    let awaited = false;
    const input = {then() { awaited = true; }} as unknown as Promise<{ok:true,value:number}>;
    const skipped = await lazy(false, input); check(skipped.ok && skipped.value === 4);
    check(!awaited); check(calls.join() === '4'); calls.length = 0;
    const skippedBoolean = await shortCircuit(false, input);
    check(skippedBoolean.ok && !skippedBoolean.value && !awaited);
    check(await shortCircuit(true, Promise.resolve(failure)) === failure);
    check(await option(Promise.resolve(undefined)) === undefined); check(calls.length === 0);
    check(await option(Promise.resolve(0)) === 5); check(calls.join() === '5');
    const error = new Error('rejection'); let caught: unknown;
    try { await nested(Promise.reject(error)); } catch (e) { caught = e; }
    check(caught === error);
    console.log('async returns');
}
main().catch(e => { throw e; });
"#,
    );
    assert_eq!(actual.trim(), "async returns");
}

#[test]
fn incompatible_question_mark_returns_are_e005() {
    for source in [
        "export fn run(input: Option<number>): Result<number, string> { Ok(input?) }",
        "export fn run(input: Result<number, string>): Option<number> { Some(input?) }",
        "export fn run(input: Result<number, number>): Result<number, string> { Ok(input?) }",
    ] {
        let dir = fixture(&[("main.tg", source)]);
        rejected(dir.path(), "main.tg", &["E005"]);
    }
}

#[test]
fn collect_preserves_tuple_bindings_and_accumulates_independent_failures() {
    let dir = fixture(&[(
        "main.tg",
        r#"
export fn both(pair: Result<(number, number), string>, other: Result<number, string>): Result<number, Array<string>> {
    collect {
        const (a, b) = pair?
        const c = 1 + other?
        a + b + c
    }
}
"#,
    )]);
    compile(dir.path(), "main.tg");
    let actual = run_checked(
        dir.path(),
        r#"
import {both} from './main';
const ok = both({ok:true, value:[2, 3]}, {ok:true, value:4});
const err = both({ok:false, error:'pair'}, {ok:false, error:'other'});
console.log(JSON.stringify([ok,err]));
"#,
    );
    assert_eq!(
        actual.trim(),
        r#"[{"ok":true,"value":10},{"ok":false,"error":["pair","other"]}]"#
    );
}
