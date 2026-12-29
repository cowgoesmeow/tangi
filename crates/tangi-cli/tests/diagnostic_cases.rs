use std::{
    fs,
    process::{Command, Output},
};

fn run(source: &str, args: &[&str]) -> (tempfile::TempDir, Output) {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("package.json"), "{\"type\":\"module\"}").unwrap();
    fs::write(root.path().join("case.tg"), source).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root.path())
        .arg("test")
        .args(args)
        .output()
        .unwrap();
    (root, output)
}

fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

#[test]
fn exact_errors_pass_without_emitting_or_executing() {
    let (root, output) = run(
        "const value: number = \"wrong\"\ntest \"must not execute\" { assert false }",
        &["--expect-error", "E001", "case.tg"],
    );
    assert!(output.status.success(), "{}", text(&output));
    assert!(text(&output).contains("no execution"));
    assert!(!root.path().join(".tangi-tests-output").exists());
    assert!(!root.path().join(".tangi").exists());
}

#[test]
fn successful_compilation_and_wrong_error_are_failures() {
    for (source, expected) in [
        ("const value: number = 1", "got []"),
        ("const value = missing", "E002"),
        (
            "const first: number = \"wrong\"\nconst second = missing",
            "E002",
        ),
    ] {
        let (_, output) = run(source, &["--expect-error", "E001", "case.tg"]);
        assert!(!output.status.success(), "{}", text(&output));
        assert!(
            text(&output).contains("diagnostic mismatch"),
            "{}",
            text(&output)
        );
        assert!(text(&output).contains(expected), "{}", text(&output));
    }
}

#[test]
fn exact_multiset_rejects_extra_errors_and_accepts_repeated_codes() {
    let source = "const first: number = \"wrong\"\nconst second: number = \"also wrong\"";
    for codes in [
        vec!["--expect-error", "E001"],
        vec!["--expect-error", "E001,E001"],
        vec!["--expect-error", "E001", "--expect-error", "E001"],
    ] {
        let mut args = codes.clone();
        args.push("case.tg");
        let (_, output) = run(source, &args);
        assert_eq!(
            output.status.success(),
            codes.len() > 2 || codes[1].contains(','),
            "{}",
            text(&output)
        );
    }
}

#[test]
fn diagnostic_mode_is_explicit_and_incompatible_with_runtime_options() {
    for args in [
        vec!["--expect-error", "E001"],
        vec!["--expect-error", "E001", "."],
        vec!["--expect-error", "bad", "case.tg"],
        vec!["--expect-error", "E001", "case.tg", "--coverage"],
        vec!["--expect-error", "E001", "case.tg", "--host", "node"],
        vec!["--expect-error", "E001", "case.tg", "--watch"],
    ] {
        let (_, output) = run("const value: number = \"wrong\"", &args);
        assert!(!output.status.success(), "{}", text(&output));
    }
}

#[test]
fn uncoded_parse_errors_do_not_match_expected_checker_errors() {
    let (_, output) = run("fn broken( {", &["--expect-error", "E001", "case.tg"]);
    assert!(!output.status.success(), "{}", text(&output));
    assert!(
        text(&output).contains("diagnostic mismatch"),
        "{}",
        text(&output)
    );
}

#[test]
fn todo_example_tables_properties_and_snapshots_execute_with_coverage() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("package.json"), "{\"type\":\"module\"}").unwrap();
    for (name, source) in [
        (
            "todo.tg",
            include_str!("../../../examples/todo-app/src/todo.tg"),
        ),
        (
            "types.tg",
            include_str!("../../../examples/todo-app/src/types.tg"),
        ),
        (
            "validation.test.tg",
            include_str!("../../../examples/todo-app/src/validation.test.tg"),
        ),
    ] {
        fs::write(root.path().join(name), source).unwrap();
    }
    let output = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root.path())
        .args(["test", ".", "--coverage", "--reporter", "json"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", text(&output));
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["failed"], 0);
    assert_eq!(report["coverage"]["covered"], report["coverage"]["total"]);
    eprintln!(
        "todo example: {} passed; top-level function coverage {}/{}",
        report["passed"], report["coverage"]["covered"], report["coverage"]["total"]
    );
    for prefix in ["table:", "property:", "snapshot:"] {
        assert!(
            report["cases"]
                .as_array()
                .unwrap()
                .iter()
                .any(|case| case["name"].as_str().unwrap().starts_with(prefix))
        );
    }
    let functions = report["coverage"]["functions"].as_array().unwrap();
    for name in ["validateTodo", "parseTodo", "parseTodos"] {
        let function = functions
            .iter()
            .find(|function| function["name"] == name)
            .unwrap();
        assert!(function["hits"].as_u64().unwrap() > 0, "{function}");
    }
}
