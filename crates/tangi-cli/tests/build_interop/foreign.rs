use super::{compile, fixture, rejected, run_checked};

#[test]
fn check_rejects_an_invalid_generated_schema_call_and_recovers_without_output() {
    let bad = "export fn decode(input: unknown) { StandardSchema.validate(42, input) }";
    let dir = fixture(&[("main.tg", bad)]);
    let check = || {
        std::process::Command::new(env!("CARGO_BIN_EXE_tangi"))
            .current_dir(dir.path())
            .args(["check", "main.tg"])
            .output()
            .unwrap()
    };
    for _ in 0..2 {
        let output = check();
        let diagnostics = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(
            diagnostics.contains("TS2345") && diagnostics.contains("main.tg"),
            "{diagnostics}"
        );
        assert!(!dir.path().join("main.ts").exists());
    }
    let build = super::build(dir.path());
    assert!(
        !build.status.success() && String::from_utf8_lossy(&build.stderr).contains("TS2345"),
        "{build:?}"
    );
    std::fs::write(
        dir.path().join("main.tg"),
        "export fn decode(input: string): string { input }",
    )
    .unwrap();
    super::success(check());
    assert!(!dir.path().join("main.ts").exists());
}

#[test]
fn handler_calls_check_actual_arguments_including_local_bindings() {
    let sdk = r#"
        export interface Context<T, P = string> { json(value: string, status: 200 | 201): string }
        export function router<T>() { return 1; }
        export function get(app: number, path: string, handler: (c: Context<any>) => string) {
            return handler({json: (value, status) => value + status});
        }
    "#;
    let source = r#"import { router, get, Context } from "./sdk"
struct Bindings { DB: string }
fn handleCreate(c: Context<{ Bindings: Bindings }>): string {
    const status = 201
    c.json("hi", status)
}
export const app = router<Bindings>() |> get("/c", handleCreate)"#;
    let dir = fixture(&[("sdk.ts", sdk), ("main.tg", source)]);
    compile(dir.path(), "main.tg");
    assert_eq!(
        run_checked(dir.path(), "import {app} from './main'; console.log(app);").trim(),
        "hi201"
    );
    for invalid in [
        source.replace("201", "\"wrong\""),
        source.replace("201", "500"),
        source.replace(", status)", ", 500)"),
    ] {
        let dir = fixture(&[("sdk.ts", sdk), ("main.tg", &invalid)]);
        let errors = rejected(dir.path(), "main.tg", &["TS2345"]);
        assert!(errors.contains("main.tg:5:18"), "{errors}");
    }
    let standalone = r#"import { Context } from "./sdk"
export fn create(message: string, c: Context<string>): string { c.json(message, 201) }"#;
    let dir = fixture(&[("sdk.ts", sdk), ("main.tg", standalone)]);
    compile(dir.path(), "main.tg");
    let invalid = standalone.replace("201", "500");
    let dir = fixture(&[("sdk.ts", sdk), ("main.tg", &invalid)]);
    rejected(dir.path(), "main.tg", &["TS2345"]);
    let mixed = standalone.replace("{ Context }", "{ Context, router }")
        + "\nexport fn other() { router<string>() }";
    let dir = fixture(&[("sdk.ts", sdk), ("main.tg", &mixed)]);
    compile(dir.path(), "main.tg");
    let invalid = mixed.replace("201", "500");
    let dir = fixture(&[("sdk.ts", sdk), ("main.tg", &invalid)]);
    rejected(dir.path(), "main.tg", &["TS2345"]);
}

const LIB: &str = "export function identity<T>(x:T):T { return x; }
export function pick(x:string): string;
export function pick(x:number): number;
export function pick(x:string|number) { return x; }
export function transform<T,U>(x:T, fn:(v:T)=>U):U { return fn(x); }";

#[test]
fn indexed_utility_overloads_preserve_the_selected_result() {
    let dir = fixture(&[
        (
            "sdk.ts",
            r#"
type Row = Readonly<Pick<{ id: number; name: string; hidden: boolean }, 'id' | 'name'>>;
export function read(key: 'id'): Row['id'];
export function read(key: 'name'): Row['name'];
export function read(key: keyof Row) { return ({id: 42, name: 'Ada'})[key]; }
"#,
        ),
        (
            "main.tg",
            r#"
import { read } from "./sdk"
export fn id(): number { read("id") }
export fn name(): string { read("name") }
"#,
        ),
    ]);
    compile(dir.path(), "main.tg");
    let output = run_checked(
        dir.path(),
        "import { id, name } from './main'; console.log(id(), name());",
    );
    assert_eq!(output.trim(), "42 Ada");
}

#[test]
fn foreign_overloads_and_generics_are_instantiated_per_use() {
    let dir = fixture(&[
        ("lib.ts", LIB),
        ("index.ts", "export { identity, pick } from './lib';"),
        ("math.tg", "export fn inc(n: number): number { n + 1 }"),
        (
            "main.tg",
            r#"import { inc } from "./math"
import { identity, pick } from "./index"
export fn a(n: number): number { inc(identity(n)) }
export fn b(s: string): string { identity(s) }
export fn c(n: number): number { pick(n) }
export fn d(s: string): string { pick(s) }
export fn e(n: number): number { identity({ x: n }).x }
export fn f(n: number): Array<number> { identity([n, n + 1]) }
"#,
        ),
    ]);
    compile(dir.path(), "math.tg");
    compile(dir.path(), "main.tg");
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
fn foreign_overload_failures_are_reported_on_tangi_source() {
    let dir = fixture(&[
        ("lib.ts", LIB),
        (
            "main.tg",
            "import { pick } from \"./lib\"\nexport fn bad(x: boolean): number { pick(x) }\n",
        ),
    ]);
    let error = rejected(dir.path(), "main.tg", &["TS2769"]);
    assert!(
        error.contains("main.tg") && !error.contains(".tangi-foreign"),
        "{error}"
    );
}

#[test]
fn foreign_records_with_methods_keep_checked_fields() {
    let sdk = r#"export interface Person { label: string; greet(): string }
export function read(): Person {
    return { label: "Ada", greet() { return this.label; } };
}"#;
    let source = r#"import { read } from "./sdk"
export fn direct(): string { read().label }
export fn bound(): string {
    const person = read()
    person.label
}
export fn greeting(): string { read().greet() }"#;
    let dir = fixture(&[("sdk.ts", sdk), ("main.tg", source)]);
    compile(dir.path(), "main.tg");
    assert_eq!(
        run_checked(
            dir.path(),
            "import {direct,bound,greeting} from './main'; console.log(direct(),bound(),greeting());"
        )
        .trim(),
        "Ada Ada Ada"
    );
    for (body, codes) in [
        ("bad() { read().missing }", &["E021"][..]),
        ("bad(): number { read().label }", &["E001"]),
    ] {
        let invalid = format!("import {{ read }} from \"./sdk\"\nexport fn {body}");
        let dir = fixture(&[("sdk.ts", sdk), ("main.tg", &invalid)]);
        rejected(dir.path(), "main.tg", codes);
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
    let source = r#"import { read, select } from "./sdk"
export fn selected(): string {
    const row = read()
    const nested = row.child
    const alias = nested
    alias.label
}
export fn optional(): string {
    match read().extra { Some(v) -> v, None -> "none" }
}
export fn input(): string { select({ label: "ok" }) }"#;
    let dir = fixture(&[("sdk.ts", sdk), ("main.tg", source)]);
    compile(dir.path(), "main.tg");
    assert_eq!(
        run_checked(dir.path(), "import {selected, optional, input} from './main'; console.log(selected(), optional(), input());").trim(),
        "Ada none ok"
    );
    for (body, codes) in [
        ("read().child.payload", &["E059"][..]),
        ("read().missing", &["E021"]),
        (
            "const row = read()\n    const label = row.label\n    row",
            &["E059"],
        ),
    ] {
        let invalid = format!("{source}\nexport fn bad() {{ {body} }}");
        let dir = fixture(&[("sdk.ts", sdk), ("main.tg", &invalid)]);
        rejected(dir.path(), "main.tg", codes);
    }
}

#[test]
fn callback_field_reads_do_not_select_an_outer_binding_with_the_same_name() {
    let sdk = r#"
        export function read() { return { label: "Ada", age: null as unknown }; }
        export function apply(fn: (row: { age: number }) => number) { return fn({ age: 37 }); }
    "#;
    let source = r#"import { read, apply } from "./sdk"
export fn label(): string {
    const row = read()
    const _age = apply((row) => row.age)
    row.label
}"#;
    let dir = fixture(&[("sdk.ts", sdk), ("main.tg", source)]);
    compile(dir.path(), "main.tg");
    assert_eq!(
        run_checked(
            dir.path(),
            "import {label} from './main'; console.log(label());"
        )
        .trim(),
        "Ada"
    );
    let invalid = source.replace("row.label", "row.age");
    let dir = fixture(&[("sdk.ts", sdk), ("main.tg", &invalid)]);
    rejected(dir.path(), "main.tg", &["E059"]);
    let unrelated = format!("{invalid}\nexport fn make() {{ (value) => value.name }}");
    let dir = fixture(&[("sdk.ts", sdk), ("main.tg", &unrelated)]);
    let diagnostics = rejected(dir.path(), "main.tg", &["E001", "E059"]);
    assert!(diagnostics.contains("main.tg:7:37"), "{diagnostics}");
}

#[test]
fn opaque_receivers_check_each_selected_field() {
    let sdk = r#"export interface Person {
    label: string; age: number; payload: unknown; next(): Person; child: Person
}
export function read(): Person {
    return { label: "Ada", age: 37, payload: null, next() { return this }, get child() { return this } };
}"#;
    let source = r#"import { read } from "./sdk"
const person = read()
export fn direct(): string { read().label }
export fn age(): number { person.age }
export fn label(): string { person.label }
export fn nested(): string { person.child.label }
export fn chained(): string {
    const local = read()
    local.next().label
}"#;
    let dir = fixture(&[("sdk.ts", sdk), ("main.tg", source)]);
    compile(dir.path(), "main.tg");
    assert_eq!(
        run_checked(
            dir.path(),
            "import {direct,age,label,nested,chained} from './main'; console.log(direct(),age(),label(),nested(),chained());"
        ).trim(),
        "Ada 37 Ada Ada Ada"
    );
    for (body, codes) in [
        ("read().missing", &["E021"][..]),
        ("person.missing", &["E021"]),
        ("read().payload", &["E059"]),
        ("person.child.payload", &["E059"]),
        ("const alias = person\n    alias.payload", &["E059"]),
        ("const child = person.child\n    child.payload", &["E059"]),
        ("person.next().payload", &["E059"]),
    ] {
        let invalid = format!("{source}\nexport fn bad() {{ {body} }}");
        let dir = fixture(&[("sdk.ts", sdk), ("main.tg", &invalid)]);
        rejected(dir.path(), "main.tg", codes);
    }
}

#[test]
fn fluent_generic_methods_keep_their_own_receiver_and_check_results() {
    let sdk = r#"
        interface Reader<T> { next(): Reader<T>; get(): T; unchecked(): unknown }
        export function reader<T>(value: T): Reader<T> {
            return { next() { return this }, get() { return value }, unchecked() { return value } };
        }"#;
    let source = r#"import { reader } from "./sdk"
const first = reader({ label: "Ada" }).next()
export fn label(): string { first.get().label }
export fn count(): number {
    const other = reader(37)
    other.next().get()
}"#;
    let dir = fixture(&[("sdk.ts", sdk), ("main.tg", source)]);
    compile(dir.path(), "main.tg");
    assert_eq!(
        run_checked(
            dir.path(),
            "import {label, count} from './main'; console.log(label(), count());"
        )
        .trim(),
        "Ada 37"
    );
    for (replacement, codes) in [
        ("first.get().wrong", &["E021"][..]),
        ("first.missing()", &["TS2339"]),
        ("first.unchecked()", &["E059"]),
    ] {
        let invalid = source.replace("first.get().label", replacement);
        let dir = fixture(&[("sdk.ts", sdk), ("main.tg", &invalid)]);
        rejected(dir.path(), "main.tg", codes);
    }
}

#[test]
fn bound_nullable_results_preserve_required_null_and_convert_explicitly() {
    let sdk = r#"
        export function read(present: boolean): number | null { return present ? 7 : null; }
        export function consume(value: number | undefined): number { return value === undefined ? 10 : value; }
        export function list(): Array<number | null> { return [7, null]; }
        export function score(values: Array<number | null>): number {
            return values[0] === 7 && values[1] === null ? 100 : 0;
        }
        export function row(): { value: number | null; get(): number } {
            return { value: null, get() { return 7; } };
        }
        export function check(r: { value: number | null; get(): number }): number {
            return r.value === null && r.get() === 7 ? 1000 : 0;
        }
        interface Recursive { value: number | null; next(): Recursive }
        export function recursive(): Recursive { return { value: null, next() { return this; } }; }
        export function field(r: { value: number | null }): number {
            return r.value === null ? 10000 : 0;
        }
    "#;
    let source = r#"import { read, consume, list, score, row, check, recursive, field } from "./sdk"
const missing = read(false)
const found = read(true)
const values = list()
const record = row()
const node = recursive()
export fn result(): number { consume(Option.fromNullable(missing)) + consume(Option.fromNullable(found)) + score(values) + check(record) + field(node) }"#;
    let dir = fixture(&[("sdk.ts", sdk), ("main.tg", source)]);
    compile(dir.path(), "main.tg");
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
    let source = r#"import { reader } from "./sdk"
const first = reader()
export fn count(): number { first.next().get() }"#;
    let dir = fixture(&[("sdk.ts", &sdk), ("main.tg", source)]);
    compile(dir.path(), "main.tg");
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
    let source = r#"import { schema, validate } from "./sdk"
const builder = schema()
export fn valid(): boolean { validate(builder).success }"#;
    let dir = fixture(&[("sdk.ts", sdk), ("main.tg", source)]);
    compile(dir.path(), "main.tg");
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
        let dir = fixture(&[("sdk.ts", sdk), ("main.tg", &invalid)]);
        rejected(dir.path(), "main.tg", &["E021"]);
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
            "main.tg",
            "import { unchecked } from \"./lib\"\nexport fn bad(): number { unchecked() }\n",
        ),
    ]);
    assert!(rejected(dir.path(), "main.tg", &["E059"]).contains("any or unknown"));
}

#[test]
fn foreign_contextual_callback_retains_input_type() {
    let dir = fixture(&[
        ("lib.ts", LIB),
        (
            "main.tg",
            "import { transform } from \"./lib\"\nexport fn run(n: number): number { transform(n, (x) => x + 1) }\n",
        ),
    ]);
    compile(dir.path(), "main.tg");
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
            "main.tg",
            r#"import create from "./index"
import { Box, map, text } from "./index"
export fn wrap<T>(value: T): Box<T> { create(value) }
export fn numberValue(): number {
    map(wrap(41), (value) => Box(value + 1)).value.value
}
export fn stringValue(): string { text(Box("ok")) }
"#,
        ),
    ]);
    compile(dir.path(), "main.tg");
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
            "main.tg",
            r#"import create from "./index"
import { text } from "./index"
export fn bad(): string { text(create(1)) }
"#,
        ),
    ]);
    let error = rejected(dir.path(), "main.tg", &["TS2345"]);
    assert!(
        error.contains("main.tg") && !error.contains(".tangi-foreign"),
        "{error}"
    );
}
