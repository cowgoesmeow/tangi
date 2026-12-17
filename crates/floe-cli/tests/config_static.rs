use std::{fs, path::Path, process::Command};

fn run(root: &Path, args: &[&str], success: bool) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_floe"))
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.status.success(), success, "{args:?}: {text}");
    text
}

#[test]
fn static_config_is_checked_formatted_and_never_emitted() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), "{}").unwrap();
    fs::write(root.join("base.jsonc"), r#"{"conditions":["development"]}"#).unwrap();
    fs::write(root.join("floe.config.fl"), "import { defineConfig } from \"floe/config\"\nlet runtime=\"browser\"\nlet config=defineConfig({extends: \"./base.jsonc\", runtime: runtime})\nexport default config\n").unwrap();
    fs::write(root.join("main.fl"), "export let answer = 42\n").unwrap();
    run(root, &["check", "floe.config.fl"], true);
    run(root, &["check", "."], true);
    run(root, &["fmt", "floe.config.fl"], true);
    run(root, &["fmt", "floe.config.fl", "--check"], true);
    run(root, &["build", "floe.config.fl", "--emit-stdout"], true);
    run(root, &["build", "."], true);
    assert!(root.join(".floe/main.ts").is_file());
    assert!(!root.join(".floe/floe.config.ts").exists());
    assert!(!root.join(".floe/floe.config.d.fl.ts").exists());
    let env = run(root, &["env", "main.fl"], true);
    assert!(
        env.contains(&root.join("floe.config.fl").display().to_string()),
        "{env}"
    );
    assert!(env.contains("Runtime: browser"), "{env}");
    fs::write(
        root.join("consumer.fl"),
        "import config from \"./floe.config.fl\"\n",
    )
    .unwrap();
    assert!(run(root, &["check", "consumer.fl"], false).contains("not an application module"));
}

#[test]
fn native_config_wins_without_parsing_shadowed_jsonc() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("floe.config.fl"), "import { defineConfig } from \"floe/config\"\nlet config = defineConfig({runtime: \"browser\"})\nexport default config\n").unwrap();
    fs::write(root.join("main.fl"), "export let title = document.title\n").unwrap();
    fs::write(root.join("floe.jsonc"), "not valid jsonc").unwrap();
    for args in [
        &["env", "main.fl"],
        &["check", "."],
        &["check", "floe.config.fl"],
        &["build", "."],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_floe"))
            .current_dir(root)
            .args(args)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{args:?}: {stderr}");
        assert_eq!(stderr.matches("warning: using").count(), 1, "{stderr}");
        assert!(
            stderr.contains("floe.config.fl; ignoring") && stderr.contains("floe.jsonc"),
            "{stderr}"
        );
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(!stdout.contains("ignoring"));
        if args[0] == "env" {
            assert!(stdout.contains("Runtime: browser"), "{stdout}");
        }
    }
    fs::write(root.join("floe.jsonc"), r#"{"runtime":"node"}"#).unwrap();
    fs::write(root.join("floe.config.fl"), "let invalid = 1").unwrap();
    let error = run(root, &["env"], false);
    assert!(
        error.contains("ignoring") && error.contains("defineConfig"),
        "{error}"
    );
}

#[test]
fn dynamic_configuration_is_rejected_without_running_it() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("floe.config.fl"), "import { defineConfig } from \"floe/config\"\nlet config = defineConfig({runtime: readRuntime()})\nexport default config\n").unwrap();
    for args in [
        vec!["check", "floe.config.fl"],
        vec!["build", "floe.config.fl"],
        vec!["fmt", "floe.config.fl"],
        vec!["check", "."],
        vec!["env"],
    ] {
        run(root, &args, false);
    }
    assert!(!root.join(".floe").exists());
}
