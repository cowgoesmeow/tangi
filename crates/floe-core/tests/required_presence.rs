#![cfg(feature = "native")]

use floe_core::build::PackageCompiler;
use std::fs;

fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("tsconfig.json"), r#"{"compilerOptions":{"strict":true,"exactOptionalPropertyTypes":true,"types":[]}}"#).unwrap();
    fs::write(dir.path().join("sdk.ts"), r#"
export type Required = { id: number; value: number | undefined };
export type NullableRequired = { id: number; value: number | null | undefined };
export function required(input: Required): boolean { return Object.hasOwn(input, 'value'); }
export function nullable(input: NullableRequired): boolean { return Object.hasOwn(input, 'value'); }
export function optional(input: { id: number; value?: number }): boolean { return Object.hasOwn(input, 'value'); }
export function optionalNullable(input: { id: number; value?: number | null }): boolean { return Object.hasOwn(input, 'value'); }
export function nested(input: { child: NullableRequired }): boolean { return Object.hasOwn(input.child, 'value'); }
export function rest(...inputs: Required[]): boolean { return inputs.every(input => Object.hasOwn(input, 'value')); }
export function readRequired(): Required { return { id: 1, value: undefined }; }
export function readNullable(): NullableRequired { return { id: 1, value: null }; }
export function readOptionalNullable(): { id: number; value?: number | null } { return { id: 1, value: null }; }
export function array(input: NullableRequired[]): boolean { return input.every(item => Object.hasOwn(item, 'value')); }
export const api = { accept: required, acceptNullable: nullable };
export function optionalChild(input: { child: NullableRequired | undefined }): boolean { return input.child === undefined || Object.hasOwn(input.child, 'value'); }
"#).unwrap();
    dir
}

#[test]
fn required_undefined_capable_foreign_keys_cannot_be_omitted() {
    let dir = project();
    for (body, valid) in [
        ("required({ id: 1 })", false),
        ("nullable({ id: 1 })", false),
        ("let input = { id: 1 }\nrequired(input)", false),
        ("let input = { id: 1 }\nnullable(input)", false),
        ("nested({ child: { id: 1 } })", false),
        ("let child = { id: 1 }\nnested({ child: child })", false),
        ("rest({ id: 1 })", false),
        ("required({ id: 1, value: None })", true),
        ("nullable({ id: 1, value: None })", true),
        ("nullable({ id: 1, value: Some(null) })", true),
        ("required({ id: 1, value: Some(1) })", true),
        ("optional({ id: 1 })", true),
        ("optionalNullable({ id: 1 })", true),
        ("required(readRequired())", true),
        ("nullable(readNullable())", true),
        ("optionalNullable(readOptionalNullable())", true),
        ("const input = readOptionalNullable()\noptionalNullable(input)", true),
        ("optionalChild({ child: Some({ id: 1 }) })", false),
        ("optionalChild({ child: Some({ id: 1, value: None }) })", true),
        ("optionalChild({ child: None })", true),
    ] {
        let imports = ["required", "nullable", "optional", "optionalNullable", "nested", "rest", "readRequired", "readNullable", "readOptionalNullable", "optionalChild"]
            .into_iter()
            .filter(|name| body.contains(&format!("{name}(")))
            .collect::<Vec<_>>()
            .join(", ");
        let source = format!("import trusted {{ {imports} }} from \"./sdk\"\nexport fn run(): boolean {{ {body} }}");
        let compiled = PackageCompiler::new(dir.path().to_owned())
            .in_revision()
            .compile_file(&dir.path().join("main.fl"), source);
        assert_eq!(!compiled.has_errors(), valid, "{body}: {:?}", compiled.diagnostics);
        if !valid {
            assert!(compiled.diagnostics.iter().any(|d| d.message.contains("value")), "{body}: {:?}", compiled.diagnostics);
        }
    }
}

#[test]
fn member_calls_and_nested_named_records_preserve_required_keys() {
    let dir = project();
    for (imports, source, valid) in [
        ("api", "export fn run(): boolean { api.accept({ id: 1 }) }", false),
        ("api", "export fn run(): boolean { api.acceptNullable({ id: 1 }) }", false),
        ("api", "export fn run(): boolean { api.accept({ id: 1, value: None }) }", true),
        ("api", "export fn run(): boolean { api.acceptNullable({ id: 1, value: Some(null) }) }", true),
        ("nested", "type Child = { id: number }\nexport fn run(child: Child): boolean { nested({ child: child }) }", false),
        ("array", "type Child = { id: number }\nexport fn run(child: Child): boolean { array([child]) }", false),
        ("nested", "type Child = { id: number, value: Option<number | null> }\nexport fn run(child: Child): boolean { nested({ child: child }) }", true),
        ("array", "type Child = { id: number, value: Option<number | null> }\nexport fn run(child: Child): boolean { array([child]) }", true),
    ] {
        let source = format!("import trusted {{ {imports} }} from \"./sdk\"\n{source}");
        let compiled = PackageCompiler::new(dir.path().to_owned())
            .in_revision()
            .compile_file(&dir.path().join("main.fl"), source);
        assert_eq!(!compiled.has_errors(), valid, "{imports}: {:?}", compiled.diagnostics);
        if !valid {
            assert!(compiled.diagnostics.iter().any(|d| d.message.contains("value")), "{:?}", compiled.diagnostics);
        }
    }
}
