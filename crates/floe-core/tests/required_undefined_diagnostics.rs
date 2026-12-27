#![cfg(feature = "native")]

use floe_core::build::PackageCompiler;
use std::fs;

#[test]
fn required_undefined_reports_the_field_without_object_prototype_members() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true,"exactOptionalPropertyTypes":true,"types":[]}}"#,
    )
    .unwrap();
    fs::write(dir.path().join("sdk.ts"), r#"
export function mixed(value: { label?: string; required: undefined }): boolean { return value.required === undefined; }
export function wrapped(value: { label?: string }): boolean { return mixed({ ...value, required: undefined }); }
export function optional(value: { label?: string }): boolean { return true; }
export function nullable(value: { label?: string; required: string | undefined }): boolean { return true; }
"#).unwrap();
    for (body, valid) in [
        ("mixed({ label: None, required: None })", false),
        ("mixed({ label: None })", false),
        ("mixed({ label: None, required: Some(\"bad\") })", false),
        ("wrapped({ label: None })", true),
        ("optional({ label: None })", true),
        ("nullable({ label: None, required: None })", true),
    ] {
        let name = body.split('(').next().unwrap();
        let source = format!(
            "import trusted {{ {name} }} from \"./sdk\"\nexport fn run(): boolean {{ {body} }}"
        );
        let compiled = PackageCompiler::new(dir.path().to_owned())
            .in_revision()
            .compile_file(&dir.path().join("main.fl"), source);
        assert_eq!(
            !compiled.has_errors(),
            valid,
            "{body}: {:?}",
            compiled.diagnostics
        );
        if !valid {
            let messages = compiled
                .diagnostics
                .iter()
                .map(|d| d.message.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            if !body.contains("Some(") {
                assert!(messages.contains("required"), "{messages}");
            }
            for name in ["toString", "toLocaleString", "valueOf"] {
                assert!(!messages.contains(name), "{messages}");
            }
            if !body.contains("Some(") {
                assert!(
                    messages.contains("undefined") && messages.contains("typed TypeScript wrapper"),
                    "{messages}"
                );
            }
        }
    }
}
