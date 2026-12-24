#![cfg(feature = "native")]

use floe_core::{
    interop::{TsType, tsrs::TsrsResolver},
    parser::Parser,
};
use std::{collections::HashMap, fs, path::PathBuf};

fn resolve(root: &std::path::Path, source: &str) -> floe_core::interop::tsrs::TsrsResult {
    let program = Parser::new(source).parse_program().unwrap();
    TsrsResolver::new(root).resolve_imports(&program, &HashMap::new(), root, &Default::default())
}

fn check(root: &std::path::Path, source: &str) -> floe_core::analyse::AnalysedModule {
    let result = resolve(root, source);
    floe_core::analyse::analyse_module(
        source,
        floe_core::analyse::ModuleInputs {
            externs: floe_core::analyse::ExternTypes {
                dts_imports: result.exports,
                foreign_calls: result.calls,
                foreign_diagnostics: result.diagnostics,
                ..Default::default()
            },
            ..Default::default()
        },
    )
}

#[test]
fn contextual_primitive_fields_use_native_member_evidence() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("tsconfig.json"),
        r#"{"compilerOptions":{"module":"NodeNext","moduleResolution":"NodeNext","strict":true,"types":[]}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("sdk.d.ts"),
        "export function transform<T>(callback: (value: string) => T): T;",
    )
    .unwrap();
    let source = r#"import trusted { transform } from "./sdk"
export let count() -> number = { transform((value) -> value.length) }
"#;
    let analysed = check(dir.path(), source);
    assert!(
        analysed.diagnostics.is_empty(),
        "{:?}",
        analysed.diagnostics
    );
    let wrong = source.replace("value.length", "value.missing");
    let analysed = check(dir.path(), &wrong);
    assert!(
        analysed
            .diagnostics
            .iter()
            .any(|d| d.code.as_deref() == Some("TS2339") && d.message.contains("missing")),
        "{:?}",
        analysed.diagnostics
    );
    let wrong_return = source.replace("count() -> number", "count() -> string");
    let analysed = check(dir.path(), &wrong_return);
    assert!(
        analysed
            .diagnostics
            .iter()
            .any(|d| d.message.contains("number") && d.message.contains("string")),
        "{:?}",
        analysed.diagnostics
    );
    let ordinary = check(
        dir.path(),
        "export let count(value: string) -> number = { value.length }",
    );
    assert!(
        ordinary
            .diagnostics
            .iter()
            .any(|d| d.code.as_deref() == Some("E021")),
        "{:?}",
        ordinary.diagnostics
    );
}

#[test]
fn uppercase_imported_function_members_use_construct_return_type() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true,"types":[]}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("sdk.d.ts"),
        "export function Factory(): { name: string };",
    )
    .unwrap();
    let source = r#"import trusted { Factory } from "./sdk"
export let name() -> string = { Factory().name }
"#;
    let analysed = check(dir.path(), source);
    assert!(
        analysed.diagnostics.is_empty(),
        "{:?}",
        analysed.diagnostics
    );
    let wrong_return = source.replace("name() -> string", "name() -> number");
    let analysed = check(dir.path(), &wrong_return);
    assert!(
        analysed
            .diagnostics
            .iter()
            .any(|d| d.message.contains("number") && d.message.contains("string")),
        "{:?}",
        analysed.diagnostics
    );
    let missing = source.replace("Factory().name", "Factory().missing");
    let analysed = check(dir.path(), &missing);
    assert!(
        analysed
            .diagnostics
            .iter()
            .any(|d| d.message.contains("missing")),
        "{:?}",
        analysed.diagnostics
    );
}

#[test]
fn contextual_callback_returns_preserve_discriminants() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("sdk.d.ts"),
        "export function choose<T extends {kind: 'ready' | 'failed'}>(build: () => T): T;
         export function select(build: () => {kind: 'ready'}): number;
         export function select(build: () => {kind: 'failed'}): string;
         export function expectReady(value: {kind: 'ready'}): boolean;
         export function expectFailed(value: {kind: 'failed'}): boolean;",
    )
    .unwrap();
    let source = r#"import trusted { choose, select, expectReady } from "./sdk"
let inferred() = { expectReady(choose(() -> { kind: "ready" })) }
let selected() = { select(() -> { kind: "ready" }) }
"#;
    for (kind, expected) in [("ready", "number"), ("failed", "string")] {
        let variant = source.replace(
            "select(() -> { kind: \"ready\"",
            &format!("select(() -> {{ kind: \"{kind}\""),
        );
        let result = resolve(dir.path(), &variant);
        assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
        // Only select returns a primitive other than boolean.
        assert!(result.calls.values().any(|ty| matches!(ty, TsType::Function { return_type, .. } if **return_type == TsType::Primitive(expected.into()))), "{:?}", result.calls);
    }
    // The exact discriminator is required by expectReady: a widened `string`
    // or the whole constraint union would fail TypeScript assignability.
    let bad = source.replace("kind: \"ready\"", "kind: \"other\"");
    assert!(!resolve(dir.path(), &bad).diagnostics.is_empty());
    let wrong_discriminant = source.replace("expectReady", "expectFailed");
    let result = resolve(dir.path(), &wrong_discriminant);
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.code.as_deref() == Some("TS2345")
                && d.message.contains("{ kind: \"ready\"; }")),
        "must infer the exact ready discriminant, not string or its constraint: {:?}",
        result.diagnostics
    );
}

#[test]
fn callback_optional_and_rest_inputs_keep_existing_projection() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true,"types":[]}}"#,
    )
    .unwrap();
    fs::write(dir.path().join("sdk.d.ts"), "export function optional(cb: (value?: number) => number): number;\nexport function rest(cb: (...values: number[]) => number): number;").unwrap();
    let source = r#"import trusted { optional, rest } from "./sdk"
let first() = { optional((value) -> 0) }
let second() = { rest((value) -> value) }
"#;
    let result = resolve(dir.path(), source);
    assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
    let input = |name: &str| {
        let export = result.exports["./sdk"]
            .iter()
            .find(|e| e.name == name)
            .unwrap();
        let TsType::Function { params, .. } = &export.ts_type else {
            panic!("{export:?}")
        };
        let TsType::Function { params, .. } = &params[0].ty else {
            panic!("{export:?}")
        };
        params[0].ty.clone()
    };
    assert!(
        matches!(input("optional"), TsType::Union(parts) if parts.contains(&TsType::Undefined))
    );
    assert!(matches!(input("rest"), TsType::Array(_)));
    let bad = source.replace("(value) ->", "(value: string) ->");
    let result = resolve(dir.path(), &bad);
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.code.as_deref() == Some("TS2345")),
        "{:?}",
        result.diagnostics
    );
}

#[test]
#[ignore = "requires experiments/tsrs-interop installed npm dependencies"]
fn installed_npm_inference_and_mismatch_origins() {
    let experiment = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../experiments/tsrs-interop")
        .canonicalize()
        .unwrap();
    assert!(
        experiment.join("node_modules/zod").exists(),
        "run bun install --frozen-lockfile in experiments/tsrs-interop"
    );
    let dir = tempfile::tempdir_in(&experiment).unwrap();
    fs::write(dir.path().join("tsconfig.json"), r#"{"compilerOptions":{"strict":true,"types":[],"module":"NodeNext","moduleResolution":"NodeNext","skipLibCheck":true}}"#).unwrap();
    let source = r#"import trusted { z } from "zod"
import trusted { format, getUnixTime } from "date-fns"
let count() = { z.string().transform((value) -> value.length).parse("hello") }
let label() = { z.number().transform((value) -> "ready").parse(42) }
let formatted() = { format(0, "yyyy") }
let seconds() = { getUnixTime(0) }
let scalarLiteral() = { z.literal("ready").parse("ready") }
let arrayLiteral() = { z.literal(["ready", "failed"]).parse("failed") }
"#;
    let result = resolve(dir.path(), source);
    assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
    for (name, expected) in [("format", "string"), ("getUnixTime", "number")] {
        let export = result.exports["date-fns"]
            .iter()
            .find(|e| e.name == name)
            .unwrap();
        assert!(
            matches!(&export.ts_type, TsType::Function { return_type, .. } if **return_type == TsType::Primitive(expected.into())),
            "{export:?}"
        );
    }
    for expected in ["string", "number"] {
        assert!(
            result.calls.values().any(|ty| matches!(ty,
            TsType::Object(fields) if fields.iter().any(|field|
                field.name == "parse" && matches!(&field.ty,
                    TsType::Function { return_type, .. }
                        if **return_type == TsType::Primitive(expected.into()))))),
            "schema parse must infer {expected}: {:?}",
            result.calls
        );
    }
    let bad = r#"import trusted { format } from "date-fns"
let bad() = { format(0, { invalid: "𐐀" }) }
"#;
    let result = resolve(dir.path(), bad);
    let error = result
        .diagnostics
        .iter()
        .find(|d| d.code.as_deref() == Some("TS2345"))
        .expect("argument mismatch");
    assert!(error.message.contains("string"), "{}", error.message);
    assert_eq!(error.span.start as usize, bad.find("{ invalid").unwrap());
    let bad_callback = r#"import trusted { z } from "zod"
let bad() = { z.string().transform((value) -> value.missing).parse("hello") }
"#;
    let result = resolve(dir.path(), bad_callback);
    let error = result
        .diagnostics
        .iter()
        .find(|d| d.code.as_deref() == Some("TS2339"))
        .expect("contextual callback mismatch");
    assert!(error.message.contains("string"), "{}", error.message);
    assert_eq!(
        error.span.start as usize,
        bad_callback.find("value.missing").unwrap()
    );
    let bad_overload = r#"import trusted { z } from "zod"
let bad() = { z.literal({ invalid: true }) }
"#;
    let result = resolve(dir.path(), bad_overload);
    let error = result
        .diagnostics
        .iter()
        .find(|d| d.code.as_deref() == Some("TS2769"))
        .expect("no matching npm overload");
    assert!(error.message.contains("overload"), "{}", error.message);
    assert!(
        result.calls.is_empty(),
        "failed overloads must not supply fallback types"
    );
    let consumer = r#"import trusted { z } from "zod"
export let scalar() -> string = { z.literal("ready").parse("ready") }
export let alternatives() -> string = { z.literal(["ready", "failed"]).parse("failed") }
export let transformed() -> number = { z.number().transform((value) -> value + 1).parse(42) }
export let count() -> number = { z.string().transform((value) -> value.length).parse("hello") }
"#;
    let analysed = check(dir.path(), consumer);
    assert!(
        analysed.diagnostics.is_empty(),
        "{:?}",
        analysed.diagnostics
    );
    let incompatible = consumer.replace("alternatives() -> string", "alternatives() -> number");
    let analysed = check(dir.path(), &incompatible);
    assert!(
        analysed
            .diagnostics
            .iter()
            .any(|d| d.message.contains("number") && d.message.contains("string")),
        "{:?}",
        analysed.diagnostics
    );
}
