use super::{compile, fixture, run_checked};

#[test]
fn correctness_generic_records_infer_nested_fields_and_preserve_defaults() {
    let source = r#"
export type Box<T> = { value: T, extra: number = 3 }
type Pair<T> = { first: T, second: T }
export let box() -> Box<number> = { Box { value: 42 } }
export let nested() -> Box<Array<number>> = { Box { value: [1, 2, 3] } }
export let spread() -> Box<number> = {
    let original = Box { value: 4 }
    Box { value: 5, ..original }
}
export let pair() -> number = {
    let both = Pair { first: 20, second: 22 }
    both.first + both.second
}
"#;
    let dir = fixture(&[("main.fl", source)]);
    compile(dir.path(), "main.fl");
    let result = run_checked(
        dir.path(),
        r#"
import {box, nested, spread, pair, type Box} from './main';
const first: Box<number> = box();
const values: readonly number[] = nested().value;
const updated: Box<number> = spread();
console.log(JSON.stringify([first, values, updated, pair()]));
"#,
    );
    assert_eq!(
        result.trim(),
        r#"[{"value":42,"extra":3},[1,2,3],{"value":5,"extra":3},42]"#
    );
}

#[test]
fn correctness_annotated_union_bindings_keep_generic_payloads_for_every_arm() {
    let source = r#"
let identity<T>(x: T) -> T = { x }
let mapResult<T, U, E>(r: Result<T, E>, f: (T) -> U) -> Result<U, E> = {
    match r { Ok(n) -> Ok(f(n)), Err(e) -> Err(e) }
}
export let run(flag: boolean) -> (Result<number, string>, Option<number>) = {
    let result: Result<number, string> = if flag { Ok(3) } else { Err("failed") }
    let option: Option<number> = if flag { Some(4) } else { None }
    (mapResult(result, (n) -> n + 1), identity(option))
}
export let absent() -> Option<number> = {
    let option: Option<number> = None
    identity(option)
}
export let present() -> Result<number, string> = {
    let result: Result<number, string> = Ok(7)
    mapResult(result, (n) -> n + 2)
}
"#;
    let dir = fixture(&[("main.fl", source)]);
    compile(dir.path(), "main.fl");
    let result = run_checked(
        dir.path(),
        r#"
import {run, absent, present} from './main';
const yes: readonly [{ok:true,value:number}|{ok:false,error:string},number|null|undefined] = run(true);
const no: typeof yes = run(false);
const missing: number|null|undefined = absent();
const ok: {ok:true,value:number}|{ok:false,error:string} = present();
console.log(JSON.stringify([yes, no, missing, ok]));
"#,
    );
    assert_eq!(
        result.trim(),
        r#"[[{"ok":true,"value":4},4],[{"ok":false,"error":"failed"},null],null,{"ok":true,"value":9}]"#
    );
}
