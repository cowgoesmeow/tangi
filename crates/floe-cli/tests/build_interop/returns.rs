use super::{RECORDER, compile, fixture, rejected, run_checked};

#[test]
fn nested_result_returns_stop_at_the_first_failure_in_source_order() {
    let dir = fixture(&[
        ("counter.ts", RECORDER),
        (
            "main.fl",
            r#"import trusted { record } from "./counter"
let join(a: number, b: number, c: number) -> number = { a + b + c }
export let invoke(input: Result<number, string>) -> Result<number, string> = {
    Ok(join(record(1), input?, record(2)))
}
export let binary(first: Result<number, string>, second: Result<number, string>) -> Result<number, string> = {
    Ok(record(3) + first? + record(4) + second? + record(5))
}
export let nested(input: Result<Result<number, string>, string>) -> Result<number, string> = {
    Ok((input?)? + record(6))
}
"#,
        ),
    ]);
    compile(dir.path(), "main.fl");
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
            "main.fl",
            r#"import trusted { record } from "./counter"
export let choose(flag: boolean, input: Result<number, string>) -> Result<number, string> = {
    match flag {
        true -> Ok(input? + record(10)),
        false -> Ok(record(20))
    }
}
export let andThen(flag: boolean, input: Result<number, string>) -> Result<boolean, string> = {
    Ok(flag && input? > 0 && record(30) > 0)
}
export let orElse(flag: boolean, input: Result<number, string>) -> Result<boolean, string> = {
    Ok(flag || input? > 0 || record(40) > 0)
}
"#,
        ),
    ]);
    compile(dir.path(), "main.fl");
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
            "main.fl",
            r#"import trusted { record } from "./counter"
export let option(input: Option<number>) -> Option<number> = { Some(record(1) + input? + record(2)) }
export let boolean(input: Option<boolean>) -> Option<boolean> = { Some(input?) }
"#,
        ),
    ]);
    compile(dir.path(), "main.fl");
    let actual = run_checked(
        dir.path(),
        r#"
import { option, boolean } from './main';
import { calls } from './counter';
function check(value: boolean) { if (!value) throw new Error('option return contract'); }
check(option(null) === undefined); check(option(undefined) === undefined);
check(calls.join() === '1,1'); calls.length = 0;
check(option(0) === 3); check(boolean(false) === false);
check(boolean(null) === undefined); check(calls.join() === '1,2');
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
            "main.fl",
            r#"import trusted { record } from "./counter"
export async let nested(input: Promise<Result<number, string>>) -> Result<number, string> = {
    Ok(record(1) + (input |> await)? + record(2))
}
export async let lazy(flag: boolean, input: Promise<Result<number, string>>) -> Result<number, string> = {
    match flag {
        true -> Ok((input |> await)? + record(3)),
        false -> Ok(record(4))
    }
}
export async let option(input: Promise<Option<number>>) -> Option<number> = {
    Some((input |> await)? + record(5))
}
export async let shortCircuit(flag: boolean, input: Promise<Result<number, string>>) -> Result<boolean, string> = {
    Ok(flag && (input |> await)? > 0 && record(6) > 0)
}
"#,
        ),
    ]);
    compile(dir.path(), "main.fl");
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
    check(await option(Promise.resolve(null)) === undefined); check(calls.length === 0);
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
        "export let run(input: Option<number>) -> Result<number, string> = { Ok(input?) }",
        "export let run(input: Result<number, string>) -> Option<number> = { Some(input?) }",
        "export let run(input: Result<number, number>) -> Result<number, string> = { Ok(input?) }",
    ] {
        let dir = fixture(&[("main.fl", source)]);
        rejected(dir.path(), "main.fl", &["E005"]);
    }
}

#[test]
fn collect_preserves_tuple_bindings_and_accumulates_independent_failures() {
    let dir = fixture(&[(
        "main.fl",
        r#"
export let both(pair: Result<(number, number), string>, other: Result<number, string>) -> Result<number, Array<string>> = {
    collect {
        let (a, b) = pair?
        let c = 1 + other?
        a + b + c
    }
}
"#,
    )]);
    compile(dir.path(), "main.fl");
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
