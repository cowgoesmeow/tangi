#![cfg(feature = "native")]

use floe_core::build::PackageCompiler;
use std::fs;

fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("tsconfig.json"), r#"{"compilerOptions":{"strict":true,"exactOptionalPropertyTypes":true,"types":[]}}"#).unwrap();
    fs::write(dir.path().join("sdk.ts"), r#"
export type Required = { value: number | undefined };
export type NullableRequired = { value: number | null | undefined };
export function required(input: Required): boolean { return Object.hasOwn(input, 'value'); }
export function nullable(input: NullableRequired): boolean { return Object.hasOwn(input, 'value'); }
export function optional(input: { value?: number }): boolean { return Object.hasOwn(input, 'value'); }
export function optionalNullable(input: { value?: number | null }): boolean { return Object.hasOwn(input, 'value'); }
export function nested(input: { child: NullableRequired }): boolean { return Object.hasOwn(input.child, 'value'); }
export function rest(...inputs: Required[]): boolean { return inputs.every(input => Object.hasOwn(input, 'value')); }
export function readRequired(): Required { return { value: undefined }; }
export function readNullable(): NullableRequired { return { value: null }; }
"#).unwrap();
    dir
}

#[test]
fn required_undefined_capable_foreign_keys_cannot_be_omitted() {
    let dir = project();
    for (body, valid) in [
        ("required({})", false),
        ("nullable({})", false),
        ("let input = {}\nrequired(input)", false),
        ("let input = {}\nnullable(input)", false),
        ("nested({ child: {} })", false),
        ("let child = {}\nnested({ child: child })", false),
        ("rest({})", false),
        ("required({ value: None })", true),
        ("nullable({ value: None })", true),
        ("nullable({ value: Some(null) })", true),
        ("required({ value: Some(1) })", true),
        ("optional({})", true),
        ("optionalNullable({})", true),
        ("required(readRequired())", true),
        ("nullable(readNullable())", true),
    ] {
        let imports = ["required", "nullable", "optional", "optionalNullable", "nested", "rest", "readRequired", "readNullable"]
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
