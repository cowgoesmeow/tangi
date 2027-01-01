use std::fs;
use std::path::Path;
use std::process::{Command, Output};

fn put(root: &Path, path: &str, source: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, source).unwrap();
}

fn build(root: &Path, extra: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root)
        .args([
            "build",
            "src",
            "--emit",
            "js",
            "--root-dir",
            "src",
            "--out-dir",
            "dist",
        ])
        .args(extra)
        .output()
        .unwrap()
}

fn success(output: Output) {
    assert!(output.status.success(), "{output:?}");
}

fn fixture(root: &Path) {
    put(root, "package.json", r#"{"type":"module"}"#);
    put(
        root,
        "src/edge.ts",
        "export class DomainError extends Error {}\nlet calls = 0;\nexport function failure(): Error { return new DomainError('mixed'); }\nexport function tick(): number { return ++calls; }\n",
    );
    put(
        root,
        "src/operation.tg",
        "import { failure, tick } from \"./edge\"\nexport fn failureFromTangi(): Error { failure() }\nexport fn tickFromTangi(): number { tick() }\n",
    );
}

#[test]
fn default_js_preserves_host_classes_singletons_and_owned_outputs() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fixture(root);
    success(build(root, &[]));
    assert!(!root.join("dist/edge.js").exists());
    assert!(!root.join("dist/edge.d.ts").exists());
    put(
        root,
        "consumer.ts",
        "import { DomainError, tick } from './src/edge.ts';\nimport { failureFromTangi, tickFromTangi } from './dist/operation.js';\nif (!(failureFromTangi() instanceof DomainError)) throw new Error('split class');\nif (tickFromTangi() !== 1 || tick() !== 2) throw new Error('split singleton');\n",
    );
    success(
        Command::new("bun")
            .current_dir(root)
            .arg("consumer.ts")
            .output()
            .unwrap(),
    );
    // Switching modes must remove only outputs from the old owned graph.
    success(build(root, &["--dependencies", "emit"]));
    assert!(root.join("dist/edge.js").is_file());
    put(root, "dist/handwritten.js", "export const keep = true;\n");
    success(build(root, &["--dependencies", "preserve"]));
    assert!(!root.join("dist/edge.js").exists());
    assert!(root.join("dist/handwritten.js").is_file());
}

#[test]
fn repeat_builds_distinguish_owned_typescript_from_host_sources() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    put(root, "package.json", r#"{"type":"module"}"#);
    put(root, "src/value.tg", "export fn value(): number { 42 }\n");
    put(
        root,
        "src/main.tg",
        "import { value } from \"./value\"\nexport fn answer(): number { value() }\n",
    );
    for _ in 0..2 {
        success(
            Command::new(env!("CARGO_BIN_EXE_tangi"))
                .current_dir(root)
                .args(["build", "src", "--root-dir", "src", "--out-dir", "src"])
                .output()
                .unwrap(),
        );
        success(build(root, &[]));
    }
    let output = fs::read_to_string(root.join("dist/main.js")).unwrap();
    assert!(output.contains("./value.js"), "{output}");
    assert!(!output.contains("../src/value.ts"), "{output}");
}

#[test]
fn emit_mode_is_standalone_and_manifest_mode_can_be_overridden() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fixture(root);
    put(
        root,
        "package.json",
        r#"{"type":"module","tangi":{"dependencies":"emit"}}"#,
    );
    success(build(root, &[]));
    put(
        root,
        "dist/consumer.js",
        "import { DomainError, tick } from './edge.js';\nimport { failureFromTangi, tickFromTangi } from './operation.js';\nif (!(failureFromTangi() instanceof DomainError)) throw new Error('split class');\nif (tickFromTangi() !== 1 || tick() !== 2) throw new Error('split singleton');\n",
    );
    fs::remove_dir_all(root.join("src")).unwrap();
    success(
        Command::new("bun")
            .current_dir(root)
            .arg("dist/consumer.js")
            .output()
            .unwrap(),
    );
    fixture(root);
    put(
        root,
        "package.json",
        r#"{"type":"module","tangi":{"dependencies":"invalid"}}"#,
    );
    let invalid = build(root, &[]);
    assert!(!invalid.status.success());
    assert!(
        String::from_utf8_lossy(&invalid.stderr)
            .contains("tangi.dependencies must be preserve or emit")
    );
    success(build(root, &["--dependencies", "preserve"]));
    assert!(!root.join("dist/edge.js").exists());
}

#[test]
fn preserve_owns_only_tangi_roots_but_keeps_host_diagnostics() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    put(root, "package.json", r#"{"type":"module"}"#);
    put(root, "generated/value.js", "export const value = 42;\n");
    put(
        root,
        "generated/value.d.ts",
        "export declare const value: number;\n",
    );
    put(
        root,
        "host/edge.ts",
        "export { value } from '../generated/value.js';\n",
    );
    put(
        root,
        "src/operation.tg",
        "import { value } from \"../host/edge\"\nexport fn answer(): number { value }\n",
    );
    success(build(root, &[]));
    put(
        root,
        "consumer.ts",
        "import { answer } from './dist/operation.js'; if (answer() !== 42) throw new Error('wrong host');\n",
    );
    success(
        Command::new("bun")
            .current_dir(root)
            .arg("consumer.ts")
            .output()
            .unwrap(),
    );
    let deployment = build(root, &["--dependencies", "emit"]);
    assert!(!deployment.status.success());
    assert!(String::from_utf8_lossy(&deployment.stderr).contains("root-dir"));
    put(
        root,
        "host/edge.ts",
        "export const value: number = 'invalid';\n",
    );
    assert!(
        !build(root, &[]).status.success(),
        "preserving a host must not suppress its TypeScript diagnostics"
    );
    put(root, "host/edge.tg", "export const value = 42\n");
    fs::remove_file(root.join("host/edge.ts")).unwrap();
    let escaped = build(root, &[]);
    assert!(!escaped.status.success());
    assert!(String::from_utf8_lossy(&escaped.stderr).contains("root-dir"));
}

#[test]
fn preserve_type_edges_do_not_emit_runtime_imports_or_copy_host_facades() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    put(root, "package.json", r#"{"type":"module"}"#);
    put(
        root,
        "host/catalog.ts",
        "export interface Catalog { value: number }\nexport { value } from '../generated/value.js';\n",
    );
    put(
        root,
        "generated/value.js",
        "throw new Error('type-only host executed');\n",
    );
    put(
        root,
        "generated/value.d.ts",
        "export declare const value: number;\n",
    );
    put(
        root,
        "src/operation.tg",
        "import { Catalog } from \"../host/catalog\"\nexport fn accept(item: Catalog): Catalog { item }\n",
    );
    success(build(root, &[]));
    let js = fs::read_to_string(root.join("dist/operation.js")).unwrap();
    assert!(!js.contains("catalog"), "{js}");
    let declaration = fs::read_to_string(root.join("dist/operation.d.ts")).unwrap();
    assert!(declaration.contains("../host/catalog.ts"), "{declaration}");
    assert!(!root.join("dist/catalog.js").exists());
    put(
        root,
        "consumer.ts",
        "import { accept } from './dist/operation.js'; const value = { value: 42 }; if (accept(value) !== value) throw new Error('copied record');\n",
    );
    success(
        Command::new("bun")
            .current_dir(root)
            .arg("consumer.ts")
            .output()
            .unwrap(),
    );
}

#[test]
fn preserve_leaves_npm_requests_external() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    put(root, "package.json", r#"{"type":"module"}"#);
    put(
        root,
        "node_modules/fixture/package.json",
        r#"{"name":"fixture","type":"module","exports":{"types":"./index.d.ts","default":"./index.js"}}"#,
    );
    put(
        root,
        "node_modules/fixture/index.d.ts",
        "export declare function value(): number;\n",
    );
    put(
        root,
        "node_modules/fixture/index.js",
        "export const value = () => 42;\n",
    );
    put(
        root,
        "src/operation.tg",
        "import { value } from \"fixture\"\nexport fn answer(): number { value() }\n",
    );
    for mode in ["preserve", "emit"] {
        success(build(root, &["--dependencies", mode]));
        let js = fs::read_to_string(root.join("dist/operation.js")).unwrap();
        assert!(
            js.contains("\"fixture\"") || js.contains("'fixture'"),
            "{js}"
        );
        assert!(!root.join("dist/node_modules").exists());
    }
}

#[test]
fn typescript_rebases_declaration_only_edges_without_a_runtime_module() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    put(
        root,
        "src/api.d.ts",
        "export type Item = { label: string };\n",
    );
    put(
        root,
        "src/main.tg",
        "import { Item } from \"./api\"\nexport fn label(item: Item): string { item.label }\n",
    );
    success(
        Command::new(env!("CARGO_BIN_EXE_tangi"))
            .current_dir(root)
            .args(["build", "src", "--out-dir", "dist"])
            .output()
            .unwrap(),
    );
    for path in ["dist/src/main.ts", "dist/src/main.d.tg.ts"] {
        let output = fs::read_to_string(root.join(path)).unwrap();
        assert!(output.contains("../../src/api"), "{path}: {output}");
    }
}

#[test]
fn default_typescript_output_preserves_hosts_without_an_explicit_root() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fixture(root);
    success(
        Command::new(env!("CARGO_BIN_EXE_tangi"))
            .current_dir(root)
            .args(["build", "src", "--out-dir", "dist"])
            .output()
            .unwrap(),
    );
    put(
        root,
        "consumer.ts",
        "import { DomainError, tick } from './src/edge.ts';\nimport { failureFromTangi, tickFromTangi } from './dist/src/operation.ts';\nif (!(failureFromTangi() instanceof DomainError)) throw new Error('split class');\nif (tickFromTangi() !== 1 || tick() !== 2) throw new Error('split singleton');\n",
    );
    success(
        Command::new("bun")
            .current_dir(root)
            .arg("consumer.ts")
            .output()
            .unwrap(),
    );
    assert!(!root.join("dist/src/edge.ts").exists());
}

#[test]
fn explicit_tangi_import_reports_conflicting_host_virtual_identity() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    put(root, "package.json", r#"{"type":"module"}"#);
    put(root, "src/edge.tg", "export fn value(): number { 42 }\n");
    let original = "export const hostState = { calls: 0 };\n";
    put(root, "src/edge.ts", original);
    put(
        root,
        "src/operation.tg",
        "import { value } from \"./edge.tg\"\nexport fn answer(): number { value() }\n",
    );
    for mode in ["preserve", "emit"] {
        let output = build(root, &["--dependencies", mode]);
        assert!(!output.status.success(), "{mode}: {output:?}");
        let message = String::from_utf8_lossy(&output.stderr);
        assert!(message.contains("src/edge.tg"), "{message}");
        assert!(message.contains("src/edge.ts"), "{message}");
        assert!(message.contains("identities conflict"), "{message}");
        assert!(message.contains("rename or move"), "{message}");
        assert_eq!(
            fs::read_to_string(root.join("src/edge.ts")).unwrap(),
            original
        );
    }
    fs::rename(root.join("src/edge.ts"), root.join("src/host.ts")).unwrap();
    success(build(root, &[]));
}
