#![cfg(feature = "native")]

use std::fs;
use tangi_core::build::{CompiledFile, PackageCompiler};

fn compile(body: &str) -> CompiledFile {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("foreign.ts"),
        r#"
export interface Product { sku: string; stock: number }
export function inspect(product: Product): number { return product.stock; }
"#,
    )
    .unwrap();
    let source = format!("import trusted {{ inspect }} from \"./foreign\"\n{body}");
    fs::write(root.join("main.tg"), &source).unwrap();
    let compiled = PackageCompiler::new(root.to_owned())
        .in_revision()
        .compile_file(&root.join("main.tg"), source);
    if !compiled.has_errors() {
        fs::write(root.join("main.ts"), &compiled.code).unwrap();
        let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../node_modules/typescript/bin/tsc");
        let checked = std::process::Command::new("bun")
            .arg(tsc)
            .args([
                "--strict",
                "--exactOptionalPropertyTypes",
                "--noEmit",
                "--skipLibCheck",
                "--target",
                "ES2022",
                "--module",
                "ESNext",
                "--moduleResolution",
                "bundler",
                "--allowImportingTsExtensions",
            ])
            .arg(root.join("main.ts"))
            .output()
            .unwrap();
        assert!(
            checked.status.success(),
            "{}{}",
            String::from_utf8_lossy(&checked.stdout),
            String::from_utf8_lossy(&checked.stderr)
        );
    }
    compiled
}

#[test]
fn tangi_records_satisfy_imported_interfaces_structurally() {
    let compiled = compile(
        r#"
struct Item { sku: string, stock: number, label: string }
export fn named(): number {
    const item = Item { sku: "beans", stock: 3, label: "Beans" }
    inspect(item)
}
export fn literal(): number { inspect({ sku: "beans", stock: 3 }) }
"#,
    );
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
}

#[test]
fn structural_interface_calls_reject_missing_and_incompatible_fields() {
    for value in [
        "{ sku: \"beans\" }",
        "{ sku: \"beans\", stock: \"three\" }",
        "{ sku: \"beans\", stock: 3, label: \"Beans\" }",
    ] {
        let compiled = compile(&format!(
            "export fn invalid(): number {{ inspect({value}) }}"
        ));
        assert!(
            compiled.has_errors(),
            "invalid interface input accepted: {value}"
        );
        assert!(
            compiled
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code.as_deref() == Some("E001")
                    || diagnostic
                        .code
                        .as_deref()
                        .is_some_and(|code| code.starts_with("TS"))),
            "{:?}",
            compiled.diagnostics
        );
    }
}
