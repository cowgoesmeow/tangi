use std::path::Path;
use std::process::{Command, Output};

fn cli(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_floe"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap()
}
fn fixture(text: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
    std::fs::write(dir.path().join("package.json"), "{\"type\":\"module\"}").unwrap();
    std::fs::write(
        dir.path().join("tsconfig.json"),
        "{\"compilerOptions\":{\"strict\":true,\"target\":\"ESNext\",\"types\":[]}}",
    )
    .unwrap();
    std::fs::write(dir.path().join("input.ts"), text).unwrap();
    dir
}

#[test]
fn parse_diagnostics_preserve_message_range_and_precede_overloads() {
    for prefix in ["", "export function overloaded(value: string): number;\n"] {
        let source = format!("{prefix}export const x = ;");
        let root = fixture(&source);
        let output = cli(root.path(), &["migrate", "input.ts", "--analyze", "--json"]);
        assert!(!output.status.success());
        let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        let diagnostic = &report["files"][0]["diagnostics"][0];
        assert_eq!(diagnostic["code"], "migration/parse-error");
        assert_eq!(diagnostic["message"], "Expression expected.");
        assert_eq!(diagnostic["evidence"], ";");
        let line = if prefix.is_empty() { 1 } else { 2 };
        assert_eq!(
            diagnostic["range"],
            serde_json::json!({
                "start": { "line": line, "column": 18 },
                "end": { "line": line, "column": 19 }
            })
        );
        let output = cli(root.path(), &["migrate", "input.ts", "--analyze"]);
        assert!(!output.status.success());
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(text.contains("Expression expected."), "{text}");
        assert!(text.contains(&format!(":{line}:18-{line}:19:")), "{text}");
        assert!(!text.contains("getText"), "{text}");
        assert!(
            !text.contains("migration/overload-or-ambient-function"),
            "{text}"
        );
        assert!(!root.path().join("input.fl").exists());
    }
}

#[test]
fn missing_annotation_diagnostics_do_not_include_unrelated_declarations() {
    for declaration in [
        "export function input(value): number { return value; }",
        "export function input(value: number) { return value; }",
        "export interface Input { value; }",
    ] {
        let source =
            format!("export const unrelated: string = \"private-unrelated\";\n{declaration}");
        let root = fixture(&source);
        let output = cli(root.path(), &["migrate", "input.ts", "--analyze", "--json"]);
        assert!(!output.status.success());
        let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        let diagnostic = &report["files"][0]["diagnostics"][0];
        assert_eq!(
            diagnostic["message"],
            "Explicit parameter and return types are required"
        );
        assert_eq!(diagnostic["evidence"], declaration);
        assert_eq!(diagnostic["range"]["start"]["line"], 2);
        assert_eq!(diagnostic["range"]["end"]["line"], 2);
        assert!(
            !String::from_utf8(output.stdout)
                .unwrap()
                .contains("private-unrelated")
        );
        let output = cli(root.path(), &["migrate", "input.ts", "--analyze"]);
        assert!(!output.status.success());
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(text.contains(declaration), "{text}");
        assert!(!text.contains("private-unrelated"), "{text}");
        assert!(!root.path().join("input.fl").exists());
    }
}

#[test]
fn unsupported_declarations_have_actionable_text_and_json_evidence() {
    for (declaration, code, advice) in [
        (
            "export class Client { constructor(readonly url: string) {} }",
            "class",
            "instance behavior",
        ),
        (
            "export enum Status { Pending = 2, Done = 4 }",
            "enum",
            "reverse mappings",
        ),
        (
            "export namespace SDK { export interface Config { url: string } }",
            "namespace",
            "merging",
        ),
        (
            "export type Payload<T> = T extends Promise<infer U> ? U : T;",
            "conditional-type",
            "conditional type",
        ),
        (
            "export type Flags<T> = { readonly [K in keyof T]?: boolean };",
            "mapped-type",
            "mapped type",
        ),
        (
            "export function parse(value: string): number;\nexport function parse(value: string | number): number { return Number(value); }",
            "overload-or-ambient-function",
            "wrapper",
        ),
    ] {
        let root = fixture(declaration);
        let dir = root.path();
        let output = cli(dir, &["migrate", "input.ts", "--analyze", "--json"]);
        assert!(!output.status.success(), "{declaration}");
        let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["schemaVersion"], 1);
        assert_eq!(report["ready"], 0);
        let diagnostic = &report["files"][0]["diagnostics"][0];
        assert_eq!(diagnostic["code"], format!("migration/{code}"));
        assert!(
            diagnostic["help"].as_str().unwrap().contains(advice),
            "{diagnostic}"
        );
        assert_eq!(
            diagnostic["evidence"].as_str().unwrap(),
            declaration.split('\n').next().unwrap()
        );
        assert_eq!(diagnostic["range"]["start"]["line"], 1);
        assert!(diagnostic["range"]["end"]["column"].as_u64().unwrap() > 1);
        assert!(diagnostic["file"].as_str().unwrap().ends_with("input.ts"));
        let text = cli(dir, &["migrate", "input.ts", "--analyze"]);
        assert!(!text.status.success());
        let text = String::from_utf8(text.stdout).unwrap();
        assert!(text.contains(&format!("[migration/{code}]")), "{text}");
        assert!(text.contains(advice), "{text}");
        assert!(
            text.contains(diagnostic["evidence"].as_str().unwrap()),
            "{text}"
        );
        assert!(!dir.join("input.fl").exists());
        assert_eq!(
            std::fs::read_to_string(dir.join("input.ts")).unwrap(),
            declaration
        );
    }
}

#[test]
fn json_analysis_reports_ready_files_and_validation_failures_without_writes() {
    let root = fixture("export function identity(value: number): number { return value; }");
    let dir = root.path();
    std::fs::write(dir.join("blocked.ts"), "export const blocked: number = 1;").unwrap();
    std::fs::write(dir.join("blocked.fl"), "user-owned").unwrap();
    let output = cli(dir, &["migrate", ".", "--analyze", "--json"]);
    assert!(!output.status.success());
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["ready"], 1);
    assert_eq!(report["total"], 2);
    let files = report["files"].as_array().unwrap();
    assert_eq!(files[0]["diagnostics"][0]["code"], "migration/validation");
    assert_eq!(files[1]["ready"], true);
    assert!(!dir.join("input.fl").exists());
    assert_eq!(
        std::fs::read_to_string(dir.join("blocked.fl")).unwrap(),
        "user-owned"
    );
    assert!(!cli(dir, &["migrate", ".", "--json"]).status.success());
}

#[test]
fn directory_analysis_uses_typescript_resolution_for_ordering_and_cycles() {
    for declaration in [
        "import { value } from './z.service';",
        "import dependency = require('./z.service');",
        "type Dependency = import('./z.service').Value;",
        "import { value } from '@local/service';",
        "const dependency = require('./z.service');",
        "const dependency = require('@local/service');",
        "const load = () => import(`./z.service`);",
    ] {
        let root = fixture(declaration);
        let dir = root.path();
        std::fs::write(
            dir.join("tsconfig.json"),
            r#"{"compilerOptions":{"strict":true,"module":"CommonJS","moduleResolution":"Node","baseUrl":".","paths":{"@local/*":["z.*"]},"types":[]}}"#,
        ).unwrap();
        std::fs::write(
            dir.join("z.service.ts"),
            "export const value: number = 1;\nexport type Value = number;",
        )
        .unwrap();
        // A filename-extension replacement would incorrectly select this unrelated file.
        std::fs::write(dir.join("z.ts"), "export const unrelated: number = 2;").unwrap();
        let output = cli(dir, &["migrate", ".", "--analyze"]);
        assert!(
            !output.status.success(),
            "unsupported import must not be declared ready"
        );
        let text = String::from_utf8(output.stdout).unwrap();
        let order = text.split("NOT READY").next().unwrap();
        let dependency = order.find("z.service.ts").unwrap();
        let dependent = order.find("input.ts").unwrap();
        assert!(dependency < dependent, "{declaration}\n{text}");
        assert!(!text.contains("Cycle:"), "{text}");
        assert!(!dir.join("input.fl").exists());
        assert!(!dir.join("z.service.fl").exists());

        std::fs::write(
            dir.join("z.service.ts"),
            "export type Value = import('./input').Value;",
        )
        .unwrap();
        let output = cli(dir, &["migrate", ".", "--analyze"]);
        assert!(!output.status.success());
        let text = String::from_utf8(output.stdout).unwrap();
        let cycle = text
            .lines()
            .find(|line| line.starts_with("Cycle:"))
            .unwrap();
        assert!(
            cycle.contains("input.ts") && cycle.contains("z.service.ts"),
            "{declaration}\n{text}"
        );
        assert!(!cycle.contains("/z.ts"), "{text}");
        assert!(!dir.join("input.fl").exists());
        assert!(!dir.join("z.service.fl").exists());
    }
}

#[test]
fn directory_preview_accounts_for_siblings_created_before_importers() {
    let root = fixture(
        "import { value } from './dep'; export function read(): number { return value(); }",
    );
    let dir = root.path();
    std::fs::write(
        dir.join("dep.ts"),
        "export function value(): number { return 1; }",
    )
    .unwrap();
    for flag in [Some("--analyze"), Some("--dry-run"), None] {
        let mut args = vec!["migrate", "."];
        args.extend(flag);
        let output = cli(dir, &args);
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(!output.status.success(), "{text}");
        assert!(text.contains("dep.ts: READY"), "{text}");
        assert!(
            text.contains("input.ts: NOT READY") && text.contains("Ambiguous import"),
            "{text}"
        );
        assert_eq!(dir.join("dep.fl").exists(), flag.is_none());
        assert!(!dir.join("input.fl").exists());
    }
}

#[test]
fn preview_and_publication_agree_on_pinned_aliases_and_js_index_shadowing() {
    for (specifier, mapping) in [
        ("./dep.js", None),
        ("@local/dep", Some("./dep.ts")),
        ("@local/dep", Some("./src/../dep")),
    ] {
        let pinned = mapping == Some("./dep.ts");
        let root = fixture(&format!(
            "import {{ value }} from '{specifier}'; export function read(): number {{ return value; }}"
        ));
        let dir = root.path();
        let target = if let Some(mapping) = mapping {
            std::fs::create_dir(dir.join("src")).unwrap();
            std::fs::write(dir.join("tsconfig.json"), serde_json::json!({"compilerOptions":{"strict":true,"target":"ESNext","moduleResolution":"bundler","module":"ESNext","paths":{"@local/dep":[mapping]},"types":[]}}).to_string()).unwrap();
            "dep.ts"
        } else {
            std::fs::create_dir(dir.join("dep")).unwrap();
            std::fs::write(dir.join("dep.js"), "export const value = 1;").unwrap();
            std::fs::write(dir.join("dep.d.ts"), "export declare const value: number;").unwrap();
            "dep/index.ts"
        };
        std::fs::write(dir.join(target), "export const value: number = 2;").unwrap();
        for args in [&["migrate", ".", "--dry-run"][..], &["migrate", "."][..]] {
            let output = cli(dir, args);
            let text = String::from_utf8_lossy(&output.stdout);
            assert_eq!(output.status.success(), pinned, "{text}");
            assert_eq!(text.contains("input.ts: READY"), pinned, "{text}");
            if !pinned && args.len() == 3 {
                assert!(text.contains("Ambiguous import"), "{text}");
            }
        }
        assert_eq!(dir.join("input.fl").exists(), pinned);
    }
}

#[test]
fn explicit_migration_ignores_empty_project_globs_but_rejects_invalid_config() {
    let root = fixture("export const value: number = 1;");
    let dir = root.path();
    std::fs::write(
        dir.join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true,"target":"ESNext","types":[]},"include":["missing/**/*.ts"]}"#,
    ).unwrap();
    let output = cli(dir, &["migrate", "input.ts", "--dry-run"]);
    success(&output);
    assert!(String::from_utf8_lossy(&output.stdout).contains("export const value"));
    assert!(!dir.join("input.fl").exists());
    let output = cli(dir, &["migrate", ".", "--analyze"]);
    success(&output);
    assert!(String::from_utf8_lossy(&output.stdout).contains("1/1 files validated"));
    assert!(!dir.join("input.fl").exists());

    for (config, expected) in [
        (
            r#"{"compilerOptions":{"target":"not-a-target"},"include":["missing/**/*.ts"]}"#,
            "TS6046",
        ),
        (r#"{"compilerOptions": "#, "tsconfig.json"),
    ] {
        std::fs::write(dir.join("tsconfig.json"), config).unwrap();
        let output = cli(dir, &["migrate", "input.ts", "--dry-run"]);
        assert!(!output.status.success());
        let diagnostics = String::from_utf8_lossy(&output.stderr);
        assert!(diagnostics.contains(expected), "{diagnostics}");
        assert!(diagnostics.contains("error"), "{diagnostics}");
        assert!(output.stdout.is_empty());
        assert!(!dir.join("input.fl").exists());
    }
}
fn success(output: &Output) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn explicit_candidate_runs_with_the_original_still_present() {
    let original = "export function value(): number { return 42; }";
    let root = fixture(original);
    let dir = root.path();
    success(&cli(dir, &["migrate", "input.ts"]));
    // Distinguish the two implementations without touching the original.
    std::fs::write(
        dir.join("input.fl"),
        "export fn value(): number { 43 }",
    )
    .unwrap();
    std::fs::write(
        dir.join("main.fl"),
        "import { value } from \"./input.fl\"\nexport const answer = value()",
    )
    .unwrap();
    std::fs::write(
        dir.join("consumer.test.fl"),
        "import { answer } from \"./main\"\ntest \"candidate\" { assert answer == 43 }",
    )
    .unwrap();
    for host in ["node", "bun"] {
        success(&cli(dir, &["test", "consumer.test.fl", "--host", host]));
    }
    let build = || {
        cli(
            dir,
            &["build", "main.fl", "--emit", "js", "--out-dir", "lib"],
        )
    };
    success(&build());
    success(
        &Command::new("node")
            .current_dir(dir)
            .args([
                "--input-type=module",
                "-e",
                "import {answer} from './lib/main.js'; if (answer !== 43) process.exit(1)",
            ])
            .output()
            .unwrap(),
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("input.ts")).unwrap(),
        original
    );
    for (imports, reason) in [
        (
            "import { value } from \"./input\"",
            "ambiguous relative module",
        ),
        (
            "import { value } from \"./input.fl\"\nimport \"./input.ts\"",
            "multiple modules emit",
        ),
    ] {
        std::fs::write(
            dir.join("main.fl"),
            format!("{imports}\nexport const answer = value()"),
        )
        .unwrap();
        let out = build();
        let error = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success() && error.contains(reason), "{error}");
    }
}

#[test]
fn preview_write_and_runtime_preserve_strings_numbers_and_async() {
    let text = r#"
export type State = { kind: 'ready'; value: string } | { kind: 'waiting' };
export const message: string = '${literal}\\b\b\f\n😀';
export function divide(a: number, b: number, c: number): number { return a / (b / c); }
export function echo(value: string): string { return value; }
export async function later(value: Promise<string>): Promise<string> { return await value; }
export function absent(): string | undefined { return undefined; }
export function unlabelled(): string | null { return null; }
export function display(s: string | null): string { return s === null ? 'unknown' : s; }
export function displayUndefined(s: string | undefined): string { if (s !== undefined) { return s; } else { return 'unknown'; } }
export function guard(s: string | null): string { if (s === null) return 'missing'; return s; }
export function discount(n: number): number { const doubled = n * 2; if (n > 10) { return doubled; } return n; }
"#;
    let dir = fixture(text);
    let preview = cli(dir.path(), &["migrate", "input.ts", "--dry-run"]);
    success(&preview);
    assert!(!dir.path().join("input.fl").exists());
    assert_eq!(
        std::fs::read_to_string(dir.path().join("input.ts")).unwrap(),
        text
    );
    let write = cli(dir.path(), &["migrate", "input.ts"]);
    success(&write);
    assert_eq!(
        std::fs::read(dir.path().join("input.fl")).unwrap(),
        preview.stdout
    );
    let again = cli(dir.path(), &["migrate", "input.ts"]);
    assert!(!again.status.success());
    let built = cli(dir.path(), &["build", "input.fl", "--emit-stdout"]);
    success(&built);
    let mut code = String::from_utf8(built.stdout).unwrap();
    code.push_str(r#"
if (message !== '${literal}\\b\b\f\n😀') throw Error('string changed');
if (divide(8, 4, 2) !== 4 || divide(1, 2, 1) !== 0.5) throw Error('numeric order changed');
if (await later(Promise.resolve('done')) !== 'done') throw Error('async changed');
if (absent() !== undefined || unlabelled() !== null) throw Error('absence changed');
if (display(null) !== 'unknown' || display('') !== '' || display('hello') !== 'hello') throw Error('nullable input changed');
if (displayUndefined(undefined) !== 'unknown' || displayUndefined('') !== '') throw Error('undefined input changed');
if (guard(null) !== 'missing' || guard('') !== '' || guard('x') !== 'x') throw Error('guard narrowing changed');
if (discount(10) !== 10 || discount(11) !== 22) throw Error('guard branch changed');
"#);
    let runtime = Command::new("node")
        .args(["--input-type=module-typescript", "-e", &code])
        .output()
        .unwrap();
    success(&runtime);
}

#[test]
fn api_and_lossy_nullable_rejections_leave_no_candidate() {
    for text in [
        "export type Absence = string | null | undefined;",
        "export function shadow(undefined: number): number { return undefined; }",
        "export function Array(n: number): number { return n; }",
    ] {
        let dir = fixture(text);
        let output = cli(dir.path(), &["migrate", "input.ts", "--dry-run"]);
        assert!(!output.status.success(), "unexpected success: {text}");
        assert!(!dir.path().join("input.fl").exists());
        assert_eq!(
            std::fs::read_to_string(dir.path().join("input.ts")).unwrap(),
            text
        );
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            error.contains("public API") || error.contains("input.ts:"),
            "{error}"
        );
    }
}

#[test]
fn rejects_hidden_absence_suspension_and_prototype_changes_before_publication() {
    for (text, diagnostic) in [
        (
            "export async function f(flag: boolean, p: Promise<number>): Promise<number> { if (flag) { const x = await p; return x + 1; } return 0; }",
            "suspension timing",
        ),
        (
            "export async function f(flag: boolean, p: Promise<number>): Promise<number> { if (flag) return 0; else { await p; return 1; } }",
            "suspension timing",
        ),
        (
            "export function missing<T>(x: T | null): boolean { if (x === null) return true; return false; }",
            "generic payload",
        ),
        (
            "type Payload<T> = T; export function present<T>(x: Payload<T> | undefined): boolean { if (x !== undefined) return true; return false; }",
            "generic payload",
        ),
        (
            "export function bits(n: number): number { return n & 1; }",
            "Unsupported operator &; keep this operation in a TypeScript helper",
        ),
        (
            "export function skip(n: number): number { if (n > 0) { const x = n; } return n; }",
            "fallback return",
        ),
        (
            "export function isNull(x: void | null): boolean { return x === null ? true : false; }",
            "distinct null/undefined",
        ),
        (
            "type Missing = void; export function isNull(x: Missing | null): boolean { return x === null ? true : false; }",
            "distinct null/undefined",
        ),
        (
            "type Maybe = string | undefined; export function isNull(x: Maybe | null): boolean { return x === null ? true : false; }",
            "pass an explicit tagged value",
        ),
        (
            "export function isNull(x: (string | undefined) | null): boolean { return x === null ? true : false; }",
            "distinct null/undefined",
        ),
        (
            "type Item = { name: string }; export async function f(x: string | null, p: Promise<string>, o: Item): Promise<string> { return (x === null ? await p : x) + o.name; }",
            "suspension timing",
        ),
        (
            "type Item = { name: string }; export async function f(x: string | null, p: Promise<string>, o: Item): Promise<string> { if (x === null) { return await p; } else { return x + o.name; } }",
            "suspension timing",
        ),
        (
            "type Wrapped = { __proto__: number }; export function wrap(__proto__: number): Wrapped { return { __proto__ }; }",
            "prototype setter",
        ),
    ] {
        let dir = fixture(text);
        for args in [
            &["migrate", "input.ts", "--dry-run"][..],
            &["migrate", "input.ts"][..],
        ] {
            let output = cli(dir.path(), args);
            assert!(!output.status.success(), "unexpected success: {text}");
            let error = String::from_utf8_lossy(&output.stderr);
            assert!(error.contains(diagnostic), "{error}");
            assert!(error.contains("input.ts:"), "{error}");
            assert!(!dir.path().join("input.fl").exists());
            assert_eq!(
                std::fs::read_to_string(dir.path().join("input.ts")).unwrap(),
                text
            );
        }
    }
}

#[test]
fn named_imports_generics_await_and_named_variants_preserve_runtime() {
    let root = fixture(
        r#"
import { identity as local } from './dependency';
import type { Box as Container } from './dependency';
export type Ready<T> = { kind: 'ready'; value: T };
export interface Waiting { kind: 'waiting' }
export type State<T> = Ready<T> | Waiting;
export function state(value: State<string>): State<string> { return value; }
export function identity<T>(value: T): T { return value; }
export function boxed(value: Container<string>): Container<string> { return value; }
export async function later(value: Promise<string>): Promise<string> {
  const first: string = await value;
  return local<string>(identity<string>(first));
}
export async function drain(value: Promise<string>): Promise<void> { await value; return; }
"#,
    );
    let dir = root.path();
    std::fs::write(dir.join("dependency.ts"), "export type Box<T> = { value: T }; export function identity<T>(value: T): T { return value; }").unwrap();
    success(&cli(dir, &["migrate", "input.ts", "--dry-run"]));
    assert!(!dir.join("input.fl").exists());
    success(&cli(dir, &["migrate", "input.ts"]));
    success(&cli(
        dir,
        &["build", "input.fl", "--emit", "js", "--out-dir", "lib"],
    ));
    success(&Command::new("node").current_dir(dir).args(["--input-type=module", "-e", r#"
import { later, drain, identity, boxed, state } from './lib/input.js';
if (await later(Promise.resolve('ready')) !== 'ready') throw Error('await/generic alias');
const box = { value: 'payload' };
if (boxed(box) !== box || identity(box) !== box) throw Error('identity');
for (const value of [{ kind: 'ready', value: 'payload' }, { kind: 'waiting' }]) {
  if (state(value) !== value) throw Error('union tag or payload changed');
}
if (await drain(Promise.resolve('done')) !== undefined) throw Error('void');
const failure = Error('rejection');
try { await later(Promise.reject(failure)); throw Error('lost rejection'); } catch (e) { if (e !== failure) throw e; }
"#]).output().unwrap());
}

#[test]
fn unsupported_imports_generics_and_ambiguous_tags_fail_closed() {
    for text in [
        "import './dependency.ts'; export const value: number = 1;",
        "import * as dependency from './dependency.ts'; export const value: number = 1;",
        "export function identity<T extends string>(value: T): T { return value; }",
        "export type Box<T = string> = { value: T };",
        "type A = { kind: 'same'; a: string }; type B = { kind: 'same'; b: number }; export type State = A | B;",
    ] {
        let root = fixture(text);
        std::fs::write(root.path().join("dependency.ts"), "export const value = 1;").unwrap();
        let output = cli(root.path(), &["migrate", "input.ts"]);
        assert!(!output.status.success(), "{text}");
        assert!(!root.path().join("input.fl").exists());
        assert!(String::from_utf8_lossy(&output.stderr).contains("input.ts:"));
    }
}

#[test]
fn imported_generic_discriminated_union_alias_migrates() {
    let root = fixture(
        "import { preserve as keep } from './state.js'; import type { State as Status } from './state.js'; export function state(value: Status<string>): Status<string> { return keep(value); }",
    );
    std::fs::write(root.path().join("state.ts"), "export type Ready<T> = { kind: 'ready'; value: T }; export interface Waiting { kind: 'waiting' } export type State<T> = Ready<T> | Waiting; export function preserve(value: State<string>): State<string> { return value; }").unwrap();
    success(&cli(root.path(), &["migrate", "input.ts"]));
    success(&cli(
        root.path(),
        &["build", "input.fl", "--emit", "js", "--out-dir", "lib"],
    ));
    success(&Command::new("node").current_dir(root.path()).args(["--input-type=module", "-e", "import { state } from './lib/input.js'; for (const value of [{kind:'ready',value:'payload'}, {kind:'waiting'}]) if (state(value) !== value) throw Error('identity');"]).output().unwrap());
}

#[test]
fn migration_rejects_file_and_directory_sibling_rebinding() {
    for directory in [false, true] {
        let root = fixture(
            "import { value } from './dep'; export function read(): number { return value(); }",
        );
        let dependency = if directory {
            std::fs::create_dir(root.path().join("dep")).unwrap();
            root.path().join("dep/index")
        } else {
            root.path().join("dep")
        };
        std::fs::write(
            dependency.with_extension("ts"),
            "export function value(): number { return 1; }",
        )
        .unwrap();
        std::fs::write(
            dependency.with_extension("fl"),
            "export fn value(): number { 2 }",
        )
        .unwrap();
        for args in [
            &["migrate", "input.ts", "--dry-run"][..],
            &["migrate", "input.ts"][..],
        ] {
            let output = cli(root.path(), args);
            assert!(!output.status.success());
            assert!(
                String::from_utf8_lossy(&output.stderr).contains("Ambiguous import"),
                "{output:?}"
            );
            assert!(!root.path().join("input.fl").exists());
        }
        std::fs::write(root.path().join("tsconfig.json"), r#"{"compilerOptions":{"strict":true,"target":"ESNext","allowImportingTsExtensions":true,"types":[]}}"#).unwrap();
        let explicit = if directory {
            "./dep/index.ts"
        } else {
            "./dep.ts"
        };
        std::fs::write(root.path().join("input.ts"), format!("import {{ value }} from '{explicit}'; export function read(): number {{ return value(); }}")).unwrap();
        success(&cli(root.path(), &["migrate", "input.ts"]));
        success(&cli(
            root.path(),
            &["build", "input.fl", "--emit", "js", "--out-dir", "lib"],
        ));
        success(&Command::new("node").current_dir(root.path()).args(["--input-type=module", "-e", "import { read } from './lib/input.js'; if(read() !== 1) throw Error('rebound to Floe');"]).output().unwrap());
    }
}

#[test]
fn migration_rejects_javascript_imports_shadowed_at_deployment() {
    for implementation in ["dep.ts", "dep.js"] {
        let root = fixture(
            "import { value } from './dep.js'; export function read(): number { return value(); }",
        );
        std::fs::write(
            root.path().join(implementation),
            "export function value() { return 1; }",
        )
        .unwrap();
        if implementation == "dep.js" {
            std::fs::write(
                root.path().join("dep.d.ts"),
                "export declare function value(): number;",
            )
            .unwrap();
        }
        std::fs::write(
            root.path().join("dep.fl"),
            "export fn value(): number { 2 }",
        )
        .unwrap();
        let output = cli(root.path(), &["migrate", "input.ts"]);
        assert!(!output.status.success());
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("Ambiguous import"),
            "{output:?}"
        );
        assert!(!root.path().join("input.fl").exists());
    }
}

#[test]
fn migration_rejects_changed_verbatim_import_evaluation() {
    for imports in [
        "import { type Config } from './register.js';",
        "import { Config } from './register.js';",
        "import { type Config, marker } from './register.js';",
    ] {
        let root = fixture(&format!(
            "{imports} export function read(value: Config): Config {{ return value; }}"
        ));
        std::fs::write(root.path().join("tsconfig.json"), r#"{"compilerOptions":{"strict":true,"target":"ESNext","module":"ESNext","verbatimModuleSyntax":true,"types":[]}}"#).unwrap();
        std::fs::write(root.path().join("register.ts"), "export interface Config { value: string } export const marker: number = 1; globalThis.console.log('registered');").unwrap();
        let output = cli(root.path(), &["migrate", "input.ts"]);
        assert!(!output.status.success(), "{imports}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("import runtime semantics"),
            "{output:?}"
        );
        assert!(!root.path().join("input.fl").exists());
    }
}

#[test]
fn migration_preserves_mixed_value_and_type_imports() {
    let root = fixture(
        "import { type Config, marker as readMarker } from './register.js'; export function read(value: Config): number { return readMarker(value); }",
    );
    std::fs::write(root.path().join("register.ts"), "export interface Config { value: number } export function marker(value: Config): number { return value.value; }").unwrap();
    success(&cli(root.path(), &["migrate", "input.ts"]));
    success(&cli(
        root.path(),
        &["build", "input.fl", "--emit", "js", "--out-dir", "lib"],
    ));
    success(&Command::new("node").current_dir(root.path()).args(["--input-type=module", "-e", "import { read } from './lib/input.js'; if(read({value:42}) !== 42) throw Error('value import changed');"]).output().unwrap());
}

#[test]
fn migration_rejects_path_alias_rebinding_to_a_floe_sibling() {
    let root = fixture(
        "import { value } from '@local/dep'; export function read(): number { return value(); }",
    );
    std::fs::write(root.path().join("tsconfig.json"), r#"{"compilerOptions":{"strict":true,"target":"ESNext","moduleResolution":"bundler","module":"ESNext","paths":{"@local/dep":["./dep"]},"types":[]}}"#).unwrap();
    std::fs::write(
        root.path().join("dep.ts"),
        "export function value(): number { return 1; }",
    )
    .unwrap();
    std::fs::write(
        root.path().join("dep.fl"),
        "export fn value(): number { 2 }",
    )
    .unwrap();
    let output = cli(root.path(), &["migrate", "input.ts"]);
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("Floe dependency"),
        "{output:?}"
    );
    assert!(!root.path().join("input.fl").exists());
}
