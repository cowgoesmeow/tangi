#![cfg(feature = "native")]

use std::{fs, process::Command};
use tangi_core::build::PackageCompiler;

fn run_driver(root: &std::path::Path, driver: &str) {
    fs::write(root.join("driver.ts"), driver).unwrap();
    let output = Command::new("bun")
        .arg(root.join("driver.ts"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
}

#[test]
fn strict_equality_compares_identity_without_trait_wrapper_effects() {
    let dir = tempfile::tempdir().unwrap();
    let source = r#"
struct Row { id: number, read: () -> number }
trait Named { fn key(self): number }
impl Named for Row { fn key(self): number { self.id } }
export fn same(a: () -> number, b: () -> number, id: number): boolean {
    const first = Row { id: 1, read: a }
    const second = Row { id, read: b }
    first == second
}
"#;
    let output = PackageCompiler::new(dir.path().to_owned())
        .in_revision()
        .compile_file(&dir.path().join("main.tg"), source.into());
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    fs::write(dir.path().join("main.ts"), output.code).unwrap();
    run_driver(
        dir.path(),
        r#"
import { same, Row__make } from './main.ts';
const read = () => 1;
if (same(read,read,1) || same(read,read,2) || same(read,()=>1,1)) throw Error('distinct record identity');
const first = Row__make({ id: 1, read }).key;
const second = Row__make({ id: 2, read }).key;
if (first() === second() || same(first,second,1) || same(first,first,1)) throw Error('distinct records with callbacks');
"#,
    );
}

#[test]
fn direct_struct_calls_preserve_receiver_evaluation_and_select_the_right_overload() {
    let dir = tempfile::tempdir().unwrap();
    let source = r#"
struct Counter { value: number }
impl Counter {
    fn plus(self, amount: number): number { self.value + amount }
}
fn make(tick: () -> number): Counter {
    tick()
    Counter { value: 40 }
}
export fn run(tick: () -> number): number { make(tick).plus(2) }
struct Offset { value: number }
impl Offset { fn plus(self, amount: number): number { self.value - amount } }
export fn other(): number { Offset { value: 44 }.plus(2) }
export fn named(): number { Counter { value: 40 }.plus(amount: 2) }
export fn partial(): number {
    const add = Counter { value: 40 }.plus(_)
    add(2)
}
"#;
    let output = PackageCompiler::new(dir.path().to_owned())
        .in_revision()
        .compile_file(&dir.path().join("main.tg"), source.into());
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    assert!(output.code.contains("Counter__plus("), "{}", output.code);
    assert!(!output.code.contains(".plus("), "{}", output.code);
    fs::write(dir.path().join("main.ts"), output.code).unwrap();
    run_driver(
        dir.path(),
        r#"
import { run, other, named, partial } from './main.ts';
let calls = 0;
if (run(() => { return ++calls; }) !== 42 || calls !== 1) throw Error('receiver evaluation');
if (other() !== 42) throw Error('receiver overload');
if (named() !== 42 || partial() !== 42) throw Error('argument placement');
"#,
    );
}

#[test]
fn imported_struct_receiver_uses_its_exported_impl_function() {
    let dir = tempfile::tempdir().unwrap();
    let dependency = r#"
export struct Counter { value: number }
export impl Counter { fn plus(self, amount: number): number { self.value + amount } }
"#;
    let source = r#"
import { Counter } from "./counter"
export fn run(counter: Counter): number { counter.plus(2) }
export fn constructed(): number { Counter { value: 40 }.plus(2) }
"#;
    fs::write(dir.path().join("counter.tg"), dependency).unwrap();
    fs::write(dir.path().join("main.tg"), source).unwrap();
    let compiler = PackageCompiler::new(dir.path().to_owned()).in_revision();
    let producer = compiler.compile_file(&dir.path().join("counter.tg"), dependency.into());
    assert!(!producer.has_errors(), "{:?}", producer.diagnostics);
    fs::write(dir.path().join("counter.ts"), producer.code).unwrap();
    let consumer = compiler.compile_file(&dir.path().join("main.tg"), source.into());
    assert!(!consumer.has_errors(), "{:?}", consumer.diagnostics);
    assert!(
        !consumer.code.contains("counter.plus("),
        "{}",
        consumer.code
    );
    fs::write(dir.path().join("main.ts"), consumer.code).unwrap();
    run_driver(
        dir.path(),
        "import { run, constructed } from './main.ts';\nif (run({ value: 40 }) !== 42 || constructed() !== 42) throw Error('imported impl');",
    );
}

#[test]
fn direct_struct_calls_validate_argument_types_counts_and_labels() {
    let dir = tempfile::tempdir().unwrap();
    for (name, expression) in [
        ("wrong_type", "counter.plus(\"wrong\")"),
        ("missing", "counter.plus()"),
        ("extra", "counter.plus(1, 2)"),
        ("unknown_label", "counter.plus(other: 2)"),
    ] {
        let source = format!(
            "struct Counter {{ value: number }}\nimpl Counter {{ fn plus(self, amount: number): number {{ self.value + amount }} }}\nexport fn bad(counter: Counter): number {{ {expression} }}"
        );
        let output = PackageCompiler::new(dir.path().to_owned())
            .in_revision()
            .compile_file(&dir.path().join(format!("{name}.tg")), source.into());
        assert!(output.has_errors(), "{name} unexpectedly accepted");
        assert!(
            !output
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.message.contains("with dot syntax")),
            "{name} rejected method syntax rather than arguments: {:?}",
            output.diagnostics,
        );
    }
}

#[test]
fn callable_fields_and_native_map_methods_keep_their_own_receiver_semantics() {
    let dir = tempfile::tempdir().unwrap();
    let source = r#"
struct Counter { plus: (number) -> number }
impl Counter { fn plus(self, amount: number): number { amount + 100 } }
export fn field(counter: Counter): number { counter.plus(2) }
export fn native(map: Map<string, number>): Option<number> { map.get("answer") }
"#;
    let output = PackageCompiler::new(dir.path().to_owned())
        .in_revision()
        .compile_file(&dir.path().join("main.tg"), source.into());
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    fs::write(dir.path().join("main.ts"), output.code).unwrap();
    run_driver(
        dir.path(),
        "import { field, native } from './main.ts';\nif (field({ plus: n => n + 40 }) !== 42 || native(new Map([['answer', 42]])) !== 42) throw Error('native receiver');",
    );
}

#[test]
fn struct_method_values_are_not_implicitly_bound() {
    let dir = tempfile::tempdir().unwrap();
    let source = r#"
struct Counter { value: number }
impl Counter { fn plus(self, amount: number): number { self.value + amount } }
export fn bad(counter: Counter) { counter.plus }
"#;
    let output = PackageCompiler::new(dir.path().to_owned())
        .in_revision()
        .compile_file(&dir.path().join("main.tg"), source.into());
    assert!(output.has_errors(), "method value unexpectedly accepted");
}

#[test]
fn associated_functions_and_trait_methods_do_not_gain_implicit_receivers() {
    let dir = tempfile::tempdir().unwrap();
    for (name, source) in [
        (
            "associated",
            r#"
struct Counter { value: number }
impl Counter { fn inspect(counter: Counter): number { counter.value } }
export fn bad(counter: Counter): number { counter.inspect() }
"#,
        ),
        (
            "trait",
            r#"
struct Counter { value: number }
trait Inspect { fn inspect(self): number }
impl Inspect for Counter { fn inspect(self): number { self.value } }
export fn bad(counter: Counter): number { counter.inspect() }
"#,
        ),
    ] {
        let output = PackageCompiler::new(dir.path().to_owned())
            .in_revision()
            .compile_file(&dir.path().join(format!("{name}.tg")), source.into());
        assert!(
            output.has_errors(),
            "{name} unexpectedly gained a dot receiver"
        );
    }
}

#[test]
fn generic_methods_and_associated_functions_are_scoped_and_callable_from_typescript() {
    let dir = tempfile::tempdir().unwrap();
    let source = r#"
export struct Box<T> { value: T }
export impl Box<T> {
    fn new(value: T): Box<T> { Box { value } }
    fn get(self): T { self.value }
    fn map<U>(self, f: (T) -> U): Box<U> { Box { value: f(self.value) } }
}
struct Other { value: number }
impl Other { fn get(self): number { self.value + 1 } }
fn get(n: number): number { n + 2 }
export fn run(): number {
    const box = Box.new(21)
    const doubled = box.map((n) => n * 2)
    const answer = doubled.get()
    const _text: string = box.map<string>((n) => n.toString()).get()
    const piped: number = doubled |> Box.get
    const other = Other { value: 41 }
    const _numbers = [1, 2] |> map((n) => n + 1)
    answer + Box.get(doubled) + piped + get(40) + other.get()
}
"#;
    let output = PackageCompiler::new(dir.path().to_owned())
        .in_revision()
        .compile_file(&dir.path().join("main.tg"), source.into());
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    fs::write(dir.path().join("main.ts"), &output.code).unwrap();
    run_driver(
        dir.path(),
        r#"
import { Box, run } from './main.ts';
const result = Box.get(Box.map(Box.new(21), n => n * 2));
if (run() !== 210 || result !== 42) throw Error('method dispatch');
"#,
    );
}

#[test]
fn struct_methods_reject_unqualified_calls_and_incompatible_nominal_receivers() {
    for expression in [
        "display(user)",
        "User.display(company)",
        r#"User.display({ name: "Ada" })"#,
        "company.display()",
        "Box.new(42).get()",
        "User.new(42)",
        r#"user.new("Ada")"#,
    ] {
        let source = format!(
            r#"
struct User {{ name: string }}
struct Company {{ name: string }}
impl User {{
    fn display(self): string {{ self.name }}
    fn new(name: string): User {{ User {{ name }} }}
}}
struct Box<T> {{ value: T }}
impl Box<T> {{
    fn new(value: T): Box<T> {{ Box {{ value }} }}
    fn get(self): T {{ self.value }}
}}
export fn bad(user: User, company: Company): string {{ {expression} }}
"#
        );
        let dir = tempfile::tempdir().unwrap();
        let output = PackageCompiler::new(dir.path().to_owned())
            .in_revision()
            .compile_file(&dir.path().join("main.tg"), source.into());
        assert!(output.has_errors(), "accepted {expression}");
    }
}

#[test]
fn enum_methods_factories_and_unbound_references_execute() {
    let dir = tempfile::tempdir().unwrap();
    let source = r#"
export enum Status { Pending, Failed(string), }
impl Status {
    export fn isTerminal(self): boolean {
        match self { Status.Pending -> false, Status.Failed(_) -> true }
    }
    fn fail(message: string): Status { Status.Failed(message) }
}
export fn run(): boolean {
    const inspect = Status.isTerminal
    inspect(Status.fail("failure")) && !Status.Pending.isTerminal()
}
"#;
    let output = PackageCompiler::new(dir.path().to_owned())
        .in_revision()
        .compile_file(&dir.path().join("main.tg"), source.into());
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    fs::write(dir.path().join("main.ts"), output.code).unwrap();
    run_driver(
        dir.path(),
        r#"
import { Status, run } from "./main.ts";
if (!run() || Status.isTerminal(Status.Pending) || !Status.isTerminal(Status.Failed("failure"))) {
    throw Error("enum method dispatch");
}
"#,
    );
}

#[test]
fn chained_generic_methods_and_unbound_references_specialize_independently() {
    let dir = tempfile::tempdir().unwrap();
    let source = r#"
struct Box<T> { value: T }
impl Box<T> {
    fn new(value: T): Box<T> { Box { value } }
    fn map<U>(self, f: (T) -> U): Box<U> { Box { value: f(self.value) } }
    fn get(self): T { self.value }
}
fn read<T>(box: Box<T>, project: (Box<T>) -> T): T { project(box) }
export fn run(): number {
    const make = Box.new
    const get = Box.get
    const _text: string = get(make("text"))
    const _flag: boolean = get(make(true))
    const projected: number = read(make(42), get)
    make(20).map((n) => n + 1).map((n) => n * 2).get() + projected
}
"#;
    let output = PackageCompiler::new(dir.path().to_owned())
        .in_revision()
        .compile_file(&dir.path().join("main.tg"), source.into());
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    fs::write(dir.path().join("main.ts"), output.code).unwrap();
    run_driver(
        dir.path(),
        r#"
import { run } from "./main.ts";
if (run() !== 84) throw Error("generic method chain");
"#,
    );
}

#[test]
fn qualified_variants_keep_their_owner_and_runtime_payload_layout() {
    let dir = tempfile::tempdir().unwrap();
    let source = r#"
enum First { Empty, Payload(number), }
enum Second { Empty, Payload(string), }
fn first(value: First): number {
    match value { First.Empty -> 0, First.Payload(n) -> n }
}
fn second(value: Second): string {
    match value { Second.Empty -> "", Second.Payload(text) -> text }
}
export fn run(): boolean {
    first(First.Payload(42)) == 42 && second(Second.Payload("right")) == "right"
}
"#;
    let output = PackageCompiler::new(dir.path().to_owned())
        .in_revision()
        .compile_file(&dir.path().join("main.tg"), source.into());
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    fs::write(dir.path().join("main.ts"), output.code).unwrap();
    run_driver(
        dir.path(),
        r#"
import { run } from "./main.ts";
if (!run()) throw Error("qualified variants");
"#,
    );
}

#[test]
fn qualified_patterns_and_constructors_reject_another_owner() {
    for expression in [
        "match value { Second.Empty -> 0, First.Payload(n) -> n }",
        "match value { First.Empty -> 0, First.Payload(n) -> n } + First.Missing(1)",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let source = format!(
            r#"
enum First {{ Empty, Payload(number), }}
enum Second {{ Empty, Payload(string), }}
fn invalid(value: First): number {{ {expression} }}
"#
        );
        let output = PackageCompiler::new(dir.path().to_owned())
            .in_revision()
            .compile_file(&dir.path().join("main.tg"), source);
        assert!(output.has_errors(), "invalid qualified variant accepted");
    }
}

#[test]
fn unbound_method_references_keep_receiver_argument_requirements() {
    let dir = tempfile::tempdir().unwrap();
    let source = r#"
struct Counter { value: number }
impl Counter { fn plus(self, amount: number): number { self.value + amount } }
fn invalid(): number {
    const add = Counter.plus
    add(2)
}
"#;
    let output = PackageCompiler::new(dir.path().to_owned())
        .in_revision()
        .compile_file(&dir.path().join("main.tg"), source.into());
    assert!(
        output.has_errors(),
        "unbound reference lost its receiver parameter"
    );
}

#[test]
fn explicit_barrels_forward_owner_namespaces_without_method_helpers() {
    let dir = tempfile::tempdir().unwrap();
    let dependency = r#"
export struct User { name: string }
impl User { export fn label(self): string { self.name } }
export enum Status { Pending, Failed(string), }
impl Status {
    export fn terminal(self): boolean {
        match self { Status.Pending -> false, Status.Failed(_) -> true }
    }
}
"#;
    let barrel = "export { User, Status } from \"./owner\"";
    fs::write(dir.path().join("owner.tg"), dependency).unwrap();
    fs::write(dir.path().join("barrel.tg"), barrel).unwrap();
    let compiler = PackageCompiler::new(dir.path().to_owned()).in_revision();
    for (name, source) in [("owner", dependency), ("barrel", barrel)] {
        let output = compiler.compile_file(&dir.path().join(format!("{name}.tg")), source.into());
        assert!(!output.has_errors(), "{:?}", output.diagnostics);
        fs::write(dir.path().join(format!("{name}.ts")), output.code).unwrap();
    }
    run_driver(
        dir.path(),
        r#"
import * as api from "./barrel.ts";
if (Object.keys(api).sort().join(",") !== "Status,User") throw Error("barrel helpers leaked");
if (api.User.label({ name: "Ada" }) !== "Ada" || !api.Status.terminal(api.Status.Failed("error"))) {
    throw Error("barrel owner namespace");
}
"#,
    );
}

#[test]
fn generic_enum_factories_methods_and_payload_inference_chain() {
    let dir = tempfile::tempdir().unwrap();
    let source = r#"
export enum Cell<T> { CellValue(T), }
export impl Cell<T> {
    fn make(value: T): Cell<T> { Cell.CellValue(value) }
    fn get(self): T { match self { Cell.CellValue(value) -> value } }
    fn map<U>(self, f: (T) -> U): Cell<U> {
        match self { Cell.CellValue(value) -> Cell.CellValue(f(value)) }
    }
}
export fn run(): number {
    Cell.make(20).map((n) => n + 1).map((n) => n * 2).get()
}
"#;
    let output = PackageCompiler::new(dir.path().to_owned())
        .in_revision()
        .compile_file(&dir.path().join("main.tg"), source.into());
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    fs::write(dir.path().join("main.ts"), output.code).unwrap();
    run_driver(
        dir.path(),
        r#"
import { Cell, run } from "./main.ts";
if (run() !== 42 || Cell.get(Cell.map(Cell.CellValue(21), n => n * 2)) !== 42) {
    throw Error("generic enum chain");
}
"#,
    );
}

#[test]
fn importing_an_opaque_enum_does_not_expose_its_factory() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("secret.tg"),
        "#[opaque] export enum Secret<T> { SecretValue(T), NoSecret }",
    )
    .unwrap();
    let output = PackageCompiler::new(dir.path().to_owned())
        .in_revision()
        .compile_file(
            &dir.path().join("main.tg"),
            r#"import { Secret } from "./secret"
const make = Secret.SecretValue
const forged = make("forged")"#
                .into(),
        );
    assert!(
        output
            .diagnostics
            .iter()
            .any(|d| d.message.contains("cannot construct opaque type")),
        "{:?}",
        output.diagnostics
    );
}

#[test]
fn qualified_constructor_references_preserve_payloads_and_polymorphism() {
    let dir = tempfile::tempdir().unwrap();
    let source = r#"
enum Other { Failed(number), }
export enum Status { Pending, Failed(string), }
export enum Cell<T> { CellValue(T), }
export fn run(): boolean {
    const make = Status.Failed
    const cell = Cell.CellValue
    const text: Cell<string> = cell("generic")
    const number: Cell<number> = cell(42)
    const valid = match make("failure") {
        Status.Pending -> false,
        Status.Failed(message) -> message == "failure",
    }
    valid && (match text { Cell.CellValue(value) -> value == "generic" })
        && (match number { Cell.CellValue(value) -> value == 42 })
}
"#;
    let output = PackageCompiler::new(dir.path().to_owned())
        .in_revision()
        .compile_file(&dir.path().join("main.tg"), source.into());
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    fs::write(dir.path().join("main.tsx"), output.code).unwrap();
    run_driver(
        dir.path(),
        r#"
import { Cell, Status, run } from "./main.tsx";
if (!run() || Status.Failed("payload").value !== "payload" || Cell.CellValue(42).value !== 42) {
    throw Error("qualified constructor reference");
}
"#,
    );
}

#[test]
fn copied_qualified_enum_defaults_keep_unqualified_runtime_tags() {
    let dir = tempfile::tempdir().unwrap();
    let producer = r#"
export enum Status { Pending, Failed(string), }
export struct Config {
    status: Status = Status.Pending,
    failed: Status = Status.Failed("copied"),
    make: (string) -> Status = Status.Failed,
}
"#;
    let consumer = r#"
import { Config, Status } from "./config"
export fn run(): boolean {
    const config = Config {}
    const pending = match config.status { Status.Pending -> true, Status.Failed(_) -> false }
    const failed = match config.failed { Status.Pending -> false, Status.Failed(message) -> message == "copied" }
    const made = match config.make("made") { Status.Pending -> false, Status.Failed(message) -> message == "made" }
    pending && failed && made
}
"#;
    fs::write(dir.path().join("config.tg"), producer).unwrap();
    fs::write(dir.path().join("main.tg"), consumer).unwrap();
    let compiler = PackageCompiler::new(dir.path().to_owned()).in_revision();
    for (name, source) in [("config", producer), ("main", consumer)] {
        let output = compiler.compile_file(&dir.path().join(format!("{name}.tg")), source.into());
        assert!(!output.has_errors(), "{:?}", output.diagnostics);
        fs::write(dir.path().join(format!("{name}.ts")), output.code).unwrap();
    }
    run_driver(
        dir.path(),
        r#"
import { run } from "./main.ts";
if (!run()) throw Error("copied qualified enum default");
"#,
    );
}

#[test]
fn qualified_enum_spreads_are_checked_and_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let source = r#"
enum Status { Pending, Failed(string), }
fn invalid(): Status { Status.Pending(...missing) }
"#;
    let output = PackageCompiler::new(dir.path().to_owned())
        .in_revision()
        .compile_file(&dir.path().join("main.tg"), source.into());
    assert!(
        output
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message.contains("missing")),
        "{:?}",
        output.diagnostics
    );
    assert!(
        output
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message.contains("do not support spread")),
        "{:?}",
        output.diagnostics
    );
}
