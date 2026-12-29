#![cfg(feature = "native")]

use floe_core::build::PackageCompiler;
use std::fs;

fn compile(source: &str) -> floe_core::build::CompiledFile {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("catalog.ts"), r#"
export interface PickupInput {
    counter: string;
    actions: string[];
    name?: string | null;
}
export function pickupInput(value: unknown): PickupInput | undefined {
    return undefined;
}
"#).unwrap();
    fs::write(root.join("main.fl"), source).unwrap();
    PackageCompiler::new(root.to_owned())
        .in_revision()
        .compile_file(&root.join("main.fl"), source.into())
}

#[test]
fn imported_result_fields_are_inferred_without_type_import() {
    let compiled = compile(r#"
import trusted { pickupInput } from "./catalog"
export fn counter(raw: unknown): Result<string, string> {
    const input = pickupInput(raw) |> Option.toResult("Invalid pickup details.")?
    Ok(input.counter)
}
"#);
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
}

#[test]
fn inferred_imported_fields_reject_wrong_result_types() {
    let compiled = compile(r#"
import trusted { pickupInput } from "./catalog"
export fn counter(raw: unknown): Result<number, string> {
    const input = pickupInput(raw) |> Option.toResult("Invalid pickup details.")?
    Ok(input.counter)
}
"#);
    assert!(compiled.has_errors(), "foreign string field must not become unknown");
}
