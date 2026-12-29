#![cfg(feature = "native")]

use std::fs;
use tangi_core::build::PackageCompiler;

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
export function requiredNullable(value: { label?: string; required: string | null }): boolean { return !Object.prototype.hasOwnProperty.call(value, "label") && Object.prototype.hasOwnProperty.call(value, "required") && value.required === null; }
"#).unwrap();
    for (body, valid) in [
        ("mixed({ label: None, required: None })", false),
        ("mixed({ label: None })", false),
        ("mixed({ label: None, required: Some(\"bad\") })", false),
        ("wrapped({ label: None })", true),
        ("optional({ label: None })", true),
        ("nullable({ label: None, required: None })", true),
        ("requiredNullable({ label: None, required: null })", true),
        ("requiredNullable({ label: None, required: None })", false),
        (
            "requiredNullable({ label: None, required: Some(\"bad\") })",
            false,
        ),
        ("requiredNullable({ label: None, required: 123 })", false),
    ] {
        let name = body.split('(').next().unwrap();
        let source = format!(
            "import trusted {{ {name} }} from \"./sdk\"\nexport fn run(): boolean {{ {body} }}"
        );
        let compiled = PackageCompiler::new(dir.path().to_owned())
            .in_revision()
            .compile_file(&dir.path().join("main.tg"), source);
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
            if name == "requiredNullable" {
                assert!(messages.contains("string"), "{body}: {messages}");
            } else if !body.contains("Some(") {
                assert!(messages.contains("required"), "{messages}");
            }
            for name in ["toString", "toLocaleString", "valueOf"] {
                assert!(!messages.contains(name), "{messages}");
            }
            if !body.contains("Some(") && name != "requiredNullable" {
                assert!(
                    messages.contains("undefined") && messages.contains("typed TypeScript wrapper"),
                    "{messages}"
                );
            }
        }
    }
}

#[test]
fn explicit_null_is_present_while_optional_none_omits_the_key_at_runtime() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true,"exactOptionalPropertyTypes":true,"target":"ES2022","types":[]}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("sdk.ts"),
        r#"export function inspect(value: { omitted?: string; present: string | null }): boolean {
    return !Object.hasOwn(value, "omitted") && Object.hasOwn(value, "present") && value.present === null;
}
export function nested(value: string | null): string | null { return value; }"#,
    )
    .unwrap();
    let source = r#"import trusted { inspect, nested } from "./sdk"
export fn run(): boolean { inspect({ omitted: None, present: nested(null) }) }"#;
    let compiled = PackageCompiler::new(dir.path().to_owned())
        .in_revision()
        .compile_file(&dir.path().join("main.tg"), source.into());
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
    fs::write(dir.path().join("main.ts"), compiled.code).unwrap();
    fs::write(
        dir.path().join("consumer.ts"),
        r#"import { run } from "./main"; if (run() !== true) throw new Error("null presence or None omission was lost");"#,
    )
    .unwrap();
    let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules/typescript/bin/tsc");
    let strict = std::process::Command::new("bun")
        .arg(tsc)
        .args([
            "--strict",
            "--exactOptionalPropertyTypes",
            "--noEmit",
            "--target",
            "es2022",
            "--module",
            "esnext",
            "--moduleResolution",
            "bundler",
        ])
        .arg(dir.path().join("consumer.ts"))
        .output()
        .unwrap();
    assert!(
        strict.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&strict.stdout),
        String::from_utf8_lossy(&strict.stderr)
    );
    let runtime = std::process::Command::new("bun")
        .arg(dir.path().join("consumer.ts"))
        .output()
        .unwrap();
    assert!(
        runtime.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&runtime.stdout),
        String::from_utf8_lossy(&runtime.stderr)
    );
}
