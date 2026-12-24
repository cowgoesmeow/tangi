use std::process::Command;

fn migrate(source: &str) -> (tempfile::TempDir, std::process::Output) {
    let dir = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
    std::fs::write(dir.path().join("package.json"), "{\"type\":\"module\"}").unwrap();
    std::fs::write(dir.path().join("tsconfig.json"), r#"{"compilerOptions":{"strict":true,"exactOptionalPropertyTypes":true,"target":"ESNext","types":[]}}"#).unwrap();
    std::fs::write(dir.path().join("input.ts"), source).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_floe"))
        .current_dir(dir.path())
        .args(["migrate", "input.ts", "--dry-run"])
        .output()
        .unwrap();
    (dir, output)
}

#[test]
fn optional_data_properties_preserve_exact_optional_contracts() {
    for source in [
        "export interface Data { value?: string; count: number } export function read(data: Data): number { return data.count; }",
        "export type Data<T> = { value?: T }; export function identity<T>(data: Data<T>): Data<T> { return data; }",
        "export interface Data<T> { value?: T; count: number } export function identity<T>(data: Data<T>): Data<T> { return data; }",
        "type MigrationFields0 = string; export type Data = { value?: MigrationFields0 };",
        "export type Data<T> = { nested: { value?: T }; count: number }; export function read<T>(data: Data<T>): number { return data.count; }",
    ] {
        let (dir, output) = migrate(source);
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        assert!(!dir.path().join("input.fl").exists());
        assert_eq!(std::fs::read_to_string(dir.path().join("input.ts")).unwrap(), source);
    }
}

#[test]
fn unsafe_optional_members_and_initializers_keep_specific_rejections() {
    for (source, message) in [
        ("export interface Data { readonly value?: string }", "Unsupported modifier"),
        ("export interface Data { value?(): string }", "Only data property signatures"),
        ("export interface Data { value?: string | null }", "preserve exact optionality"),
        ("export interface Data { value?: string | undefined }", "preserve exact optionality"),
        ("export const value = Date.now();", "Global runtime APIs"),
        ("export const value = (() => 1)();", "Unsupported expression"),
        ("export let value = 1;", "Mutable bindings"),
        ("export function first(): number { return second(); } export function second(): number { return first(); }", "Mutually recursive functions"),
        ("export const value: number = read(); const later: number = 1; function read(): number { return later; }", "Forward constant dependency"),
        ("export const first: number = second, second: number = 1;", "Forward constant dependency"),
        ("export const first: number = first;", "Self-referential constant"),
        ("type Missing = string | undefined; export interface Data { value?: Missing }", "preserve exact optionality"),
        ("export const Math = { pow: 1 };", "Binding collides with a Floe builtin"),
        ("export const value = await Promise.resolve(1);", "Top-level await initializers"),
        ("export const value = {};", "Empty object literals"),
    ] {
        let (dir, output) = migrate(source);
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains(message), "{}", String::from_utf8_lossy(&output.stderr));
        assert!(!dir.path().join("input.fl").exists());
    }
}
