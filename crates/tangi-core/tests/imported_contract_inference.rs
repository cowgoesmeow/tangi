#![cfg(feature = "native")]

use std::fs;
use tangi_core::build::PackageCompiler;

fn compile(source: &str) -> tangi_core::build::CompiledFile {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("tsconfig.json"), r#"{"compilerOptions":{"target":"ES2022","strict":true,"lib":["ES2022","DOM"],"types":[]}}"#).unwrap();
    fs::write(
        root.join("catalog.ts"),
        r#"
export function locationOf(request: Request): URL { return new URL(request.url); }
export function respond(): Response { return new Response(); }
export interface PickupInput {
    counter: string;
    actions: string[];
    name?: string | null;
}
export function pickupInput(value: unknown): PickupInput | undefined {
    return undefined;
}
"#,
    )
    .unwrap();
    fs::write(root.join("main.tg"), source).unwrap();
    PackageCompiler::new(root.to_owned())
        .in_revision()
        .compile_file(&root.join("main.tg"), source.into())
}

#[test]
fn imported_result_fields_are_inferred_without_type_import() {
    let compiled = compile(
        r#"
import trusted { pickupInput } from "./catalog"
export fn counter(raw: unknown): Result<string, string> {
    const input = pickupInput(raw) |> Option.toResult("Invalid pickup details.")?
    Ok(input.counter)
}
"#,
    );
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
}

#[test]
fn inferred_imported_fields_reject_wrong_result_types() {
    let compiled = compile(
        r#"
import trusted { pickupInput } from "./catalog"
export fn counter(raw: unknown): Result<number, string> {
    const input = pickupInput(raw) |> Option.toResult("Invalid pickup details.")?
    Ok(input.counter)
}
"#,
    );
    assert!(
        compiled.has_errors(),
        "foreign string field must not become unknown"
    );
}

#[test]
fn global_interfaces_keep_identity_at_imported_function_boundaries() {
    let compiled = compile(
        r#"
import trusted { locationOf, respond } from "./catalog"
export fn handle(request: Request): Response {
    const _url = locationOf(request)
    respond()
}
"#,
    );
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
}
