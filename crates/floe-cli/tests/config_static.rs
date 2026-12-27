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
fn cold_cache_rejection_preserves_new_context_and_ambient_invalidation() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(
        root.join("src/main.fl"),
        "export fn value(x: number): number { x + 1 }\n",
    )
    .unwrap();
    let args = ["build", "src", "--out-dir", "out"];
    run(root, &args, true);
    run(root, &args, true);
    fs::write(
        root.join("floe.jsonc"),
        r#"{"runtime":"es","types":["./globals.d.ts"]}"#,
    )
    .unwrap();
    fs::write(
        root.join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true}}"#,
    )
    .unwrap();
    fs::write(
        root.join("globals.d.ts"),
        "declare const buildNumber: number;\n",
    )
    .unwrap();
    fs::write(
        root.join("src/main.fl"),
        "export fn value(x: number): number { x + buildNumber }\n",
    )
    .unwrap();
    run(root, &args, true);
    let output = root.join("out/src/main.ts");
    let before = fs::read_to_string(&output).unwrap();
    assert!(before.contains("buildNumber"));
    // Neither input discovery nor source contents change on this failure.
    fs::write(
        root.join("globals.d.ts"),
        "declare const buildNumber: string;\n",
    )
    .unwrap();
    run(root, &args, false);
    assert_eq!(fs::read_to_string(&output).unwrap(), before);
    fs::write(
        root.join("globals.d.ts"),
        "declare const buildNumber: number;\n",
    )
    .unwrap();
    run(root, &args, true);
    // Removing the environment must not keep accepting its ambient symbols.
    fs::remove_file(root.join("floe.jsonc")).unwrap();
    run(root, &args, false);
    assert_eq!(fs::read_to_string(&output).unwrap(), before);
}

#[test]
fn browser_build_accepts_literal_and_narrowed_boolean_conditions() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    run(root, &["config", "init", "--runtime", "browser"], true);
    fs::write(
        root.join("main.fl"),
        r#"export const result = if true { 1 } else { 2 }
export const other = if false { 1 } else { 2 }
export fn choose(flag: boolean): number {
    if flag { if flag { 3 } else { 4 } } else { 5 }
}
"#,
    )
    .unwrap();
    run(root, &["check", "main.fl"], true);
    run(root, &["build", "main.fl"], true);
    let output = Command::new("bun")
        .current_dir(root)
        .args([
            "-e",
            "import { result, other, choose } from './.floe/main.ts';
             console.log(result, other, choose(true), choose(false))",
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "1 2 3 5");
}

#[test]
fn init_creates_one_valid_portable_config_and_never_overwrites() {
    for (name, other, args) in [
        ("floe.config.fl", "floe.jsonc", &["config", "init"][..]),
        (
            "floe.jsonc",
            "floe.config.fl",
            &["config", "init", "--jsonc"][..],
        ),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        run(root, args, true);
        assert!(run(root, &["config", "validate"], true).contains(name));
        assert!(run(root, &["config", "show"], true).contains("Runtime: es"));
        if name == "floe.config.fl" {
            run(root, &["fmt", "--check", name], true);
        }
        fs::write(root.join(name), "user edits").unwrap();
        for args in [&["config", "init"][..], &["config", "init", "--jsonc"][..]] {
            let error = run(root, args, false);
            assert!(
                error.contains(name) && error.contains("floe config validate"),
                "{error}"
            );
        }
        assert_eq!(fs::read_to_string(root.join(name)).unwrap(), "user edits");
        assert!(!root.join(other).exists());
        fs::write(root.join(other), "other edits").unwrap();
        let error = run(root, args, false);
        assert!(error.contains("floe.config.fl already exists"), "{error}");
        assert_eq!(fs::read_to_string(root.join(name)).unwrap(), "user edits");
        assert_eq!(fs::read_to_string(root.join(other)).unwrap(), "other edits");
    }
}

#[test]
fn runtime_typo_reports_a_repair_without_rewriting_configuration() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("floe.jsonc");
    let content = r#"{"runtime":"browesr"}"#;
    fs::write(&path, content).unwrap();
    let error = run(tmp.path(), &["config", "validate"], false);
    assert!(error.contains("did you mean \"browser\"?"), "{error}");
    assert_eq!(fs::read_to_string(path).unwrap(), content);
}

#[test]
fn init_selects_the_requested_runtime_in_either_format() {
    for runtime in ["es", "browser", "node", "bun", "worker"] {
        for jsonc in [false, true] {
            let tmp = tempfile::tempdir().unwrap();
            let mut args = vec!["config", "init", "--runtime", runtime];
            if jsonc {
                args.push("--jsonc");
            }
            run(tmp.path(), &args, true);
            let shown = run(tmp.path(), &["config", "show"], true);
            let file = if jsonc {
                "floe.jsonc"
            } else {
                "floe.config.fl"
            };
            assert!(shown.contains(file), "{shown}");
            assert!(shown.contains(&format!("Runtime: {runtime}\n")), "{shown}");
        }
    }
}

#[test]
fn invalid_or_missing_runtime_leaves_no_config_behind() {
    let tmp = tempfile::tempdir().unwrap();
    for args in [
        &["config", "init", "--runtime", "deno"][..],
        &["config", "init", "--jsonc", "--runtime"][..],
    ] {
        assert!(run(tmp.path(), args, false).contains("--runtime"));
        assert!(!tmp.path().join("floe.config.fl").exists());
        assert!(!tmp.path().join("floe.jsonc").exists());
    }
}

#[test]
fn show_resolves_all_targets_and_validate_checks_inherited_files() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let child = root.join("src");
    fs::create_dir(&child).unwrap();
    fs::write(root.join("package.json"), "{}").unwrap();
    fs::write(
        root.join("base.jsonc"),
        r#"{"conditions":["development"],"types":["custom"]}"#,
    )
    .unwrap();
    fs::write(root.join("floe.jsonc"), "ignored").unwrap();
    fs::write(
        root.join("floe.config.fl"),
        r#"import { defineConfig } from "floe/config"
const config = defineConfig({
    extends: "./base.jsonc",
    environments: { web: { runtime: "browser", include: ["src/**"] }, api: "node" },
})
export default config
"#,
    )
    .unwrap();
    for cmd in ["show", "validate"] {
        let text = run(&child, &["config", cmd], true);
        assert!(
            text.contains("ignoring") && text.contains("floe.jsonc"),
            "{text}"
        );
        if cmd == "show" {
            for value in [
                "Environment: web",
                "Environment: api",
                "Runtime: node",
                "Types: custom",
                "Conditions: browser, import, default, development",
                "Include: src/**",
            ] {
                assert!(text.contains(value), "{text}");
            }
        }
    }
    fs::write(root.join("base.jsonc"), "broken").unwrap();
    for cmd in ["validate", "show"] {
        assert!(run(&child, &["config", cmd], false).contains("base.jsonc"));
    }
    fs::write(child.join("package.json"), "{}").unwrap();
    for cmd in ["validate", "show"] {
        assert!(run(&child, &["config", cmd], false).contains("floe config init"));
    }
}

#[test]
fn static_config_is_checked_formatted_and_never_emitted() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), "{}").unwrap();
    fs::write(root.join("base.jsonc"), r#"{"conditions":["development"]}"#).unwrap();
    fs::write(root.join("floe.config.fl"), "import { defineConfig } from \"floe/config\"\nconst runtime=\"browser\"\nconst config=defineConfig({extends: \"./base.jsonc\", runtime: runtime})\nexport default config\n").unwrap();
    fs::write(root.join("main.fl"), "export const answer = 42\n").unwrap();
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
    fs::write(root.join("floe.config.fl"), "import { defineConfig } from \"floe/config\"\nconst config = defineConfig({runtime: \"browser\"})\nexport default config\n").unwrap();
    fs::write(
        root.join("main.fl"),
        "export const title = document.title\n",
    )
    .unwrap();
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
    fs::write(root.join("floe.config.fl"), "import { defineConfig } from \"floe/config\"\nconst config = defineConfig({runtime: readRuntime()})\nexport default config\n").unwrap();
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
