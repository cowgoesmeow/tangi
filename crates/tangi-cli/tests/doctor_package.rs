use std::fs;
use std::path::Path;
use std::process::Command;

use serde_json::json;

fn library() -> tempfile::TempDir {
    // Producer sees the workspace's locked TypeScript and dev-only dequal.
    let tmp = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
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
    let before = fs::read_dir(root).unwrap().count();
    let result = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root.join("lib"))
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
    assert_eq!(fs::read_dir(root).unwrap().count(), before);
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
    pkg["exports"]["./helpers"] = json!("./lib/tangi-helpers.js");
    fs::write(path, pkg.to_string()).unwrap();
    verify(root, false, "Stale ./helpers");
}

#[test]
fn omitted_wildcard_runtime_and_commonjs_leak_fail() {
    let tmp = library();
    let root = tmp.path();
    fs::write(root.join("lib/other.d.ts"), "export {};").unwrap();
    verify(root, false, "example/parts/other");
    let path = root.join("package.json");
    let mut pkg: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    pkg["exports"]["./parts/*"] = json!("./lib/*.js");
    fs::write(path, pkg.to_string()).unwrap();
    verify(root, false, "example/parts/other");
    fs::write(root.join("lib/other.js"), "import './dep.cjs';").unwrap();
    fs::write(root.join("lib/dep.cjs"), "require('dequal');").unwrap();
    verify(root, false, "dequal");
}

#[test]
fn rejects_temporary_consumers_inside_the_producer() {
    let tmp = library();
    let result = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(tmp.path())
        .env("TMPDIR", tmp.path())
        .env("TEMP", tmp.path())
        .env("TMP", tmp.path())
        .args(["doctor", "--package"])
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("outside the project"));
}

#[test]
fn declaration_values_must_exist_without_evaluating_esm() {
    let tmp = library();
    let root = tmp.path();
    fs::write(root.join("lib/n.d.ts"),
        "export declare const n: number; export interface Shape {} export declare const missing: number;").unwrap();
    verify(root, false, "Missing runtime export missing");
    fs::write(
        root.join("lib/n.d.ts"),
        "export declare const n: number; export interface Shape {}",
    )
    .unwrap();
    fs::write(
        root.join("lib/index.js"),
        "export { n as default, n } from './n.js'; throw Error('never execute');",
    )
    .unwrap();
    fs::write(
        root.join("lib/index.d.ts"),
        "export { n as default, n } from './n.js'; export type { Shape } from './n.js';",
    )
    .unwrap();
    verify(root, true, "Doctor: Node");
    fs::write(root.join("lib/index.js"), "export { n } from './n.js';").unwrap();
    verify(root, false, "Missing runtime export default");
}

#[test]
fn nested_conditional_patterns_respect_private_exclusions() {
    let tmp = library();
    let root = tmp.path();
    let path = root.join("package.json");
    let mut pkg: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    pkg["exports"]["./parts/*"] = json!({
        "node": {"import": {"types": "./lib/*.d.ts", "default": "./lib/*.js"}},
        "default": "./lib/*.js"
    });
    pkg["exports"]["./parts/private"] = serde_json::Value::Null;
    fs::write(path, pkg.to_string()).unwrap();
    fs::write(
        root.join("lib/private.d.ts"),
        "export declare const secret: number;",
    )
    .unwrap();
    verify(root, true, "@fixture/example/parts/n");
    fs::write(root.join("lib/absent.d.ts"), "export {};").unwrap();
    verify(root, false, "example/parts/absent");
}

#[test]
fn commonjs_dynamic_values_are_not_rejected_as_missing_esm_exports() {
    let tmp = library();
    let root = tmp.path();
    fs::write(
        root.join("lib/dynamic.cjs"),
        "module.exports = Object.fromEntries([['dynamic', 1]]);",
    )
    .unwrap();
    fs::write(
        root.join("lib/dynamic.d.cts"),
        "export declare const dynamic: number;",
    )
    .unwrap();
    let path = root.join("package.json");
    let mut pkg: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    pkg["exports"]["./dynamic"] = json!({
        "types": "./lib/dynamic.d.cts", "default": "./lib/dynamic.cjs"
    });
    fs::write(path, pkg.to_string()).unwrap();
    verify(root, true, "Doctor: Node");
}

#[cfg(unix)]
#[test]
fn linked_transitive_dependencies_are_checked_from_independent_archives() {
    use std::os::unix::fs::symlink;
    let tmp = library();
    let root = tmp.path();
    let path = root.join("package.json");
    let mut pkg: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    pkg["workspaces"] = json!(["linked", "transitive"]);
    pkg["dependencies"] = json!({"linked": "workspace:*"});
    pkg["files"] = json!(["lib", "public.js", "public.d.ts"]);
    pkg["exports"]["./*"] = json!({"types": "./*.d.ts", "import": "./*.js"});
    fs::write(root.join("public.js"), "export const publicValue = 1;").unwrap();
    fs::write(
        root.join("public.d.ts"),
        "export declare const publicValue: number;",
    )
    .unwrap();
    fs::write(path, pkg.to_string()).unwrap();
    fs::write(
        root.join("lib/n.js"),
        "import { value } from 'linked'; export const n = value;",
    )
    .unwrap();
    for (name, dependencies, code) in [
        (
            "linked",
            json!({"transitive": "workspace:*"}),
            "export { value } from 'transitive';",
        ),
        ("transitive", json!({}), "export const value = 1;"),
    ] {
        let dir = root.join(name);
        fs::create_dir_all(dir.join("dist")).unwrap();
        fs::write(dir.join("dist/index.js"), code).unwrap();
        fs::write(
            dir.join("dist/index.d.ts"),
            "export declare const value: number;",
        )
        .unwrap();
        fs::write(
            dir.join("package.json"),
            json!({
                "name": name, "version": "1.0.0", "type": "module",
                "files": ["dist"], "dependencies": dependencies,
                "exports": {"types": "./dist/index.d.ts", "import": "./dist/index.js"},
                "scripts": {"prepack": "exit 1"}
            })
            .to_string(),
        )
        .unwrap();
    }
    fs::create_dir(root.join("node_modules")).unwrap();
    symlink(root.join("linked"), root.join("node_modules/linked")).unwrap();
    symlink(
        root.join("transitive"),
        root.join("node_modules/transitive"),
    )
    .unwrap();
    verify(root, true, "Doctor: Node");
    let transitive = root.join("transitive");
    let manifest = transitive.join("package.json");
    let mut dependency: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    dependency["files"] = json!(["dist/index.d.ts"]);
    fs::write(manifest, dependency.to_string()).unwrap();
    // The source file still exists through the workspace link but not in its pack.
    verify(root, false, "transitive");
}

#[test]
fn unresolved_runtime_reexport_binding_fails_without_public_internal_entry() {
    let tmp = library();
    let root = tmp.path();
    let path = root.join("package.json");
    let mut pkg: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    pkg["exports"] = json!({
        ".": {"types": "./lib/index.d.ts", "import": "./lib/index.js"}
    });
    fs::write(path, pkg.to_string()).unwrap();
    fs::write(root.join("lib/n.js"), "export const other = 1;").unwrap();
    verify(root, false, "Missing runtime export n");
}

#[test]
fn builtin_reexports_are_checked_without_loading_the_entry() {
    let tmp = library();
    let root = tmp.path();
    fs::write(
        root.join("lib/n.js"),
        "export { basename as n } from 'node:path'; throw Error('do not run');",
    )
    .unwrap();
    fs::write(
        root.join("lib/n.d.ts"),
        "export declare function n(path: string): string;",
    )
    .unwrap();
    verify(root, true, "Doctor: Node");
}

#[test]
fn missing_runtime_for_late_types_fallback_is_reported() {
    let tmp = library();
    let root = tmp.path();
    fs::write(root.join("package.json"), r#"{"name":"@fixture/example","type":"module","version":"1.0.0","files":["lib","types"],"exports":{"./*":{"import":"./lib/*.js","types":"./types/*.d.ts"}}}"#).unwrap();
    fs::create_dir(root.join("types")).unwrap();
    fs::write(
        root.join("types/extra.d.ts"),
        "export declare const extra: number;",
    )
    .unwrap();
    verify(root, false, "extra");
    let path = root.join("package.json");
    let mut pkg: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    pkg["exports"]["./*"]["types"] = json!({
        "import": "./primary/*.d.ts",
        "default": "./types/*.d.ts"
    });
    fs::write(path, pkg.to_string()).unwrap();
    verify(root, false, "extra");
}

#[test]
fn wildcard_conditions_do_not_enumerate_shadowed_defaults() {
    let tmp = library();
    let root = tmp.path();
    let path = root.join("package.json");
    let mut pkg: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    pkg["files"] = json!(["lib", "fallback"]);
    // Keep insertion order explicit even when serde_json uses sorted maps.
    pkg["exports"]["./parts/*"] = json!("CONDITIONAL_PATTERN");
    fs::write(&path, pkg.to_string().replace(
        "\"CONDITIONAL_PATTERN\"",
        r#"{"node":{"import":{"types":"./lib/*.d.ts","default":"./lib/*.js"}},"default":"./fallback/*.js"}"#,
    )).unwrap();
    fs::create_dir(root.join("fallback")).unwrap();
    fs::write(root.join("fallback/extra.js"), "export const extra = 1;").unwrap();
    fs::write(
        root.join("fallback/extra.d.ts"),
        "export declare const extra: number;",
    )
    .unwrap();
    verify(root, true, "@fixture/example/parts/n");
    // Ordering, not a hard-coded preference for node, selects the branch.
    pkg["exports"]["./parts/*"] =
        serde_json::from_str(r#"{"import":{"default":"./lib/*.js"},"node":"./fallback/*.js"}"#)
            .unwrap();
    fs::write(path, pkg.to_string()).unwrap();
    verify(root, true, "@fixture/example/parts/n");
}

#[test]
fn type_only_star_does_not_require_declared_classes_at_runtime() {
    let tmp = library();
    let root = tmp.path();
    let path = root.join("package.json");
    let mut pkg: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    pkg["exports"] = json!({
        ".": {"types": "./lib/index.d.ts", "import": "./lib/index.js"}
    });
    fs::write(path, pkg.to_string()).unwrap();
    fs::write(root.join("lib/model.d.ts"), "export declare class Model {}").unwrap();
    fs::write(
        root.join("lib/index.d.ts"),
        "export { n } from './n.js'; export type * from './model.js';",
    )
    .unwrap();
    verify(root, true, "Doctor: Node");
    // The same edge without `type` promises a real class value.
    fs::write(
        root.join("lib/index.d.ts"),
        "export { n } from './n.js'; export * from './model.js';",
    )
    .unwrap();
    verify(root, false, "Missing runtime export Model");
}
