//! End-to-end cover for the exit code of the two `tangi build` paths that
//! print TypeScript to stdout.
//!
//! `@tangilang/core` runs `tangi build --emit-stdout <file>` with
//! `execFileSync`, which throws on a non-zero exit only and drops stderr
//! when the exit is zero. The Vite and esbuild plugins hand whatever
//! comes back to the bundler. So a zero exit on a file codegen could not
//! emit serves `undefined` where a value belongs, and reports nothing.
//! These tests run the real binary and read its exit code. See issue
//! #1493.

use std::io::Write;
use std::process::{Command, Stdio};

/// `bogusName` resolves to nothing, so checked emission reports E002.
const BROKEN: &str = "export fn main(): number { bogusName(1) }\n";

const SOUND: &str = "export fn main(): number { 1 }\n";

/// Write `source` into a fresh directory and run
/// `tangi build --emit-stdout` over the file.
fn build_emit_stdout(source: &str) -> std::process::Output {
    build_emit_stdout_with_args(source, &[])
}

fn build_emit_stdout_with_args(source: &str, args: &[&str]) -> std::process::Output {
    let project = tempfile::tempdir().expect("failed to create a temp directory");
    let file = project.path().join("main.tg");
    std::fs::write(&file, source).expect("failed to write the source file");

    Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(project.path())
        .arg("build")
        .arg("--emit-stdout")
        .arg("main.tg")
        .args(args)
        .output()
        .expect("failed to run tangi build --emit-stdout")
}

/// Pipe `source` into `tangi build -` and return what the run produced.
fn build_stdin(source: &str) -> std::process::Output {
    build_stdin_with_args(source, &[])
}

fn build_stdin_with_args(source: &str, args: &[&str]) -> std::process::Output {
    let project = tempfile::tempdir().expect("failed to create a temp directory");

    let mut child = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(project.path())
        .arg("build")
        .arg("-")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed to spawn tangi build -");
    child
        .stdin
        .as_mut()
        .expect("stdin is piped")
        .write_all(source.as_bytes())
        .expect("failed to write the source to stdin");

    child
        .wait_with_output()
        .expect("failed to run tangi build -")
}

#[test]
fn build_emit_stdout_exits_non_zero_for_a_file_codegen_cannot_emit() {
    let output = build_emit_stdout(BROKEN);

    assert!(
        !output.status.success(),
        "the run must fail, because its caller reads the exit code and nothing else. stdout: {}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("E002"),
        "the run must say why it failed, got: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        String::from_utf8_lossy(&output.stdout).is_empty(),
        "a file codegen cannot emit must reach no caller, got: {}",
        String::from_utf8_lossy(&output.stdout)
    );
}

#[test]
fn build_emit_stdout_still_prints_a_sound_file_and_exits_zero() {
    let output = build_emit_stdout(SOUND);

    assert!(
        output.status.success(),
        "a sound file must still compile, stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("function main"),
        "a sound file must still reach stdout, got: {}",
        String::from_utf8_lossy(&output.stdout)
    );
}

#[test]
fn build_stdin_exits_non_zero_for_a_file_codegen_cannot_emit() {
    let output = build_stdin(BROKEN);

    assert!(
        !output.status.success(),
        "the stdin path carries the same contract as the file path. stdout: {}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(
        String::from_utf8_lossy(&output.stdout).is_empty(),
        "a file codegen cannot emit must reach no caller, got: {}",
        String::from_utf8_lossy(&output.stdout)
    );
}

#[test]
fn build_stdin_still_prints_a_sound_file_and_exits_zero() {
    let output = build_stdin(SOUND);

    assert!(
        output.status.success(),
        "a sound file must still compile, stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("function main"),
        "a sound file must still reach stdout, got: {}",
        String::from_utf8_lossy(&output.stdout)
    );
}

#[test]
fn checker_errors_do_not_reach_either_stdout_consumer() {
    let source = "export fn mismatch(): boolean { 1 == \"hello\" }\n";
    for output in [build_emit_stdout(source), build_stdin(source)] {
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{stderr}");
        assert!(stderr.contains("E008"), "{stderr}");
        assert!(output.stdout.is_empty(), "{output:?}");
    }
}

#[test]
fn incomplete_edits_fail_without_cascades_and_repaired_file_builds() {
    let project = tempfile::tempdir().unwrap();
    let file = project.path().join("main.tg");
    let cases = [
        (
            "const value = (1 +)",
            "const value = (1 + 2)",
            "expected expression",
        ),
        (
            "const value = 1 +)",
            "const value = 1 + 2",
            "expected expression",
        ),
        ("fn f() { 1 +) }", "fn f() { 1 + 2 }", "expected expression"),
        (
            "test \"broken\" { 1 +) }",
            "test \"broken\" { 1 + 2 }",
            "expected expression",
        ),
        ("const x = mock<User>(", "const x = 1", "rightparen"),
        ("const x = mock<User>(]", "const x = 1", "rightparen"),
        (
            "const text = `${1 +}`\nconst broken = (1 +)",
            "const text = `${1 + 2}`\nconst broken = (1 + 2)",
            "expected expression",
        ),
        (
            "const value = match true { true }",
            "const value = match true { true -> 1, false -> 2 }",
            "pattern -> expression",
        ),
        (
            "const value = match true { true -> , false -> 2 }",
            "const value = match true { true -> 1, false -> 2 }",
            "expected expression",
        ),
        (
            "import { value } from \"./missing_recovery_module\"\nconst answer = value",
            "const answer = 1",
            "cannot find module",
        ),
        (
            "fn take(x: number): number { x }\nconst value = take(\"bad\")",
            "fn take(x: number): number { x }\nconst value = take(1)",
            "expected",
        ),
    ];
    for (broken, repaired, message) in cases {
        std::fs::write(&file, format!("{broken}\nconst intact = 42\n")).unwrap();
        let run = || {
            Command::new(env!("CARGO_BIN_EXE_tangi"))
                .current_dir(project.path())
                .args(["build", "--emit-stdout", "main.tg"])
                .output()
                .unwrap()
        };
        let output = run();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{broken}: {stderr}");
        assert!(
            stderr.to_lowercase().contains(message),
            "{broken}: {stderr}"
        );
        assert!(!stderr.contains("undefined variable"), "{broken}: {stderr}");
        assert!(output.stdout.is_empty(), "{broken}: {output:?}");
        std::fs::write(&file, format!("{repaired}\nconst intact = 42\n")).unwrap();
        let output = run();
        assert!(
            output.status.success(),
            "{repaired}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!output.stdout.is_empty(), "{repaired}");
    }
}

#[test]
fn type_mismatches_explain_arguments_returns_and_bindings() {
    let source = "fn take(value: number): number { value }\nconst assigned: number = \"bad\"\nfn returned(): number { \"wrong\" }\nconst called = take(\"argument\")\n";
    let output = build_emit_stdout(source);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    for expected in [
        r#"binding annotation: expected `number`, found `"bad"`"#,
        "function `returned`: expected return type `number`, found `string`",
        "argument 1 to `take`: expected `number`, found `string`",
        "change the annotation",
        "change the return annotation",
        "parameter's expected type",
    ] {
        assert!(stderr.contains(expected), "missing {expected}: {stderr}");
    }
    assert!(output.stdout.is_empty(), "{output:?}");
}

#[test]
fn build_rejects_an_unknown_backend_before_reading_input() {
    let output = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .args(["build", "-", "--backend", "unknown"])
        .stdin(Stdio::null())
        .output()
        .expect("failed to run tangi build");
    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("oxc"), "{stderr}");
    assert!(output.stdout.is_empty());
}

#[test]
fn default_and_explicit_oxc_compile_file_and_stdin_to_identical_stdout() {
    for (default, explicit) in [
        (
            build_emit_stdout(SOUND),
            build_emit_stdout_with_args(SOUND, &["--backend", "oxc"]),
        ),
        (
            build_stdin(SOUND),
            build_stdin_with_args(SOUND, &["--backend", "oxc"]),
        ),
    ] {
        assert_eq!(default.stdout, explicit.stdout);
        for output in [default, explicit] {
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            let code = String::from_utf8(output.stdout).expect("output is UTF-8");
            assert!(code.contains("function main"), "{code}");
            assert!(!code.contains("@ts-nocheck"), "{code}");
            assert!(code.contains("sourceMappingURL=data:"), "{code}");
        }
    }
}
