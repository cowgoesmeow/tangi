#![cfg(feature = "native")]

use tangi_core::{
    build::PackageCompiler,
    parser::{
        Parser,
        ast::{ItemKind, TypeDef, TypeExprKind},
    },
};

fn compile(source: &str) -> tangi_core::build::CompiledFile {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("contracts.tg");
    std::fs::write(&path, source).unwrap();
    PackageCompiler::new(root.path().to_owned())
        .in_revision()
        .compile_file(&path, source.into())
}

#[test]
fn r1_required_absence_is_not_parameter_omission() {
    let required = compile("fn required(value: Option<number>): number { 1 }\nrequired()");
    assert!(
        required.has_errors(),
        "a required Option argument cannot be omitted"
    );
    let defaulted =
        compile("fn recent(limit: number = 25): number { limit }\nconst result: number = recent()");
    assert!(!defaulted.has_errors(), "{:?}", defaulted.diagnostics);
    let nullable = compile("fn required(value: number | null): number { 1 }\nrequired()");
    assert!(
        nullable.has_errors(),
        "null is a value, not an optional argument"
    );
}

#[test]
fn callable_syntax_retains_binders_omission_and_tuple_splices() {
    let program = Parser::new("type Runner = <T: Array<unknown> = Array<number>>(value: Option<number> = None, ...T) -> T").parse_program().unwrap();
    let ItemKind::TypeDecl(declaration) = &program.items[0].kind else {
        panic!("expected alias")
    };
    let TypeDef::Alias(alias) = &declaration.def else {
        panic!("expected alias")
    };
    let TypeExprKind::Function {
        type_params,
        params,
        return_type,
    } = &alias.kind
    else {
        panic!("expected callable")
    };
    assert_eq!(type_params[0].name, "T");
    assert!(type_params[0].constraint.is_some());
    assert!(type_params[0].default.is_some());
    assert!(params[0].optional);
    assert!(!params[0].rest);
    assert!(!params[1].optional);
    assert!(params[1].rest);
    assert!(matches!(&return_type.kind, TypeExprKind::Named { name, .. } if name == "T"));
}

#[test]
fn polymorphic_fields_are_chosen_independently_on_each_call() {
    let output = compile(
        r#"
type Runner = { run: <T>(value: T) -> T }
export fn useRunner(runner: Runner): number {
    const text: string = runner.run<string>("hello")
    runner.run<number>(42)
}
export fn identity<T>(value: T): T { value }
const numeric: number = identity(42)
const textual: string = identity("hello")
"#,
    );
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
}

#[test]
fn polymorphic_fields_reject_a_single_concrete_instantiation() {
    let output = compile(
        r#"
type Identity = <T>(value: T) -> T
fn numeric(value: number): number { value }
const identity: Identity = numeric
"#,
    );
    assert!(
        output.has_errors(),
        "a number-only implementation is not universally quantified"
    );
}

#[test]
fn optional_contracts_accept_concrete_defaults_but_not_required_implementations() {
    let accepted = compile(
        r#"
type Recent = (limit: Option<number> = None) -> number
fn recent(limit: number = 25): number { limit }
const operation: Recent = recent
const result: number = operation()
"#,
    );
    assert!(!accepted.has_errors(), "{:?}", accepted.diagnostics);
    let rejected = compile(
        r#"
type Recent = (limit: Option<number> = None) -> number
fn recent(limit: Option<number>): number { 1 }
const operation: Recent = recent
"#,
    );
    assert!(
        rejected.has_errors(),
        "the implementation must accept every omitted call"
    );
}

#[test]
fn rest_forwarding_preserves_required_tuple_positions_and_results() {
    let output = compile(
        r#"
export fn preserve<Args: Array<unknown>, T>(operation: (...Args) -> T): (...Args) -> T { operation }
fn operation(label: string, count: number): string { label }
const forwarded = preserve(operation)
const result: string = forwarded("ready", 2)
"#,
    );
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    for invalid in [
        "forwarded(2, \"ready\")",
        "forwarded(\"ready\")",
        "forwarded(\"ready\", 2, 3)",
    ] {
        let source = format!(
            "fn preserve<Args: Array<unknown>, T>(operation: (...Args) -> T): (...Args) -> T {{ operation }}\nfn operation(label: string, count: number): string {{ label }}\nconst forwarded = preserve(operation)\n{invalid}"
        );
        let rejected = compile(&source);
        assert!(
            rejected.has_errors(),
            "accepted invalid tuple call: {invalid}"
        );
    }
}

#[test]
fn rest_forwarding_preserves_optional_tail_slots() {
    let output = compile(
        r#"
fn preserve<Args: Array<unknown>, T>(operation: (...Args) -> T): (...Args) -> T { operation }
fn operation(label: string, count: number = 2): string { label }
const forwarded = preserve(operation)
const first: string = forwarded("ready")
const second: string = forwarded("ready", 3)
"#,
    );
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
}

#[test]
fn generic_defaults_and_intersection_bounds_keep_the_call_contract() {
    let output = compile(
        r#"
type HasId = { id: number }
type HasName = { name: string }
struct User { id: number, name: string }
export fn select<T: HasId & HasName = User>(value: T): T { value }
const selected: User = select(User { id: 1, name: "Ada" })
"#,
    );
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    let rejected = compile(
        r#"
type HasId = { id: number }
type HasName = { name: string }
fn select<T: HasId & HasName>(value: T): T { value }
select({ id: 1 })
"#,
    );
    assert!(
        rejected.has_errors(),
        "every intersection requirement must hold"
    );
}

#[test]
fn generic_trait_method_binders_and_defaults_are_checked() {
    let output = compile(
        r#"
trait Repository {
    fn transaction<T>(self, operation: (number) -> T): T;
    fn recent(self, limit: Option<number> = None): number;
}
struct Store {}
impl Repository for Store {
    fn transaction<T>(self, operation: (number) -> T): T { operation(1) }
    fn recent(self, limit: number = 25): number { limit }
}
"#,
    );
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
}

#[test]
fn executable_tuple_rest_forwarding_preserves_calls_and_declarations() {
    let source = r#"
export fn admit<Args: Array<unknown>, T>(operation: (...Args) -> Promise<T>): (...Args) -> Promise<T> {
    (...args: Args) => operation(...args)
}
export fn wrapped<Args: Array<unknown>, T>(operation: (...Args) -> Promise<T>): (...Args) -> Promise<T> {
    (...args: Args) => {
        const run = () => operation(...args)
        run()
    }
}
fn convert(value: string): number;
fn convert(value: number): string;
fn convert(value) { if value is string { value.length } else { "number" } }
fn apply<T, U>(operation: (T) -> U, value: T): U { operation(value) }
export const numeric: number = apply(convert, "hello")
export const textual: string = apply(convert, 42)
"#;
    let output = compile(source);
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    let invalid = format!("{source}\nconst bad = apply(convert, true)");
    assert!(compile(&invalid).has_errors());
    let root = tempfile::tempdir().unwrap();
    let module = root.path().join("forward.ts");
    std::fs::write(&module, output.code).unwrap();
    let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules/typescript/bin/tsc");
    let generated = std::process::Command::new("bun")
        .arg(&tsc)
        .args([
            "--strict",
            "--declaration",
            "--skipLibCheck",
            "--target",
            "ES2023",
            "--module",
            "commonjs",
            "--outDir",
        ])
        .arg(root.path().join("js"))
        .arg(&module)
        .output()
        .unwrap();
    assert!(
        generated.status.success(),
        "{}{}",
        String::from_utf8_lossy(&generated.stdout),
        String::from_utf8_lossy(&generated.stderr)
    );
    let caller = root.path().join("caller.ts");
    std::fs::write(
        &caller,
        r#"
import { admit, wrapped, numeric, textual } from "./js/forward";
const count: number = numeric;
const label: string = textual;
// @ts-expect-error the selected result cannot be the other overload's result
const wrong: string = numeric;
for (const forward of [admit, wrapped]) {
    const operation = forward((label: string, count?: number) => Promise.resolve(label));
    const first: Promise<string> = operation("one");
    const second: Promise<string> = operation("two", 2);
    // @ts-expect-error required first tuple position
    operation();
    // @ts-expect-error tuple position type
    operation(2);
    // @ts-expect-error optional tail type
    operation("bad", "count");
    // @ts-expect-error tuple upper bound
    operation("bad", 1, 2);
    // @ts-expect-error preserved result
    const wrong: Promise<number> = operation("bad");
}
"#,
    )
    .unwrap();
    let checked = std::process::Command::new("bun")
        .arg(&tsc)
        .args([
            "--strict",
            "--noEmit",
            "--skipLibCheck",
            "--target",
            "ES2023",
            "--module",
            "commonjs",
        ])
        .arg(&caller)
        .output()
        .unwrap();
    assert!(
        checked.status.success(),
        "{}{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
    let executed = std::process::Command::new("node")
        .current_dir(root.path())
        .args(["-e", r#"
const { admit, wrapped } = require("./js/forward.js");
for (const forward of [admit, wrapped]) {
    const seen = [];
    const promise = Promise.resolve("same");
    const call = forward(function (...args) { seen.push([arguments.length, ...args]); return promise; });
    for (const args of [[], ["one"], ["two", 2], ["explicit", undefined]]) {
        if (call(...args) !== promise) throw Error("promise identity");
    }
    if (JSON.stringify(seen) !== JSON.stringify([[0], [1, "one"], [2, "two", 2], [2, "explicit", undefined]])) {
        throw Error("argument count or order: " + JSON.stringify(seen));
    }
}
"#]).output().unwrap();
    assert!(
        executed.status.success(),
        "{}",
        String::from_utf8_lossy(&executed.stderr)
    );
}

#[test]
fn executable_tuple_rest_forwarding_checks_types_and_formats() {
    for body in [
        "(...args: Args) => operation(...args)",
        "(...args: Args) => { const run = () => operation(...args)\nrun() }",
    ] {
        let declaration = format!(
            "fn admit<Args: Array<unknown>, T>(operation: (...Args) -> Promise<T>): (...Args) -> Promise<T> {{ {body} }}\n"
        );
        let valid = format!(
            "{declaration}fn operation(label: string, count: number = 2): Promise<string> {{ Promise.resolve(label) }}\nconst forwarded = admit(operation)\nconst first: Promise<string> = forwarded(\"ok\")\nconst second: Promise<string> = forwarded(\"ok\", 2)"
        );
        let checked = compile(&valid);
        assert!(!checked.has_errors(), "{:?}", checked.diagnostics);
        for invocation in [
            "forwarded(2)",
            "forwarded()",
            "forwarded(\"ok\", \"bad\")",
            "forwarded(\"ok\", 2, 3)",
        ] {
            let source = format!(
                "{declaration}fn operation(label: string, count: number = 2): Promise<string> {{ Promise.resolve(label) }}\nconst forwarded = admit(operation)\n{invocation}"
            );
            assert!(
                compile(&source).has_errors(),
                "accepted invalid call: {invocation}"
            );
        }
        let formatted = tangi_core::formatter::format(&declaration).unwrap();
        let reformatted = tangi_core::formatter::format(&formatted).unwrap();
        assert_eq!(formatted, reformatted);
        assert!(!compile(&formatted).has_errors());
    }
    for source in [
        "fn invalid() { (...args: number) => args }",
        "fn invalid<Args>(operation: (...Args) -> number) { (...args: Args) => operation(...args) }",
        "fn invalid() { (...args: Array<number>, after: number) => after }",
        "fn invalid() { (...args: Array<number> = []) => args }",
        "fn invalid<Args: Array<unknown>>(operation: (...Args) -> number): (...Args) -> number { (...args: Array<number>) => operation(...args) }",
        "fn invalid<Args: Array<unknown>, Other: Array<unknown>>(operation: (...Args) -> number): (...Other) -> number { (...args: Other) => operation(...args) }",
    ] {
        assert!(
            compile(source).has_errors(),
            "accepted invalid rest: {source}"
        );
    }
}

#[test]
fn generic_bound_annotations_do_not_replace_results_during_formatting() {
    let source = r#"
fn inferred<T: Array<unknown>>(value: T) { value }
fn explicit<T: Array<unknown>>(value: T): number { 1 }
const inferredResult: Array<number> = inferred([1])
const explicitResult: number = explicit([1])
"#;
    let formatted = tangi_core::formatter::format_with_error(source).unwrap();
    assert_eq!(
        formatted,
        tangi_core::formatter::format_with_error(&formatted).unwrap()
    );
    for source in [source, formatted.as_str()] {
        let output = compile(source);
        assert!(!output.has_errors(), "{:?}", output.diagnostics);
    }
}

#[test]
fn generic_trait_contracts_reject_concrete_results_and_required_defaults() {
    for source in [
        r#"
trait Repository { fn transaction<T>(self, operation: (number) -> T): T; }
struct Store {}
impl Repository for Store {
    fn transaction<T>(self, operation: (number) -> T): T { 1 }
}
"#,
        r#"
trait Repository { fn recent(self, limit: Option<number> = None): number; }
struct Store {}
impl Repository for Store {
    fn recent(self, limit: Option<number>): number { 1 }
}
"#,
    ] {
        let output = compile(source);
        assert!(
            output.has_errors(),
            "accepted an implementation that does not cover its trait contract"
        );
    }
}

#[test]
fn identical_optional_callable_contracts_keep_the_absence_value() {
    let output = compile(
        r#"
type Page = (cursor: string | null, include: Option<boolean> = None) -> number
type Repository = { page: Page }
fn copyPage(page: Page): Page { page }
fn copyRepository(repository: Repository): Repository { repository }
fn count(cursor: string | null, include: Option<boolean> = None): number { 1 }
const page: Page = copyPage(count)
const repository: Repository = copyRepository({ page })
const omitted: number = repository.page(null)
const present: number = repository.page(null, Some(true))
const absent: number = repository.page(null, None)

trait OptionalReader { fn read(self, include: Option<boolean> = None): number; }
struct Reader {}
impl OptionalReader for Reader {
    fn read(self, include: Option<boolean> = None): number { 1 }
}
"#,
    );
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
}

#[test]
fn async_generic_contracts_compare_adopted_payloads_without_erasing_binders() {
    let output = compile(
        r#"
export async fn invoke<T>(operation: () -> Promise<T>): T {
    operation() |> await
}
export async fn identity<T>(value: T): T { value }
export fn implicit<T>(operation: () -> Promise<T>): Promise<T> {
    operation() |> await
}
"#,
    );
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    for source in [
        "async fn invalid<T>(value: T): T { 1 }",
        "async fn invalid<T, U>(value: U): T { value }",
    ] {
        assert!(
            compile(source).has_errors(),
            "accepted an invalid generic async contract"
        );
    }
}

#[test]
fn record_held_callbacks_keep_the_enclosing_callers_generic_identity() {
    let output = compile(
        r#"
type Source<T> = {
    read: () -> T,
    transform: <U>(value: U) -> T,
    fetch: () -> Promise<T>,
}
export fn read<T>(source: Source<T>): T { source.read() }
export fn transform<T>(source: Source<T>): T { source.transform<number>(1) }
export async fn fetchSource<T>(source: Source<T>): T { source.fetch() |> await }
"#,
    );
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    let invalid = compile(
        r#"
type Source<T> = { read: () -> T }
fn invalid<T, U>(source: Source<T>): U { source.read() }
"#,
    );
    assert!(
        invalid.has_errors(),
        "a member callback cannot replace the caller's chosen type"
    );
}
