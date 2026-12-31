use super::{build_file, compile, fixture, run_checked};

fn assert_record_rejected(source: &str, expected: &str) {
    let dir = fixture(&[("main.tg", source)]);
    let output = build_file(dir.path(), "main.tg");
    assert_eq!(output.status.code(), Some(1), "{source}\n{output:?}");
    let diagnostics = String::from_utf8_lossy(&output.stderr);
    assert!(diagnostics.contains(expected), "{source}\n{diagnostics}");
    for extension in ["ts", "tsx", "d.tg.ts"] {
        assert!(
            !dir.path()
                .join("main.tg")
                .with_extension(extension)
                .exists(),
            "invalid record published {extension}"
        );
    }
}

#[test]
fn nested_record_updates_contextualize_destructured_fields() {
    let source = r#"
struct Row { name: string, points: number }
struct Rule { label: string, score: (Row) -> number }
struct Board { rule: Rule, enabled: boolean }
export fn run(): number {
    const rule = Rule { label: "score", score: ({ points }) => points }
    const board = Board { rule, enabled: true }
    const next = Board { ...board, rule: Rule { ...board.rule, score: ({ points }) => points + 2 } }
    const row = Row { name: "Ada", points: 3 }
    next.rule.score(row) + board.rule.score(row)
}
"#;
    let dir = fixture(&[("main.tg", source)]);
    compile(dir.path(), "main.tg");
    let result = run_checked(
        dir.path(),
        "import { run } from './main'; console.log(run());",
    );
    assert_eq!(result.trim(), "8");
    let structural = source
        .replace("struct Row {", "type Row = {")
        .replace("Row { name:", "{ name:");
    let dir = fixture(&[("main.tg", &structural)]);
    compile(dir.path(), "main.tg");
    let result = run_checked(
        dir.path(),
        "import { run } from './main'; console.log(run());",
    );
    assert_eq!(result.trim(), "8");
    assert_record_rejected(
        &source.replace("({ points }) => points + 2", "({ missing }) => 0"),
        "field `missing` does not exist",
    );
    assert_record_rejected(
        "struct Row { name: string, points: number }\nexport fn bad() { Row { ...{ name: \"Ada\" } } }",
        "missing required field `points`",
    );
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
fn correctness_settable_inherited_defaults_and_required_keys() {
    let dir = fixture(&[
        (
            "dep.tg",
            r#"
export struct ImportedBase { required: Settable<string>, optional: Settable<string> = Unchanged }
export struct ImportedUpdate { ...ImportedBase, id: number }
"#,
        ),
        (
            "main.tg",
            r#"
import { ImportedUpdate } from "./dep"
struct Base { required: Settable<string>, optional: Settable<string> = Unchanged }
struct Middle { ...Base, middle: number }
export struct Update { ...Middle, id: number }
type Alias = Update
export fn local(): Update {
    Update { optional: Unchanged, required: Unchanged, middle: 2, id: 1 }
}
export fn aliased(): Alias {
    Update { optional: Unchanged, required: Unchanged, middle: 2, id: 1 }
}
export fn imported(): ImportedUpdate {
    ImportedUpdate { optional: Unchanged, required: Unchanged, id: 3 }
}
export fn spread(): Update {
    const original = Update { optional: Value("before"), required: Value("before"), middle: 2, id: 1 }
    Update { ...original, optional: Unchanged, required: Unchanged }
}
"#,
        ),
    ]);
    compile(dir.path(), "dep.tg");
    compile(dir.path(), "main.tg");
    let result = run_checked(
        dir.path(),
        r#"
import { local, aliased, imported, spread, type Update } from './main';
const checked: Update = local();
for (const value of [checked, aliased(), imported()]) {
    if (Object.hasOwn(value, 'optional')) throw new Error('inherited default must omit');
    if (!Object.hasOwn(value, 'required') || value.required !== undefined) throw new Error('inherited required key');
}
const copied = spread();
if (copied.optional !== 'before') throw new Error('omitted override must preserve spread');
if (!Object.hasOwn(copied, 'required') || copied.required !== undefined) throw new Error('required override');
console.log('ok');
"#,
    );
    assert_eq!(result.trim(), "ok");
}

#[test]
fn correctness_settable_required_keys_survive_nested_generic_inference() {
    let mut source = String::from(
        "export struct Slot<T> { seed: T, value: Settable<T>, optional: Settable<T> = Unchanged }\n\
         export struct Envelope<T> { slot: Slot<T>, history: Array<Slot<T>> }\n\
         fn identity<T>(value: T): T { value }\n",
    );
    source.push_str(
        "export struct RequiredUpdate { name: Settable<string> }\n\
         export fn required(): RequiredUpdate { RequiredUpdate { name: Unchanged } }\n\
         export fn cleared(): RequiredUpdate { RequiredUpdate { name: Clear } }\n\
         export fn valued(): RequiredUpdate { RequiredUpdate { name: Value(\"set\") } }\n",
    );
    let mut consumer = String::from("import * as api from './main';\n");
    consumer.push_str(
        "const required: api.RequiredUpdate = api.required();\n\
         if (!Object.hasOwn(required, 'name') || required.name !== undefined) throw new Error('required key');\n\
         if (api.cleared().name !== null || api.valued().name !== 'set') throw new Error('other states');\n",
    );
    for (case, (ty, seed)) in [
        ("string", "\"text\""),
        ("number", "7"),
        ("Array<number>", "[1, 2]"),
        ("Array<Array<number>>", "[[1], []]"),
    ]
    .into_iter()
    .enumerate()
    {
        for (permutation, order) in FIELD_ORDERS.into_iter().enumerate() {
            let name = format!("case{case}_{permutation}");
            let fields = ordered_fields(
                [
                    &format!("seed: {seed}"),
                    "value: Unchanged",
                    "optional: Unchanged",
                ],
                order,
            );
            source.push_str(&format!(
                "export fn {name}(): Envelope<{ty}> {{\n\
                 const slot = identity(Slot {{ {fields} }})\n\
                 Envelope {{ slot, history: [Slot {{ ...slot, value: Unchanged }}] }}\n}}\n"
            ));
            consumer.push_str(&format!(
                "const {name}: api.Envelope<{ty}> = api.{name}();\n\
                 for (const slot of [{name}.slot, ...{name}.history]) {{\n\
                 if (!Object.hasOwn(slot, 'value') || slot.value !== undefined) throw new Error('{name}: required');\n\
                 if (Object.hasOwn(slot, 'optional')) throw new Error('{name}: optional');\n\
                 }}\n"
            ));
        }
    }
    consumer.push_str("console.log('ok');\n");
    let dir = fixture(&[("main.tg", &source)]);
    compile(dir.path(), "main.tg");
    assert_eq!(run_checked(dir.path(), &consumer).trim(), "ok");
    let declarations = std::process::Command::new("node")
        .current_dir(dir.path())
        .arg(super::modules().join("typescript/bin/tsc"))
        .args([
            "--strict",
            "--exactOptionalPropertyTypes",
            "--declaration",
            "--emitDeclarationOnly",
            "--target",
            "es2022",
            "--module",
            "node16",
            "--outDir",
            "declarations",
            "main.ts",
        ])
        .output()
        .expect("emit strict TypeScript declarations");
    assert!(declarations.status.success(), "{declarations:?}");
    std::fs::write(
        dir.path().join("declaration-driver.ts"),
        consumer.replace("'./main'", "'./declarations/main'"),
    )
    .expect("write declaration consumer");
    let checked = super::typecheck(dir.path(), "declaration-driver.ts");
    assert!(checked.status.success(), "{checked:?}");
}

#[test]
fn correctness_generic_records_infer_nested_fields_and_preserve_defaults() {
    let source = r#"
export struct Box<T> { value: T, extra: number = 3 }
struct Pair<T> { first: T, second: T }
export fn box(): Box<number> { Box { value: 42 } }
export fn nested(): Box<Array<number>> { Box { value: [1, 2, 3] } }
export fn spread(): Box<number> {
    const original = Box { value: 4 }
    Box { ...original, value: 5 }
}
export fn pair(): number {
    const both = Pair { first: 20, second: 22 }
    both.first + both.second
}
export fn structural(): number {
    const both = Pair {
        first: { left: 1, right: 2 },
        second: { right: 3, left: 4 },
    }
    both.first.left + both.second.left
}
"#;
    let dir = fixture(&[("main.tg", source)]);
    compile(dir.path(), "main.tg");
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
fn identity<T>(x: T): T { x }
fn mapResult<T, U, E>(r: Result<T, E>, f: (T) -> U): Result<U, E> {
    match r { Ok(n) -> Ok(f(n)), Err(e) -> Err(e) }
}
export fn run(flag: boolean): (Result<number, string>, Option<number>) {
    const result: Result<number, string> = if flag { Ok(3) } else { Err("failed") }
    const option: Option<number> = if flag { Some(4) } else { None }
    (mapResult(result, (n) => n + 1), identity(option))
}
export fn absent(): Option<number> {
    const option: Option<number> = None
    identity(option)
}
export fn present(): Result<number, string> {
    const result: Result<number, string> = Ok(7)
    mapResult(result, (n) => n + 2)
}
"#;
    let dir = fixture(&[("main.tg", source)]);
    compile(dir.path(), "main.tg");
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
            "struct Group<T> {{ items: Array<T>, first: T, second: T }}\n\
             export fn run(): number {{ const p = Group {{ {fields} }}\np.first + p.second }}"
        );
        let dir = fixture(&[("main.tg", &source)]);
        compile(dir.path(), "main.tg");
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
            "struct Triple<T> {{ first: T, second: T, third: T }}\n\
             export fn run(): Array<Array<number>> {{ const p = Triple {{ {fields} }}\np.second }}"
        );
        let dir = fixture(&[("main.tg", &source)]);
        compile(dir.path(), "main.tg");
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
                    "struct Group<T> {{ items: Array<T>, first: T, second: T }}\n\
                 export fn run(): number {{ const p = Group {{ {fields} }}\n0 }}"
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
                "struct Triple<T> {{ first: T, second: T, third: T }}\n\
             export fn run(): number {{ const p = Triple {{ {fields} }}\n0 }}"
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
                    "struct Group<T> {{ items: Array<T>, first: T, second: T }}\n\
                 export fn bad<U, V>(x: U, y: V): number {{ const p = Group {{ {fields} }}\n0 }}"
                ),
                "field `",
            );
        }
    }
    for replacement in ["first: 1", "second: 1"] {
        assert_record_rejected(
            &format!(
                r#"
struct Pair<T> {{ first: T, second: T }}
export fn bad<U>(x: U): number {{
    const original = Pair {{ first: x, second: x }}
    const p = Pair {{ ...original, {replacement} }}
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
struct Group<T> {{ items: Array<T>, first: T, second: T }}
export fn bad(): number {{
    const missing = {{ items: [] }}
    const p = Group {{ ...missing, {explicit} }}
    0
}}
"#
            ),
            "field `",
        );
    }
    let source = r#"
export struct Group<T> { items: Array<T>, first: T, second: T }
export fn copy<U>(x: U): Group<U> {
    const original = Group { items: [], first: x, second: x }
    Group { ...original, second: x }
}
export fn reverse<U>(x: U): Group<U> {
    const original = Group { second: x, first: x, items: [] }
    Group { ...original, first: x }
}
"#;
    let dir = fixture(&[("main.tg", source)]);
    compile(dir.path(), "main.tg");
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
            // Applied structs store one argument per parameter, regardless of
            // how many fields reference it. Two arguments really branch.
            "struct Nest<T, U> { first: T, second: U }\nexport fn run(): number {\nconst n0 = 1\n"
                .to_owned()
        } else {
            "struct Nest<T> { first: T }\nexport fn run(): number {\nconst n0 = 1\n".to_owned()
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
    let dir = fixture(&[("main.tg", &small)]);
    compile(dir.path(), "main.tg");
    let compact = program(14, true).replace(
        "Nest<T, U> { first: T, second: U }",
        "Nest<T> { first: T, second: T }",
    );
    let dir = fixture(&[("main.tg", &compact)]);
    compile(dir.path(), "main.tg");
    for (levels, branching) in [(14, true), (70, false)] {
        assert_record_rejected(&program(levels, branching), "structural complexity budget");
    }
}

#[test]
fn correctness_named_record_spreads_constrain_generic_and_concrete_fields() {
    for (definition, source, explicit) in [
        (
            "struct Head { first: number }",
            "Head { first: 1 }",
            "second: \"wrong\"",
        ),
        (
            "struct Head { second: number }",
            "Head { second: 1 }",
            "first: \"wrong\"",
        ),
        (
            "struct Head { first: number }\ntype Alias = Head",
            "makeHead()",
            "second: \"wrong\"",
        ),
    ] {
        let helper = if source == "makeHead()" {
            "fn makeHead(): Alias { Head { first: 1 } }"
        } else {
            ""
        };
        assert_record_rejected(
            &format!(
                r#"
{definition}
struct Pair<T> {{ first: T, second: T }}
{helper}
export fn bad(): number {{
    const head = {source}
    const pair = Pair {{ ...head, {explicit} }}
    0
}}
"#
            ),
            "field `",
        );
    }
    for field_type in ["unknown", "Array<unknown>", "Array<Array<unknown>>"] {
        let value = match field_type {
            "unknown" => "1",
            "Array<unknown>" => "[1]",
            _ => "[[1]]",
        };
        let expected = field_type.replace("unknown", "number");
        assert_record_rejected(
            &format!(
                r#"
struct Head {{ first: {field_type} }}
struct Pair {{ first: {expected}, second: number }}
export fn bad(x: {field_type}): number {{
    const head = Head {{ first: x }}
    const pair = Pair {{ ...head, second: 1 }}
    0
}}
"#
            ),
            "from spread",
        );
        // The literal is deliberately stored behind the declared unknown
        // contract; a spread cannot silently narrow that contract either.
        assert_record_rejected(
            &format!(
                r#"
struct Head {{ first: {field_type} }}
struct Pair<T> {{ first: T, second: T }}
export fn bad(x: {field_type}): number {{
    const head = Head {{ first: x }}
    const pair = Pair {{ ...head, second: {value} }}
    0
}}
"#
            ),
            "field `",
        );
    }
    let source = r#"
struct Head { first: number }
type Alias = Head
struct Pair<T> { first: T, second: T }
fn head(): Alias { Head { first: 20 } }
export fn run(): number {
    const original = head()
    const pair = Pair { ...original, second: 22 }
    const updated = Pair { ...pair, first: 1 }
    pair.first + pair.second + updated.first
}
"#;
    let dir = fixture(&[("main.tg", source)]);
    compile(dir.path(), "main.tg");
    assert_eq!(
        run_checked(
            dir.path(),
            "import {run} from './main'; console.log(run());"
        )
        .trim(),
        "43"
    );
}

#[test]
fn correctness_genuine_unknown_record_inputs_cannot_be_narrowed_by_other_fields() {
    for (parameter, first, second) in [
        ("unknown", "x", "1"),
        ("Array<unknown>", "x", "[1]"),
        ("Array<Array<unknown>>", "x", "[[1]]"),
        ("(unknown, number)", "x", "(1, 2)"),
        ("Result<unknown, string>", "x", "Ok(1)"),
        ("Array<Result<unknown, string>>", "x", "[Ok(1)]"),
        ("Settable<unknown>", "x", "Value(1)"),
        ("unknown", "[x]", "[1]"),
        ("unknown", "[[x]]", "[[1]]"),
        ("unknown", "[[], [x]]", "[[1]]"),
        ("unknown", "{ values: [x] }", "{ values: [1] }"),
        ("unknown", "(x, 1)", "(1, 2)"),
        ("unknown", "[1, \"wrong\"]", "[1]"),
        ("unknown", "[x, 1]", "[1]"),
        ("unknown", "[1, x]", "[1]"),
        ("unknown", "[[1, x]]", "[[1]]"),
        ("unknown", "{ values: [1, x] }", "{ values: [1] }"),
        ("unknown", "([1, x], 1)", "([1], 2)"),
        ("unknown", "Ok([1, x])", "Ok([1])"),
        ("unknown", "Some([1, x])", "Some([1])"),
        ("unknown", "Value([1, x])", "Value([1])"),
    ] {
        for fields in [
            format!("first: {first}, second: {second}"),
            format!("second: {second}, first: {first}"),
        ] {
            assert_record_rejected(
                &format!(
                    "struct Pair<T> {{ first: T, second: T }}\n\
                 export fn bad(x: {parameter}): number {{ const pair = Pair {{ {fields} }}\n0 }}"
                ),
                "field `",
            );
        }
    }
    for parameters in [
        "x: U, y: unknown",
        "x: Array<U>, y: Array<unknown>",
        "x: (U, number), y: (unknown, number)",
    ] {
        for fields in ["first: x, second: y", "second: y, first: x"] {
            assert_record_rejected(
                &format!(
                    "struct Pair<T> {{ first: T, second: T }}\n\
                 export fn bad<U>({parameters}): number {{ const pair = Pair {{ {fields} }}\n0 }}"
                ),
                "field `",
            );
        }
    }
    for (parameter, value, field) in [
        ("unknown", "x", "number"),
        ("Array<unknown>", "x", "Array<number>"),
        ("unknown", "[x]", "Array<number>"),
        ("unknown", "[1, x]", "Array<number>"),
        ("unknown", "{ values: [x] }", "Row"),
    ] {
        assert_record_rejected(
            &format!(
                "type Row = {{ values: Array<number> }}\n\
             struct Target {{ value: {field} }}\n\
             export fn bad(x: {parameter}): number {{ const target = Target {{ value: {value} }}\n0 }}"
            ),
            "field `",
        );
    }
}

#[test]
fn correctness_literal_absence_is_safe_without_narrowing_unknown_contracts() {
    let source = r#"
type Row = { values: Array<number> }
export struct Data {
    values: Array<Array<number>>,
    maybe: Option<number>,
    status: Result<number, string>,
    pair: (Array<number>, Option<string>),
    row: Row,
    update: Settable<string> = Unchanged,
}
export struct Pair<T> { first: T, second: T }
export fn run(): Data {
    Data {
        values: [[], [1]],
        maybe: None,
        status: Ok(2),
        update: Unchanged,
        pair: ([], None),
        row: { values: [] },
    }
}
export fn retain(x: unknown): Pair<unknown> {
    Pair { first: x, second: x }
}
export fn arrays(x: unknown): Pair<Array<unknown>> {
    Pair { first: [x], second: [x] }
}
export fn annotated(): Row {
    const values: Array<number> = []
    { values }
}
"#;
    let dir = fixture(&[("main.tg", source)]);
    compile(dir.path(), "main.tg");
    let result = run_checked(
        dir.path(),
        r#"
import {run, retain, arrays, annotated, type Data, type Pair} from './main';
const value: Data = run();
const update: string|null|undefined = value.update;
const unknown: Pair<unknown> = retain('text');
const nested: Pair<readonly unknown[]> = arrays('text');
console.log(JSON.stringify([
    value.values, value.maybe, value.status, value.pair, value.row, update,
    unknown.first, nested.second, annotated().values,
]));
"#,
    );
    assert_eq!(
        result.trim(),
        r#"[[[],[1]],null,{"ok":true,"value":2},[[],null],{"values":[]},null,"text",["text"],[]]"#
    );
}

#[test]
fn correctness_named_spreads_preserve_promise_arguments_and_runtime_identity() {
    let source = r#"
export struct Row {
    value: Promise<number>,
    values: Array<Promise<string>>,
    nested: Promise<Array<number>>,
    callback: (number) -> Promise<number>,
}
type Alias = Row
export fn copy(row: Row): Row { Row { ...row } }
export fn copyAlias(row: Alias): Row { Row { ...row } }
"#;
    let dir = fixture(&[("main.tg", source)]);
    compile(dir.path(), "main.tg");
    let result = run_checked(
        dir.path(),
        r#"
import {copy, copyAlias, type Row} from './main';
const input: Row = {
    value: Promise.resolve(7),
    values: [Promise.resolve('ok')],
    nested: Promise.resolve([3, 4]),
    callback: async n => n + 1,
};
const direct: Row = copy(input);
const aliased: Row = copyAlias(input);
Promise.all([direct.value, direct.values[0], direct.nested, direct.callback(5), aliased.value])
    .then(values => console.log(JSON.stringify([
        values, direct.value === input.value, direct.values === input.values,
        direct.callback === input.callback, direct !== input,
    ])));
"#,
    );
    assert_eq!(result.trim(), r#"[[7,"ok",[3,4],6,7],true,true,true,true]"#);

    assert_record_rejected(
        r#"
struct Row { value: Promise<number> }
struct Other { value: Promise<string> }
export fn bad(row: Other): number {
    const copy = Row { ...row }
    0
}
"#,
        "from spread",
    );
}

#[test]
fn correctness_record_literal_validation_preserves_rigid_generic_identities() {
    for (parameters, first, second) in [
        ("x: U", "[1, x]", "[1]"),
        ("x: U", "[x, 1]", "[x]"),
        ("x: U", "[[1, x]]", "[[1]]"),
        ("x: U", "{ values: [1, x] }", "{ values: [1] }"),
        ("x: U", "([1, x], 1)", "([1], 2)"),
        ("x: U", "Ok([1, x])", "Ok([1])"),
        ("x: U", "Some([1, x])", "Some([1])"),
        ("x: U", "Value([1, x])", "Value([1])"),
        ("x: U, y: V", "[x, y]", "[x]"),
        ("x: U, y: V", "[x]", "[y]"),
    ] {
        for fields in [
            format!("first: {first}, second: {second}"),
            format!("second: {second}, first: {first}"),
        ] {
            assert_record_rejected(
                &format!(
                    "struct Pair<T> {{ first: T, second: T }}\n\
                     export fn bad<U, V>({parameters}): number {{ const pair = Pair {{ {fields} }}\n0 }}"
                ),
                "field `",
            );
        }
    }
    let source = r#"
export struct Pair<T> { first: T, second: T }
export fn arrays<U>(x: U): Pair<Array<U>> {
    Pair { first: [x, x], second: [x] }
}
export fn nested<U>(x: U): Pair<Array<Array<U>>> {
    Pair { first: [[x, x]], second: [[x]] }
}
export fn tuples<U>(x: U): Pair<(Array<U>, number)> {
    Pair { first: ([x, x], 1), second: ([x], 2) }
}
export fn options<U>(x: U): Pair<Option<Array<U>>> {
    Pair { first: Some([x, x]), second: Some([x]) }
}
export fn absent<U>(x: U): Pair<Option<Array<U>>> {
    Pair { first: None, second: Some([x]) }
}
"#;
    let dir = fixture(&[("main.tg", source)]);
    compile(dir.path(), "main.tg");
    let result = run_checked(
        dir.path(),
        r#"
import {arrays, nested, tuples, options, absent, type Pair} from './main';
const a: Pair<readonly string[]> = arrays('a');
const b: Pair<readonly (readonly number[])[]> = nested(7);
const c: Pair<readonly [readonly boolean[], number]> = tuples(true);
const d: Pair<readonly string[]|null|undefined> = options('x');
const e: Pair<readonly number[]|null|undefined> = absent(1);
console.log(JSON.stringify([a.first, b.first, c.first, d.second, e.first]));
"#,
    );
    assert_eq!(
        result.trim(),
        r#"[["a","a"],[[7,7]],[[true,true],1],["x"],null]"#
    );
}

#[test]
fn correctness_outer_spread_aliases_preserve_nested_nominal_types() {
    let source = r#"
export struct Child { value: number }
export struct Row {
    child: Child,
    children: Array<Child>,
    pending: Promise<Child>,
}
type Alias = Row
type Chain = Alias
type Shape = {
    child: Child,
    children: Array<Child>,
    pending: Promise<Child>,
}
export fn copy(row: Row): Row { Row { ...row } }
export fn copyAlias(row: Alias): Row { Row { ...row } }
export fn copyChain(row: Chain): Row { Row { ...row } }
export fn copyShape(row: Shape): Row { Row { ...row } }
"#;
    let dir = fixture(&[("main.tg", source)]);
    compile(dir.path(), "main.tg");
    let result = run_checked(
        dir.path(),
        r#"
import {copy, copyAlias, copyChain, copyShape, type Child, type Row} from './main';
const child: Child = {value: 7};
const row: Row = {child, children: [child], pending: Promise.resolve(child)};
const copies: Row[] = [copy(row), copyAlias(row), copyChain(row), copyShape(row)];
Promise.all(copies.map(copy => copy.pending)).then(values => console.log(JSON.stringify([
    values.map(value => value.value),
    copies.every(copy => copy.child === child && copy.children === row.children
        && copy.pending === row.pending && copy !== row),
])));
"#,
    );
    assert_eq!(result.trim(), "[[7,7,7,7],true]");

    assert_record_rejected(
        r#"
struct Child { value: number }
struct OtherChild { value: number }
struct Row { child: Child }
struct OtherRow { child: OtherChild }
type Alias = OtherRow
export fn bad(row: Alias): number {
    const copy = Row { ...row }
    0
}
"#,
        "from spread",
    );
}

#[test]
fn correctness_failed_array_inference_keeps_its_diagnostic_without_panicking() {
    for source in [
        "struct Row { values: Array<number> }\n\
         const broken = (x) => Row { values: [x, [x], 0] }",
        "struct Row { values: Array<Array<number>> }\n\
         const broken = (x) => Row { values: [[x, [x], 0], []] }",
        "struct Box<T> { value: T }\n\
         const broken = (x) => Box { value: ([x, [x], 0]) }",
    ] {
        assert_record_rejected(source, "infinite type");
    }
}

#[test]
fn correctness_absent_result_arms_do_not_constrain_generic_record_fields() {
    let mut source = String::new();
    let mut calls = Vec::new();
    let mut index = 0;
    for (field, value, proof) in [
        ("Result<number, T>", "Ok(1)", "Result<number, string>"),
        (
            "Result<T, string>",
            "Err(\"bad\")",
            "Result<string, string>",
        ),
        (
            "Array<Result<number, T>>",
            "[Ok(1), Ok(2)]",
            "Array<Result<number, string>>",
        ),
        (
            "Array<Result<number, T>>",
            "[Ok(1), Err(\"bad\")]",
            "Array<Result<number, string>>",
        ),
        (
            "(Result<number, T>, number)",
            "(Ok(1), 2)",
            "(Result<number, string>, number)",
        ),
        (
            "Option<Result<number, T>>",
            "Some(Ok(1))",
            "Option<Result<number, string>>",
        ),
    ] {
        for fields in [
            format!("first: {value}, second: \"text\""),
            format!("second: \"text\", first: {value}"),
        ] {
            // Give emitted tuple literals a tuple context rather than JS array
            // widening; construction must still infer its own generic fields.
            let annotation = if field.starts_with('(') {
                format!(": Pair{index}<string>")
            } else {
                String::new()
            };
            source.push_str(&format!(
                "type Pair{index}<T> = {{ first: {field}, second: T }}\n\
                 export fn run{index}(): Result<number, number> {{\n\
                 let pair{annotation} = Pair{index} {{ {fields} }}\n\
                 const first: {proof} = pair.first\n\
                 const second: string = pair.second\n\
                 Ok({index})\n}}\n"
            ));
            calls.push(format!("actual.run{index}()"));
            index += 1;
        }
    }
    let dir = fixture(&[("main.tg", &source)]);
    compile(dir.path(), "main.tg");
    let driver = format!(
        "import * as actual from './main';\n\
         const results: ({{ok:true,value:number}}|{{ok:false,error:number}})[] = [{}];\n\
         for (const [index, result] of results.entries()) {{\n\
         if (!result.ok || result.value !== index) throw new Error(JSON.stringify(results));\n}}\n\
         console.log('matched');",
        calls.join(",")
    );
    assert_eq!(run_checked(dir.path(), &driver).trim(), "matched");

    for (field, value) in [
        ("Result<number, T>", "Err(1)"),
        ("Result<T, string>", "Ok(1)"),
    ] {
        for fields in [
            format!("first: {value}, second: \"wrong\""),
            format!("second: \"wrong\", first: {value}"),
        ] {
            assert_record_rejected(
                &format!(
                    "struct Pair<T> {{ first: {field}, second: T }}\n\
                 export fn bad(): Result<number, number> {{\n\
                 const pair = Pair {{ {fields} }}\nOk(0)\n}}"
                ),
                "field `",
            );
        }
    }
}

const NATIVE_VALIDATION_TYPES: &str = r#"
export struct Todo { text: string }
export enum Validation { Valid { text: string }, Empty, }
"#;
const NATIVE_VALIDATOR: &str = r#"
import { Validation } from "./types"
export impl string {
    fn validate(self): Validation {
        match self { "" -> Empty, _ -> Valid(self) }
    }
}
"#;
const NATIVE_VALIDATION_CONSUMER: &str = r#"
import { Todo } from "./types"
import { for string } from "./validation"
export fn convert(input: string): Todo {
    match input |> validate {
        Valid { text } -> Todo { text },
        Empty -> Todo { text: "empty" },
    }
}
"#;

#[test]
fn correctness_imported_native_variant_payloads_retain_their_declared_types() {
    for imported_type in ["", "import { Validation } from \"./types\"\n"] {
        let consumer = format!("{imported_type}{NATIVE_VALIDATION_CONSUMER}");
        let dir = fixture(&[
            ("types.tg", NATIVE_VALIDATION_TYPES),
            ("validation.tg", NATIVE_VALIDATOR),
            ("main.tg", &consumer),
        ]);
        for file in ["types.tg", "validation.tg", "main.tg"] {
            compile(dir.path(), file);
        }
        let result = run_checked(
            dir.path(),
            r#"
import {convert} from './main';
import type {Todo} from './types';
const todos: Todo[] = [convert('hello'), convert('')];
console.log(JSON.stringify(todos));
"#,
        );
        assert_eq!(result.trim(), r#"[{"text":"hello"},{"text":"empty"}]"#);
    }
    for (types, consumer, expected) in [
        (
            NATIVE_VALIDATION_TYPES.to_owned(),
            NATIVE_VALIDATION_CONSUMER.replace("Valid { text }", "Valid(text)"),
            "has named fields",
        ),
        (
            NATIVE_VALIDATION_TYPES.replace("Valid { text: string }", "Valid { text: unknown }"),
            NATIVE_VALIDATION_CONSUMER.to_owned(),
            "field `text`: expected `string`, found `unknown`",
        ),
    ] {
        let dir = fixture(&[
            ("types.tg", &types),
            ("validation.tg", NATIVE_VALIDATOR),
            ("main.tg", &consumer),
        ]);
        let output = build_file(dir.path(), "main.tg");
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(expected),
            "{output:?}"
        );
        assert!(
            !dir.path().join("main.ts").exists(),
            "published invalid pattern"
        );
    }
}

#[test]
fn correctness_imported_native_alias_is_available_in_producer_signatures() {
    let dir = fixture(&[
        ("types.tg", "export struct Person { name: string }\n"),
        (
            "producer.tg",
            "import { Person as Contact } from \"./types\"\nexport fn identity(value: Contact): Contact { value }\n",
        ),
        (
            "main.tg",
            "import { identity } from \"./producer\"\nexport const passThrough = identity\n",
        ),
    ]);
    for file in ["types.tg", "producer.tg", "main.tg"] {
        compile(dir.path(), file);
    }
    let output = run_checked(
        dir.path(),
        "import {passThrough} from './main';\nconst result: string = passThrough({name: 'Ada'}).name;\nconsole.log(result);",
    );
    assert_eq!(output.trim(), "Ada");
}

#[test]
fn correctness_foreign_signature_wins_over_unrelated_transitive_type() {
    let dir = fixture(&[
        (
            "sdk.ts",
            "export interface Person<T> { text: T }\nexport function read(): Person<string> { return { text: 'Ada' }; }\n",
        ),
        (
            "native.tg",
            "export struct Person<A, B> { first: A, last: B }\nexport fn one(): number { 1 }\n",
        ),
        (
            "producer.tg",
            r#"
import trusted { Person, read } from "./sdk"
import { one } from "./native"
export fn count(): number { one() }
export fn loadPerson(): Person<string> { read() }
"#,
        ),
        (
            "main.tg",
            "import { loadPerson } from \"./producer\"\nexport const item = loadPerson()\n",
        ),
    ]);
    for file in ["native.tg", "producer.tg", "main.tg"] {
        compile(dir.path(), file);
    }
    let output = run_checked(
        dir.path(),
        r#"
import {item} from './main';
const name: string = item.text;
console.log(name);
"#,
    );
    assert_eq!(output.trim(), "Ada");
}

#[test]
fn correctness_foreign_signature_dependencies_remain_foreign_and_checked() {
    let sdk = r#"
export interface Person { text: string }
export const person: Person = {text: 'foreign'};
export function read(): Person { return person; }
"#;
    let producer = r#"
import trusted { Person, read } from "./sdk"
export fn loadPerson(): Person { read() }
"#;
    let consumer = "import { loadPerson } from \"./producer\"\nexport const item = loadPerson()\n";
    let dir = fixture(&[
        ("sdk.ts", sdk),
        ("producer.tg", producer),
        ("main.tg", consumer),
    ]);
    compile(dir.path(), "producer.tg");
    compile(dir.path(), "main.tg");
    let result = run_checked(
        dir.path(),
        r#"
import {item} from './main';
import {person, type Person} from './sdk';
const value: Person = item;
console.log(JSON.stringify([value.text, value === person]));
"#,
    );
    assert_eq!(result.trim(), r#"["foreign",true]"#);

    let sdk = sdk.replace("text: string", "text: unknown");
    let consumer = r#"
import { loadPerson } from "./producer"
struct Row { text: string }
export fn make(): Row { Row { text: loadPerson().text } }
"#;
    let dir = fixture(&[
        ("sdk.ts", &sdk),
        ("producer.tg", producer),
        ("main.tg", consumer),
    ]);
    let output = build_file(dir.path(), "main.tg");
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("field `text`: expected `string`"),
        "{output:?}"
    );
    assert!(
        !dir.path().join("main.ts").exists(),
        "published unknown as string"
    );
}

#[test]
fn grouped_calls_and_awaited_imports_preserve_nested_result_context() {
    let worker = r#"
export async fn later<T>(value: T): T { value }
export fn select(note: string, value: Result<number, string>, other: Result<number, string>): Result<number, string> {
    if note == "first" { value } else { other }
}
"#;
    let main = r#"
import { later, select } from "./worker"
export enum Reply<T> { Ready(T), Missing, }
export struct Batch { rows: Array<(Reply<number>, Reply<string>)> }
fn transform(make: () -> Reply<string>): Reply<string> { make() }
export async fn load(): Batch {
    const n = 7 |> later |> await
    const name = transform(() => match Ready(n) { Ready(_) -> Ready("Ada"), Missing -> Missing })
    Batch { rows: [(Ready(n), name), (Missing, Ready("Lin"))] }
}
export const repeated: Result<number, string> = Ok(9) |> (select)(other: _, note: "first", value: _)
export const direct: Result<number, string> = (select)(other: Ok(3), value: Ok(2), note: "second")
"#;
    let dir = fixture(&[("worker.tg", worker), ("main.tg", main)]);
    compile(dir.path(), "worker.tg");
    compile(dir.path(), "main.tg");
    let result = run_checked(
        dir.path(),
        r#"
import { load, repeated, direct, type Reply } from './main';
async function verify() {
    const rows: Array<readonly [Reply<number>, Reply<string>]> = (await load()).rows;
    // @ts-expect-error a numeric reply cannot be consumed as a string reply
    const wrong: Reply<string> = (await load()).rows[0][0];
    if (!repeated.ok || repeated.value !== 9 || !direct.ok || direct.value !== 3) throw Error('slots');
    const [n, name] = rows[0];
    if (n.__tag !== 'Ready' || name.__tag !== 'Ready') throw Error('payload');
    console.log(n.value, name.value);
}
verify();
"#,
    );
    assert_eq!(result.trim(), "7 Ada");
    for invalid in [
        "export fn wrong(): number { later(1) }",
        "export async fn wrong(): string { later(1) |> await }",
        "export const wrong = Ok(1) |> (select)(note: _, value: _, other: Ok(3))",
        "export const wrong = (select)(value: Ok(2), other: Ok(3), bad: \"first\")",
    ] {
        let source = format!("{main}\n{invalid}\n");
        let dir = fixture(&[("worker.tg", worker), ("main.tg", &source)]);
        let output = build_file(dir.path(), "main.tg");
        assert!(!output.status.success(), "{invalid}");
        let diagnostics = String::from_utf8_lossy(&output.stderr);
        assert!(
            diagnostics.contains("main.tg") && diagnostics.contains("E001"),
            "{diagnostics}"
        );
    }
}

#[test]
fn foreign_pipe_callbacks_infer_each_stage_and_reject_invalid_reads() {
    let dir = fixture(&[
        (
            "sdk.ts",
            r#"
export function transform<T,U>(xs:T[], cb:(entry:T)=>U):U[] { return xs.map(cb) }
export function apply<T,U>(cb:(entry:T)=>U, x:T):U { return cb(x) }
"#,
        ),
        (
            "main.tg",
            r#"
import trusted { transform, apply } from "./sdk"
export fn sizes(xs: Array<string>) {
    xs |> transform((word) => word.length) |> transform((n) => n + 1)
}
export fn size(s: string) { s |> apply((word) => word.length, _) }
"#,
        ),
    ]);
    compile(dir.path(), "main.tg");
    let result = run_checked(
        dir.path(),
        r#"
import { sizes, size } from "./main";
const values: number[] = sizes(["", "Tangi"]);
const single: number = size("abc");
// @ts-expect-error a generic pipe must not erase the callback's output
const wrong: string = sizes(["Tangi"])[0];
console.log(values.join(",") + ":" + single);
"#,
    );
    assert_eq!(result.trim(), "1,6:3");
    std::fs::write(
        dir.path().join("bad.tg"),
        r#"
import trusted { transform } from "./sdk"
export fn bad(xs: Array<string>) {
    xs |> transform((word) => word.length) |> transform((n) => n.missing)
}
"#,
    )
    .unwrap();
    let output = build_file(dir.path(), "bad.tg");
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success() && errors.contains("missing") && errors.contains("number"),
        "{errors}"
    );
}

#[test]
fn imported_callbacks_follow_parameter_dependencies_in_named_pipes() {
    let dir = fixture(&[
        (
            "compose.tg",
            r#"
export fn compose<T, U, V>(value: T, first: (T) -> U, second: (U) -> V): V {
    second(first(value))
}
export fn reversed<T, U, V>(value: T, second: (U) -> V, first: (T) -> U): V {
    second(first(value))
}
"#,
        ),
        (
            "main.tg",
            r#"
import { compose, reversed } from "./compose"
struct Profile { name: string }
struct User { profile: Profile }
export const direct = compose(second: (user) => user.profile.name, value: "Ada", first: (name) => User { profile: Profile { name } })
export const piped = "Lin" |> compose(second: (user) => user.profile.name, first: (name) => User { profile: Profile { name } })
export const reverse = "Sam" |> reversed(first: (name) => User { profile: Profile { name } }, second: (user) => user.profile.name)
export const identity = (pair: (string, string)) => pair
export const tuple = reversed("Ada", (pair) => pair[0], (name) => (name, name))
"#,
        ),
    ]);
    compile(dir.path(), "compose.tg");
    compile(dir.path(), "main.tg");
    let result = run_checked(
        dir.path(),
        r#"
import { direct, piped, reverse, tuple, identity } from './main';
const names: string[] = [direct, piped, reverse, tuple, identity(["Id", "B"] as const)[0]];
console.log(names.join(','));
"#,
    );
    assert_eq!(result.trim(), "Ada,Lin,Sam,Ada,Id");
}

#[test]
fn foreign_callbacks_preserve_contextual_mutable_tuple_returns() {
    let dir = fixture(&[
        (
            "sdk.ts",
            "export function consume(make: () => [number, number]): number { return make()[0]; }\nexport function combine(make: () => [number, number], finish: () => number): number { return make()[0] + finish(); }",
        ),
        (
            "main.tg",
            r#"import { consume, combine } from "./sdk"
export const first = consume(() => (1, 2))
export const second = combine(() => (3, 4), () => 1)
"#,
        ),
    ]);
    compile(dir.path(), "main.tg");
    let output = run_checked(
        dir.path(),
        "import { first, second } from './main'; console.log(first, second);",
    );
    assert_eq!(output.trim(), "1 4");
}

#[test]
fn async_nullable_matches_preserve_laziness_suspensions_and_errors() {
    let dir = fixture(&[(
        "main.tg",
        r#"
export async fn choose(value: Option<number>, work: (number) -> Promise<number>, mark: (string) -> ()): number {
    const result = match value {
        Some(n) -> {
            mark("some")
            work(n) |> await
        },
        None -> {
            mark("none")
            0
        },
    }
    mark("after")
    result
}
export async fn fallible(value: Option<number>, work: (number) -> Promise<Result<number, string>>, mark: (string) -> ()): Result<number, string> {
    const result = match value {
        Some(n) -> {
            const checked = (work(n) |> await)?
            checked + 1
        },
        None -> 0,
    }
    mark("after")
    Ok(result)
}
export async fn subject(work: () -> Promise<Option<number>>, mark: (string) -> ()): number {
    const result = match (work() |> await) {
        Some(n) -> {
            mark("some")
            n
        },
        None -> 0,
    }
    mark("after")
    result
}
export fn guarded(value: Option<number>, work: (number) -> Promise<number>, mark: (string) -> ()): Promise<number> {
    match value {
        Some(n) when (work(n) |> await) > 0 -> {
            mark("selected")
            n
        },
        _ -> {
            mark("fallback")
            0
        },
    }
}
export async fn retain(value: Option<number>, work: (number) -> Promise<number>, observe: (Promise<number>) -> ()): number {
    const pending = match value {
        Some(n) -> {
            work(n) |> await
            work(n)
        },
        None -> work(0),
    }
    observe(pending)
    pending |> await
}
export async fn tuple(flag: boolean, work: () -> Promise<number>): (number, string) {
    match flag {
        true -> (work() |> await, "yes"),
        false -> (0, "no"),
    }
}
export async fn collected(value: Option<number>, work: (number) -> Promise<number>, mark: (string) -> ()): Result<number, Array<Error>> {
    collect {
        const n = match value {
            Some(n) -> work(n) |> await,
            None -> 0,
        }
        mark("after")
        n
    }
}
export async fn collectedTail(value: Option<number>, work: (number) -> Promise<number>, mark: (string) -> ()): Result<number, Array<Error>> {
    collect {
        mark("before")
        match value {
            Some(n) -> work(n) |> await,
            None -> 0,
        }
    }
}
export async fn collectedMany(work: (number) -> Promise<number>): Result<number, Array<Error>> {
    collect {
        const a = match true { true -> work(1) |> await, false -> 0 }
        let b = 0
        b = match true { true -> work(a) |> await, false -> 0 }
        match true { true -> work(b) |> await, false -> 0 }
        match true { true -> work(b) |> await, false -> 0 }
    }
}
export fn reassignTuple(): number {
    let pair = (1, 2)
    pair = (3, 4)
    const (first, second) = pair
    first + second
}
export async fn reassignAsyncTuple(work: (number) -> Promise<number>): number {
    let tuple = (1, "one", false)
    tuple = (2, "two", true)
    const (n, label, enabled) = tuple
    const result = match enabled {
        true -> work(n) |> await,
        false -> 0,
    }
    result + (label |> String.length)
}
export async fn failedBeforeTail(input: Result<number, string>, work: (number) -> Promise<number>): Result<number, Array<string>> {
    collect {
        const n = input?
        match n {
            _ -> work(n) |> await,
        }
    }
}
"#,
    )]);
    compile(dir.path(), "main.tg");
    let result = run_checked(
        dir.path(),
        r#"
import { choose, fallible, subject, guarded, retain, tuple, collected, collectedTail, collectedMany, reassignTuple, reassignAsyncTuple, failedBeforeTail } from './main';
async function check() {
    const events: string[] = [];
    const mark = (s: string) => { events.push(s); };
    const work = async (n: number) => { mark('work'); return n + 1; };
    const absent: Promise<number> = choose(undefined, work, mark);
    if (events.join() !== 'none,after') throw Error('absent arm suspended or eager work');
    if (await absent !== 0) throw Error('absent value');
    events.length = 0;
    const present = choose(4, work, mark);
    queueMicrotask(() => mark('tick'));
    if (events.join() !== 'some,work') throw Error('work order');
    if (await present !== 5 || events.join() !== 'some,work,after,tick')
        throw Error('extra match suspension: ' + events);
    events.length = 0;
    const error = new Error('rejection');
    try { await choose(1, () => Promise.reject(error), mark); throw Error('resolved'); }
    catch (caught) { if (caught !== error) throw caught; }
    if (events.join() !== 'some') throw Error('continued after rejection');
    events.length = 0;
    const failed = await fallible(1, async () => ({ ok: false as const, error: 'bad' }), mark);
    if (failed.ok || failed.error !== 'bad' || events.length) throw Error('lost early return');
    const passed = await fallible(1, async n => ({ ok: true as const, value: n }), mark);
    if (!passed.ok || passed.value !== 2 || events.join() !== 'after') throw Error('success');
    events.length = 0;
    const selected = subject(async () => { mark('subject'); return 7; }, mark);
    queueMicrotask(() => mark('tick'));
    if (await selected !== 7 || events.join() !== 'subject,some,after,tick')
        throw Error('subject evaluation or suspension: ' + events);
    events.length = 0;
    const skippedGuard: Promise<number> = guarded(undefined, work, mark);
    if (events.join() !== 'fallback') throw Error('skipped guard suspended');
    if (await skippedGuard !== 0) throw Error('guard fallback');
    events.length = 0;
    if (await guarded(-2, work, mark) !== 0 || events.join() !== 'work,fallback')
        throw Error('guard fallthrough');
    events.length = 0;
    const selectedGuard = guarded(2, work, mark);
    queueMicrotask(() => mark('tick'));
    if (await selectedGuard !== 2 || events.join() !== 'work,selected,tick')
        throw Error('guard selected timing: ' + events);
    const promise = Promise.resolve(12);
    for (const value of [undefined, 1]) {
        let observed = false;
        const answer = retain(value, () => promise, pending => {
            if (pending !== promise) throw Error('match assimilated promise-valued arm');
            observed = true;
        });
        if (value === undefined && !observed) throw Error('unselected await suspended');
        if (await answer !== 12 || !observed) throw Error('promise result');
    }
    const pair: readonly [number, string] = await tuple(true, async () => 5);
    if (pair[0] !== 5 || pair[1] !== 'yes') throw Error('awaited tuple');
    const missingPair: readonly [number, string] = await tuple(false, () => { throw Error('eager tuple'); });
    if (missingPair[0] !== 0 || missingPair[1] !== 'no') throw Error('fallback tuple');
    events.length = 0;
    const absentCollection = collected(undefined, work, mark);
    if (events.join() !== 'after') throw Error('absent collect binding suspended');
    const absentResult = await absentCollection;
    if (!absentResult.ok || absentResult.value !== 0) throw Error('absent collect result');
    events.length = 0;
    const collection = collected(2, work, mark);
    queueMicrotask(() => mark('tick'));
    const collectedResult = await collection;
    if (!collectedResult.ok || collectedResult.value !== 3 || events.join() !== 'work,after,tick')
        throw Error('collect binding timing: ' + events);
    events.length = 0;
    const tailResult = await collectedTail(3, work, mark);
    if (!tailResult.ok || tailResult.value !== 4 || events.join() !== 'before,work')
        throw Error('collect tail');
    events.length = 0;
    const many = await collectedMany(work);
    if (!many.ok || many.value !== 4 || events.join() !== 'work,work,work,work')
        throw Error('collect plan scopes and assignments');
    events.length = 0;
    try { await collected(1, () => Promise.reject(error), mark); throw Error('resolved'); }
    catch (caught) { if (caught !== error) throw caught; }
    if (events.length) throw Error('collect continued after rejection');
    if (reassignTuple() !== 7 || await reassignAsyncTuple(async n => n + 1) !== 6)
        throw Error('tuple reassignment narrowed to initializer literals');
    let tailCalls = 0;
    const suppressedTail = await failedBeforeTail({ ok: false, error: 'earlier' }, n => {
        tailCalls++;
        return Promise.reject(error);
    });
    if (suppressedTail.ok || suppressedTail.error.join() !== 'earlier' || tailCalls)
        throw Error('failed collect evaluated async tail');
    const successfulTail = await failedBeforeTail({ ok: true, value: 5 }, async n => {
        tailCalls++;
        return n + 1;
    });
    if (!successfulTail.ok || successfulTail.value !== 6 || tailCalls !== 1)
        throw Error('successful collect skipped async tail');
    console.log('ok');
}
check().catch(error => { throw error; });
"#,
    );
    assert_eq!(result.trim(), "ok");
}

#[test]
fn async_match_temporaries_preserve_literal_results_and_callback_context() {
    let dir = fixture(&[(
        "main.tg",
        r#"
export struct Row { points: number }
export async fn choose(p: Promise<boolean>, a: Partial<Row>, b: Partial<Row>) {
    match (p |> await) { true -> a, false -> b }
}
export async fn label(p: Promise<boolean>) {
    match (p |> await) {
        true -> "yes",
        false -> "no",
    }
}
export async fn blockLabel(p: Promise<boolean>) {
    match (p |> await) {
        true -> {
            "yes"
        },
        false -> {
            "no"
        },
    }
}
export async fn count(p: Promise<boolean>, mark: (number) -> number) {
    Array.count(
        match (p |> await) {
            true -> [mark(1), mark(2)],
            false -> [mark(-1)],
        },
        (n) => mark(n) > 0,
    )
}
export async fn mapped(p: Promise<boolean>) {
    Array.map(
        match (p |> await) { true -> [1], false -> [2] },
        (n) => n + 1,
    )
}
"#,
    )]);
    compile(dir.path(), "main.tg");
    let output = run_checked(
        dir.path(),
        r#"
import { choose, label, blockLabel, count, mapped } from './main';
async function check() {
    const omitted: { points?: number } = await choose(Promise.resolve(true), {}, {points: 1});
    if ('points' in omitted) throw Error('optional property became required');
    const yes: 'yes' | 'no' = await label(Promise.resolve(true));
    const no: 'yes' | 'no' = await label(Promise.resolve(false));
    if (yes !== 'yes' || no !== 'no') throw Error('literal result');
    const blocked: 'yes' | 'no' = await blockLabel(Promise.resolve(true));
    if (blocked !== 'yes' || await blockLabel(Promise.resolve(false)) !== 'no')
        throw Error('block literal result');
    const events: number[] = [];
    const mark = (n: number) => { events.push(n); return n; };
    const pending: Promise<number> = count(Promise.resolve(true), mark);
    if (events.length) throw Error('awaited match evaluated early');
    if (await pending !== 2 || events.join() !== '1,2,1,2')
        throw Error('callback or match evaluation order: ' + events);
    events.length = 0;
    if (await count(Promise.resolve(false), mark) !== 0 || events.join() !== '-1,-1')
        throw Error('callback or branch selection');
    const values: number[] = await mapped(Promise.resolve(true));
    if (values.join() !== '2') throw Error('lifted map callback');
    const error = new Error('rejected');
    events.length = 0;
    try { await count(Promise.reject(error), mark); throw Error('resolved'); }
    catch (caught) { if (caught !== error) throw caught; }
    if (events.length) throw Error('callbacks ran after rejection');
    console.log('ok');
}
check().catch(error => { throw error; });
"#,
    );
    assert_eq!(output.trim(), "ok");
}

#[test]
fn foreign_pipe_probes_reuse_results_and_keep_boundary_context() {
    let chain = " |> add(_, _)".repeat(25);
    let source = format!(
        r#"
import trusted {{ add, read, inc, fetchRow, consume }} from "./sdk"
export fn twice(x: number): number {{ x{chain} }}
export fn next(x: Option<number>): number {{ x |> read(_) |> inc(_) }}
export fn name(x: number): string {{
    const row = x |> fetchRow(_)
    row.name
}}
async fn load(): number {{ 1 }}
export fn consumeLater(): number {{ load() |> consume(_) }}
"#
    );
    let dir = fixture(&[
        (
            "sdk.ts",
            r#"
export function add(x:number,y:number) { return x+y }
export function read(x:number|undefined) { return x ?? 0 }
export function inc(x:number) { return x+1 }
export function fetchRow(x:number):{name:string,metadata:unknown} { return {name:String(x),metadata:x} }
export function consume(p:Promise<number>) { return 7 }
"#,
        ),
        ("main.tg", &source),
    ]);
    compile(dir.path(), "main.tg");
    let result = run_checked(
        dir.path(),
        r#"
import { twice, next, name, consumeLater } from "./main";
console.log([twice(1), next(undefined), next(3), name(42), consumeLater()].join(","));
"#,
    );
    assert_eq!(result.trim(), "33554432,1,4,42,7");
}

#[test]
fn foreign_pipe_intermediates_adapt_null_and_undefined_for_each_consumer() {
    let dir = fixture(&[
        (
            "sdk.ts",
            r#"
export function lookupNull(x:number):number|null { return x < 0 ? null : x }
export function lookupUndefined(x:number):number|undefined { return x < 0 ? undefined : x }
export function readUndefined(x:number|undefined):number {
    if (x === null) throw new Error("expected undefined, not null");
    return x === undefined ? 10 : x + 1;
}
export function readNull(x:number|null):number {
    if (x === undefined) throw new Error("expected null, not undefined");
    return x === null ? 20 : x + 2;
}
"#,
        ),
        (
            "main.tg",
            r#"
import trusted { lookupNull, lookupUndefined, readUndefined, readNull } from "./sdk"
export fn toUndefined(x: number): number {
    x |> lookupNull(_) |> Option.fromNullable |> readUndefined(_)
}
export fn toNull(x: number): number {
    x |> lookupUndefined(_) |> Option.toNullable |> readNull(_)
}
"#,
        ),
    ]);
    compile(dir.path(), "main.tg");
    let result = run_checked(
        dir.path(),
        r#"
import { toUndefined, toNull } from "./main";
console.log([toUndefined(-1), toUndefined(3), toNull(-1), toNull(3)].join(","));
"#,
    );
    assert_eq!(result.trim(), "10,4,20,5");
}

#[test]
fn foreign_pipe_intermediates_preserve_applicable_nullable_overloads() {
    let dir = fixture(&[
        (
            "sdk.ts",
            r#"
export function read(x:number):string|null { return x < 0 ? null : String(x) }
export function pick(x:string):number;
export function pick(x:string|null):boolean;
export function pick(x:string|null):number|boolean { return x === null }
"#,
        ),
        (
            "main.tg",
            r#"
import trusted { read, pick } from "./sdk"
export fn selected(x: number): boolean { x |> read() |> pick() }
"#,
        ),
    ]);
    compile(dir.path(), "main.tg");
    let result = run_checked(
        dir.path(),
        r#"
import { selected } from "./main";
const absent: boolean = selected(-1);
const present: boolean = selected(3);
console.log([absent, present].join(","));
"#,
    );
    assert_eq!(result.trim(), "true,false");
}

#[test]
fn foreign_pipe_and_bound_arguments_adapt_successive_rejections() {
    let dir = fixture(&[
        (
            "sdk.ts",
            r#"
export function lookup(x:number):number|null { return x < 0 ? null : x }
export function consume(a:number|undefined,b:number|undefined):number {
    if (a === null || b === null) throw new Error("expected undefined");
    return (a ?? 10) + (b ?? 20);
}
"#,
        ),
        (
            "main.tg",
            r#"
import trusted { lookup, consume } from "./sdk"
export fn bound(n: number): number {
    const x = lookup(n) |> Option.fromNullable
    consume(x, x)
}
export fn piped(n: number): number {
    n |> lookup(_) |> Option.fromNullable |> consume(_, _)
}
"#,
        ),
    ]);
    compile(dir.path(), "main.tg");
    let result = run_checked(
        dir.path(),
        r#"
import { bound, piped } from "./main";
console.log([bound(-1), bound(3), piped(-1), piped(3)].join(","));
"#,
    );
    assert_eq!(result.trim(), "30,6,30,6");
}
