use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

#[test]
fn explains_propagation_offline_and_rejects_retired_codes() {
    let explain = |code: &str| {
        Command::new(env!("CARGO_BIN_EXE_tangi"))
            .args(["explain", code, "--json"])
            .output()
            .unwrap()
    };
    let response = explain("e005");
    assert!(response.status.success());
    let data: serde_json::Value = serde_json::from_slice(&response.stdout).unwrap();
    assert_eq!(data["code"], "E005");
    assert!(data["help"].as_str().unwrap().contains(".await?"));
    let unknown = explain("E010");
    assert!(!unknown.status.success());
    assert!(unknown.stdout.is_empty());
}

fn preview(root: &Path, path: &str, source: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root)
        .args(["preview", path])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(source.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn preview_uses_unsaved_source_and_real_package_without_writes() {
    let project = tempfile::tempdir().unwrap();
    fs::create_dir(project.path().join("src")).unwrap();
    fs::write(project.path().join("package.json"), "{\"type\":\"module\"}").unwrap();
    fs::write(
        project.path().join("src/value.tg"),
        "export fn value(): number { 42 }\n",
    )
    .unwrap();
    let output = preview(
        project.path(),
        "src/unsaved.tg",
        "import { value } from \"./value\"\nexport fn main(): number { value() }\n",
    );
    assert!(output.status.success(), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stdout).contains("value()"));
    assert!(!project.path().join("src/unsaved.tg").exists());
    assert!(!project.path().join(".tangi").exists());
    assert_eq!(fs::read_dir(project.path().join("src")).unwrap().count(), 1);
}

#[test]
fn preview_rejects_bad_source_without_stdout_or_artifacts() {
    let project = tempfile::tempdir().unwrap();
    let output = preview(
        project.path(),
        "unsaved.tg",
        "export fn main(): number { missingName() }\n",
    );
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert_eq!(fs::read_dir(project.path()).unwrap().count(), 0);
    let output = preview(
        project.path(),
        "absent/unsaved.tg",
        "export fn main(): number { 1 }\n",
    );
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("source directory"));
}

fn run(root: &Path, host: &str, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root)
        .args(["run", "main.tg", "--host", host, "--"])
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn bun_does_not_install_imports_from_javascript_adapters() {
    if Command::new("bun").arg("--version").output().is_err() {
        return;
    }
    let project = tempfile::tempdir().unwrap();
    fs::write(
        project.path().join("main.tg"),
        "import trusted { execute } from \"./adapter\"\nexecute()\n",
    )
    .unwrap();
    fs::write(
        project.path().join("adapter.ts"),
        r#"export function execute(): void {
        void import("tangi-missing-offline-package");
    }"#,
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(project.path())
        .env("BUN_CONFIG_REGISTRY", "http://127.0.0.1:1/")
        .args(["run", "main.tg"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        error.contains("Cannot find package") || error.contains("Cannot find module"),
        "{error}"
    );
    assert!(!project.path().join("node_modules").exists());
}

#[test]
fn installed_hosts_run_real_graph_offline_and_forward_arguments_and_exit_status() {
    let project = tempfile::tempdir().unwrap();
    fs::write(project.path().join("package.json"), "{\"type\":\"module\"}").unwrap();
    fs::write(
        project.path().join("main.tg"),
        "import trusted { execute } from \"./adapter\"\nexecute()\n",
    )
    .unwrap();
    fs::write(project.path().join("adapter.ts"), "declare const process: { argv: string[]; exitCode: number };\nexport function execute(): void { console.log(process.argv.slice(2).join('|')); process.exitCode = 23; }\n").unwrap();
    for host in ["node", "bun"] {
        if Command::new(host).arg("--version").output().is_err() {
            continue;
        }
        let output = run(project.path(), host, &["space value", "--flag"]);
        assert_eq!(output.status.code(), Some(23), "{host}: {output:?}");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout).trim(),
            "space value|--flag"
        );
        assert!(!fs::read_dir(project.path()).unwrap().any(|entry| {
            entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".tangi-run-")
        }));
    }
}

#[test]
fn runtime_exception_points_to_original_tangi_source() {
    let project = tempfile::tempdir().unwrap();
    fs::write(
        project.path().join("main.tg"),
        "import trusted { fail } from \"./adapter\"\n\nfail()\n",
    )
    .unwrap();
    fs::write(
        project.path().join("adapter.ts"),
        "export function fail(): void { throw new Error('runtime-marker'); }\n",
    )
    .unwrap();
    for host in ["node", "bun"] {
        if Command::new(host).arg("--version").output().is_err() {
            continue;
        }
        let output = run(project.path(), host, &[]);
        assert!(!output.status.success(), "{output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("runtime-marker"), "{stderr}");
        assert!(stderr.contains("main.tg:3"), "{host}: {stderr}");
    }
}

#[test]
fn run_reports_missing_host_and_never_installs_it() {
    let project = tempfile::tempdir().unwrap();
    fs::write(
        project.path().join("main.tg"),
        "export fn main(): number { 1 }\n",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(project.path())
        .env("PATH", "")
        .args(["run", "main.tg"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("failed to start bun"),
        "{output:?}"
    );
    assert_eq!(fs::read_dir(project.path()).unwrap().count(), 1);
}

#[test]
fn run_resolves_installed_package_without_network() {
    let project = tempfile::tempdir().unwrap();
    let package = project.path().join("node_modules/local-value");
    fs::create_dir_all(&package).unwrap();
    fs::write(project.path().join("package.json"), "{\"type\":\"module\"}").unwrap();
    fs::write(package.join("package.json"), "{\"name\":\"local-value\",\"type\":\"module\",\"exports\":{\"types\":\"./index.d.ts\",\"import\":\"./index.js\"}}").unwrap();
    fs::write(
        package.join("index.d.ts"),
        "export function value(): number;\n",
    )
    .unwrap();
    fs::write(
        package.join("index.js"),
        "export function value() { return 42; }\n",
    )
    .unwrap();
    fs::write(
        project.path().join("adapter.ts"),
        "export function show(n: number): void { console.log(n); }\n",
    )
    .unwrap();
    fs::write(project.path().join("main.tg"), "import trusted { value } from \"local-value\"\nimport trusted { show } from \"./adapter\"\nshow(value())\n").unwrap();
    for host in ["node", "bun"] {
        if Command::new(host).arg("--version").output().is_err() {
            continue;
        }
        let output = run(project.path(), host, &[]);
        assert!(output.status.success(), "{host}: {output:?}");
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "42");
    }
}
