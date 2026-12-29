use std::fs;
use std::path::Path;
use std::process::{Command, Output};

fn doctor(root: &Path, success: bool) -> String {
    let output: Output = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root)
        .env("PATH", root)
        .arg("doctor")
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.status.success(), success, "{text}");
    text
}

fn source(root: &Path) {
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("src/main.tg"),
        "export fn answer(): number { 42 }\n",
    )
    .unwrap();
}

#[test]
fn standalone_needs_no_configuration_and_writes_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    source(root);
    let text = doctor(root, true);
    assert!(text.contains("standalone project"), "{text}");
    assert!(
        text.contains(&format!("Source root: {}", root.join("src").display())),
        "{text}"
    );
    assert!(!root.join(".tangi").exists());
    assert!(!root.join("node_modules").exists());
    assert!(!root.join("package.json").exists());
    assert_eq!(fs::read_dir(root).unwrap().count(), 1);
}

#[test]
fn nested_member_reports_package_roots_and_missing_integration_without_writes() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"workspaces":["packages/*"]}"#,
    )
    .unwrap();
    let member = root.join("packages/app");
    source(&member);
    let manifest = r#"{"dependencies":{"vite":"*"},"tangi":{"outDir":"generated","emit":"js"}}"#;
    fs::write(member.join("package.json"), manifest).unwrap();
    let nested = member.join("src/deep");
    fs::create_dir(&nested).unwrap();
    let text = doctor(&nested, true);
    assert!(
        text.contains(&format!("Project root: {}", member.display())),
        "{text}"
    );
    assert!(
        text.contains(&format!(
            "Output root: {}",
            member.join("generated").display()
        )),
        "{text}"
    );
    assert!(
        text.contains(&format!("Workspace: {} (member)", root.display())),
        "{text}"
    );
    assert!(text.contains("tangi add vite"), "{text}");
    assert!(!member.join("tangi").exists());
    assert!(!member.join("generated").exists());
    assert_eq!(
        fs::read_to_string(member.join("package.json")).unwrap(),
        manifest
    );
}

#[test]
fn malformed_local_and_enclosing_configuration_is_fatal() {
    for file in ["package.json", "tsconfig.json"] {
        let tmp = tempfile::tempdir().unwrap();
        source(tmp.path());
        fs::write(tmp.path().join(file), "{ invalid").unwrap();
        let text = doctor(tmp.path(), false);
        assert!(text.contains(file), "{text}");
        assert!(!tmp.path().join(".tangi").exists());
    }
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("package.json"), r#"{"workspaces":42}"#).unwrap();
    let member = tmp.path().join("app");
    source(&member);
    fs::write(member.join("package.json"), "{}").unwrap();
    let text = doctor(&member, false);
    assert!(text.contains("workspaces"), "{text}");
}

#[test]
fn excluded_member_and_unresolved_import_fail_without_artifacts() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"workspaces":["packages/*","!packages/app"]}"#,
    )
    .unwrap();
    let member = root.join("packages/app");
    source(&member);
    fs::write(member.join("package.json"), "{}").unwrap();
    assert!(doctor(&member, false).contains("excludes"));
    fs::write(
        root.join("package.json"),
        r#"{"workspaces":["packages/*"]}"#,
    )
    .unwrap();
    fs::write(
        member.join("src/main.tg"),
        "import { absent } from \"./missing.tg\"\nexport fn answer(): number { absent() }\n",
    )
    .unwrap();
    let text = doctor(&member, false);
    assert!(text.contains("missing"), "{text}");
    assert!(!member.join(".tangi").exists());
}

#[test]
fn conflicting_settings_explain_precedence() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    source(root);
    fs::write(
        root.join("package.json"),
        r#"{"tangi":{"source":"src","outDir":"generated"}}"#,
    )
    .unwrap();
    fs::write(
        root.join("tsconfig.json"),
        r#"{"compilerOptions":{"rootDir":"other","outDir":"ts-dist"}}"#,
    )
    .unwrap();
    let text = doctor(root, true);
    assert!(text.contains("overrides tsconfig rootDir"), "{text}");
    assert!(text.contains("does not control Tangi output"), "{text}");
    assert!(!root.join("generated").exists());
    assert!(!root.join("ts-dist").exists());
}

#[test]
fn jsonc_conflicts_and_generated_adapters_are_reported_correctly() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    source(root);
    fs::write(root.join("package.json"), r#"{"dependencies":{"vite":"*","tsdown":"*","bunup":"*","esbuild":"*"},"tangi":{"source":"src"}}"#).unwrap();
    fs::write(
        root.join("tsconfig.json"),
        "{ // accepted JSONC\n\"compilerOptions\":{\"rootDir\":\"other\",},\n}",
    )
    .unwrap();
    fs::create_dir(root.join("tangi")).unwrap();
    for adapter in ["vite", "rolldown", "bun", "esbuild"] {
        fs::write(
            root.join(format!("tangi/{adapter}.ts")),
            "// local adapter\n",
        )
        .unwrap();
    }
    let text = doctor(root, true);
    assert!(text.contains("overrides tsconfig rootDir"), "{text}");
    assert!(!text.contains("missing Tangi"), "{text}");
}

#[test]
fn editor_probe_needs_no_project_or_editor_and_writes_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("package.json"), "{invalid").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(tmp.path())
        .env("PATH", tmp.path())
        .args(["doctor", "--editors"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{text}");
    assert!(
        text.contains(concat!(
            "CLI: compatible (version ",
            env!("CARGO_PKG_VERSION"),
            ")"
        )),
        "{text}"
    );
    assert!(text.contains("Neovim: absent (version unknown)"), "{text}");
    assert!(text.contains("Running editor LSP: unknown"), "{text}");
    assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1);
}

#[test]
fn editor_and_package_probes_are_explicit_alternatives() {
    let tmp = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(tmp.path())
        .args(["doctor", "--editors", "--package"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("cannot be used with"), "{error}");
    assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 0);
}
