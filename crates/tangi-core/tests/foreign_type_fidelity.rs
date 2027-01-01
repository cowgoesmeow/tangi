#![cfg(feature = "native")]

use std::{collections::HashMap, fs};
use tangi_core::{diagnostic::Severity, interop::tsrs::TsrsResolver, parser::Parser};

fn fixture(declarations: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true,"types":[],"target":"ES2023"}}"#,
    )
    .unwrap();
    fs::write(dir.path().join("sdk.ts"), declarations).unwrap();
    dir
}

fn errors(root: &std::path::Path, source: &str) -> Vec<tangi_core::diagnostic::Diagnostic> {
    let program = Parser::new(source)
        .parse_program()
        .expect("parse foreign fixture");
    let foreign = TsrsResolver::new(root).resolve_imports(
        &program,
        &HashMap::new(),
        root,
        &Default::default(),
    );
    let result = tangi_core::analyse::analyse_module(
        source,
        tangi_core::analyse::ModuleInputs {
            externs: tangi_core::analyse::ExternTypes {
                dts_imports: foreign.exports,
                foreign_calls: foreign.calls,
                foreign_constructs: foreign.constructs,
                foreign_diagnostics: foreign.diagnostics,
                dts_generic_params: foreign.generic_param_defs,
                ..Default::default()
            },
            ..Default::default()
        },
    );
    result
        .diagnostics
        .into_iter()
        .filter(|d| d.severity == Severity::Error)
        .collect()
}

#[test]
fn imported_record_returns_check_required_fields_and_allow_optional_omission() {
    let root = fixture("export interface Claims { id: string; expiry: number; start?: number }");
    let source = r#"
import { Claims } from "./sdk"
export fn issue(id: string): Claims { { id, expiry: 1 } }
"#;
    let diagnostics = errors(root.path(), source);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    assert!(!errors(root.path(), &source.replace(", expiry: 1", "")).is_empty());
    assert!(!errors(root.path(), &source.replace("expiry: 1", "expiry: id")).is_empty());
}

#[test]
fn an_awaited_local_callback_keeps_foreign_fields_after_a_null_check() {
    let root = fixture(
        r#"
export type Session = { id: string };
export type Credentials = { key: string };
export type Request = { auth: Credentials };
export type Failure = 'missing' | 'stale';
"#,
    );
    let source = r#"
import { Session, Request, Failure } from "./sdk"
export fn access(input: Request, read: (string) -> Promise<Session | null>, write: (string) -> boolean): Promise<Failure | null> {
    const found = read(input.auth.key).await
    if found == null { "missing" } else if write(found.id) { null } else { "stale" }
}
"#;
    let diagnostics = errors(root.path(), source);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    assert!(!errors(root.path(), &source.replace("found.id", "found.missing")).is_empty());
    assert!(!errors(root.path(), &source.replace("auth.key", "auth.missing")).is_empty());
    assert!(!errors(root.path(), &source.replace("stale", "unexpected")).is_empty());
}

#[test]
fn imported_numeric_projections_support_arithmetic_and_ordering() {
    let dir = fixture(
        r#"
export type AccessTokenClaims = { exp: number; nbf?: number };
export type JwtRuntimeConfig = { accessTokenTtlSeconds: number };
export type SignAccessTokenInput = { ttlSeconds?: number };
"#,
    );
    let source = r#"
import { AccessTokenClaims, JwtRuntimeConfig, SignAccessTokenInput } from "./sdk"
export fn validate(seconds: number): number {
    if seconds < 0 { throw Error("negative seconds") } else { seconds }
}
export fn expiry(input: SignAccessTokenInput, config: JwtRuntimeConfig, iat: number): number {
    const ttl = Option.unwrapOr(input.ttlSeconds, config.accessTokenTtlSeconds)
    iat + ttl
}
export fn expired(claims: AccessTokenClaims, now: number): boolean { claims.exp <= now }
export fn premature(claims: AccessTokenClaims, now: number): boolean {
    match claims.nbf { Some(start) -> start > now, None -> false }
}
"#;
    assert!(
        errors(dir.path(), source).is_empty(),
        "{:?}",
        errors(dir.path(), source)
    );
}

#[test]
fn numeric_literal_results_retain_their_foreign_contract() {
    let dir =
        fixture("export type Created = 201; export function created(): Created { return 201; }");
    let source =
        "import { Created, created } from \"./sdk\"\nexport fn status(): Created { created() }";
    assert!(
        errors(dir.path(), source).is_empty(),
        "{:?}",
        errors(dir.path(), source)
    );
}

#[test]
fn intentional_unknown_inputs_are_preserved_without_unchecked_results() {
    let dir = fixture(
        "export function read(): unknown { return null; }\nexport function readAny(): any { return null; }\nexport function inspect(value: unknown): boolean { return value === null; }",
    );
    let valid = "import { inspect } from \"./sdk\"\nexport fn test(value: unknown): boolean { inspect(value) }";
    assert!(
        errors(dir.path(), valid).is_empty(),
        "{:?}",
        errors(dir.path(), valid)
    );
    for function in ["read", "readAny"] {
        let source =
            format!("import {{ {function} }} from \"./sdk\"\nexport const value = {function}()");
        let diagnostics = errors(dir.path(), &source);
        assert!(
            diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code.as_deref() == Some("E059")
                    && diagnostic.message.contains("any or unknown")),
            "{diagnostics:?}"
        );
    }
}

#[test]
fn foreign_defaults_constraints_and_no_infer_remain_ts_owned() {
    let dir = fixture(
        r#"
export type Scope = "read" | "write";
export function choose<T extends string>(choices: T[], fallback: NoInfer<T>): T { return fallback; }
export function empty<T = string>(): T | undefined { return undefined; }
"#,
    );
    let prefix = "import { Scope, choose, empty } from \"./sdk\"\n";
    let valid = format!(
        "{prefix}export fn selected(choices: Array<Scope>): Scope {{ choose(choices, \"read\") }}\nexport fn absent(): Option<string> {{ empty() }}\nexport fn numeric(): Option<number> {{ empty<number>() }}"
    );
    assert!(
        errors(dir.path(), &valid).is_empty(),
        "{:?}",
        errors(dir.path(), &valid)
    );
    let invalid = format!(
        "{prefix}export fn selected(choices: Array<Scope>): Scope {{ choose(choices, \"other\") }}"
    );
    assert!(!errors(dir.path(), &invalid).is_empty());
    let invalid = format!("{prefix}export fn selected(): number {{ choose([1], 2) }}");
    assert!(!errors(dir.path(), &invalid).is_empty());
}

#[test]
fn contextual_map_result_and_schema_handler_types_are_preserved() {
    let dir = fixture(
        r#"
export function map<T, U>(values: T[], callback: (value: T) => U): U[] { return values.map(callback); }
export interface Schema<T> { parse(value: unknown): T; }
export const schema: Schema<{ count: number }> = { parse() { return { count: 1 }; } };
export function handle<T, U>(schema: Schema<T>, callback: (input: T) => U): U { return callback(schema.parse(null)); }
"#,
    );
    let valid = r#"
import { map, schema, handle } from "./sdk"
export fn increment(): Array<number> { map([1, 2], (value) => value + 1) }
export fn count(): number { handle(schema, (input) => input.count + 1) }
"#;
    assert!(
        errors(dir.path(), valid).is_empty(),
        "{:?}",
        errors(dir.path(), valid)
    );
    let invalid = "import { schema, handle } from \"./sdk\"\nexport fn count(): string { handle(schema, (input) => input.count + 1) }";
    assert!(!errors(dir.path(), invalid).is_empty());
}

#[test]
fn intermediate_builder_aliases_keep_independent_projected_members() {
    let dir = fixture(
        r#"
export interface Query { where(value: number): Query; execute(): { count: number; label: string }; }
export function query(): Query { return { where() { return this; }, execute() { return { count: 1, label: "one" }; } }; }
"#,
    );
    let source = r#"
import { query } from "./sdk"
export fn count(): number {
    const start = query()
    const narrowed = start.where(1)
    const row = narrowed.execute()
    const label: string = row.label
    row.count
}
"#;
    assert!(
        errors(dir.path(), source).is_empty(),
        "{:?}",
        errors(dir.path(), source)
    );
}
