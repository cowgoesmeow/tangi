use std::process::Command;

#[test]
fn editor_tasks_report_source_locations_without_ariadne() {
    let project = tempfile::tempdir().unwrap();
    let source = project.path().join("main.tg");
    std::fs::write(&source, "// Unicode: 🚀\nconst broken: number = \"wrong\"\ntest \"checked\" { assert broken == 1 }\n").unwrap();
    for command in ["check", "build", "test"] {
        let output = Command::new(env!("CARGO_BIN_EXE_tangi"))
            .current_dir(project.path())
            .args([command, "main.tg", "--diagnostics-json"])
            .output()
            .unwrap();
        assert!(
            !output.status.success(),
            "{command} accepted invalid source"
        );
        let stderr = String::from_utf8(output.stderr).unwrap();
        let diagnostics: Vec<serde_json::Value> = stderr
            .lines()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .filter(|value| value["type"] == "diagnostic")
            .collect();
        assert!(!diagnostics.is_empty(), "{command}: {stderr}");
        assert!(
            diagnostics
                .iter()
                .any(|value| value["line"] == 2 && value["column"].as_u64().unwrap() > 0)
        );
        assert!(
            diagnostics
                .iter()
                .all(|value| value["file"].as_str().unwrap().ends_with("main.tg"))
        );
        assert!(
            !stderr.contains('╭'),
            "{command} leaked human source frames: {stderr}"
        );
    }
}

#[test]
fn structured_errors_keep_byte_columns_across_crlf_and_unicode() {
    let project = tempfile::tempdir().unwrap();
    let lines = [
        "const a = \"café\" + missingFirst",
        "const b = \"雪\" + missingSecond",
    ];
    std::fs::write(project.path().join("main.tg"), lines.join("\r\n")).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(project.path())
        .args(["check", "main.tg", "--diagnostics-json"])
        .output()
        .unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    for (index, line) in lines.iter().enumerate() {
        let column = line.find("missing").unwrap() + 1;
        assert!(
            stderr
                .lines()
                .filter_map(|s| serde_json::from_str::<serde_json::Value>(s).ok())
                .any(|d| d["line"] == index + 1
                    && d["column"] == column
                    && d["severity"] == "Error"),
            "{stderr}"
        );
    }
}

#[test]
fn editor_test_failures_report_assertion_location() {
    let project = tempfile::tempdir().unwrap();
    for (source, line, column) in [
        ("test \"broken\" {\n    assert false\n}\n", 2, 5),
        ("test \"🚀\" { assert false }\n", 1, 15),
    ] {
        std::fs::write(project.path().join("main.tg"), source).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_tangi"))
            .current_dir(project.path())
            .args(["test", "main.tg", "--diagnostics-json"])
            .output()
            .unwrap();
        assert!(!output.status.success());
        let stderr = String::from_utf8(output.stderr).unwrap();
        let diagnostic = stderr
            .lines()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .find(|value| value["type"] == "diagnostic")
            .unwrap_or_else(|| panic!("{stderr}"));
        assert_eq!(diagnostic["line"], line);
        assert_eq!(diagnostic["column"], column);
        assert!(
            diagnostic["message"]
                .as_str()
                .unwrap()
                .contains("assertion failed")
        );
    }
}
