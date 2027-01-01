use serde_json::{Value, json};
use std::path::Path;
use std::process::{Command, Output};

fn impact(root: &Path, files: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root)
        .args(["impact", "--json"])
        .args(files)
        .output()
        .unwrap()
}

fn report(output: &Output) -> Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn fixture() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("src")).unwrap();
    std::fs::create_dir(root.path().join("tests")).unwrap();
    for (file, source) in [
        ("package.json", r#"{"scripts":{"build":"touch executed"}}"#),
        ("src/base.tg", "export fn base(): number { 1 }\n"),
        (
            "src/middle.tg",
            "import { base } from \"./base\"\nexport fn middle(): number { base() }\n",
        ),
        (
            "src/top.tg",
            "import { middle } from \"./middle\"\nexport fn top(): number { middle() }\n",
        ),
        (
            "src/other.tg",
            "export fn other(): number { 7 }\nconst forgotten = 4\n",
        ),
        (
            "tests/top.test.tg",
            "import { top } from \"../src/top\"\ntest \"top works\" { assert top() == 1 }\n",
        ),
    ] {
        std::fs::write(root.path().join(file), source).unwrap();
    }
    root
}

#[test]
fn extensionless_import_follows_runtime_even_with_a_declaration_companion() {
    for extension in ["js", "mjs"] {
        let root = fixture();
        let src = root.path().join("src");
        std::fs::write(
            src.join("main.tg"),
            "import { compute } from \"./loader\"\nexport fn answer(): number { compute() }\n",
        )
        .unwrap();
        std::fs::write(
            src.join("loader.d.ts"),
            "export declare function compute(): number;",
        )
        .unwrap();
        std::fs::write(
            src.join(format!("loader.{extension}")),
            "export { compute } from './peer.js';",
        )
        .unwrap();
        std::fs::write(
            src.join("peer.js"),
            "export function compute() { return 42; }",
        )
        .unwrap();
        let result = report(&impact(root.path(), &["src/peer.js"]));
        assert_eq!(result["affectedBuildInputs"], json!(["src/main.tg"]));
    }
}

#[test]
fn transitive_impact_includes_tests_but_not_unrelated_builds() {
    let root = fixture();
    let first = impact(root.path(), &["src/base.tg"]);
    let info = report(&first);
    assert_eq!(first.stdout, impact(root.path(), &["src/base.tg"]).stdout);
    assert_eq!(
        info["affectedBuildInputs"],
        json!(["src/base.tg", "src/middle.tg", "src/top.tg"])
    );
    assert_eq!(info["affectedTests"][0]["file"], "tests/top.test.tg");
    assert!(
        info["exportsAtRisk"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["name"] == "top")
    );
    assert!(
        !info["exportsAtRisk"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["name"] == "other")
    );
    assert_eq!(info["commands"][0]["argv"], json!(["tangi", "build"]));
    assert!(!root.path().join(".tangi").exists());
    assert!(!root.path().join("executed").exists());
}

#[test]
fn whole_package_unrelated_and_test_only_selections() {
    let root = fixture();
    let all = report(&impact(root.path(), &[]));
    assert_eq!(
        all["affectedBuildInputs"],
        json!(["src/base.tg", "src/middle.tg", "src/other.tg", "src/top.tg"])
    );
    assert!(
        all["unusedPrivateDeclarations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["name"] == "forgotten")
    );
    let other = report(&impact(root.path(), &["src/other.tg"]));
    assert_eq!(other["affectedBuildInputs"], json!(["src/other.tg"]));
    assert_eq!(other["affectedTests"], json!([]));
    let test = report(&impact(root.path(), &["tests/top.test.tg"]));
    assert_eq!(test["affectedBuildInputs"], json!([]));
    assert_eq!(
        test["commands"][0]["argv"],
        json!(["tangi", "test", "--", "tests/top.test.tg"])
    );
}

#[test]
fn unknown_external_and_broken_inputs_fail_without_a_partial_plan() {
    let root = fixture();
    std::fs::write(root.path().join("unknown.tg"), "export const unknown = 1\n").unwrap();
    let outside = tempfile::NamedTempFile::new().unwrap();
    for file in ["missing.tg", "unknown.tg", outside.path().to_str().unwrap()] {
        let output = impact(root.path(), &[file]);
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
    }
    std::fs::write(root.path().join("src/other.tg"), "export fn broken(\n").unwrap();
    let output = impact(root.path(), &["src/base.tg"]);
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    std::fs::write(
        root.path().join("src/other.tg"),
        "import { missing } from \"./missing\"\nexport const x = missing\n",
    )
    .unwrap();
    assert!(!impact(root.path(), &["src/base.tg"]).status.success());
    assert!(!root.path().join(".tangi").exists());
}

#[test]
fn configured_packages_report_private_bindings_and_external_export_names() {
    let root = fixture();
    std::fs::write(
        root.path().join("tangi.config.tg"),
        include_str!("../../../examples/hono-api/tangi.config.tg"),
    )
    .unwrap();
    std::fs::write(
        root.path().join("src/barrel.tg"),
        r#"export { base as amount } from "./base"
export trait Display { fn display(self): string }
fn local(): number { 1 }
export default local
"#,
    )
    .unwrap();
    let info = report(&impact(root.path(), &[]));
    for name in ["amount", "Display", "default"] {
        assert!(
            info["exportsAtRisk"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["name"] == name),
            "{info}"
        );
    }
    assert!(
        info["unusedPrivateDeclarations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["name"] == "forgotten"),
        "{info}"
    );
}
