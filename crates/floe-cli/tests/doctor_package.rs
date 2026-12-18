use std::fs;
use std::path::Path;
use std::process::Command;

use serde_json::json;

fn library() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("lib")).unwrap();
    fs::write(root.join("lib/index.js"), "export { n } from './n.js';").unwrap();
    fs::write(root.join("lib/index.d.ts"), "export { n } from './n.js';").unwrap();
    fs::write(root.join("lib/n.js"), "export const n = 1;").unwrap();
    fs::write(root.join("lib/n.d.ts"), "export declare const n: number;").unwrap();
    fs::write(
        root.join("lib/help.js"),
        "throw Error('must not evaluate');",
    )
    .unwrap();
    fs::write(root.join("lib/help.d.ts"), "export {};").unwrap();
    let package = json!({
        "name":"@fixture/example", "type":"module", "version":"1.0.0", "files":["lib"],
        "exports": {
            ".":{"types":"./lib/index.d.ts","import":"./lib/index.js"},
            "./support":{"types":"./lib/help.d.ts","import":"./lib/help.js"},
            "./parts/*":{"types":"./lib/*.d.ts","import":"./lib/*.js"}
        },
        "scripts":{"prepack":"exit 1"},
        "devDependencies":{"dequal":"2.0.3"}
    });
    fs::write(root.join("package.json"), package.to_string()).unwrap();
    tmp
}

fn verify(root: &Path, success: bool, expected: &str) {
    // Load the repo's locked TypeScript from the producer, never inside the consumer.
    let modules = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../node_modules");
    let result = Command::new(env!("CARGO_BIN_EXE_floe"))
        .current_dir(root.join("lib"))
        .env("NODE_PATH", modules)
        .args(["doctor", "--package"])
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(result.status.success(), success, "{text}");
    assert!(text.contains(expected), "{text}");
    assert_eq!(fs::read_dir(root).unwrap().count(), 2);
}

#[test]
fn resolves_scoped_exports_without_executing_hooks_or_library_code() {
    let tmp = library();
    verify(tmp.path(), true, "@fixture/example/parts/n");
}

#[test]
fn missing_subpath_and_private_declaration_import_fail_outside_workspace() {
    let tmp = library();
    let root = tmp.path();
    let path = root.join("package.json");
    let mut pkg: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    pkg["files"] = json!(["lib/index.*", "lib/n.*"]);
    fs::write(&path, pkg.to_string()).unwrap();
    verify(root, false, "@fixture/example/support");
    pkg["files"] = json!(["lib"]);
    fs::write(&path, pkg.to_string()).unwrap();
    fs::write(root.join("lib/help.d.ts"), "export * from './private.js';").unwrap();
    verify(root, false, "./private.js");
}

#[test]
fn catches_dev_only_imports_and_stale_helper_exports() {
    let tmp = library();
    let root = tmp.path();
    fs::write(
        root.join("lib/n.js"),
        "export const n = () => import('dequal');",
    )
    .unwrap();
    verify(root, false, "dequal");
    let path = root.join("package.json");
    let mut pkg: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    pkg["exports"]["./helpers"] = json!({"import":"./lib/floe-helpers.js"});
    fs::write(path, pkg.to_string()).unwrap();
    verify(root, false, "Stale ./helpers");
}
