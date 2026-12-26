use std::fs;
use std::process::Command;

#[test]
fn comparisons_use_captured_record_values_instead_of_constructor_metadata() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("package.json"), "{}").unwrap();
    fs::write(
        root.path().join("point.test.fl"),
        "type Point = { x: number }\ntest \"different\" { assert Point { x: 1 } == Point { x: 2 } }",
    ).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_floe"))
        .current_dir(root.path())
        .args(["test", "point.test.fl"])
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "unequal records passed");
    assert!(error.contains("assertion failed"), "{error}");
}

#[test]
fn production_cannot_reach_an_external_suite_through_typescript() {
    let root = tempfile::tempdir().unwrap();
    for (name, body) in [
        ("package.json", "{\"type\":\"module\"}"),
        (
            "main.fl",
            "import trusted { value } from \"./bridge\"\nexport const answer = value",
        ),
        (
            "bridge.ts",
            "import './secret.test'; export const value = 42;",
        ),
        ("secret.test.fl", "export const secret = 42"),
    ] {
        fs::write(root.path().join(name), body).unwrap();
    }
    for args in [
        &["check", "main.fl"][..],
        &["build", "--emit", "js", "--out-dir", "dist", "."][..],
        &["build", "--module-json", "secret.test.fl"],
        &["build", "--emit-stdout", "secret.test.fl"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_floe"))
            .current_dir(root.path())
            .args(args)
            .output()
            .unwrap();
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{args:?} published a test module");
        assert!(error.contains("test-only module"), "{args:?}: {error}");
        assert!(!root.path().join("dist/secret.test.js").exists());
    }
}

#[cfg(unix)]
#[test]
#[ignore = "requires project Playwright and installed Chromium"]
fn worker_application_messages_cannot_complete_a_suite() {
    let root = tempfile::tempdir().unwrap();
    let project = std::env::var("FLOE_PLAYWRIGHT_PROJECT").expect("set FLOE_PLAYWRIGHT_PROJECT");
    for (name, body) in [
        ("package.json", "{\"type\":\"module\"}"),
        (
            "floe.jsonc",
            r#"{"environments":{"background":{"runtime":"worker"}}}"#,
        ),
        (
            "announce.js",
            "export function announce() { postMessage({results: []}); return 42; }",
        ),
        ("announce.d.ts", "export function announce(): number;"),
        (
            "messages.test.fl",
            "import trusted { announce } from \"./announce.js\"\ntest \"ordinary messages\" { assert announce() == 42 }",
        ),
    ] {
        fs::write(root.path().join(name), body).unwrap();
    }
    std::os::unix::fs::symlink(
        std::path::Path::new(&project).join("node_modules"),
        root.path().join("node_modules"),
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_floe"))
        .current_dir(root.path())
        .args(["test", "."])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("PASS ordinary messages"));
}
