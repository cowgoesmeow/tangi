use std::fs;
use std::path::Path;
use std::process::Command;

fn explain(root: &Path, path: Option<&str>, success: bool) -> String {
    let mut command = Command::new(env!("CARGO_BIN_EXE_tangi"));
    command.current_dir(root).arg("env");
    if let Some(path) = path {
        command.arg(path);
    }
    let output = command.output().unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.status.success(), success, "{text}");
    text
}

fn source(root: &Path, name: &str) {
    let path = root.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, "export const answer = 42\n").unwrap();
}

#[test]
fn explains_suffix_include_shared_and_package_options() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("tangi.jsonc"),
        r#"{
        "conditions": ["development"],
        "environments": {
            "client": {"runtime": "browser", "include": ["ui/**", "ui/*.tg"]},
            "server": {"runtime": "bun"}
        }
    }"#,
    )
    .unwrap();
    for name in ["entry.server.tg", "ui/view.tg", "shared.tg"] {
        source(root, name);
    }
    let suffix = explain(root, Some("entry.server.tg"), true);
    assert!(suffix.contains("Reason: suffix .server"), "{suffix}");
    assert!(suffix.contains("Environment: server"), "{suffix}");
    assert!(suffix.contains("Runtime: bun"), "{suffix}");
    assert!(!suffix.contains("Environment: client"), "{suffix}");
    assert!(suffix.contains("development"), "{suffix}");
    assert!(
        suffix.contains(&root.join("tangi.jsonc").display().to_string()),
        "{suffix}"
    );
    let include = explain(root, Some("ui/view.tg"), true);
    assert!(
        include.contains("Reason: include glob(s): ui/**, ui/*.tg"),
        "{include}"
    );
    assert!(include.contains("Runtime: browser"), "{include}");
    let shared = explain(root, Some("shared.tg"), true);
    assert!(shared.contains("Reason: shared"), "{shared}");
    assert!(shared.contains("Environment: client"), "{shared}");
    assert!(shared.contains("Environment: server"), "{shared}");
    assert!(!root.join(".tangi").exists());
}

#[test]
fn explains_single_inherited_environment_from_nested_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("base.jsonc"),
        r#"{"runtime":"node","conditions":["inherited"]}"#,
    )
    .unwrap();
    fs::write(root.join("tangi.jsonc"), r#"{"extends":"./base.jsonc"}"#).unwrap();
    source(root, "src/main.tg");
    let text = explain(&root.join("src"), Some("main.tg"), true);
    assert!(text.contains("Reason: single environment"), "{text}");
    assert!(text.contains("Runtime: node"), "{text}");
    assert!(text.contains("inherited"), "{text}");
    assert!(
        text.contains(&format!("Root: {}", root.display())),
        "{text}"
    );
    assert!(explain(root, None, true).contains("Reason: single environment"));
}

#[test]
fn unconfigured_and_missing_or_malformed_inputs_are_explicit() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), "{}").unwrap();
    source(root, "main.tg");
    let text = explain(root, Some("main.tg"), true);
    assert!(text.contains("Reason: unconfigured"), "{text}");
    assert!(text.contains("Config: none"), "{text}");
    let missing = explain(root, Some("missing.tg"), false);
    assert!(missing.contains("missing.tg"), "{missing}");
    fs::write(root.join("tangi.jsonc"), "{ invalid").unwrap();
    let malformed = explain(root, Some("main.tg"), false);
    assert!(malformed.contains("tangi.jsonc"), "{malformed}");
}

#[test]
fn conflicting_rules_fail_instead_of_claiming_an_active_target() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("tangi.jsonc"),
        r#"{"environments":{"client":{"runtime":"browser","include":["src/**"]},"server":"node"}}"#,
    )
    .unwrap();
    source(root, "src/main.server.tg");
    let text = explain(root, Some("src/main.server.tg"), false);
    assert!(text.contains("conflicting environment rules"), "{text}");
    assert!(!text.contains("Environment: server"), "{text}");
}

#[test]
fn nested_package_does_not_inherit_enclosing_environment() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("tangi.jsonc"), r#"{"runtime":"browser"}"#).unwrap();
    let member = root.join("packages/server");
    source(&member, "main.tg");
    fs::write(member.join("package.json"), "{}").unwrap();
    let text = explain(root, Some("packages/server/main.tg"), true);
    assert!(text.contains("Reason: unconfigured"), "{text}");
    assert!(!text.contains("Runtime: browser"), "{text}");
    fs::write(member.join("tangi.jsonc"), r#"{"runtime":"node"}"#).unwrap();
    let text = explain(root, Some("packages/server/main.tg"), true);
    assert!(text.contains("Runtime: node"), "{text}");
    assert!(
        text.contains(&format!("Root: {}", member.display())),
        "{text}"
    );
}
