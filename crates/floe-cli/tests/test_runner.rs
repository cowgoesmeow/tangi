use std::fs;
use std::path::Path;
use std::process::{Command, Output, Stdio};

fn fixture(files: &[(&str, &str)]) -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("package.json"), "{\"type\":\"module\"}").unwrap();
    for (name, source) in files {
        let path = root.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, source).unwrap();
    }
    root
}

fn command(root: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_floe"));
    command.current_dir(root).args(["test", "."]);
    command
}

fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn clean(root: &Path) {
    assert!(!fs::read_dir(root).unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".floe-tests-")
    }));
}

#[test]
fn discovers_whitespace_and_propagates_parse_failures_in_mixed_suites() {
    let root = fixture(&[
        (
            "good.fl",
            "test\t\"tab\" { assert true }\ntest\n\"newline\" { assert true }",
        ),
        ("broken.fl", "let broken ="),
    ]);
    let output = command(root.path()).output().unwrap();
    assert!(!output.status.success(), "{}", text(&output));
    assert!(text(&output).contains("PASS tab"), "{}", text(&output));
    assert!(text(&output).contains("PASS newline"), "{}", text(&output));
    clean(root.path());
}

#[test]
fn malformed_only_suite_fails() {
    let root = fixture(&[("broken.fl", "test \"broken\" { assert }")]);
    let output = command(root.path()).output().unwrap();
    assert!(!output.status.success(), "{}", text(&output));
    assert!(!text(&output).contains("no test blocks found"));
    clean(root.path());
}

#[test]
fn preserves_import_graph_packages_and_same_named_suites_concurrently() {
    let root = fixture(&[
        (
            "a/same.fl",
            "import { value } from \"./helper\"\nimport trusted { double } from \"./foreign\"\nimport trusted { increment } from \"fixture-package\"\ntest \"first\" { assert double(value()) == 42 assert increment(value()) == 22 }",
        ),
        ("a/helper.fl", "export let value() -> number = { 21 }"),
        (
            "a/foreign.ts",
            "export function double(value: number): number { return value * 2; }",
        ),
        (
            "b/same.fl",
            "import trusted { increment } from \"fixture-package\"\ntest \"second\" { assert increment(21) == 31 }",
        ),
        (
            "a/node_modules/fixture-package/package.json",
            "{\"name\":\"fixture-package\",\"type\":\"module\",\"exports\":\"./index.ts\"}",
        ),
        (
            "a/node_modules/fixture-package/index.ts",
            "export function increment(value: number): number { return value + 1; }",
        ),
        (
            "node_modules/fixture-package/package.json",
            "{\"name\":\"fixture-package\",\"type\":\"module\",\"exports\":\"./index.ts\"}",
        ),
        (
            "node_modules/fixture-package/index.ts",
            "export function increment(value: number): number { return value + 10; }",
        ),
    ]);
    let children: Vec<_> = (0..3)
        .map(|_| {
            command(root.path())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect();
    for child in children {
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success(), "{}", text(&output));
        assert!(text(&output).contains("PASS first"), "{}", text(&output));
        assert!(text(&output).contains("PASS second"), "{}", text(&output));
    }
    clean(root.path());
}

#[test]
fn assertion_messages_do_not_evaluate_template_interpolation() {
    let root = fixture(&[(
        "failure.fl",
        "test \"escaped\" { assert \"`${missing}\" == \"different\" }",
    )]);
    let output = command(root.path()).output().unwrap();
    assert!(!output.status.success(), "{}", text(&output));
    assert!(
        text(&output).contains("FAIL escaped: 0 passed, 1 failed"),
        "{}",
        text(&output)
    );
    assert!(
        !text(&output).contains("ReferenceError"),
        "{}",
        text(&output)
    );
    clean(root.path());
}

#[test]
fn compile_failures_do_not_prevent_other_suites_running() {
    let root = fixture(&[
        (
            "bad.fl",
            "test \"bad\" { let value: number = \"wrong\" assert value == 2 }",
        ),
        ("good.fl", "test \"good\" { assert true }"),
    ]);
    let output = command(root.path()).output().unwrap();
    assert!(!output.status.success(), "{}", text(&output));
    assert!(text(&output).contains("PASS good"), "{}", text(&output));
    clean(root.path());
}

#[test]
fn runtime_exceptions_fail_and_cleanup() {
    let root = fixture(&[
        (
            "suite.fl",
            "import trusted { explode } from \"./foreign\"\ntest \"throws\" { explode() }",
        ),
        (
            "foreign.ts",
            "export function explode(): number { throw new Error('runtime sentinel'); }",
        ),
    ]);
    let output = command(root.path()).output().unwrap();
    assert!(!output.status.success(), "{}", text(&output));
    assert!(
        text(&output).contains("runtime sentinel"),
        "{}",
        text(&output)
    );
    clean(root.path());
}

#[test]
fn missing_bun_fails_and_cleanup() {
    let root = fixture(&[("suite.fl", "test \"simple\" { assert true }")]);
    let path = tempfile::tempdir().unwrap();
    let output = command(root.path())
        .env("PATH", path.path())
        .output()
        .unwrap();
    assert!(!output.status.success(), "{}", text(&output));
    assert!(
        text(&output).contains("failed to run TypeScript tests with Bun"),
        "{}",
        text(&output)
    );
    clean(root.path());
}

#[test]
fn type_only_imports_do_not_enter_the_runtime_graph() {
    let root = fixture(&[
        (
            "suite.fl",
            "import trusted { Shape } from \"./types\"\nlet identity(value: Shape) -> Shape = { value }\ntest \"type-only\" { assert true }",
        ),
        ("types.d.ts", "export interface Shape { value: number }"),
    ]);
    let output = command(root.path()).output().unwrap();
    assert!(output.status.success(), "{}", text(&output));
    assert!(
        text(&output).contains("PASS type-only"),
        "{}",
        text(&output)
    );
    clean(root.path());
}

#[test]
fn suites_outside_the_invocation_directory_keep_package_relative_imports() {
    let root = fixture(&[
        ("src/helper.fl", "export let value() -> number = { 42 }"),
        (
            "tests/suite.fl",
            "import { value } from \"../src/helper\"\ntest \"outside\" { assert value() == 42 }",
        ),
    ]);
    let output = Command::new(env!("CARGO_BIN_EXE_floe"))
        .current_dir(root.path().join("src"))
        .args(["test", "../tests/suite.fl"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", text(&output));
    assert!(text(&output).contains("PASS outside"), "{}", text(&output));
    clean(root.path());
}

#[test]
fn package_links_accept_shell_metacharacters_as_literal_paths() {
    let root = fixture(&[
        (
            "nested %PATH% & (literal)/suite.fl",
            "import trusted { value } from \"package-fixture\"\ntest \"literal paths\" { assert value() == 42 }",
        ),
        (
            "nested %PATH% & (literal)/node_modules/package-fixture/package.json",
            "{\"name\":\"package-fixture\",\"type\":\"module\",\"exports\":\"./index.ts\"}",
        ),
        (
            "nested %PATH% & (literal)/node_modules/package-fixture/index.ts",
            "export function value(): number { return 42; }",
        ),
    ]);
    let output = command(root.path()).output().unwrap();
    assert!(output.status.success(), "{}", text(&output));
    assert!(
        text(&output).contains("PASS literal paths"),
        "{}",
        text(&output)
    );
    clean(root.path());
}
