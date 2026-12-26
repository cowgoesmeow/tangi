#![cfg(feature = "native")]

use floe_core::build::PackageCompiler;
use std::fs;

fn fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("states.ts"),
        r#"
export const states: Map<string, string> = new Map([["ready", "yes"]]);
export const inferred = new Map([["ready", 1]]);
type Alias<K, V> = Map<K, V>;
export const aliased: Alias<string, boolean> = new Map();
export const readonly: ReadonlyMap<string, string> = states;
export const fake = { get: (key: string) => key, has: (key: string) => true };
"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("shadow.ts"),
        r#"
interface Map<K, V> { get(key: K): V; has(key: K): boolean }
export declare const shadow: Map<string, string>;
"#,
    )
    .unwrap();
    dir
}

fn compile(root: &std::path::Path, imports: &str, body: &str) -> floe_core::build::CompiledFile {
    let source = format!("{imports}\n{body}\n");
    let path = root.join("main.fl");
    fs::write(&path, &source).unwrap();
    PackageCompiler::new(root.to_owned())
        .in_revision()
        .compile_file(&path, source)
}

#[test]
fn imported_standard_maps_keep_key_value_identity_and_typescript_methods() {
    let dir = fixture();
    let result = compile(
        dir.path(),
        "import { states, inferred, aliased } from \"./states\"",
        r#"
export fn lookup(key: string): Option<string> { Map.get(states, key) }
export fn present(key: string): boolean { Map.has(states, key) }
export fn numeric(key: string): Option<number> { Map.get(inferred, key) }
export fn alias(key: string): Option<boolean> { Map.get(aliased, key) }
export fn method(key: string): Option<string> { states.get(key) }
export fn methodHas(key: string): boolean { states.has(key) }
export fn update(key: string, value: string): Map<string, string> { Map.set(states, key, value) }
export fn keys(): Array<string> { Map.keys(states) }
 "#,
    );
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
    fs::write(dir.path().join("main.ts"), &result.code).unwrap();
    let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules/typescript/bin/tsc");
    let checked = std::process::Command::new("bun")
        .arg(tsc)
        .args([
            "--noEmit",
            "--strict",
            "--target",
            "ES2022",
            "--module",
            "ESNext",
            "--moduleResolution",
            "bundler",
            "--skipLibCheck",
        ])
        .arg(dir.path().join("main.ts"))
        .output()
        .unwrap();
    assert!(
        checked.status.success(),
        "{}{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
}

#[test]
fn imported_maps_reject_wrong_keys_values_and_mutable_map_impostors() {
    let dir = fixture();
    for (name, body) in [
        (
            "states",
            "export fn wrongKey(): Option<string> { Map.get(states, 1) }",
        ),
        (
            "states",
            "export fn wrongValue(): Option<number> { Map.get(states, \"ready\") }",
        ),
        (
            "states",
            "export fn wrongSet() { Map.set(states, \"ready\", 1) }",
        ),
        (
            "readonly",
            "export fn readOnly(): boolean { Map.has(readonly, \"ready\") }",
        ),
        (
            "fake",
            "export fn structural(): boolean { Map.has(fake, \"ready\") }",
        ),
        (
            "shadow",
            "export fn shadowed(): boolean { Map.has(shadow, \"ready\") }",
        ),
    ] {
        let module = if name == "shadow" { "shadow" } else { "states" };
        let result = compile(
            dir.path(),
            &format!("import {{ {name} }} from \"./{module}\""),
            body,
        );
        assert!(result.has_errors(), "accepted {body}");
    }
}
