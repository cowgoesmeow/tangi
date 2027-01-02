#![cfg(feature = "native")]

use std::{collections::HashMap, fs, path::Path};
use tangi_core::{build::PackageCompiler, interop::tsrs::TsrsResolver, parser::Parser};

fn compile(root: &Path, source: &str) -> tangi_core::build::CompiledFile {
    let path = root.join("main.tg");
    fs::write(&path, source).unwrap();
    PackageCompiler::new(root.to_owned())
        .in_revision()
        .compile_file(&path, source.into())
}

#[test]
fn module_literal_receivers_use_the_host_signature_across_items() {
    let dir = tempfile::tempdir().unwrap();
    let source = "const text = \"abc\"\nexport fn first(): number { text.charCodeAt(0) }";
    let valid = compile(dir.path(), source);
    assert!(!valid.has_errors(), "{:?}", valid.diagnostics);
    let invalid = compile(dir.path(), &source.replace("(0)", "(false)"));
    assert!(
        invalid
            .diagnostics
            .iter()
            .any(|d| d.message.contains("boolean") && d.message.contains("number")),
        "{:?}",
        invalid.diagnostics
    );
    let shadowed = compile(
        dir.path(),
        "const text = \"abc\"\nexport fn first(text: number): number { text.charCodeAt(0) }",
    );
    assert!(shadowed.has_errors());
}

#[test]
fn connected_literal_and_symbol_properties_preserve_foreign_results() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("sdk.ts"),
        r#"
export declare const key: unique symbol;
export interface Schema {
    readonly [key]: { decode(value: string): { action: { params: { count: number } } } };
    readonly unrelated: readonly [name?: string, ...rest: number[]];
    readonly "~standard": { validate(value: string): number };
}
export declare function schema(): Schema;
"#,
    )
    .unwrap();
    let source = r#"import { schema, key } from "./sdk"
fn literal(): number { schema()["~standard"].validate("ok") }
fn symbol(): number { schema()[key].decode("ok").action.params.count }
"#;
    let output = compile(dir.path(), source);
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    let bad = compile(
        dir.path(),
        &source.replace("validate(\"ok\")", "validate(42)"),
    );
    assert!(
        bad.has_errors(),
        "foreign computed calls must reject invalid input"
    );
    assert!(
        bad.diagnostics.iter().any(|d| d.message.contains("string")),
        "{:?}",
        bad.diagnostics
    );
}

#[test]
fn ordinary_foreign_satisfies_uses_original_callable_contract() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("sdk.ts"),
        r#"
export interface Publisher { (event: { userId: string }): void }
"#,
    )
    .unwrap();
    let source = r#"import { Publisher } from "./sdk"
type PublishEvent = { userId: string }
#[satisfies(Publisher)]
fn publish(event: PublishEvent) { () }
"#;
    let output = compile(dir.path(), source);
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    let output = compile(
        dir.path(),
        &source.replace("userId: string", "userId: number"),
    );
    assert!(
        output.has_errors(),
        "native projection must not bypass the foreign contract"
    );
}

#[test]
fn warm_queries_observe_upstream_contract_drift_and_recovery() {
    let dir = tempfile::tempdir().unwrap();
    let dependency = dir.path().join("sdk.ts");
    let original = "export declare function accept(value: string): number;";
    fs::write(&dependency, original).unwrap();
    let program = Parser::new("import { accept } from \"./sdk\"\nfn inspect() { accept(\"ok\") }")
        .parse_program()
        .unwrap();
    let mut resolver = TsrsResolver::new(dir.path());
    for (contract, accepted) in [
        (original, true),
        (
            "export declare function accept(value: number): number;",
            false,
        ),
        (original, true),
    ] {
        fs::write(&dependency, contract).unwrap();
        let result =
            resolver.resolve_imports(&program, &HashMap::new(), dir.path(), &Default::default());
        assert_eq!(
            result.diagnostics.is_empty(),
            accepted,
            "{:?}",
            result.diagnostics
        );
    }
}

#[test]
fn native_javascript_receivers_delegate_without_weakening_native_errors() {
    let dir = tempfile::tempdir().unwrap();
    let source = r#"
fn sliced(items: Array<number>): Array<number> { items.slice(-2, -1) }
fn text(value: string): string { value.slice(-2) }
fn date(value: Date): number { value.getTime() }
fn timestamp(year: number): number { Date.UTC(year, 0, 1) }
fn weekday(year: number): number { Date.fromMillis(Date.UTC(year, 0, 1)).getUTCDay() }
fn parts(year: number): { year: number } { { year } }
fn start(year: number): number {
    const local = parts(year)
    Date.UTC(local.year, 0, 1)
}
fn read(items: ReadonlyArray<number>): Array<number> { items.slice(-2) }
"#;
    let good = compile(dir.path(), source);
    assert!(!good.has_errors(), "{:?}", good.diagnostics);
    assert!(good.code.contains("Date.UTC(year, 0, 1)"), "{}", good.code);
    assert!(compile(dir.path(), "fn invalid() { Date.UTC(\"oops\", 0) }").has_errors());
    let bad = compile(
        dir.path(),
        "fn invalid(items: ReadonlyArray<number>) { items.push(1) }",
    );
    assert!(bad.has_errors(), "readonly must remain authoritative");
    // R1 control: ordinary native record mistakes must not become foreign unknowns.
    let control = compile(
        dir.path(),
        "fn invalid(value: { id: number }) { value.missing }",
    );
    assert!(control.has_errors());
    assert!(
        control
            .diagnostics
            .iter()
            .any(|d| d.message.contains("missing")),
        "{:?}",
        control.diagnostics
    );
}

fn npm_case(setup: &str, positive: &str, negative: &str) {
    let experiment = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../experiments/tsrs-interop")
        .canonicalize()
        .unwrap();
    let dir = tempfile::tempdir_in(&experiment).unwrap();
    fs::write(dir.path().join("tsconfig.json"), r#"{"compilerOptions":{"strict":true,"types":[],"module":"NodeNext","moduleResolution":"NodeNext","skipLibCheck":true}}"#).unwrap();
    fs::write(dir.path().join("sdk.ts"), setup).unwrap();
    let mut resolver = TsrsResolver::new(dir.path());
    for (source, accepted) in [(positive, true), (negative, false)] {
        let program = Parser::new(source).parse_program().unwrap();
        let result =
            resolver.resolve_imports(&program, &HashMap::new(), dir.path(), &Default::default());
        assert_eq!(
            result.diagnostics.is_empty(),
            accepted,
            "{:?}",
            result.diagnostics
        );
        if !accepted {
            assert!(
                result
                    .diagnostics
                    .iter()
                    .any(|d| d.code.as_deref().is_some_and(|c| c.starts_with("TS"))),
                "{:?}",
                result.diagnostics
            );
        }
    }
}

#[test]
#[ignore = "requires experiments/tsrs-interop installed npm dependencies"]
fn effect_connected_generic_callback_fixture() {
    npm_case(
        "export { Effect } from 'effect';",
        "import { Effect } from \"./sdk\"\nfn inspect() { Effect.succeed(1).pipe(Effect.map((value) => value + 1)) }",
        "import { Effect } from \"./sdk\"\nfn inspect() { Effect.succeed(1).pipe(Effect.map((value) => value.missing)) }",
    );
}

#[test]
#[ignore = "requires experiments/tsrs-interop installed npm dependencies"]
fn zod_transformed_builder_fixture() {
    npm_case(
        "export { z } from 'zod';",
        "import { z } from \"./sdk\"\nfn inspect() { z.string().transform((value) => value.length).parse(\"ready\") }",
        "import { z } from \"./sdk\"\nfn inspect() { z.string().transform((value) => value.missing).parse(\"ready\") }",
    );
}

#[test]
#[ignore = "requires experiments/tsrs-interop installed npm dependencies"]
fn arktype_literal_and_mapped_builder_fixture() {
    npm_case(
        "export { type } from 'arktype';",
        "import { type as schema } from \"./sdk\"\nfn inspect() { schema({ name: \"string\" }).pick(\"name\") }",
        "import { type as schema } from \"./sdk\"\nfn inspect() { schema({ name: \"string\" }).pick(\"missing\") }",
    );
}

#[test]
#[ignore = "requires experiments/tsrs-interop installed npm dependencies"]
fn kysely_intermediate_column_contract_fixture() {
    npm_case(
        "import type { Kysely } from 'kysely'; export type Database = Kysely<{ users: { id: number; name: string } }>;",
        "import { Database } from \"./sdk\"\nfn inspect(db: Database) { db.selectFrom(\"users\").select(\"id\").where(\"id\", \"=\", 1).execute() }",
        "import { Database } from \"./sdk\"\nfn inspect(db: Database) { db.selectFrom(\"users\").select(\"missing\").execute() }",
    );
}

#[test]
fn foreign_intersections_keep_both_sides_of_the_contract() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("sdk.ts"),
        r#"
export interface Reader { read(): string }
export interface Writer { write(value: number): void }
"#,
    )
    .unwrap();
    let source = r#"import { Reader, Writer } from "./sdk"
fn inspect(value: Reader & Writer): string {
    value.write(1)
    value.read()
}
"#;
    let good = compile(dir.path(), source);
    assert!(!good.has_errors(), "{:?}", good.diagnostics);
    let bad = compile(dir.path(), &source.replace("write(1)", "write(\"wrong\")"));
    assert!(
        bad.has_errors(),
        "the second intersection operand must remain authoritative"
    );
}

#[test]
fn foreign_brands_and_selected_predicates_remain_authoritative() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("sdk.ts"),
        r#"
export type Id = string & { readonly __brand: unique symbol };
export declare function id(): Id;
export declare function accept(value: Id): number;
export declare function isRow(value: unknown): value is { id: number };
"#,
    )
    .unwrap();
    let source = r#"import { id, accept, isRow } from "./sdk"
fn branded(): number { accept(id()) }
fn narrowed(value: unknown): number { if isRow(value) { value.id } else { 0 } }
"#;
    let good = compile(dir.path(), source);
    assert!(!good.has_errors(), "{:?}", good.diagnostics);
    let bad = compile(
        dir.path(),
        &source.replace("accept(id())", "accept(\"unbranded\")"),
    );
    assert!(
        bad.has_errors(),
        "a brand must not collapse to its primitive"
    );
    let bad = compile(dir.path(), &source.replace("value.id", "value.missing"));
    assert!(
        bad.has_errors(),
        "predicate narrowing must not invent properties"
    );
}

#[test]
fn foreign_catalog_satisfies_checks_without_widening_literals() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("sdk.ts"),
        "export interface Path { name: string; path: `/${string}` }",
    )
    .unwrap();
    let source = r#"import { Path } from "./sdk"
#[satisfies(ReadonlyArray<Path>)]
export const paths = readonly [{ name: "home", path: "/" }]
"#;
    let good = compile(dir.path(), source);
    assert!(!good.has_errors(), "{:?}", good.diagnostics);
    let bad = compile(
        dir.path(),
        &source.replace("path: \"/\"", "path: \"relative\""),
    );
    assert!(
        bad.has_errors(),
        "foreign template literal requirements must survive"
    );
}

#[test]
fn native_promise_combinators_use_connected_tuple_and_array_signatures() {
    let dir = tempfile::tempdir().unwrap();
    let source = r#"
fn tuple(): Promise<(number, string)> { Promise.all(readonly [Promise.resolve(1), Promise.resolve("ready")]) }
fn dynamic(values: Array<Promise<number>>): Promise<Array<number>> { Promise.all(values) }
fn settled(values: Array<Promise<number>>) { Promise.allSettled(values) }
fn firstSuccess(values: Array<Promise<number>>) { Promise.any(values) }
fn race(values: Array<Promise<number>>) { Promise.race(values) }
fn resolved() { Promise.resolve(1) }
fn rejected() { Promise.reject("failure") }
fn chained(value: Promise<number>) { value.then((item) => item + 1).catch((error) => 0).finally(() => ()) }
"#;
    let good = compile(dir.path(), source);
    assert!(!good.has_errors(), "{:?}", good.diagnostics);
    let bad = compile(dir.path(), "fn invalid() { Promise.all(42) }");
    assert!(
        bad.has_errors(),
        "combinators must reject non-iterable input"
    );
}

#[test]
fn native_module_operations_are_not_reinterpreted_as_ambient_members() {
    let dir = tempfile::tempdir().unwrap();
    let source = r#"
fn parsed(text: string) { Number.parseInteger(text).mapErr((_) => "invalid") }
fn safe(value: number): boolean { Number.isSafeInteger(value) }
fn finite(value: number): boolean { Number.isFinite(value) }
fn millis(value: number): Date { Date.fromMillis(value) }
"#;
    let good = compile(dir.path(), source);
    assert!(!good.has_errors(), "{:?}", good.diagnostics);
}

#[test]
fn native_tuple_indices_keep_elements_and_nested_constructors_keep_instances() {
    let dir = tempfile::tempdir().unwrap();
    let source = r#"
type Row = { id: number }
type Pair = (Row, Row)
fn first(rows: Pair): Row { rows[0] }
fn inspect(href: string): URL {
    const normalized: Array<string> = []
    normalized.push(href)
    new URL(href)
}
type Stamp = { date: Date }
fn timestamp(): Stamp { { date: new Date() } }
"#;
    let good = compile(dir.path(), source);
    assert!(!good.has_errors(), "{:?}", good.diagnostics);
    let bad = compile(dir.path(), &source.replace("rows[0]", "rows[2]"));
    assert!(
        bad.has_errors(),
        "native tuple index bounds must remain native"
    );
}

#[test]
fn sdk_interfaces_named_like_global_classes_stay_structural() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("sdk.ts"),
        r#"
export interface URL { token: number }
export declare function makeURL(): URL;
"#,
    )
    .unwrap();
    let source = r#"import { URL as LocalURL, makeURL } from "./sdk"
fn inspect(): LocalURL { makeURL() }
"#;
    let good = compile(dir.path(), source);
    assert!(!good.has_errors(), "{:?}", good.diagnostics);
    let bad = compile(
        dir.path(),
        &source.replace("inspect(): LocalURL", "inspect(): URL"),
    );
    assert!(
        bad.diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message.contains("expected return type `URL`")),
        "a package interface must not acquire the ambient class identity: {:?}",
        bad.diagnostics
    );
}
