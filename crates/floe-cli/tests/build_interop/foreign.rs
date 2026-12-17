use super::{compile, fixture, rejected, run_checked};

#[test]
fn handler_calls_check_actual_arguments_including_local_bindings() {
    let sdk = r#"
        export interface Context<T, P = string> { json(value: string, status: 200 | 201): string }
        export function router<T>() { return 1; }
        export function get(app: number, path: string, handler: (c: Context<any>) => string) {
            return handler({json: (value, status) => value + status});
        }
    "#;
    let source = r#"import trusted { router, get, Context } from "./sdk"
type Bindings = { DB: string }
let handleCreate(c: Context<{ Bindings: Bindings }>) -> string = {
    let status = 201
    c.json("hi", status)
}
export let app = router<Bindings>() |> get("/c", handleCreate)"#;
    let dir = fixture(&[("sdk.ts", sdk), ("main.fl", source)]);
    compile(dir.path(), "main.fl");
    assert_eq!(
        run_checked(dir.path(), "import {app} from './main'; console.log(app);").trim(),
        "hi201"
    );
    for invalid in [
        source.replace("201", "\"wrong\""),
        source.replace("201", "500"),
        source.replace(", status)", ", 500)"),
    ] {
        let dir = fixture(&[("sdk.ts", sdk), ("main.fl", &invalid)]);
        let errors = rejected(dir.path(), "main.fl", &["TS2345"]);
        assert!(errors.contains("main.fl:5:18"), "{errors}");
    }
    let standalone = r#"import trusted { Context } from "./sdk"
export let create(message: string, c: Context<string>) -> string = { c.json(message, 201) }"#;
    let dir = fixture(&[("sdk.ts", sdk), ("main.fl", standalone)]);
    compile(dir.path(), "main.fl");
    let invalid = standalone.replace("201", "500");
    let dir = fixture(&[("sdk.ts", sdk), ("main.fl", &invalid)]);
    rejected(dir.path(), "main.fl", &["TS2345"]);
    let mixed = standalone.replace("{ Context }", "{ Context, router }")
        + "\nexport let other() = { router<string>() }";
    let dir = fixture(&[("sdk.ts", sdk), ("main.fl", &mixed)]);
    compile(dir.path(), "main.fl");
    let invalid = mixed.replace("201", "500");
    let dir = fixture(&[("sdk.ts", sdk), ("main.fl", &invalid)]);
    rejected(dir.path(), "main.fl", &["TS2345"]);
}

const LIB: &str = "export function identity<T>(x:T):T { return x; }
export function pick(x:string): string;
export function pick(x:number): number;
export function pick(x:string|number) { return x; }
export function transform<T,U>(x:T, fn:(v:T)=>U):U { return fn(x); }";

#[test]
fn foreign_overloads_and_generics_are_instantiated_per_use() {
    let dir = fixture(&[
        ("lib.ts", LIB),
        ("index.ts", "export { identity, pick } from './lib';"),
        ("math.fl", "export let inc(n: number) -> number = { n + 1 }"),
        (
            "main.fl",
            r#"import { inc } from "./math"
import trusted { identity, pick } from "./index"
export let a(n: number) -> number = { inc(identity(n)) }
export let b(s: string) -> string = { identity(s) }
export let c(n: number) -> number = { pick(n) }
export let d(s: string) -> string = { pick(s) }
export let e(n: number) -> number = { identity({ x: n }).x }
export let f(n: number) -> Array<number> = { identity([n, n + 1]) }
"#,
        ),
    ]);
    compile(dir.path(), "math.fl");
    compile(dir.path(), "main.fl");
    assert_eq!(
        run_checked(
            dir.path(),
            "import {a,b,c,d,e,f} from './main'; console.log(a(1), b('ok'), c(3), d('yes'), e(5), ...f(6));"
        )
        .trim(),
        "2 ok 3 yes 5 6 7"
    );
}

#[test]
fn foreign_overload_failures_are_reported_on_floe_source() {
    let dir = fixture(&[
        ("lib.ts", LIB),
        (
            "main.fl",
            "import trusted { pick } from \"./lib\"\nexport let bad(x: boolean) -> number = { pick(x) }\n",
        ),
    ]);
    let error = rejected(dir.path(), "main.fl", &["TS2769"]);
    assert!(
        error.contains("main.fl") && !error.contains(".floe-foreign"),
        "{error}"
    );
}

#[test]
fn foreign_records_with_methods_keep_checked_fields() {
    let sdk = r#"export interface Person { label: string; greet(): string }
export function read(): Person {
    return { label: "Ada", greet() { return this.label; } };
}"#;
    let source = r#"import trusted { read } from "./sdk"
export let direct() -> string = { read().label }
export let bound() -> string = {
    let person = read()
    person.label
}
export let greeting() -> string = { read().greet() }"#;
    let dir = fixture(&[("sdk.ts", sdk), ("main.fl", source)]);
    compile(dir.path(), "main.fl");
    assert_eq!(
        run_checked(
            dir.path(),
            "import {direct,bound,greeting} from './main'; console.log(direct(),bound(),greeting());"
        )
        .trim(),
        "Ada Ada Ada"
    );
    for (body, codes) in [
        ("bad() = { read().missing }", &["E021", "E059"][..]),
        ("bad() -> number = { read().label }", &["E001"]),
    ] {
        let invalid = format!("import trusted {{ read }} from \"./sdk\"\nexport let {body}");
        let dir = fixture(&[("sdk.ts", sdk), ("main.fl", &invalid)]);
        rejected(dir.path(), "main.fl", codes);
    }
}

#[test]
fn selected_paths_do_not_materialize_unrelated_unknown_fields() {
    let sdk = r#"
        interface Row { label: string; extra?: string; payload: unknown; child: Row }
        export function read(): Row {
            return { label: "Ada", payload: null, get child() { return this } };
        }
        export function select(input: { label: string; unused?: Row }): string { return input.label; }
    "#;
    let source = r#"import trusted { read, select } from "./sdk"
export let selected() -> string = {
    let row = read()
    let nested = row.child
    let alias = nested
    alias.label
}
export let optional() -> string = {
    match read().extra { Some(v) -> v, None -> "none" }
}
export let input() -> string = { select({ label: "ok" }) }"#;
    let dir = fixture(&[("sdk.ts", sdk), ("main.fl", source)]);
    compile(dir.path(), "main.fl");
    assert_eq!(
        run_checked(dir.path(), "import {selected, optional, input} from './main'; console.log(selected(), optional(), input());").trim(),
        "Ada none ok"
    );
    for (body, codes) in [
        ("read().child.payload", &["E059"][..]),
        ("read().missing", &["E021", "E059"]),
        (
            "let row = read()\n    let label = row.label\n    row",
            &["E059"],
        ),
    ] {
        let invalid = format!("{source}\nexport let bad() = {{ {body} }}");
        let dir = fixture(&[("sdk.ts", sdk), ("main.fl", &invalid)]);
        rejected(dir.path(), "main.fl", codes);
    }
}

#[test]
fn callback_field_reads_do_not_select_an_outer_binding_with_the_same_name() {
    let sdk = r#"
        export function read() { return { label: "Ada", age: null as unknown }; }
        export function apply(fn: (row: { age: number }) => number) { return fn({ age: 37 }); }
    "#;
    let source = r#"import trusted { read, apply } from "./sdk"
export let label() -> string = {
    let row = read()
    let _age = apply((row) -> row.age)
    row.label
}"#;
    let dir = fixture(&[("sdk.ts", sdk), ("main.fl", source)]);
    compile(dir.path(), "main.fl");
    assert_eq!(
        run_checked(
            dir.path(),
            "import {label} from './main'; console.log(label());"
        )
        .trim(),
        "Ada"
    );
    let invalid = source.replace("row.label", "row.age");
    let dir = fixture(&[("sdk.ts", sdk), ("main.fl", &invalid)]);
    rejected(dir.path(), "main.fl", &["E059"]);
}

#[test]
fn opaque_receivers_check_each_selected_field() {
    let sdk = r#"export interface Person {
    label: string; age: number; payload: unknown; next(): Person; child: Person
}
export function read(): Person {
    return { label: "Ada", age: 37, payload: null, next() { return this }, get child() { return this } };
}"#;
    let source = r#"import trusted { read } from "./sdk"
let person = read()
export let direct() -> string = { read().label }
export let age() -> number = { person.age }
export let label() -> string = { person.label }
export let nested() -> string = { person.child.label }
export let chained() -> string = {
    let local = read()
    local.next().label
}"#;
    let dir = fixture(&[("sdk.ts", sdk), ("main.fl", source)]);
    compile(dir.path(), "main.fl");
    assert_eq!(
        run_checked(
            dir.path(),
            "import {direct,age,label,nested,chained} from './main'; console.log(direct(),age(),label(),nested(),chained());"
        ).trim(),
        "Ada 37 Ada Ada Ada"
    );
    for (body, codes) in [
        ("read().missing", &["E021", "E059"][..]),
        ("person.missing", &["E021", "E059"]),
        ("read().payload", &["E059"]),
        ("person.child.payload", &["E059"]),
        ("let alias = person\n    alias.payload", &["E059"]),
        ("let child = person.child\n    child.payload", &["E059"]),
        ("person.next().payload", &["E059"]),
    ] {
        let invalid = format!("{source}\nexport let bad() = {{ {body} }}");
        let dir = fixture(&[("sdk.ts", sdk), ("main.fl", &invalid)]);
        rejected(dir.path(), "main.fl", codes);
    }
}

#[test]
fn fluent_generic_methods_keep_their_own_receiver_and_check_results() {
    let sdk = r#"
        interface Reader<T> { next(): Reader<T>; get(): T; unchecked(): unknown }
        export function reader<T>(value: T): Reader<T> {
            return { next() { return this }, get() { return value }, unchecked() { return value } };
        }"#;
    let source = r#"import trusted { reader } from "./sdk"
let first = reader({ label: "Ada" }).next()
export let label() -> string = { first.get().label }
export let count() -> number = {
    let other = reader(37)
    other.next().get()
}"#;
    let dir = fixture(&[("sdk.ts", sdk), ("main.fl", source)]);
    compile(dir.path(), "main.fl");
    assert_eq!(
        run_checked(
            dir.path(),
            "import {label, count} from './main'; console.log(label(), count());"
        )
        .trim(),
        "Ada 37"
    );
    for (replacement, codes) in [
        ("first.get().wrong", &["E021", "E059"][..]),
        ("first.missing()", &["TS2339"]),
        ("first.unchecked()", &["E059"]),
    ] {
        let invalid = source.replace("first.get().label", replacement);
        let dir = fixture(&[("sdk.ts", sdk), ("main.fl", &invalid)]);
        rejected(dir.path(), "main.fl", codes);
    }
}

#[test]
fn bound_nullable_results_adapt_to_the_consumers_wire_sentinel() {
    let sdk = r#"
        export function read(present: boolean): number | null { return present ? 7 : null; }
        export function consume(value: number | undefined): number { return value === undefined ? 10 : value; }
        export function list(): Array<number | null> { return [7, null]; }
        export function score(values: Array<number | undefined>): number {
            return values[0] === 7 && values[1] === undefined ? 100 : 0;
        }
        export function row(): { value: number | null; get(): number } {
            return { value: null, get() { return 7; } };
        }
        export function check(r: { value: number | undefined; get(): number }): number {
            return r.value === undefined && r.get() === 7 ? 1000 : 0;
        }
        interface Recursive { value: number | null; next(): Recursive }
        export function recursive(): Recursive { return { value: null, next() { return this; } }; }
        export function field(r: { value: number | undefined }): number {
            return r.value === undefined ? 10000 : 0;
        }
    "#;
    let source = r#"import trusted { read, consume, list, score, row, check, recursive, field } from "./sdk"
let missing = read(false)
let found = read(true)
let values = list()
let record = row()
let node = recursive()
export let result() -> number = { consume(missing) + consume(found) + score(values) + check(record) + field(node) }"#;
    let dir = fixture(&[("sdk.ts", sdk), ("main.fl", source)]);
    compile(dir.path(), "main.fl");
    assert_eq!(
        run_checked(
            dir.path(),
            "import {result} from './main'; console.log(result());"
        )
        .trim(),
        "11117"
    );
}

#[test]
fn recursive_builders_keep_methods_after_large_property_lists() {
    let fields = (0..130)
        .map(|i| format!("p{i}?: string;"))
        .collect::<String>();
    let sdk = format!(
        "interface Reader {{ {fields} next(): Reader; get(): number }}
         export function reader(): Reader {{ return {{ next() {{ return this }}, get() {{ return 42 }} }} }}"
    );
    let source = r#"import trusted { reader } from "./sdk"
let first = reader()
export let count() -> number = { first.next().get() }"#;
    let dir = fixture(&[("sdk.ts", &sdk), ("main.fl", source)]);
    compile(dir.path(), "main.fl");
    assert_eq!(
        run_checked(
            dir.path(),
            "import {count} from './main'; console.log(count());"
        )
        .trim(),
        "42"
    );
}

#[test]
fn schema_builders_preserve_common_fields_without_exposing_opaque_payloads() {
    let sdk = r#"
        interface Schema { readonly parse: { (v: string): string; (v: number): number } }
        export function schema(): Schema { return { parse: <T>(v: T) => v }; }
        type Outcome = { success: true; output: string } | { success: false; issues: unknown };
        export function validate(s: Schema): Outcome { return { success: true, output: s.parse("ok") }; }
    "#;
    let source = r#"import trusted { schema, validate } from "./sdk"
let builder = schema()
export let valid() -> boolean = { validate(builder).success }"#;
    let dir = fixture(&[("sdk.ts", sdk), ("main.fl", source)]);
    compile(dir.path(), "main.fl");
    assert_eq!(
        run_checked(
            dir.path(),
            "import {valid} from './main'; console.log(valid());"
        )
        .trim(),
        "true"
    );
    for field in ["output", "issues", "missing"] {
        let invalid = source.replace(".success", &format!(".{field}"));
        let dir = fixture(&[("sdk.ts", sdk), ("main.fl", &invalid)]);
        rejected(dir.path(), "main.fl", &["E021", "E059"]);
    }
}

#[test]
fn foreign_any_is_not_an_unchecked_success() {
    let dir = fixture(&[
        (
            "lib.ts",
            "export function unchecked():any {return 'wrong';}",
        ),
        (
            "main.fl",
            "import trusted { unchecked } from \"./lib\"\nexport let bad() -> number = { unchecked() }\n",
        ),
    ]);
    assert!(rejected(dir.path(), "main.fl", &["E059"]).contains("any or unknown"));
}

#[test]
fn foreign_contextual_callback_retains_input_type() {
    let dir = fixture(&[
        ("lib.ts", LIB),
        (
            "main.fl",
            "import trusted { transform } from \"./lib\"\nexport let run(n: number) -> number = { transform(n, (x) -> x + 1) }\n",
        ),
    ]);
    compile(dir.path(), "main.fl");
    assert_eq!(
        run_checked(
            dir.path(),
            "import {run} from './main'; console.log(run(42));"
        )
        .trim(),
        "43"
    );
}

const BOX_PROJECT: &str = r#"export interface Box<T> { value: T }
export function Box<T>(value: T): Box<T> { return { value }; }
export default function create<T>(value: T): Box<T> { return Box(value); }
export function map<T, U>(box: Box<T>, fn: (value: T) => U): Box<U> {
    return Box(fn(box.value));
}
export function text(box: Box<string>): string { return box.value; }
"#;

#[test]
fn foreign_default_reexport_preserves_generic_scopes_and_type_value_names() {
    let dir = fixture(&[
        ("lib.ts", BOX_PROJECT),
        (
            "index.ts",
            "export { default, Box, map, text } from './lib';",
        ),
        (
            "main.fl",
            r#"import create from "./index"
import { Box, map, text } from "./index"
export let wrap<T>(value: T) -> Box<T> = { create(value) }
export let numberValue() -> number = {
    map(wrap(41), (value) -> Box(value + 1)).value.value
}
export let stringValue() -> string = { text(Box("ok")) }
"#,
        ),
    ]);
    compile(dir.path(), "main.fl");
    assert_eq!(
        run_checked(
            dir.path(),
            "import {numberValue,stringValue,wrap} from './main'; console.log(numberValue(), stringValue(), wrap(true).value);"
        )
        .trim(),
        "42 ok true"
    );
}

#[test]
fn foreign_default_reexport_rejects_inferred_wrong_generic_argument() {
    let dir = fixture(&[
        ("lib.ts", BOX_PROJECT),
        ("index.ts", "export { default, text } from './lib';"),
        (
            "main.fl",
            r#"import create from "./index"
import { text } from "./index"
export let bad() -> string = { text(create(1)) }
"#,
        ),
    ]);
    let error = rejected(dir.path(), "main.fl", &["TS2345"]);
    assert!(
        error.contains("main.fl") && !error.contains(".floe-foreign"),
        "{error}"
    );
}
