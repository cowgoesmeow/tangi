use super::{build_file, compile, fixture, run_checked};

fn assert_record_rejected(source: &str, expected: &str) {
    let dir = fixture(&[("main.fl", source)]);
    let output = build_file(dir.path(), "main.fl");
    assert_eq!(output.status.code(), Some(1), "{source}\n{output:?}");
    let diagnostics = String::from_utf8_lossy(&output.stderr);
    assert!(diagnostics.contains(expected), "{source}\n{diagnostics}");
    for extension in ["ts", "tsx", "d.fl.ts"] {
        assert!(
            !dir.path()
                .join("main.fl")
                .with_extension(extension)
                .exists(),
            "invalid record published {extension}"
        );
    }
}

const FIELD_ORDERS: [[usize; 3]; 6] = [
    [0, 1, 2],
    [0, 2, 1],
    [1, 0, 2],
    [1, 2, 0],
    [2, 0, 1],
    [2, 1, 0],
];

fn ordered_fields(fields: [&str; 3], order: [usize; 3]) -> String {
    order.map(|index| fields[index]).join(", ")
}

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
export let structural() -> number = {
    let both = Pair {
        first: { left: 1, right: 2 },
        second: { right: 3, left: 4 },
    }
    both.first.left + both.second.left
}
"#;
    let dir = fixture(&[("main.fl", source)]);
    compile(dir.path(), "main.fl");
    let result = run_checked(
        dir.path(),
        r#"
import {box, nested, spread, pair, structural, type Box} from './main';
const first: Box<number> = box();
const values: readonly number[] = nested().value;
const updated: Box<number> = spread();
console.log(JSON.stringify([first, values, updated, pair(), structural()]));
"#,
    );
    assert_eq!(
        result.trim(),
        r#"[{"value":42,"extra":3},[1,2,3],{"value":5,"extra":3},42,5]"#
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

#[test]
fn correctness_record_constraints_ignore_missing_evidence_in_every_field_order() {
    for order in FIELD_ORDERS {
        let fields = ordered_fields(["items: []", "first: 1", "second: 2"], order);
        let source = format!(
            "type Group<T> = {{ items: Array<T>, first: T, second: T }}\n\
             export let run() -> number = {{ let p = Group {{ {fields} }}\np.first + p.second }}"
        );
        let dir = fixture(&[("main.fl", &source)]);
        compile(dir.path(), "main.fl");
        assert_eq!(
            run_checked(
                dir.path(),
                "import {run} from './main'; console.log(run());"
            )
            .trim(),
            "3"
        );
        let fields = ordered_fields(["first: [[]]", "second: [[1]]", "third: [[2]]"], order);
        let source = format!(
            "type Triple<T> = {{ first: T, second: T, third: T }}\n\
             export let run() -> Array<Array<number>> = {{ let p = Triple {{ {fields} }}\np.second }}"
        );
        let dir = fixture(&[("main.fl", &source)]);
        compile(dir.path(), "main.fl");
        assert_eq!(
            run_checked(
                dir.path(),
                "import {run} from './main'; console.log(JSON.stringify(run()));"
            )
            .trim(),
            "[[1]]"
        );
        for fields in [
            ["items: []", "first: 1", "second: \"wrong\""],
            ["items: []", "first: \"wrong\"", "second: 1"],
            ["items: [true]", "first: 1", "second: 2"],
        ] {
            let fields = ordered_fields(fields, order);
            assert_record_rejected(
                &format!(
                    "type Group<T> = {{ items: Array<T>, first: T, second: T }}\n\
                 export let run() -> number = {{ let p = Group {{ {fields} }}\n0 }}"
                ),
                "field `",
            );
        }
        // Here T itself is compound. Missing evidence at a nested position must
        // remain refinable, without erasing contradictory later evidence.
        let fields = ordered_fields(
            ["first: [[]]", "second: [[1]]", "third: [[\"wrong\"]]"],
            order,
        );
        assert_record_rejected(
            &format!(
                "type Triple<T> = {{ first: T, second: T, third: T }}\n\
             export let run() -> number = {{ let p = Triple {{ {fields} }}\n0 }}"
            ),
            "field `",
        );
    }
}

#[test]
fn correctness_record_constraints_preserve_rigid_caller_generics_and_spreads() {
    for order in FIELD_ORDERS {
        for fields in [
            ["items: []", "first: x", "second: 1"],
            ["items: []", "first: 1", "second: x"],
            ["items: []", "first: x", "second: y"],
        ] {
            let fields = ordered_fields(fields, order);
            assert_record_rejected(
                &format!(
                    "type Group<T> = {{ items: Array<T>, first: T, second: T }}\n\
                 export let bad<U, V>(x: U, y: V) -> number = {{ let p = Group {{ {fields} }}\n0 }}"
                ),
                "field `",
            );
        }
    }
    for replacement in ["first: 1", "second: 1"] {
        assert_record_rejected(
            &format!(
                r#"
type Pair<T> = {{ first: T, second: T }}
export let bad<U>(x: U) -> number = {{
    let original = Pair {{ first: x, second: x }}
    let p = Pair {{ {replacement}, ..original }}
    0
}}
"#
            ),
            "field `",
        );
    }
    for explicit in ["first: 1, second: \"wrong\"", "second: \"wrong\", first: 1"] {
        assert_record_rejected(
            &format!(
                r#"
type Group<T> = {{ items: Array<T>, first: T, second: T }}
export let bad() -> number = {{
    let missing = {{ items: [] }}
    let p = Group {{ {explicit}, ..missing }}
    0
}}
"#
            ),
            "field `",
        );
    }
    let source = r#"
export type Group<T> = { items: Array<T>, first: T, second: T }
export let copy<U>(x: U) -> Group<U> = {
    let original = Group { items: [], first: x, second: x }
    Group { second: x, ..original }
}
export let reverse<U>(x: U) -> Group<U> = {
    let original = Group { second: x, first: x, items: [] }
    Group { first: x, ..original }
}
"#;
    let dir = fixture(&[("main.fl", source)]);
    compile(dir.path(), "main.fl");
    let result = run_checked(
        dir.path(),
        r#"
import {copy, reverse, type Group} from './main';
const a: Group<string> = copy('text');
const b: Group<number> = reverse(42);
console.log(JSON.stringify([a.first, a.second, b.first, b.second]));
"#,
    );
    assert_eq!(result.trim(), r#"["text","text",42,42]"#);
}

#[test]
fn correctness_inferred_record_expansion_has_a_structural_budget() {
    fn program(levels: usize, branching: bool) -> String {
        let mut source = if branching {
            "type Nest<T> = { first: T, second: T }\nexport let run() -> number = {\nlet n0 = 1\n"
                .to_owned()
        } else {
            "type Nest<T> = { first: T }\nexport let run() -> number = {\nlet n0 = 1\n".to_owned()
        };
        for level in 1..=levels {
            let previous = level - 1;
            let second = if branching {
                format!(", second: n{previous}")
            } else {
                String::new()
            };
            source.push_str(&format!(
                "let n{level} = Nest {{ first: n{previous}{second} }}\n"
            ));
        }
        source.push_str("0\n}\n");
        source
    }
    let small = program(5, true);
    let dir = fixture(&[("main.fl", &small)]);
    compile(dir.path(), "main.fl");
    for (levels, branching) in [(14, true), (70, false)] {
        assert_record_rejected(&program(levels, branching), "structural complexity budget");
    }
}
