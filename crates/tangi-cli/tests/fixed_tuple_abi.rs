//! Fixed tuple optional-field ABI through the CLI, strict TypeScript and Node.
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn success(output: Output) {
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn fixed_tuple_trusted_call_preserves_positions_and_effects() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("package.json"), r#"{"type":"commonjs"}"#).unwrap();
    fs::write(root.join("tsconfig.json"), r#"{"compilerOptions":{"strict":true,"exactOptionalPropertyTypes":true,"target":"ES2022","module":"Node16","moduleResolution":"Node16"}}"#).unwrap();
    fs::write(root.join("foreign.ts"), r#"
let calls = 0;
export function tuple(value: [{ label?: string }, { label?: string }]): boolean {
  calls++;
  if (value.length !== 2 || value.some(item => Object.hasOwn(item, 'label'))) throw Error('missing fields or tuple length');
  return true;
}
export function distinct(value: [{ count?: number }, { enabled?: boolean; note?: string }]): boolean {
  calls++;
  return value.length === 2 && value[0].count === 0 && value[1].enabled === false && value[1].note === '';
}
export function count(): number { return calls; }
export function both<const T extends readonly string[]>(a: T, b: string[]): number {
  if (!Object.is(a, b) || a.join(':') !== 'left:right') throw Error('repeated pipe identity');
  b.push('tail');
  return a.length;
}
export function reversed<const T extends readonly string[]>(a: string[], b: T): number {
  if (!Object.is(a, b) || b.join(':') !== 'left:right') throw Error('reversed pipe identity');
  a.push('tail');
  return b.length;
}
"#).unwrap();
    fs::write(root.join("main.tg"), r#"import trusted { tuple, distinct, both, reversed } from "./foreign"
export fn empty(): boolean { tuple([{ label: None }, { label: None }]) }
export fn present(): boolean { distinct([{ count: Some(0) }, { enabled: Some(false), note: Some("") }]) }
export fn repeated(): number { ["left", "right"] |> both(_, _) }
export fn repeatedReversed(): number { ["left", "right"] |> reversed(_, _) }
"#).unwrap();
    success(
        Command::new(env!("CARGO_BIN_EXE_tangi"))
            .current_dir(root)
            .args(["build", "main.tg", "--out-dir", "."])
            .output()
            .unwrap(),
    );
    fs::write(
        root.join("driver.ts"),
        r#"
import { empty, present, repeated, repeatedReversed } from './main';
import { count } from './foreign';
if (!empty() || !present() || count() !== 2) throw Error('tuple call or repeated effect');
if (repeated() !== 3) throw Error('const generic repeated pipe');
if (repeatedReversed() !== 3) throw Error('reversed const generic repeated pipe');
"#,
    )
    .unwrap();
    let compiler =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../node_modules/typescript/bin/tsc");
    success(
        Command::new("node")
            .current_dir(root)
            .arg(compiler)
            .args([
                "--ignoreConfig",
                "--strict",
                "--exactOptionalPropertyTypes",
                "--noEmitOnError",
                "--target",
                "es2022",
                "--module",
                "node16",
                "--outDir",
                "dist",
                "driver.ts",
            ])
            .output()
            .unwrap(),
    );
    success(
        Command::new("node")
            .current_dir(root)
            .arg("dist/driver.js")
            .output()
            .unwrap(),
    );
}

#[test]
fn fixed_tuple_rejects_arrays_with_guidance_and_wrong_lengths() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("package.json"), r#"{"type":"commonjs"}"#).unwrap();
    fs::write(root.join("foreign.ts"), "export function tuple(value: [{ label?: string }, { label?: string }]): boolean { return value.length === 2; }\nexport function triple(value: [{ label?: string }, { label?: string }, { label?: string }]): boolean { return value.length === 3; }\n").unwrap();
    for (callee, argument, needs_guidance) in [
        ("tuple", "values", true),
        ("tuple", "[{ label: None }]", false),
        (
            "tuple",
            "[{ label: None }, { label: None }, { label: None }]",
            false,
        ),
        ("triple", "({ label: None }, { label: None })", false),
        (
            "tuple",
            "({ label: None }, { label: None }, { label: None })",
            false,
        ),
    ] {
        fs::write(root.join("bad.tg"), format!(
            "import trusted {{ {callee} }} from \"./foreign\"\nexport fn bad(): boolean {{\nconst values = [{{ label: None }}, {{ label: None }}]\n{callee}({argument})\n}}\n"
        )).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_tangi"))
            .current_dir(root)
            .args(["build", "bad.tg", "--out-dir", "."])
            .output()
            .unwrap();
        assert!(
            !output.status.success(),
            "accepted invalid argument: {argument}: {output:?}\n{}",
            fs::read_to_string(root.join("bad.ts")).unwrap_or_default()
        );
        let diagnostic = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            diagnostic.contains("[E001]") || diagnostic.contains("[TS2345]"),
            "{diagnostic}"
        );
        if needs_guidance {
            assert!(
                diagnostic.contains("tuple literal") && diagnostic.contains("(first, second)"),
                "{diagnostic}"
            );
        }
    }
}

#[test]
fn repeated_pipe_does_not_make_tangi_tuples_mutable() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for (first, second) in [
        ("(number, number)", "Array<number>"),
        ("Array<number>", "(number, number)"),
    ] {
        fs::write(root.join("bad.tg"), format!(
            "fn useBoth(a: {first}, b: {second}): number {{ 1 }}\nexport fn run(pair: (number, number)): number {{ pair |> useBoth(_, _) }}\n"
        )).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_tangi"))
            .current_dir(root)
            .args(["build", "bad.tg", "--out-dir", "."])
            .output()
            .unwrap();
        assert!(
            !output.status.success(),
            "accepted readonly tuple as mutable array"
        );
        let diagnostic = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(diagnostic.contains("[E001]"), "{diagnostic}");
    }
}
