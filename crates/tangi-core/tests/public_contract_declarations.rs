#![cfg(feature = "native")]

use std::{collections::BTreeMap, fs, path::Path, process::Command};
use tangi_core::{build::PackageCompiler, interop::native::Project};

#[test]
fn public_declarations_expose_only_exported_contracts_and_methods() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("catalog.ts"),
        "export interface Product { sku: string; stock: number }",
    )
    .unwrap();
    let source = r#"
import trusted { Product } from "./catalog"
internal const secret = "private"
fn normalize(value: string): string { value }
export struct Inventory<K> { key: K, product: Product }
export impl Inventory<K> {
    fn new(key: K, product: Product): Inventory<K> { Inventory { key, product } }
    fn lookup(self, key: K): Option<Product> {
        if self.key == key { Some(self.product) } else { None }
    }
    internal fn secretKey(self): K { self.key }
}
impl Inventory<K> { fn privateKey(self): K { self.key } }
export fn label(product: Product): string { normalize(product.sku) }
"#;
    fs::write(root.join("domain.tg"), source).unwrap();
    let compiler = PackageCompiler::new(root.to_owned()).in_revision();
    let compiled = compiler.compile_file(&root.join("domain.tg"), source.into());
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
    let entry = "export { Inventory, label } from \"./domain\"";
    fs::write(root.join("public.tg"), entry).unwrap();
    let public = compiler.compile_file(&root.join("public.tg"), entry.into());
    assert!(!public.has_errors(), "{:?}", public.diagnostics);
    let emitted = Project::open(root)
        .unwrap()
        .emit(
            &BTreeMap::from([
                ("domain.ts".into(), compiled.code),
                ("public.ts".into(), public.code),
            ]),
            false,
        )
        .unwrap();
    let published = root.join("published");
    fs::create_dir(&published).unwrap();
    for (path, code) in emitted {
        fs::write(published.join(path), code).unwrap();
    }
    fs::write(
        published.join("catalog.d.ts"),
        "export interface Product { sku: string; stock: number }",
    )
    .unwrap();
    fs::write(published.join("consumer.ts"), r#"
import * as domain from './public';
import { Inventory, label } from './public';
import type { Product } from './catalog';
type Equal<A, B> = (<T>() => T extends A ? 1 : 2) extends (<T>() => T extends B ? 1 : 2) ? true : false;
type Assert<T extends true> = T;
type Values = Assert<Equal<keyof typeof domain, 'Inventory' | 'label'>>;
type Methods = Assert<Equal<keyof typeof Inventory, 'new' | 'lookup'>>;
const product: Product = { sku: 'beans', stock: 3 };
const inventory: Inventory<string> = Inventory.new('beans', product);
const found: Product | undefined = Inventory.lookup(inventory, 'beans');
const text: string = label(product);
// @ts-expect-error owner generic parameter remains concrete
Inventory.lookup(inventory, 3);
// @ts-expect-error package-internal method must not be public
Inventory.secretKey(inventory);
// @ts-expect-error file-private method must not be public
Inventory.privateKey(inventory);
// @ts-expect-error hidden implementation helper is not exported
import { normalize } from './public';
// @ts-expect-error package-internal constant is not exported
import { secret } from './public';
// @ts-expect-error generated implementation functions are not public API
import { Inventory__lookup } from './public';
"#).unwrap();
    let checked = Command::new("bun")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../node_modules/typescript/bin/tsc"))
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
        ])
        .arg(published.join("consumer.ts"))
        .output()
        .unwrap();
    assert!(
        checked.status.success(),
        "{}{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
}
