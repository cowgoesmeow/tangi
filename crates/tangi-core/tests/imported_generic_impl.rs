#![cfg(feature = "native")]

use std::fs;
use tangi_core::build::{CompiledFile, PackageCompiler};

fn compile(body: &str) -> CompiledFile {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("catalog.ts"),
        "export interface Product { sku: string; stock: number }",
    )
    .unwrap();
    let source = format!(
        r#"
import trusted {{ Product }} from "./catalog"
struct Inventory<K> {{ entries: Map<K, Product> }}
impl Inventory<K> {{
    fn lookup(self, key: K): Option<Product> {{
        self.entries |> Map.get(key)
    }}
}}
{body}
"#
    );
    fs::write(root.join("main.tg"), &source).unwrap();
    PackageCompiler::new(root.to_owned())
        .in_revision()
        .compile_file(&root.join("main.tg"), source)
}

#[test]
fn imported_product_survives_generic_impl_lookup() {
    let compiled = compile(
        r#"
export fn lookup(items: Array<Product>, key: string): Option<Product> {
    const inventory: Inventory<string> = Inventory {
        entries: items |> Array.map((product) => (product.sku, product)) |> Map.fromArray,
    }
    inventory.lookup(key)
}
export fn stock(items: Array<Product>, key: string): Option<number> {
    lookup(items, key) |> Option.map((product) => product.stock)
}
"#,
    );
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
}

#[test]
fn imported_product_lookup_rejects_wrong_keys_and_fields() {
    for body in [
        r#"
fn wrongKey(inventory: Inventory<string>): Option<Product> {
    inventory.lookup(42)
}
"#,
        r#"
fn wrongField(inventory: Inventory<string>): Option<string> {
    inventory.lookup("sku") |> Option.map((product) => product.stock)
}
"#,
    ] {
        let compiled = compile(body);
        assert!(
            compiled.has_errors(),
            "invalid lookup must be rejected: {body}"
        );
        assert!(
            compiled
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code.as_deref() == Some("E001")),
            "expected a type mismatch, got {:?}",
            compiled.diagnostics,
        );
    }
}
