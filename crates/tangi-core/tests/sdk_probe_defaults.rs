#![cfg(feature = "native")]

use std::fs;
use tangi_core::build::PackageCompiler;

#[test]
fn sdk_arguments_honor_local_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("sdk.ts"),
        "export function consume(value: string): string { return value; }",
    )
    .unwrap();
    let source = r#"
import trusted { consume } from "./sdk"
fn initial(value: string = "ready"): string { value }
fn select(prefix: string = "prefix", value: string): string { value }
export fn nested(): string { consume(initial()) }
export fn nonTrailing(): string { consume(select(prefix: "chosen", value: "selected")) }
export fn explicit(): string { consume(initial(value: "given")) }
"#;
    fs::write(root.join("main.tg"), source).unwrap();
    let compiled = PackageCompiler::new(root.to_owned())
        .in_revision()
        .compile_file(&root.join("main.tg"), source.into());
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
    assert!(compiled.code.contains("initial()"), "{}", compiled.code);
    let invalid = "import trusted { consume } from \"./sdk\"\nfn initial(value: number = 1): number { value }\nexport fn nested(): string { consume(initial()) }\n";
    fs::write(root.join("main.tg"), invalid).unwrap();
    let rejected = PackageCompiler::new(root.to_owned())
        .in_revision()
        .compile_file(&root.join("main.tg"), invalid.into());
    assert!(rejected.has_errors(), "{:?}", rejected.diagnostics);
    assert!(
        rejected
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code.as_deref() == Some("TS2345")),
        "{:?}",
        rejected.diagnostics
    );
}

#[test]
fn nontrailing_callback_defaults_preserve_return_types() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("sdk.ts"),
        "export function consume(value: string): string { return value; }\n",
    )
    .unwrap();
    let source = r#"
import trusted { consume } from "./sdk"
fn select(callback: () -> string = () => "ready", suffix: string): string {
    callback() + suffix
}
export fn run(): string { consume(select(callback: () => "chosen", suffix: "!")) }
"#;
    fs::write(root.join("main.tg"), source).unwrap();
    let compiled = PackageCompiler::new(root.to_owned())
        .in_revision()
        .compile_file(&root.join("main.tg"), source.into());
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
}
