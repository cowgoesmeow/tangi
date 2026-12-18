use std::{fs, path::Path, process::{Command, Output}};

fn run(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_floe")).current_dir(root).args(args).output().unwrap()
}
fn ok(root: &Path, args: &[&str]) {
    let output = run(root,args);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
}
fn package() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();
    let output = Command::new("node").current_dir(&root).args(["-p", "require.resolve('typescript/package.json')"]).output().unwrap();
    assert!(output.status.success(), "install repository dependencies before API tests");
    let ts = String::from_utf8(output.stdout).unwrap();
    fs::create_dir_all(dir.path().join("node_modules")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(Path::new(ts.trim()).parent().unwrap(), dir.path().join("node_modules/typescript")).unwrap();
    #[cfg(not(unix))]
    panic!("API fixture dependency linking requires Unix");
    fs::write(dir.path().join("package.json"), r#"{"type":"module","exports":{".":"./index.ts"}}"#).unwrap();
    dir
}

#[test]
fn api_strict_semantics_and_export_paths() {
    let dir = package(); let root = dir.path();
    let before = "export interface Input { name: string; tag?: string }\nexport function read(input: Input, count?: number): string { return input.name; }\nexport function generic<T>(x:T):T { return x; }\nexport function callback(cb: (value: string | number) => void): void {}\n";
    fs::write(root.join("index.ts"), before).unwrap();
    ok(root, &["api","snapshot"]);
    fs::write(root.join("index.ts"), format!("{before}\nexport const extra = 1;\n")).unwrap();
    ok(root, &["api","check"]);
    for (from,to) in [("count?: number", "count: number"), ("tag?: string", "tag: string"), ("string { return input.name", "string | undefined { return input.name"), ("generic<T>", "generic<T extends string>"), ("value: string | number", "value: string | number | boolean")] {
        fs::write(root.join("index.ts"), before.replace(from,to)).unwrap();
        let output = run(root,&["api","check"]);
        assert!(!output.status.success(), "accepted breaking change {to}");
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(errors.contains("before:") && errors.contains("after:"), "{errors}");
    }
    fs::write(root.join("index.ts"), "export const replacement = 1;\n").unwrap();
    assert!(!run(root,&["api","check"]).status.success());
}

#[test]
fn api_real_typescript_to_floe_migration_is_read_only() {
    let dir = package(); let root = dir.path();
    fs::write(root.join("index.ts"), "export function twice(value: number): number { throw new Error('must never execute'); }\n").unwrap();
    ok(root,&["api","snapshot"]);
    let baseline = fs::read(root.join("floe-api.json")).unwrap();
    fs::write(root.join("index.fl"), "export let twice(value: number) -> number = { value * 2 }\n").unwrap();
    fs::write(root.join("package.json"), r#"{"type":"module","exports":{".":{"floe":"./index.fl","types":"./missing.d.ts"}}}"#).unwrap();
    ok(root,&["api","check"]);
    assert_eq!(baseline, fs::read(root.join("floe-api.json")).unwrap());
    assert!(!root.join("index.fl.ts").exists());
    assert!(!root.join("__floe_api_emit__").exists());
    fs::write(root.join("index.fl"), "export let twice(value: number, required: number) -> number = { value + required }\n").unwrap();
    assert!(!run(root,&["api","check"]).status.success());
}

#[test]
fn api_freezes_local_aliases_and_detects_transitive_changes() {
    let dir = package(); let root = dir.path();
    fs::write(root.join("tsconfig.json"), r##"{"compilerOptions":{"module":"NodeNext","moduleResolution":"NodeNext","paths":{"#model":["./model.ts"]}}}"##).unwrap();
    fs::write(root.join("model.ts"), "export interface Model { value: string }\n").unwrap();
    fs::write(root.join("index.ts"), "export type { Model } from '#model';\n").unwrap();
    ok(root,&["api","snapshot"]);
    ok(root,&["api","check"]);
    fs::write(root.join("model.ts"), "export interface Model { value: number }\n").unwrap();
    let output = run(root,&["api","check"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("incompatible"));
}
