use std::process::Command;

fn fixture(source: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
    std::fs::write(dir.path().join("package.json"), "{\"type\":\"module\"}").unwrap();
    std::fs::write(dir.path().join("tsconfig.json"), r#"{"compilerOptions":{"strict":true,"exactOptionalPropertyTypes":true,"target":"ESNext","types":[]}}"#).unwrap();
    std::fs::write(dir.path().join("input.ts"), source).unwrap();
    dir
}

fn migrate(source: &str) -> (tempfile::TempDir, std::process::Output) {
    let dir = fixture(source);
    let output = Command::new(env!("CARGO_BIN_EXE_tangi"))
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
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!dir.path().join("input.tg").exists());
        assert_eq!(
            std::fs::read_to_string(dir.path().join("input.ts")).unwrap(),
            source
        );
    }
}

#[test]
fn unsafe_optional_members_and_initializers_keep_specific_rejections() {
    for (source, message) in [
        (
            "export interface Data { readonly value?: string }",
            "Unsupported modifier",
        ),
        (
            "export interface Data { value?(): string }",
            "Only data property signatures",
        ),
        (
            "export interface Data { value?: string | null }",
            "preserve exact optionality",
        ),
        (
            "export interface Data { value?: string | undefined }",
            "preserve exact optionality",
        ),
        (
            "export const value = Date.now();",
            "foreign or indirect functions",
        ),
        (
            "export const value = (() => 1)();",
            "foreign or indirect functions",
        ),
        ("export let value = 1;", "Mutable bindings"),
        (
            "export function first(): number { return second(); } export function second(): number { return first(); }",
            "Mutually recursive functions",
        ),
        (
            "export const value: number = read(); const later: number = 1; function read(): number { return later; }",
            "Forward constant dependency",
        ),
        (
            "export const first: number = second, second: number = 1;",
            "Forward constant dependency",
        ),
        (
            "export const first: number = first;",
            "Self-referential constant",
        ),
        (
            "type Missing = string | undefined; export interface Data { value?: Missing }",
            "preserve exact optionality",
        ),
        (
            "export const Math = { pow: 1 };",
            "Binding collides with a Tangi builtin",
        ),
        (
            "export const value = await Promise.resolve(1);",
            "Top-level await initializers",
        ),
        ("export const value = {};", "Empty object literals"),
    ] {
        let (dir, output) = migrate(source);
        assert!(!output.status.success());
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(message),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!dir.path().join("input.tg").exists());
    }
}

#[test]
fn private_throwing_foreign_initializers_are_rejected_including_local_call_chains() {
    for source in [
        "import { initialize } from 'throwing-sdk'; const _init = initialize(); export const ready = true;",
        "import { initialize } from 'throwing-sdk'; const _init = local(); function local(): boolean { const ignored = initialize(); return true; } export const ready = true;",
        "import { initialize } from 'throwing-sdk'; const _init = first(); function first(): boolean { return second(); } function second(): boolean { const ignored = initialize(); return true; } export const ready = true;",
        "import { initialize } from 'throwing-sdk'; const alias = initialize; const _init = alias(); export const ready = true;",
        "import { client } from 'throwing-sdk'; const _init = client.initialize(); export const ready = true;",
    ] {
        let dir = fixture(source);
        let dependency = dir.path().join("node_modules/throwing-sdk");
        std::fs::create_dir_all(&dependency).unwrap();
        std::fs::write(dependency.join("package.json"), r#"{"name":"throwing-sdk","type":"module","types":"./index.d.ts","main":"./index.js","exports":{".":{"types":"./index.d.ts","import":"./index.js"}}}"#).unwrap();
        std::fs::write(dependency.join("index.d.ts"), "export declare function initialize(): number; export declare const client: { initialize: typeof initialize };").unwrap();
        std::fs::write(dependency.join("index.js"), "export function initialize() { throw new Error('initializer exploded'); } export const client = { initialize };").unwrap();
        // Establish the original runtime contract: private initialization still
        // aborts evaluation, even though its result is absent from the API.
        let original = Command::new("node")
            .current_dir(dir.path())
            .args(["--input-type=module", "-e", r#"
import assert from 'node:assert/strict';
import fs from 'node:fs';
import ts from 'typescript';
const program = ts.createProgram(['input.ts'], {strict: true, exactOptionalPropertyTypes: true, noEmit: true, types: [], module: ts.ModuleKind.NodeNext, moduleResolution: ts.ModuleResolutionKind.NodeNext});
assert.deepEqual(ts.getPreEmitDiagnostics(program).map(d => ts.flattenDiagnosticMessageText(d.messageText, '\n')), []);
const js = ts.transpileModule(fs.readFileSync('input.ts', 'utf8'), {compilerOptions: {module: ts.ModuleKind.ESNext}}).outputText;
fs.writeFileSync('original.mjs', js);
// Test boundary: explicitly observe failure during module evaluation.
await assert.rejects(import('./original.mjs'), {message: 'initializer exploded'});
"#])
            .output()
            .unwrap();
        assert!(
            original.status.success(),
            "{}",
            String::from_utf8_lossy(&original.stderr)
        );
        for args in [
            vec!["migrate", "input.ts", "--dry-run"],
            vec!["migrate", "input.ts"],
        ] {
            let output = Command::new(env!("CARGO_BIN_EXE_tangi"))
                .current_dir(dir.path())
                .args(args)
                .output()
                .unwrap();
            assert!(!output.status.success());
            let diagnostics = String::from_utf8_lossy(&output.stderr);
            assert!(
                diagnostics.contains("input.ts:")
                    && diagnostics.contains("preserve thrown exceptions and module evaluation"),
                "{diagnostics}"
            );
            assert!(output.stdout.is_empty());
            assert!(!dir.path().join("input.tg").exists());
            assert_eq!(
                std::fs::read_to_string(dir.path().join("input.ts")).unwrap(),
                source
            );
        }
    }
}
