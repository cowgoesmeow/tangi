use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn run(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root)
        .args(args)
        .output()
        .unwrap()
}
fn ok(root: &Path, args: &[&str]) {
    let output = run(root, args);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
fn package() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let output = Command::new("node")
        .current_dir(&root)
        .args(["-p", "require.resolve('typescript/package.json')"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "install repository dependencies before API tests"
    );
    let ts = String::from_utf8(output.stdout).unwrap();
    fs::create_dir_all(dir.path().join("node_modules")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(
        Path::new(ts.trim()).parent().unwrap(),
        dir.path().join("node_modules/typescript"),
    )
    .unwrap();
    #[cfg(not(unix))]
    panic!("API fixture dependency linking requires Unix");
    fs::write(
        dir.path().join("package.json"),
        r#"{"type":"module","exports":{".":"./index.ts"}}"#,
    )
    .unwrap();
    dir
}

#[test]
fn api_strict_semantics_and_export_paths() {
    let dir = package();
    let root = dir.path();
    let before = "export interface Input { name: string; tag?: string }\nexport function read(input: Input, count?: number): string { return input.name; }\nexport function generic<T>(x:T):T { return x; }\nexport function callback(cb: (value: string | number) => void): void {}\n";
    fs::write(root.join("index.ts"), before).unwrap();
    ok(root, &["api", "snapshot"]);
    fs::write(
        root.join("index.ts"),
        format!("{before}\nexport const extra = 1;\n"),
    )
    .unwrap();
    ok(root, &["api", "check"]);
    for (from, to) in [
        ("count?: number", "count: number"),
        ("tag?: string", "tag: string"),
        (
            "string { return input.name",
            "string | undefined { return input.name",
        ),
        ("generic<T>", "generic<T extends string>"),
        ("value: string | number", "value: string | number | boolean"),
    ] {
        fs::write(root.join("index.ts"), before.replace(from, to)).unwrap();
        let output = run(root, &["api", "check"]);
        assert!(!output.status.success(), "accepted breaking change {to}");
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(
            errors.contains("before:") && errors.contains("after:"),
            "{errors}"
        );
    }
    fs::write(root.join("index.ts"), "export const replacement = 1;\n").unwrap();
    assert!(!run(root, &["api", "check"]).status.success());
}

#[test]
fn api_real_typescript_to_tangi_migration_is_read_only() {
    let dir = package();
    let root = dir.path();
    fs::write(
        root.join("index.ts"),
        "export function twice(value: number): number { throw new Error('must never execute'); }\n",
    )
    .unwrap();
    ok(root, &["api", "snapshot"]);
    let baseline = fs::read(root.join("tangi-api.json")).unwrap();
    fs::write(
        root.join("index.tg"),
        "export fn twice(value: number): number { value * 2 }\n",
    )
    .unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"type":"module","exports":{".":{"tangi":"./index.tg","types":"./missing.d.ts"}}}"#,
    )
    .unwrap();
    ok(root, &["api", "check"]);
    assert_eq!(baseline, fs::read(root.join("tangi-api.json")).unwrap());
    assert!(!root.join("index.tg.ts").exists());
    assert!(!root.join("__tangi_api_emit__").exists());
    fs::write(
        root.join("index.tg"),
        "export fn twice(value: number, required: number): number { value + required }\n",
    )
    .unwrap();
    assert!(!run(root, &["api", "check"]).status.success());
}

#[test]
fn api_freezes_local_aliases_and_detects_transitive_changes() {
    let dir = package();
    let root = dir.path();
    fs::write(root.join("tsconfig.json"), r##"{"compilerOptions":{"module":"NodeNext","moduleResolution":"NodeNext","paths":{"#model":["./model.ts"]}}}"##).unwrap();
    fs::write(
        root.join("model.ts"),
        "export interface Model { value: string }\n",
    )
    .unwrap();
    fs::write(
        root.join("index.ts"),
        "export type { Model } from '#model';\n",
    )
    .unwrap();
    ok(root, &["api", "snapshot"]);
    ok(root, &["api", "check"]);
    fs::write(
        root.join("model.ts"),
        "export interface Model { value: number }\n",
    )
    .unwrap();
    let output = run(root, &["api", "check"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("incompatible"));
}

fn rejects_change(root: &Path, before: &str, after: &str, diagnostic: &str) {
    fs::write(root.join("index.ts"), before).unwrap();
    ok(root, &["api", "snapshot"]);
    fs::write(root.join("index.ts"), after).unwrap();
    let output = run(root, &["api", "check"]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "accepted {after}");
    assert!(stderr.contains(diagnostic), "{stderr}");
}

#[test]
fn api_preserves_type_only_alias_chains_and_namespace_members() {
    let dir = package();
    let root = dir.path();
    fs::write(
        root.join("widget.ts"),
        "export class Widget { value: string = ''; }\n",
    )
    .unwrap();
    fs::write(
        root.join("alias.ts"),
        "export { Widget } from './widget.js';\n",
    )
    .unwrap();
    rejects_change(
        root,
        "export { Widget } from './alias.js';\n",
        "export type { Widget } from './alias.js';\n",
        "value is not compatible",
    );
    fs::write(
        root.join("index.ts"),
        "export { Widget } from './alias.js';\n",
    )
    .unwrap();
    ok(root, &["api", "snapshot"]);
    fs::write(
        root.join("alias.ts"),
        "export type { Widget } from './widget.js';\n",
    )
    .unwrap();
    let output = run(root, &["api", "check"]);
    assert!(!output.status.success(), "type-only alias chain lost");
    rejects_change(
        root,
        "export namespace Models { export interface User { id: string } }\n",
        "export {};\n",
        "namespace is not compatible",
    );
    rejects_change(
        root,
        "export namespace Models { export interface User { id: string } }\nexport namespace Models { export type Key = string }\n",
        "export namespace Models { export interface User { id: number } }\n",
        "Models.User",
    );
}

#[test]
fn api_checks_generic_defaults_arity_constraints_and_parameter_renaming() {
    let dir = package();
    let root = dir.path();
    for (before, after) in [
        (
            "export type Token<T = string> = string;",
            "export type Token<T> = string;",
        ),
        (
            "export type Token<T = string> = string;",
            "export type Token<T = number> = string;",
        ),
        (
            "export type Token<T = string> = string;",
            "export type Token<T = 'narrow'> = string;",
        ),
        (
            "export type Token<T, U> = string;",
            "export type Token<T> = string;",
        ),
        (
            "export type Token<T> = string;",
            "export type Token<T extends string> = string;",
        ),
    ] {
        rejects_change(root, before, after, "generic parameter contract");
    }
    fs::write(
        root.join("index.ts"),
        "export type Token<T extends { id: string }, U extends T = T> = U;\n",
    )
    .unwrap();
    ok(root, &["api", "snapshot"]);
    fs::write(
        root.join("index.ts"),
        "export type Token<A extends { id: string }, B extends A = A> = B;\n",
    )
    .unwrap();
    ok(root, &["api", "check"]);
    fs::write(root.join("index.ts"), "export type Token<T> = string;\n").unwrap();
    ok(root, &["api", "snapshot"]);
    fs::write(
        root.join("index.ts"),
        "export type Token<T, U = number> = string;\n",
    )
    .unwrap();
    ok(root, &["api", "check"]);
    fs::write(
        root.join("index.ts"),
        "export type Token<T extends string> = T;\n",
    )
    .unwrap();
    ok(root, &["api", "snapshot"]);
    fs::write(root.join("index.ts"), "export type Token<T> = T;\n").unwrap();
    ok(root, &["api", "check"]);
}

#[test]
fn api_rejects_global_augmentation_without_contaminating_comparison() {
    let dir = package();
    let root = dir.path();
    fs::write(root.join("index.ts"), "declare global { interface Model { value: string } }\nexport function read(): Model { return { value: '' }; }\n").unwrap();
    let output = run(root, &["api", "snapshot"]);
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("Unsupported global or module augmentation")
    );
    // Historical/externally produced baselines are rejected too.
    fs::write(root.join("index.ts"), "export const value = 1;\n").unwrap();
    fs::write(root.join("tangi-api.json"), r#"{"version":1,"entries":{".":"index.d.ts"},"files":{"index.d.ts":"declare global { interface Model { value: string } } export declare function read(): Model;"}}"#).unwrap();
    let output = run(root, &["api", "check"]);
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("Unsupported global or module augmentation")
    );
}

#[test]
fn api_declaration_directory_and_structural_diagnostics() {
    let dir = package();
    let root = dir.path();
    fs::write(
        root.join("tsconfig.json"),
        r#"{"compilerOptions":{"declarationDir":"./types"}}"#,
    )
    .unwrap();
    rejects_change(
        root,
        "export interface Model { value: string }\n",
        "export interface Model { value: number }\n",
        "value: string",
    );
    let output = run(root, &["api", "check"]);
    assert!(String::from_utf8_lossy(&output.stderr).contains("value: number"));
    assert!(!root.join("types").exists());
}

#[test]
fn api_tangi_only_tsconfig_inputs_and_jsx_overlays() {
    let dir = package();
    let root = dir.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(
        root.join("tsconfig.json"),
        r#"{"include":["src/**/*"],"compilerOptions":{"jsx":"preserve"}}"#,
    )
    .unwrap();
    fs::write(
        root.join("src/index.tg"),
        "export fn twice(value: number): number { value * 2 }\n",
    )
    .unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"type":"module","exports":{".":"./src/index.tg"}}"#,
    )
    .unwrap();
    ok(root, &["api", "snapshot"]);
    ok(root, &["api", "check"]);
    // JSX needs the TSX virtual filename for both roots and transitive imports.
    fs::write(root.join("src/view.tg"), "export fn View() { <div /> }\n").unwrap();
    fs::write(
        root.join("src/index.tg"),
        "import { View } from \"./view.tg\"\nexport fn App() { <View /> }\n",
    )
    .unwrap();
    fs::create_dir_all(root.join("node_modules/@types/react")).unwrap();
    fs::write(
        root.join("node_modules/@types/react/index.d.ts"),
        "declare namespace JSX { interface Element {} interface IntrinsicElements { div: {} } }\n",
    )
    .unwrap();
    fs::write(
        root.join("tsconfig.json"),
        r#"{"include":["src/**/*"],"compilerOptions":{"jsx":"preserve","types":["react"]}}"#,
    )
    .unwrap();
    ok(root, &["api", "snapshot"]);
    ok(root, &["api", "check"]);
    assert!(!root.join("src/index.tg.tsx").exists());
}

#[test]
fn api_normalizes_overlay_separators_and_rejects_bad_config() {
    use std::io::Write;
    use std::process::Stdio;
    let dir = package();
    let root = dir.path();
    let mut child = Command::new("node")
        .current_dir(root)
        .args(["-e", include_str!("../src/api.js")])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let overlay_path = root
        .join("index.tg.tsx")
        .to_string_lossy()
        .replace('/', "\\");
    let request = serde_json::json!({"action":"snapshot","root":root,"entries":{".":"./index.tg"},"overlays":{overlay_path:"export const value = 1;"}});
    child
        .stdin
        .take()
        .unwrap()
        .write_all(&serde_json::to_vec(&request).unwrap())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let snapshot: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(snapshot["entries"]["."], "index.tg.d.ts");
    assert!(
        snapshot["files"]["index.tg.d.ts"]
            .as_str()
            .unwrap()
            .contains("value")
    );
    fs::write(
        root.join("tsconfig.json"),
        r#"{"compilerOptions":{"jsx":"not-real"}}"#,
    )
    .unwrap();
    fs::write(root.join("index.ts"), "export const value = 1;").unwrap();
    let output = run(root, &["api", "snapshot"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("jsx"));
}

#[test]
fn api_generic_callable_contracts_ignore_declaration_syntax() {
    let dir = package();
    let root = dir.path();
    let function = "export function identity<T>(value: T): T { return value; }\n";
    let arrow = "export const identity = <T>(value: T): T => value;\n";
    let default_function = "export default function<T>(value: T): T { return value; }\n";
    let default_arrow = "export default <T>(value: T): T => value;\n";
    for (before, after) in [
        (function, arrow),
        (arrow, function),
        (default_function, default_arrow),
        (default_arrow, default_function),
    ] {
        fs::write(root.join("index.ts"), before).unwrap();
        ok(root, &["api", "snapshot"]);
        fs::write(root.join("index.ts"), after).unwrap();
        ok(root, &["api", "check"]);
    }
    rejects_change(
        root,
        "export const identity = <T = string>(value?: T): T | undefined => value;\n",
        "export function identity<T>(value?: T): T | undefined { return value; }\n",
        "generic parameter contract",
    );
    // Namespace values use the same callable signature comparison.
    fs::write(
        root.join("index.ts"),
        "export namespace Values { export function identity<T>(value: T): T { return value; } }\n",
    )
    .unwrap();
    ok(root, &["api", "snapshot"]);
    fs::write(
        root.join("index.ts"),
        "export namespace Values { export const identity = <T>(value: T): T => value; }\n",
    )
    .unwrap();
    ok(root, &["api", "check"]);
}

#[test]
fn api_type_only_function_exports_keep_their_type_query_contract() {
    let dir = package();
    let root = dir.path();
    fs::write(
        root.join("make.ts"),
        "export function make(): string { return ''; }\n",
    )
    .unwrap();
    rejects_change(
        root,
        "export type { make } from './make.js';\n",
        "export {};\n",
        "export is not compatible",
    );
    fs::write(
        root.join("index.ts"),
        "export type { make } from './make.js';\n",
    )
    .unwrap();
    ok(root, &["api", "snapshot"]);
    ok(root, &["api", "check"]);
    fs::write(
        root.join("make.ts"),
        "export function make(): number { return 1; }\n",
    )
    .unwrap();
    let output = run(root, &["api", "check"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("value is not compatible"));
}

#[test]
fn api_ignores_declaration_maps_in_both_generated_and_saved_snapshots() {
    let dir = package();
    let root = dir.path();
    fs::write(
        root.join("tsconfig.json"),
        r#"{"compilerOptions":{"declarationMap":true}}"#,
    )
    .unwrap();
    fs::write(root.join("index.ts"), "export const value = 1;\n").unwrap();
    ok(root, &["api", "snapshot"]);
    ok(root, &["api", "check"]);
    let mut snapshot: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join("tangi-api.json")).unwrap()).unwrap();
    assert!(
        snapshot["files"]
            .as_object()
            .unwrap()
            .keys()
            .all(|p| !p.ends_with(".map"))
    );
    snapshot["files"]["index.d.ts.map"] =
        serde_json::json!(r#"{"version":3,"sources":["index.ts"]}"#);
    fs::write(
        root.join("tangi-api.json"),
        serde_json::to_vec(&snapshot).unwrap(),
    )
    .unwrap();
    ok(root, &["api", "check"]);
}

#[test]
fn api_freezes_commonjs_import_equals_aliases() {
    let dir = package();
    let root = dir.path();
    fs::write(
        root.join("package.json"),
        r#"{"type":"commonjs","exports":{".":"./index.ts"}}"#,
    )
    .unwrap();
    fs::write(
        root.join("tsconfig.json"),
        r##"{"compilerOptions":{"paths":{"#model":["./model.ts"]}}}"##,
    )
    .unwrap();
    fs::write(
        root.join("model.ts"),
        "export interface Model { value: string }\n",
    )
    .unwrap();
    fs::write(root.join("index.ts"), "import Model = require('#model'); export function read(): Model.Model { return { value: '' }; }\n").unwrap();
    ok(root, &["api", "snapshot"]);
    ok(root, &["api", "check"]);
    fs::write(
        root.join("model.ts"),
        "export interface Model { value: number }\n",
    )
    .unwrap();
    fs::write(root.join("index.ts"), "import Model = require('#model'); export function read(): Model.Model { return { value: 1 }; }\n").unwrap();
    let output = run(root, &["api", "check"]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(
        stderr.contains("value: string") && stderr.contains("value: number"),
        "{stderr}"
    );
    // A baseline whose local alias escaped normalization must never resolve to candidate source.
    let mut snapshot: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join("tangi-api.json")).unwrap()).unwrap();
    snapshot["files"]["index.d.ts"] = serde_json::json!(
        "import Model = require('#model'); export declare function read(): Model.Model;"
    );
    fs::write(
        root.join("tangi-api.json"),
        serde_json::to_vec(&snapshot).unwrap(),
    )
    .unwrap();
    let output = run(root, &["api", "check"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("escapes declaration snapshot"));
}

#[test]
fn rollback_checks_consumers_of_the_new_tangi_package() {
    let dir = package();
    let root = dir.path();
    fs::write(
        root.join("index.ts"),
        "export function fee(n:number):number {return n}",
    )
    .unwrap();
    ok(root, &["api", "snapshot"]);
    let entry = ".=fee.tg";
    let candidate = root.join("fee.tg");
    let check = ["api", "check", "--entry", entry, "--rollback", "--json"];
    fs::write(&candidate, "export fn fee(n: number): number { n }").unwrap();
    let output = run(root, &check);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report, serde_json::json!({"compatible":true, "changes":[]}));
    fs::write(
        &candidate,
        "export fn fee(n: number): number { n }\nexport fn waive(): number { 0 }",
    )
    .unwrap();
    ok(root, &["api", "check", "--entry", entry]);
    let output = run(root, &check);
    assert!(!output.status.success());
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["compatible"], false);
    for change in report["changes"].as_array().unwrap() {
        assert_eq!(change["direction"], "rollback");
        assert_eq!(change["export"], "waive");
        assert_eq!(change["after"], "<removed>");
    }
    assert_eq!(report["changes"][0]["path"], ".");
    fs::write(&candidate, "export fn fee(n: string): string { n }").unwrap();
    let output = run(root, &check[..5]);
    assert!(!output.status.success());
    let text = String::from_utf8(output.stderr).unwrap();
    assert!(text.contains("upgrade: . :: fee"), "{text}");
    assert!(text.contains("rollback: . :: fee"), "{text}");
}
