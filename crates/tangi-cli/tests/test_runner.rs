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
    let mut command = Command::new(env!("CARGO_BIN_EXE_tangi"));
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

#[test]
fn generic_sort_helpers_are_parsed_as_typescript_in_non_jsx_suites() {
    let root = fixture(&[(
        "queue.tg",
        r#"
test "urgent first" {
    const sorted = Array.sortWith([1, 3, 2], [Compare.desc((n) => n)])
    assert sorted.eq([3, 2, 1])
}
"#,
    )]);
    let result = command(root.path()).output().unwrap();
    assert!(result.status.success(), "{}", text(&result));
}

#[test]
fn property_and_contract_failures_reach_the_json_report() {
    let root = fixture(&[(
        "suite.tg",
        r#"
test "range" { Property.integers(17, 100, (n) => n == 0) }
test "empty" { Property.arrays(5, 8, (xs) => Array.length(xs) > 0) }
test "stock" { Contract.invariant(false, "negative stock") }
test "race" { Model.explore(5, 2, 0, (s, a) => s + a + 1, (s) => s != 4) }
"#,
    )]);
    for host in ["node", "bun"] {
        let output = command(root.path())
            .args(["--reporter", "json", "--host", host])
            .output()
            .unwrap();
        assert!(!output.status.success());
        let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        let text = report.to_string();
        for message in [
            "seed=17 case=1 original=",
            "reduced=-1:",
            "seed=5 case=1 original=[] reduced=[]",
            "Contract.invariant: negative stock",
            "Model initial=0 actions=[1,1] state=4: invariant failed",
        ] {
            assert!(text.contains(message), "{text}");
        }
    }
}

#[test]
fn import_free_helper_locations_survive_node_source_maps_in_generated_runners() {
    let root = fixture(&[
        (
            "helpers/check.ts",
            "export function fail(): void {\n  const message: string = 'import-free sentinel';\n  throw new Error(message);\n}\n",
        ),
        (
            "suite.tg",
            "import { fail } from \"./helpers/check.ts\"\ntest \"helper\" { fail() }",
        ),
    ]);
    let emitted = command(root.path())
        .args(["--host", "node", "--emit-only"])
        .output()
        .unwrap();
    assert!(emitted.status.success(), "{}", text(&emitted));
    let directory = root.path().join(".tangi/tests/es");
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(directory.join("manifest.json")).unwrap()).unwrap();
    let runner = directory.join(manifest["suites"][0]["runner"].as_str().unwrap());
    let output = Command::new("node")
        .args(["--enable-source-maps", "--test"])
        .arg(&runner)
        .current_dir(root.path())
        .output()
        .unwrap();
    assert!(!output.status.success(), "{}", text(&output));
    let results: serde_json::Value =
        serde_json::from_slice(&fs::read(runner.parent().unwrap().join("results.json")).unwrap())
            .unwrap();
    let error = results["results"][0]["error"].as_str().unwrap();
    assert!(error.starts_with("Error: helpers/check.ts:3:9:"), "{error}");
    assert!(error.contains("import-free sentinel"), "{error}");
}

#[test]
fn typescript_helper_failures_keep_source_locations_in_native_and_generated_runs() {
    let helper = "import './dep'; import 'column-dep'; /* 𐐀 */ export function check(value: number): void { if (value !== 42) { throw new Error('helper rejected value'); } }\n";
    let column = helper[..helper.find("new Error").unwrap()]
        .encode_utf16()
        .count()
        + 1;
    let root = fixture(&[
        ("helpers/check.ts", helper),
        ("helpers/dep.ts", "export const marker = true;"),
        (
            "node_modules/column-dep/package.json",
            "{\"type\":\"module\",\"exports\":\"./index.js\"}",
        ),
        (
            "node_modules/column-dep/index.js",
            "export const marker = true;",
        ),
        (
            "suite.tg",
            "import { check } from \"./helpers/check.ts\"\ntest \"helper\" { check(1) }",
        ),
    ]);
    for host in ["bun", "node"] {
        // Bun reports the Error identifier; V8 reports the start of `new Error`.
        let expected = format!(
            "helpers/check.ts:1:{}",
            column + if host == "bun" { 4 } else { 0 }
        );
        let output = command(root.path())
            .args(["--host", host, "--reporter", "json"])
            .output()
            .unwrap();
        assert!(!output.status.success(), "{}", text(&output));
        let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        let error = report["cases"][0]["error"].as_str().unwrap();
        assert!(
            error.contains(&expected),
            "{host}: expected {expected}: {error}"
        );
        assert!(error.contains("helper rejected value"), "{error}");
        let emitted = command(root.path())
            .args(["--host", host, "--emit-only"])
            .output()
            .unwrap();
        assert!(emitted.status.success(), "{}", text(&emitted));
        let directory = root.path().join(".tangi/tests/es");
        let manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(directory.join("manifest.json")).unwrap()).unwrap();
        let runner = directory.join(manifest["suites"][0]["runner"].as_str().unwrap());
        let mut generated = Command::new(host);
        if host == "node" {
            generated.args(["--enable-source-maps", "--test"]);
        } else {
            generated.arg("test");
        }
        let output = generated
            .arg(runner)
            .current_dir(root.path())
            .output()
            .unwrap();
        assert!(!output.status.success(), "{}", text(&output));
        assert!(text(&output).contains(&expected), "{}", text(&output));
    }
}

#[test]
fn typescript_helper_rewrites_preserve_all_ecmascript_line_breaks() {
    let tail = "export function fail(): void { /* 𐐀 */ throw new Error('line break sentinel'); }";
    let column = tail[..tail.find("new Error").unwrap()]
        .encode_utf16()
        .count()
        + 1;
    for line_break in ["\n", "\r", "\r\n", "\u{2028}", "\u{2029}"] {
        let helper = format!("import './first';{line_break}import './second';{line_break}{tail}");
        let root = fixture(&[
            ("helper.ts", &helper),
            ("first.ts", "export const first = 1;"),
            ("second.ts", "export const second = 2;"),
            (
                "suite.tg",
                "import { fail } from \"./helper.ts\"\ntest \"line breaks\" { fail() }",
            ),
        ]);
        for host in ["bun", "node"] {
            let output = command(root.path())
                .args(["--host", host, "--reporter", "json"])
                .output()
                .unwrap();
            assert!(!output.status.success(), "{}", text(&output));
            let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
            let error = report["cases"][0]["error"].as_str().unwrap();
            let expected = format!("helper.ts:3:{}", column + if host == "bun" { 4 } else { 0 });
            assert!(
                error.contains(&expected),
                "{host}, {line_break:?}: expected {expected}: {error}"
            );
            assert!(error.contains("line break sentinel"), "{error}");
        }
    }
}

#[test]
fn malformed_typescript_inline_map_does_not_prevent_bun_execution() {
    let root = fixture(&[
        (
            "helper.ts",
            "export function value(): number { return 42; }\n//# sourceMappingURL=data:application/json;base64,not-a-map\n",
        ),
        (
            "suite.tg",
            "import { value } from \"./helper.ts\"\ntest \"helper\" { assert value() == 42 }",
        ),
    ]);
    let output = command(root.path())
        .args(["--host", "bun", "--reporter", "json"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", text(&output));
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["passed"], 1);
}

#[test]
fn migration_ambiguity_in_typescript_helpers_explains_how_to_pin_source() {
    let root = fixture(&[
        ("value.tg", "export fn value(): number { 42 }"),
        ("value.ts", "export function value(): number { return 1; }"),
        (
            "helper.ts",
            "import { value } from './value';\nexport function read(): number { return value(); }",
        ),
        (
            "suite.tg",
            "import { read } from \"./helper.ts\"\ntest \"candidate\" { assert read() == 42 }",
        ),
    ]);
    let output = command(root.path()).output().unwrap();
    assert!(!output.status.success(), "{}", text(&output));
    let message = text(&output);
    assert!(
        message.contains("helper.ts: ambiguous relative module ./value"),
        "{message}"
    );
    assert!(
        message.contains("explicit .ts, .tsx or .tg extension"),
        "{message}"
    );
    fs::write(
        root.path().join("helper.ts"),
        "import { value } from './value.tg';\nexport function read(): number { return value(); }",
    )
    .unwrap();
    // Pinning the source resolves migration ambiguity, but cannot make the
    // retained host and Tangi source share a virtual TypeScript identity.
    let collision = command(root.path()).output().unwrap();
    assert!(!collision.status.success(), "{}", text(&collision));
    assert!(
        text(&collision).contains("generated TypeScript module identities conflict"),
        "{}",
        text(&collision)
    );
    fs::remove_file(root.path().join("value.ts")).unwrap();
    for args in [vec![], vec!["--host", "node"], vec!["--emit-only"]] {
        let output = command(root.path()).args(args).output().unwrap();
        assert!(output.status.success(), "{}", text(&output));
    }
}

#[test]
fn list_and_failed_preserve_duplicate_identity_and_unrelated_failures() {
    let root = fixture(&[(
        "suite.tg",
        "test \"same\" { assert true }\ntest \"same\" { assert 1 == 2 }\ntest \"other\" { assert false }",
    )]);
    let run = |args: &[&str], success| {
        let output = command(root.path())
            .args(["--reporter", "json"])
            .args(args)
            .output()
            .unwrap();
        assert_eq!(output.status.success(), success, "{}", text(&output));
        let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["success"], success);
        report
    };
    let listed = command(root.path())
        .env("PATH", "")
        .args(["--list", "--filter", "same"])
        .output()
        .unwrap();
    assert!(listed.status.success(), "{}", text(&listed));
    assert_eq!(text(&listed).matches("[es] same").count(), 2);
    let first = run(&[], false);
    assert_eq!(first["failed"], 2);
    let message = first["cases"][1]["error"].as_str().unwrap();
    assert!(
        message.contains("suite.tg:2:") && message.contains("- expected: 2\n+ actual:   1"),
        "{message}"
    );
    fs::write(root.path().join("suite.tg"), "test \"same\" { assert false }\ntest \"same\" { assert true }\ntest \"other\" { assert true }").unwrap();
    let rerun = run(&["--failed", "--filter", "same"], true);
    assert_eq!(rerun["cases"][0]["ordinal"], 1);
    assert_eq!(rerun["passed"], 1);
    let remaining = run(&["--failed", "--list"], true);
    assert_eq!(remaining["cases"][0]["name"], "other");
    assert_eq!(run(&["--failed"], true)["passed"], 1);
    assert_eq!(run(&["--failed"], false)["passed"], 0);
    fs::write(root.path().join("suite.tg"), "test \"broken\" { assert }").unwrap();
    assert!(
        run(&[], false)["errors"][0]
            .as_str()
            .unwrap()
            .contains("suite.tg")
    );
}

#[test]
fn coverage_separates_packages_and_does_not_capture_function_parameters() {
    let root = fixture(&[
        ("a/package.json", "{}"),
        ("b/package.json", "{}"),
        (
            "a/src/math.tg",
            "fn value(globalThis: number): number { globalThis }\ntest \"called\" { assert value(3) == 3 }",
        ),
        (
            "b/src/math.tg",
            "fn value(globalThis: number): number { globalThis }\ntest \"uncalled\" { assert true }",
        ),
    ]);
    let output = command(root.path())
        .args(["--coverage", "--reporter", "json"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", text(&output));
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["coverage"]["total"], 2, "{report}");
    assert_eq!(report["coverage"]["covered"], 1);
}

#[test]
fn warmed_suite_loads_changed_javascript_reexports() {
    let root = fixture(&[
        ("peer.js", "export const value = 1;"),
        (
            "suite.tg",
            "export { value } from \"./peer.js\"\ntest \"runs\" { assert true }",
        ),
    ]);
    let first = command(root.path()).output().unwrap();
    assert!(first.status.success(), "{}", text(&first));
    assert!(text(&first).contains("PASS runs"));
    fs::write(
        root.path().join("peer.js"),
        "export const value = 2; throw new Error('changed peer');",
    )
    .unwrap();
    for args in [vec![], vec!["--coverage"]] {
        let output = command(root.path()).args(args).output().unwrap();
        assert!(!output.status.success(), "{}", text(&output));
        assert!(text(&output).contains("changed peer"), "{}", text(&output));
    }
}

#[test]
fn warmed_native_artifacts_never_hide_or_leak_coverage() {
    let root = fixture(&[(
        "local.tg",
        "fn helper(): number { 7 }\ntest \"isolated\" { assert helper() == 7 }",
    )]);
    for instrument in [false, true, false] {
        let mut cli = command(root.path());
        if instrument {
            cli.arg("--coverage");
        }
        let output = cli.args(["--reporter", "json"]).output().unwrap();
        assert!(output.status.success(), "{}", text(&output));
        let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["passed"], 1);
        if instrument {
            assert_eq!(report["coverage"]["covered"], 1, "{report}");
        } else {
            assert!(report.get("coverage").is_none());
        }
    }
}

#[test]
fn preparation_errors_follow_already_started_hosts_in_discovery_order() {
    let root = fixture(&[
        ("a.tg", "test \"a\" { assert true }"),
        ("b.tg", "test \"b\" { assert true }"),
        ("c.tg", "test \"c\" { assert }"),
    ]);
    let output = command(root.path())
        .env("PATH", "")
        .args(["--jobs", "2", "--reporter", "json"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    for (index, file) in ["a.tg", "b.tg", "c.tg"].iter().enumerate() {
        assert!(
            report["errors"][index].as_str().unwrap().contains(file),
            "{report}"
        );
    }
}

#[test]
fn completed_failures_survive_later_read_errors() {
    let root = fixture(&[("a.tg", "test \"early\" { assert false }")]);
    fs::write(root.path().join("z.tg"), [0xff]).unwrap();
    let output = command(root.path()).args(["--jobs", "1"]).output().unwrap();
    assert!(!output.status.success());
    fs::remove_file(root.path().join("z.tg")).unwrap();
    let rerun = command(root.path())
        .args(["--failed", "--list"])
        .output()
        .unwrap();
    assert!(
        rerun.status.success() && text(&rerun).contains("[es] early"),
        "{}",
        text(&rerun)
    );
}

#[test]
fn coverage_counts_calls_in_imports_and_uncalled_functions() {
    let root = fixture(&[
        (
            "math.tg",
            "export fn twice(x: number): number { x * 2 }\nexport fn unused(): number { 0 }",
        ),
        (
            "suite.tg",
            "import { twice } from \"./math.tg\"\ntest \"coverage\" { assert twice(twice(2)) == 8 }",
        ),
    ]);
    for host in ["bun", "node"] {
        let output = command(root.path())
            .args(["--host", host, "--coverage", "--reporter", "json"])
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", text(&output));
        let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["coverage"]["covered"], 1, "{report}");
        assert_eq!(report["coverage"]["total"], 2);
        assert_eq!(report["coverage"]["functions"][0]["hits"], 2);
        assert_eq!(report["coverage"]["functions"][1]["hits"], 0);
        assert!(report["environment_ms"]["es"].as_f64().unwrap() > 0.0);
    }
}

fn clean(root: &Path) {
    assert!(!fs::read_dir(root).unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".tangi-tests-")
    }));
}

fn runtime_dependencies(root: &Path) {
    let modules = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules")
        .canonicalize()
        .expect("run bun install --frozen-lockfile first");
    fs::create_dir_all(root.join("node_modules")).unwrap();
    for package in ["@types", "bun-types", "undici-types"] {
        let target = modules.join(package);
        if !target.exists() {
            continue;
        }
        let link = root.join("node_modules").join(package);
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, link).unwrap();
        #[cfg(windows)]
        assert!(
            Command::new("node")
                .args([
                    "--eval",
                    "require('node:fs').symlinkSync(process.argv[1], process.argv[2], 'junction')"
                ])
                .arg(target)
                .arg(link)
                .status()
                .unwrap()
                .success()
        );
    }
}

#[test]
fn discovers_whitespace_and_propagates_parse_failures_in_mixed_suites() {
    let root = fixture(&[
        (
            "good.tg",
            "test\t\"tab\" { assert true }\ntest\n\"newline\" { assert true }",
        ),
        ("broken.tg", "const broken ="),
    ]);
    let output = command(root.path()).output().unwrap();
    assert!(!output.status.success(), "{}", text(&output));
    assert!(text(&output).contains("PASS tab"), "{}", text(&output));
    assert!(text(&output).contains("PASS newline"), "{}", text(&output));
    clean(root.path());
}

#[test]
fn malformed_only_suite_fails() {
    let root = fixture(&[("broken.tg", "test \"broken\" { assert }")]);
    let output = command(root.path()).output().unwrap();
    assert!(!output.status.success(), "{}", text(&output));
    assert!(!text(&output).contains("no test blocks found"));
    clean(root.path());
}

#[test]
fn preserves_import_graph_packages_and_same_named_suites_concurrently() {
    let root = fixture(&[
        (
            "a/same.tg",
            "import { value } from \"./helper\"\nimport { double } from \"./foreign\"\nimport { increment } from \"fixture-package\"\ntest \"first\" { assert double(value()) == 42 assert increment(value()) == 22 }",
        ),
        ("a/helper.tg", "export fn value(): number { 21 }"),
        (
            "a/foreign.ts",
            "export function double(value: number): number { return value * 2; }",
        ),
        (
            "b/same.tg",
            "import { increment } from \"fixture-package\"\ntest \"second\" { assert increment(21) == 31 }",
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
        "failure.tg",
        "test \"escaped\" { assert \"`${missing}\" == \"different\" }",
    )]);
    let output = command(root.path()).output().unwrap();
    assert!(!output.status.success(), "{}", text(&output));
    assert!(text(&output).contains("FAIL escaped"), "{}", text(&output));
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
            "bad.tg",
            "test \"bad\" { const value: number = \"wrong\" assert value == 2 }",
        ),
        ("good.tg", "test \"good\" { assert true }"),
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
            "suite.tg",
            "import { explode } from \"./foreign\"\ntest \"throws\" { explode() }",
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
    let root = fixture(&[("suite.tg", "test \"simple\" { assert true }")]);
    let path = tempfile::tempdir().unwrap();
    let output = command(root.path())
        .env("PATH", path.path())
        .output()
        .unwrap();
    assert!(!output.status.success(), "{}", text(&output));
    assert!(
        text(&output).contains("required host bun unavailable"),
        "{}",
        text(&output)
    );
    clean(root.path());
}

#[test]
fn type_only_imports_do_not_enter_the_runtime_graph() {
    let root = fixture(&[
        (
            "suite.tg",
            "import { Shape } from \"./types\"\nfn identity(value: Shape): Shape { value }\ntest \"type-only\" { assert true }",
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
        ("src/helper.tg", "export fn value(): number { 42 }"),
        (
            "tests/suite.tg",
            "import { value } from \"../src/helper\"\ntest \"outside\" { assert value() == 42 }",
        ),
    ]);
    let output = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root.path().join("src"))
        .args(["test", "../tests/suite.tg"])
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
            "nested %PATH% & (literal)/suite.tg",
            "import { value } from \"package-fixture\"\ntest \"literal paths\" { assert value() == 42 }",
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

#[test]
fn targeted_names_skip_failing_blocks_and_jobs_preserve_failures() {
    let root = fixture(&[
        (
            "a.tg",
            "test \"selected alpha\" { assert true }\ntest \"excluded\" { assert false }",
        ),
        ("b.tg", "test \"selected beta\" { assert true }"),
    ]);
    for jobs in ["1", "2"] {
        let output = command(root.path())
            .args(["--filter", "selected", "--jobs", jobs])
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", text(&output));
        assert!(text(&output).contains("PASS selected alpha"));
        assert!(text(&output).contains("PASS selected beta"));
        assert!(!text(&output).contains("FAIL excluded"));
        clean(root.path());
    }
    let output = command(root.path()).args(["--jobs", "2"]).output().unwrap();
    assert!(!output.status.success(), "{}", text(&output));
    assert!(text(&output).contains("FAIL excluded"), "{}", text(&output));
    assert!(
        text(&output).contains("PASS selected beta"),
        "{}",
        text(&output)
    );
    clean(root.path());
}

#[test]
fn bounded_batches_run_every_suite_in_discovery_order() {
    let root = fixture(&[]);
    for index in 0..5 {
        fs::write(
            root.path().join(format!("suite{index}.tg")),
            format!("test \"batch{index}\" {{ assert true }}"),
        )
        .unwrap();
    }
    let output = command(root.path()).args(["--jobs", "2"]).output().unwrap();
    assert!(output.status.success(), "{}", text(&output));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut previous = 0;
    for index in 0..5 {
        let position = stdout.find(&format!("PASS batch{index}")).unwrap();
        assert!(position > previous, "{stdout}");
        previous = position;
    }
    assert!(stdout.contains("5 file(s) tested, all passed"), "{stdout}");
    clean(root.path());
}

#[test]
fn watch_reruns_dependency_users_but_not_unrelated_suites() {
    use std::io::{BufRead, BufReader};
    use std::sync::mpsc;
    use std::time::Duration;

    struct Child(std::process::Child);
    impl Drop for Child {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let root = fixture(&[
        ("value.tg", "export const value = 1"),
        (
            "a.tg",
            "import { value } from \"./value\"\ntest \"dependent\" { assert value == 1 }",
        ),
        ("b.tg", "test \"unrelated\" { assert true }"),
    ]);
    let mut child = Child(
        command(root.path())
            .arg("--watch")
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let stdout = child.0.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            if tx.send(line.unwrap()).is_err() {
                break;
            }
        }
    });
    let receive_until = |marker: &str| {
        let mut lines = String::new();
        loop {
            let line = rx.recv_timeout(Duration::from_secs(10)).unwrap();
            lines.push_str(&line);
            lines.push('\n');
            if line.contains(marker) {
                return lines;
            }
        }
    };
    let initial = receive_until("watching ");
    assert!(initial.contains("PASS dependent"), "{initial}");
    assert!(initial.contains("PASS unrelated"), "{initial}");
    fs::write(root.path().join("value.tg"), "export const value = 2").unwrap();
    let rerun = receive_until("watch test failed");
    assert!(
        rerun.contains(&format!(
            "testing {}...",
            root.path().join("a.tg").display()
        )),
        "{rerun}"
    );
    assert!(
        !rerun.contains(&format!(
            "testing {}...",
            root.path().join("b.tg").display()
        )),
        "{rerun}"
    );
    drop(child);
    reader.join().unwrap();
    clean(root.path());
}

#[test]
fn watch_recovers_when_an_external_typed_dependency_is_fixed() {
    use std::io::{BufRead, BufReader};
    use std::sync::mpsc;
    use std::time::Duration;

    struct Child(std::process::Child);
    impl Drop for Child {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let root = fixture(&[
        ("project/package.json", "{\"type\":\"module\"}"),
        (
            "project/tsconfig.json",
            r#"{"compilerOptions":{"baseUrl":".","paths":{"shared":["../shared/value.ts"]}}}"#,
        ),
        (
            "project/suite.tg",
            "import { value } from \"shared\"\ntest \"external recovery\" { const result: number = value() assert result == 1 }",
        ),
        (
            "shared/value.ts",
            "export function value(): string { return 'wrong'; }",
        ),
    ]);
    let project = root.path().join("project");
    let diagnostics = root.path().join("watch-errors.log");
    let mut child = Child(
        command(&project)
            .arg("--watch")
            .stdout(Stdio::piped())
            .stderr(fs::File::create(&diagnostics).unwrap())
            .spawn()
            .unwrap(),
    );
    let stdout = child.0.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            if tx.send(line.unwrap()).is_err() {
                break;
            }
        }
    });
    let receive_until = |marker: &str| {
        let mut lines = String::new();
        loop {
            let line = rx
                .recv_timeout(Duration::from_secs(10))
                .unwrap_or_else(|error| {
                    panic!(
                        "{error}: {lines}\n{}",
                        fs::read_to_string(&diagnostics).unwrap()
                    );
                });
            lines.push_str(&line);
            lines.push('\n');
            if line.contains(marker) {
                return lines;
            }
        }
    };
    let initial = receive_until("watching ");
    assert!(initial.contains("watch test failed"), "{initial}");
    let initial_diagnostics = fs::read_to_string(&diagnostics).unwrap();
    assert!(
        initial_diagnostics.contains("expected `number`, found `string`"),
        "{initial_diagnostics}"
    );
    fs::write(
        root.path().join("shared/value.ts"),
        "export function value(): number { return 1; }",
    )
    .unwrap();
    let recovered = receive_until("watch test complete");
    assert!(recovered.contains("PASS external recovery"), "{recovered}");
    drop(child);
    reader.join().unwrap();
    clean(&project);
}

#[test]
fn shared_suites_use_native_node_and_bun_and_external_tests_are_discovered_once() {
    let root = fixture(&[
        (
            "tangi.jsonc",
            r#"{"environments":{"server":{"runtime":"node"},"native":{"runtime":"bun"}}}"#,
        ),
        (
            "src/math.tg",
            "fn hidden(): number { 42 }\nexport const value = 42\ntest \"private\" { assert hidden() == 42 }",
        ),
        (
            "src/math.test.tg",
            "import { value } from \"./math\"\ntest \"colocated\" { assert value == 42 }",
        ),
        (
            "tests/integration.test.tg",
            "import { value } from \"../src/math\"\ntest \"integration\" { assert value == 42 }",
        ),
        ("tests/nested/package.json", "{}"),
        (
            "tests/nested/ignored.test.tg",
            "test \"nested excluded\" { assert false }",
        ),
    ]);
    runtime_dependencies(root.path());
    let output = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root.path())
        .arg("test")
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", text(&output));
    let stdout = String::from_utf8_lossy(&output.stdout);
    for name in ["private", "colocated", "integration"] {
        assert_eq!(
            stdout.matches(&format!("PASS {name}")).count(),
            2,
            "{stdout}"
        );
    }
    assert!(stdout.contains("environment=server host=node"), "{stdout}");
    assert!(stdout.contains("environment=native host=bun"), "{stdout}");
    assert!(!stdout.contains("nested excluded"), "{stdout}");
}

#[test]
fn emit_only_is_inspectable_filtered_and_preserves_owned_output_on_failure() {
    let root = fixture(&[
        (
            "tangi.jsonc",
            r#"{"environments":{"client":{"runtime":"browser"},"background":{"runtime":"worker"}}}"#,
        ),
        (
            "src/shared.test.tg",
            "test \"selected\" { assert 42 == 42 }\ntest \"other\" { assert false }",
        ),
        (
            "src/only.test.background.tg",
            "test \"background only\" { assert true }",
        ),
    ]);
    let output = command(root.path())
        .args([
            "--emit-only",
            "--environment",
            "client",
            "--filter",
            "selected",
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", text(&output));
    assert!(text(&output).contains("not executed"), "{}", text(&output));
    assert!(!text(&output).contains("all passed"));
    let output_dir = root.path().join(".tangi/tests/client");
    let manifest = fs::read_to_string(output_dir.join("manifest.json")).unwrap();
    let value: serde_json::Value = serde_json::from_str(&manifest).unwrap();
    assert_eq!(value["runtime"], "browser");
    assert_eq!(value["suites"].as_array().unwrap().len(), 1);
    assert_eq!(value["suites"][0]["source"], "src/shared.test.tg");
    assert_eq!(value["suites"][0]["cases"].as_array().unwrap().len(), 1);
    assert_eq!(value["suites"][0]["cases"][0]["name"], "selected");
    let entry = output_dir.join(value["suites"][0]["entry"].as_str().unwrap());
    assert!(entry.is_file());
    fs::write(output_dir.join("user.txt"), "keep").unwrap();
    fs::write(
        root.path().join("src/shared.test.tg"),
        "test \"broken\" { assert }",
    )
    .unwrap();
    let failed = command(root.path())
        .args(["--emit-only", "--environment", "client"])
        .output()
        .unwrap();
    assert!(!failed.status.success());
    assert_eq!(
        fs::read_to_string(output_dir.join("manifest.json")).unwrap(),
        manifest
    );
    assert_eq!(
        fs::read_to_string(output_dir.join("user.txt")).unwrap(),
        "keep"
    );
    assert!(entry.is_file());
    fs::write(
        root.path().join("src/shared.test.tg"),
        "export const noCases = 42",
    )
    .unwrap();
    let regenerated = command(root.path()).arg("--emit-only").output().unwrap();
    assert!(regenerated.status.success(), "{}", text(&regenerated));
    assert!(!entry.exists(), "stale suite entry must be pruned");
    let empty: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(output_dir.join("manifest.json")).unwrap())
            .unwrap();
    assert_eq!(empty["suites"], serde_json::json!([]));
    assert_eq!(
        fs::read_to_string(output_dir.join("user.txt")).unwrap(),
        "keep"
    );
}

#[test]
fn environment_selection_cannot_force_ineligible_suites_or_grant_apis() {
    let root = fixture(&[
        (
            "tangi.jsonc",
            r#"{"environments":{"server":{"runtime":"node"},"client":{"runtime":"browser"}}}"#,
        ),
        ("only.test.client.tg", "test \"client\" { assert true }"),
    ]);
    let output = command(root.path())
        .args(["--environment", "server"])
        .output()
        .unwrap();
    assert!(!output.status.success(), "{}", text(&output));
    assert!(
        text(&output).contains("selected suite never ran"),
        "{}",
        text(&output)
    );
    let unknown = command(root.path())
        .args(["--environment", "typo"])
        .output()
        .unwrap();
    assert!(!unknown.status.success());
    assert!(text(&unknown).contains("unknown configured environment"));
    fs::write(root.path().join("tangi.jsonc"), r#"{"runtime":"es"}"#).unwrap();
    fs::write(
        root.path().join("only.test.client.tg"),
        "test \"portable\" { console.log(process.pid) }",
    )
    .unwrap();
    let output = command(root.path())
        .args(["--host", "node"])
        .output()
        .unwrap();
    assert!(!output.status.success(), "{}", text(&output));
    assert!(!text(&output).contains("PASS portable"));
}

#[test]
fn node_async_rejection_preserves_source_and_assertion_values() {
    let root = fixture(&[
        ("tangi.jsonc", r#"{"runtime":"node"}"#),
        (
            "async.test.tg",
            "import { reject } from \"./reject\"\ntest \"async rejected\" { reject() }\ntest \"values\" { assert 41 == 42 }",
        ),
        (
            "reject.ts",
            "export function reject(): Promise<void> { return Promise.reject(new Error('async sentinel')); }",
        ),
    ]);
    runtime_dependencies(root.path());
    let output = command(root.path()).output().unwrap();
    assert!(!output.status.success(), "{}", text(&output));
    for marker in [
        "async sentinel",
        "async.test.tg:2:",
        "actual=41",
        "expected=42",
    ] {
        assert!(
            text(&output).contains(marker),
            "{marker}: {}",
            text(&output)
        );
    }
}

#[test]
fn production_excludes_test_modules_and_rejects_production_imports() {
    let root = fixture(&[
        (
            "src/math.tg",
            "export const value = 42\ntest \"inline private\" { assert value == 42 }",
        ),
        ("src/math.test.tg", "test \"external only\" { assert true }"),
        (
            "tests/integration.test.tg",
            "test \"integration\" { assert true }",
        ),
    ]);
    let output = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root.path())
        .args(["build", "--emit", "js", "--out-dir", "dist"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", text(&output));
    assert!(root.path().join("dist/math.js").is_file());
    assert!(!root.path().join("dist/math.test.js").exists());
    assert!(!root.path().join("dist/math.test.d.ts").exists());
    let map = fs::read_to_string(root.path().join("dist/math.js.map")).unwrap();
    assert!(!map.contains("inline private"), "{map}");
    let js = fs::read_to_string(root.path().join("dist/math.js")).unwrap();
    assert!(!js.contains("__tangi_register"));
    fs::write(
        root.path().join("src/math.tg"),
        "import { testValue } from \"./math.test\"\nexport const value = testValue",
    )
    .unwrap();
    fs::write(
        root.path().join("src/math.test.tg"),
        "export const testValue = 42\ntest \"external only\" { assert true }",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root.path())
        .arg("check")
        .output()
        .unwrap();
    assert!(!output.status.success(), "{}", text(&output));
    assert!(
        text(&output).contains("production module cannot import test-only module"),
        "{}",
        text(&output)
    );
}

#[test]
fn browser_harness_cannot_claim_success_without_results() {
    let root = fixture(&[
        ("tangi.jsonc", r#"{"runtime":"worker"}"#),
        ("suite.test.tg", "test \"worker must run\" { assert true }"),
        ("empty-harness.mjs", "// Intentionally reports no results."),
    ]);
    let output = command(root.path())
        .args(["--browser-harness", "empty-harness.mjs"])
        .output()
        .unwrap();
    assert!(!output.status.success(), "{}", text(&output));
    assert!(
        text(&output).contains("harness did not report results"),
        "{}",
        text(&output)
    );
}

/// Run explicitly with TANGI_PLAYWRIGHT_PROJECT pointing to a project that has
/// Playwright and its Chromium installed. No substitute browser or mock runner.
#[cfg(unix)]
#[test]
#[ignore = "requires project Playwright and installed Chromium"]
fn portable_suite_executes_on_all_four_real_hosts() {
    let project = std::env::var("TANGI_PLAYWRIGHT_PROJECT").expect("set TANGI_PLAYWRIGHT_PROJECT");
    let root = fixture(&[
        (
            "tangi.jsonc",
            r#"{"environments":{"server":{"runtime":"node"},"native":{"runtime":"bun"},"client":{"runtime":"browser"},"background":{"runtime":"worker"}}}"#,
        ),
        (
            "portable.test.tg",
            "fn hidden(): number { 21 }\ntest \"portable shared\" { assert hidden() * 2 == 42 }\nproperty \"portable patch\" (edit: Option<boolean>, saved: boolean) { assert edit == None implies Option.unwrapOr(edit, saved) == saved }",
        ),
        (
            "realm.js",
            "export function realm() { return typeof window !== 'undefined' ? 'page' : typeof WorkerGlobalScope !== 'undefined' && self instanceof WorkerGlobalScope ? 'worker' : 'server'; }",
        ),
        ("realm.d.ts", "export function realm(): string;"),
        (
            "realm.test.client.tg",
            "import { realm } from \"./realm.js\"\ntest \"real page\" { assert realm() == \"page\" }",
        ),
        (
            "realm.test.background.tg",
            "import { realm } from \"./realm.js\"\ntest \"real worker\" { assert realm() == \"worker\" }",
        ),
    ]);
    std::os::unix::fs::symlink(
        Path::new(&project).join("node_modules"),
        root.path().join("node_modules"),
    )
    .unwrap();
    let output = command(root.path()).args(["--jobs", "1"]).output().unwrap();
    assert!(output.status.success(), "{}", text(&output));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(stdout.matches("PASS portable patch").count(), 4, "{stdout}");
    assert_eq!(
        stdout.matches("PASS portable shared").count(),
        4,
        "{stdout}"
    );
    assert!(stdout.contains("PASS real page"), "{stdout}");
    assert!(stdout.contains("PASS real worker"), "{stdout}");
    let coverage = command(root.path())
        .args([
            "--filter",
            "portable shared",
            "--reporter",
            "json",
            "--coverage",
        ])
        .output()
        .unwrap();
    assert!(coverage.status.success(), "{}", text(&coverage));
    let report: serde_json::Value = serde_json::from_slice(&coverage.stdout).unwrap();
    assert_eq!(report["coverage"]["functions"][0]["hits"], 4, "{report}");
    assert_eq!(report["environment_ms"].as_object().unwrap().len(), 4);
    fs::write(root.path().join("async.ts"), "export function reject(): Promise<void> { return Promise.reject(new Error('all-host async sentinel')); }").unwrap();
    fs::write(
        root.path().join("portable.test.tg"),
        "import { reject } from \"./async\"\ntest \"async failure\" { reject() }",
    )
    .unwrap();
    let failed = command(root.path())
        .args(["--jobs", "1", "--filter", "async failure"])
        .output()
        .unwrap();
    assert!(!failed.status.success(), "{}", text(&failed));
    assert!(
        text(&failed).contains("4 file(s) tested, 4 with failures"),
        "{}",
        text(&failed)
    );
    assert!(
        text(&failed).contains("all-host async sentinel"),
        "{}",
        text(&failed)
    );
}

#[cfg(unix)]
#[test]
fn configured_node_executes_without_bun_on_path() {
    let root = fixture(&[
        ("tangi.jsonc", r#"{"runtime":"node"}"#),
        ("suite.test.tg", "test \"node only\" { assert 42 == 42 }"),
    ]);
    runtime_dependencies(root.path());
    let node = std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|path| path.join("node"))
        .find(|path| path.is_file())
        .expect("Node is required for this acceptance test")
        .canonicalize()
        .unwrap();
    let bin = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(node, bin.path().join("node")).unwrap();
    let output = command(root.path())
        .env("PATH", bin.path())
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", text(&output));
    assert!(
        text(&output).contains("PASS node only"),
        "{}",
        text(&output)
    );
    assert!(
        text(&output).contains("environment=node host=node"),
        "{}",
        text(&output)
    );
}

#[test]
fn external_suites_do_not_gain_private_visibility() {
    let root = fixture(&[
        ("src/math.tg", "const hidden = 42"),
        (
            "tests/math.test.tg",
            "import { hidden } from \"../src/math\"\ntest \"not public\" { assert hidden == 42 }",
        ),
    ]);
    let output = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root.path())
        .arg("check")
        .output()
        .unwrap();
    assert!(!output.status.success(), "{}", text(&output));
    assert!(!text(&output).contains("all passed"));
}

#[test]
fn configured_conditions_reach_the_native_runner() {
    let root = fixture(&[
        (
            "tangi.jsonc",
            r#"{"runtime":"node","conditions":["development"]}"#,
        ),
        (
            "suite.test.tg",
            "import { value } from \"conditional-fixture\"\ntest \"checked condition\" { assert value == 42 }",
        ),
        (
            "node_modules/conditional-fixture/package.json",
            r#"{"type":"module","exports":{".":{"development":{"types":"./dev.d.ts","import":"./dev.js"},"types":"./prod.d.ts","import":"./prod.js"}}}"#,
        ),
        (
            "node_modules/conditional-fixture/dev.d.ts",
            "export declare const value: number;",
        ),
        (
            "node_modules/conditional-fixture/prod.d.ts",
            "export declare const value: number;",
        ),
        (
            "node_modules/conditional-fixture/dev.js",
            "export const value = 42;",
        ),
        (
            "node_modules/conditional-fixture/prod.js",
            "export const value = 0;",
        ),
    ]);
    runtime_dependencies(root.path());
    let output = command(root.path()).output().unwrap();
    assert!(output.status.success(), "{}", text(&output));
    assert!(
        text(&output).contains("PASS checked condition"),
        "{}",
        text(&output)
    );
}

#[test]
fn node_graph_includes_javascript_and_prefers_typescript_source_over_stale_js() {
    let root = fixture(&[
        ("tangi.jsonc", r#"{"runtime":"node"}"#),
        (
            "suite.test.tg",
            "import { jsValue } from \"./value.js\"\nimport { tsValue } from \"./source.js\"\ntest \"mixed graph\" { assert jsValue == 21 assert tsValue == 42 }",
        ),
        (
            "value.js",
            "export const jsValue = 21;\n//# sourceMappingURL=data:application/json;base64,not-a-map\n",
        ),
        ("value.d.ts", "export declare const jsValue: number;"),
        ("source.ts", "export const tsValue: number = 42;"),
        ("source.js", "export const tsValue = 0;"),
    ]);
    runtime_dependencies(root.path());
    let output = command(root.path()).output().unwrap();
    assert!(output.status.success(), "{}", text(&output));
    assert!(
        text(&output).contains("PASS mixed graph"),
        "{}",
        text(&output)
    );
}

#[test]
fn native_teardown_reports_all_cases_including_failures() {
    let root = fixture(&[(
        "nested/suite.test.tg",
        "test \"first\" { assert true }\ntest \"second\" { assert false }\ntest \"last\" { assert true }",
    )]);
    for host in ["bun", "node"] {
        let output = command(root.path())
            .args(["--host", host, "--reporter", "json"])
            .output()
            .unwrap();
        assert!(!output.status.success());
        let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["passed"], 2, "{host}: {report}");
        assert_eq!(report["failed"], 1, "{host}: {report}");
        assert_eq!(report["cases"][1]["status"], "failed");
        assert_eq!(report["cases"][2]["name"], "last");
    }
}

#[test]
fn early_successful_host_exit_cannot_hide_selected_cases() {
    let root = fixture(&[
        (
            "suite.test.tg",
            "import { stop } from \"./stop\"\ntest \"must execute\" { stop() }",
        ),
        (
            "stop.ts",
            "export function stop(): void { (globalThis as any).process.exit(0); }",
        ),
    ]);
    for host in ["node", "bun"] {
        let output = command(root.path())
            .args(["--host", host])
            .output()
            .unwrap();
        assert!(!output.status.success(), "{host}: {}", text(&output));
        assert!(
            text(&output).contains("omitted selected cases"),
            "{host}: {}",
            text(&output)
        );
    }
}

#[test]
fn pathless_tests_only_package_does_not_require_a_source_directory() {
    let root = fixture(&[
        (
            "package.json",
            r#"{"type":"module","tangi":{"source":"src"}}"#,
        ),
        (
            "tests/only.test.tg",
            "test \"tests only\" { assert 42 == 42 }",
        ),
    ]);
    let output = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root.path())
        .arg("test")
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", text(&output));
    assert!(
        text(&output).contains("PASS tests only"),
        "{}",
        text(&output)
    );
    let checked = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root.path())
        .arg("check")
        .output()
        .unwrap();
    assert!(checked.status.success(), "{}", text(&checked));
}

#[test]
fn pathless_discovery_does_not_enter_a_tests_package() {
    let root = fixture(&[
        ("src/main.tg", "test \"package suite\" { assert true }"),
        ("tests/package.json", "{}"),
        (
            "tests/foreign.test.tg",
            "test \"foreign package\" { assert false }",
        ),
    ]);
    let output = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root.path())
        .arg("test")
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", text(&output));
    assert!(
        text(&output).contains("PASS package suite"),
        "{}",
        text(&output)
    );
    assert!(
        !text(&output).contains("foreign package"),
        "{}",
        text(&output)
    );
}

#[test]
fn host_override_cannot_replace_a_configured_runtime() {
    for (runtime, host) in [
        ("node", "bun"),
        ("bun", "node"),
        ("browser", "node"),
        ("worker", "bun"),
    ] {
        let root = fixture(&[
            ("tangi.jsonc", &format!(r#"{{"runtime":"{runtime}"}}"#)),
            ("suite.test.tg", "test \"configured host\" { assert true }"),
        ]);
        let output = command(root.path())
            .args(["--host", host])
            .output()
            .unwrap();
        assert!(!output.status.success(), "{}", text(&output));
        assert!(
            text(&output).contains("--host is incompatible with configured runtime"),
            "{}",
            text(&output)
        );
    }
}

#[test]
#[cfg(unix)]
fn portable_export_keeps_the_installed_link_and_rejects_an_escaping_entry() {
    let root = fixture(&[
        (
            "suite.test.tg",
            "import { value } from \"./bridge\"\ntest \"linked export\" { assert value == 42 }",
        ),
        ("bridge.ts", "export { value } from 'linked-pkg';"),
        (
            "sibling/package.json",
            r#"{"type":"module","exports":{".":{"types":"./index.d.ts","import":"./index.js"}}}"#,
        ),
        ("sibling/index.d.ts", "export declare const value: number;"),
        ("sibling/index.js", "export const value = 42;"),
    ]);
    fs::create_dir(root.path().join("node_modules")).unwrap();
    std::os::unix::fs::symlink("../sibling", root.path().join("node_modules/linked-pkg")).unwrap();
    let run = || {
        command(root.path())
            .args(["--host", "node"])
            .output()
            .unwrap()
    };
    let out = run();
    assert!(
        out.status.success() && text(&out).contains("PASS linked export"),
        "{}",
        text(&out)
    );
    fs::rename(
        root.path().join("sibling/index.js"),
        root.path().join("outside.js"),
    )
    .unwrap();
    std::os::unix::fs::symlink("../outside.js", root.path().join("sibling/index.js")).unwrap();
    let out = run();
    assert!(
        !out.status.success() && text(&out).contains("escapes the package"),
        "{}",
        text(&out)
    );
}

#[test]
fn portable_hosts_use_checked_exports_without_reinterpreting_packages() {
    let root = fixture(&[
        (
            "suite.test.tg",
            "import { value } from \"./bridge\"\ntest \"portable conditions\" { assert value == 42 }",
        ),
        ("bridge.ts", "export { value } from 'conditional-runtime';"),
        (
            "node_modules/conditional-runtime/package.json",
            r#"{"type":"module","exports":{".":{"types":"./index.d.ts","node":"./node.js","bun":"./bun.js","import":"./portable.cjs"}}}"#,
        ),
        (
            "node_modules/conditional-runtime/index.d.ts",
            "export declare const value: number;",
        ),
        (
            "node_modules/conditional-runtime/node.js",
            "export const value = 0;",
        ),
        (
            "node_modules/conditional-runtime/bun.js",
            "export const value = 1;",
        ),
        (
            "node_modules/conditional-runtime/portable.cjs",
            "exports.value = require('./value.json').value;",
        ),
        (
            "node_modules/conditional-runtime/value.json",
            "{\"value\":42}",
        ),
    ]);
    for configured in [false, true] {
        if configured {
            fs::write(root.path().join("tangi.jsonc"), "{\"runtime\":\"es\"}").unwrap();
        }
        for host in ["node", "bun"] {
            let output = command(root.path())
                .args(["--host", host])
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{configured}/{host}: {}",
                text(&output)
            );
            assert!(
                text(&output).contains("PASS portable conditions"),
                "{}",
                text(&output)
            );
        }
    }
    let output = command(root.path())
        .args(["--host", "node", "--emit-only"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", text(&output));
    let moved = tempfile::tempdir().unwrap();
    let project = moved.path().join("relocated");
    fs::rename(root.path(), &project).unwrap();
    let manifest: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(project.join(".tangi/tests/es/manifest.json")).unwrap(),
    )
    .unwrap();
    let runner = project
        .join(".tangi/tests/es")
        .join(manifest["suites"][0]["runner"].as_str().unwrap());
    let output = Command::new("node")
        .arg("--test")
        .arg(runner)
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", text(&output));
    assert!(
        text(&output).contains("PASS portable conditions"),
        "{}",
        text(&output)
    );
}

#[test]
fn emit_initialization_does_not_apply_file_suffix_rules_to_directories() {
    let root = fixture(&[
        ("example.client.app/package.json", "{\"type\":\"module\"}"),
        (
            "example.client.app/tangi.jsonc",
            r#"{"environments":{"client":"es","server":"es"}}"#,
        ),
        (
            "example.client.app/shared.test.tg",
            "test \"shared\" { assert true }",
        ),
    ]);
    let project = root.path().join("example.client.app");
    let output = command(&project).arg("--emit-only").output().unwrap();
    assert!(output.status.success(), "{}", text(&output));
    for environment in ["client", "server"] {
        let manifest: serde_json::Value = serde_json::from_str(
            &fs::read_to_string(project.join(format!(".tangi/tests/{environment}/manifest.json")))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(manifest["suites"][0]["cases"][0]["name"], "shared");
    }
}

#[cfg(unix)]
#[test]
fn implicit_tests_root_does_not_follow_symlinks() {
    let outside = fixture(&[(
        "outside.test.tg",
        "test \"outside package\" { assert false }",
    )]);
    fs::remove_file(outside.path().join("package.json")).unwrap();
    let root = fixture(&[("src/suite.tg", "test \"inside package\" { assert true }")]);
    std::os::unix::fs::symlink(outside.path(), root.path().join("tests")).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root.path())
        .arg("test")
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", text(&output));
    assert!(
        text(&output).contains("PASS inside package"),
        "{}",
        text(&output)
    );
    assert!(
        !text(&output).contains("outside package"),
        "{}",
        text(&output)
    );
}

#[test]
fn explicit_mjs_and_cjs_requests_do_not_select_typescript_siblings() {
    let root = fixture(&[
        (
            "suite.test.tg",
            "import { value } from \"./bridge\"\ntest \"explicit modules\" { assert value == 42 }",
        ),
        (
            "bridge.ts",
            "import { value as a } from './value.mjs'; import { value as b } from './other.cjs'; export const value = a + b;",
        ),
        ("value.mjs", "export const value = 20;"),
        ("value.d.mts", "export declare const value: number;"),
        ("value.ts", "export const value = 0;"),
        ("other.cjs", "exports.value = 22;"),
        ("other.d.cts", "export declare const value: number;"),
        ("other.ts", "export const value = 0;"),
    ]);
    for host in ["node", "bun"] {
        let output = command(root.path())
            .args(["--host", host])
            .output()
            .unwrap();
        assert!(output.status.success(), "{host}: {}", text(&output));
        assert!(
            text(&output).contains("PASS explicit modules"),
            "{}",
            text(&output)
        );
    }
}

#[test]
fn async_failure_points_to_the_expression_not_the_test_declaration() {
    let root = fixture(&[
        (
            "suite.test.tg",
            "import { reject } from \"./reject\"\ntest \"statement location\" {\n  assert true\n\n  reject()\n}",
        ),
        (
            "reject.ts",
            "export async function reject(): Promise<void> { throw new Error('statement sentinel'); }",
        ),
    ]);
    for host in ["node", "bun"] {
        let output = command(root.path())
            .args(["--host", host])
            .output()
            .unwrap();
        assert!(!output.status.success(), "{}", text(&output));
        assert!(
            text(&output).contains("suite.test.tg:5:3"),
            "{host}: {}",
            text(&output)
        );
    }
}

#[test]
fn filtered_watch_accepts_cached_matches_but_rejects_a_truly_empty_selection() {
    use std::io::{BufRead, BufReader};
    use std::sync::mpsc;
    use std::time::Duration;
    struct Child(std::process::Child);
    impl Drop for Child {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let root = fixture(&[
        ("suite.tg", "test \"selected\" { assert true }"),
        ("unrelated.tg", "export const value = 1"),
    ]);
    let mut child = Child(
        command(root.path())
            .args(["--watch", "--filter", "selected"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let stdout = child.0.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            if tx.send(line.unwrap()).is_err() {
                break;
            }
        }
    });
    let receive_until = |marker: &str| {
        let mut lines = String::new();
        loop {
            let line = rx.recv_timeout(Duration::from_secs(10)).unwrap();
            lines.push_str(&line);
            lines.push('\n');
            if line.contains(marker) {
                return lines;
            }
        }
    };
    assert!(receive_until("watching ").contains("PASS selected"));
    fs::write(root.path().join("unrelated.tg"), "export const value = 2").unwrap();
    let unchanged = receive_until("watch test complete");
    assert!(!unchanged.contains("watch test failed"), "{unchanged}");
    assert!(!unchanged.contains("PASS selected"), "{unchanged}");
    fs::write(
        root.path().join("suite.tg"),
        "test \"excluded\" { assert true }",
    )
    .unwrap();
    receive_until("watch test failed");
    drop(child);
    reader.join().unwrap();
}

#[test]
fn exact_test_selection_excludes_longer_names_and_requires_a_filter() {
    let root = fixture(&[(
        "suite.tg",
        "test \"save\" { assert true }\ntest \"save as\" { assert false }",
    )]);
    let run = |args: &[&str]| command(root.path()).args(args).output().unwrap();
    let exact = run(&["--filter", "save", "--exact"]);
    assert!(exact.status.success(), "{}", text(&exact));
    assert!(text(&exact).contains("PASS save"));
    let partial = run(&["--filter", "save"]);
    assert!(
        text(&partial).contains("FAIL save as"),
        "{}",
        text(&partial)
    );
    assert_eq!(run(&["--exact"]).status.code(), Some(2));
}

#[test]
fn repeated_closed_suites_invalidate_source_and_selected_cases() {
    let root = fixture(&[(
        "suite.tg",
        "test \"passing\" { assert true }\ntest \"failing\" { assert false }",
    )]);
    for _ in 0..2 {
        let output = command(root.path())
            .args(["--filter", "passing"])
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", text(&output));
        assert!(text(&output).contains("PASS passing"), "{}", text(&output));
    }
    let output = command(root.path()).output().unwrap();
    assert!(!output.status.success(), "{}", text(&output));
    assert!(text(&output).contains("FAIL failing"), "{}", text(&output));
    fs::write(
        root.path().join("suite.tg"),
        "test \"passing\" { assert false }",
    )
    .unwrap();
    let output = command(root.path())
        .args(["--filter", "passing"])
        .output()
        .unwrap();
    assert!(!output.status.success(), "{}", text(&output));
    assert!(text(&output).contains("FAIL passing"), "{}", text(&output));
    clean(root.path());
}

#[test]
fn serial_suites_observe_earlier_host_changes_to_typed_inputs() {
    let root = fixture(&[
        (
            "a.tg",
            "import { mutate } from \"./writer\"\ntest \"mutate\" { mutate() assert true }",
        ),
        (
            "b.tg",
            "import { value } from \"./value\"\nconst actual: number = value()\ntest \"later\" { assert actual == 1 }",
        ),
        ("value.ts", "export function value(): number { return 1; }"),
        (
            "writer.ts",
            "import { writeFileSync } from 'node:fs';\nexport function mutate(): void { writeFileSync('value.ts', 'export function value(): string { return \"changed\"; }'); }",
        ),
    ]);
    runtime_dependencies(root.path());
    let output = command(root.path()).args(["--jobs", "1"]).output().unwrap();
    assert!(!output.status.success(), "{}", text(&output));
    assert!(text(&output).contains("PASS mutate"), "{}", text(&output));
    assert!(
        text(&output).contains("TS2322") && text(&output).contains("b.tg:2:"),
        "{}",
        text(&output)
    );
    assert!(!text(&output).contains("PASS later"), "{}", text(&output));
    clean(root.path());
}

#[test]
fn nested_tangi_failure_reports_the_throw_expression_on_native_hosts() {
    let root = stack_fixture();
    for host in ["node", "bun"] {
        let output = command(root.path())
            .args(["--host", host, "--reporter", "json"])
            .output()
            .unwrap();
        assert_mapped_failure(&output);
    }
}

fn stack_fixture() -> tempfile::TempDir {
    fixture(&[
        (
            "nested/(helpers)/crash.tg",
            "export fn crash(): number {\n    unreachable\n}\n",
        ),
        (
            "nested/caller.tg",
            "import { crash } from \"./(helpers)/crash\"\nexport fn call(): number { crash() + 1 }\n",
        ),
        (
            "nested/unicode name.tg",
            "export fn crashUnicode(): number { /* 𐐀 */ unreachable }\n",
        ),
        (
            "suite.test.tg",
            "import { call } from \"./nested/caller\"\nimport { crashUnicode } from \"./nested/unicode name\"\ntest \"boom\" { assert call() == 1 }\ntest \"unicode\" { assert crashUnicode() == 1 }\ntest \"statement\" { call() }\n",
        ),
    ])
}

fn assert_mapped_failure(output: &Output) {
    assert!(!output.status.success(), "{}", text(output));
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("JSON report");
    let error = report["cases"][0]["error"]
        .as_str()
        .unwrap_or_else(|| panic!("missing failure: {}", text(output)));
    assert!(error.contains("nested/(helpers)/crash.tg:2:5"), "{error}");
    assert!(!error.contains("crash.js:"), "{error}");
    let unicode = "export fn crashUnicode(): number { /* 𐐀 */ ";
    let column = unicode.encode_utf16().count() + 1;
    let unicode_error = report["cases"][1]["error"]
        .as_str()
        .expect("Unicode failure");
    assert!(
        unicode_error.contains(&format!("nested/unicode name.tg:1:{column}")),
        "{unicode_error}"
    );
    let statement = report["cases"][2]["error"]
        .as_str()
        .expect("statement failure");
    assert!(
        statement.contains("nested/(helpers)/crash.tg:2:5"),
        "{statement}"
    );
    assert!(statement.contains("nested/caller.tg:2:"), "{statement}");
}

#[cfg(unix)]
#[test]
#[ignore = "requires project Playwright and installed Chromium"]
fn nested_tangi_failure_reports_the_throw_expression_in_page_and_worker() {
    let project = std::env::var("TANGI_PLAYWRIGHT_PROJECT").expect("set TANGI_PLAYWRIGHT_PROJECT");
    for runtime in ["browser", "worker"] {
        let root = stack_fixture();
        fs::write(
            root.path().join("tangi.jsonc"),
            format!(r#"{{"runtime":"{runtime}"}}"#),
        )
        .unwrap();
        std::os::unix::fs::symlink(
            Path::new(&project).join("node_modules"),
            root.path().join("node_modules"),
        )
        .unwrap();
        let output = command(root.path())
            .args(["--reporter", "json"])
            .output()
            .unwrap();
        assert_mapped_failure(&output);
    }
}

#[test]
fn unknown_stack_paths_fall_back_to_the_real_test_statement() {
    let root = fixture(&[
        (
            "suite.test.tg",
            "import { fail } from \"./foreign\"\ntest \"unknown stack\" {\n    fail()\n}\n",
        ),
        (
            "foreign.ts",
            "export function fail(): void { const error = new Error('unknown sentinel'); error.stack = 'Error: unknown sentinel\\n    at fake (file:///outside/nested/crash.js:2:5)'; throw error; }\nexport const marker = '//# sourceMappingURL=data:application/json;base64,not-a-map';\n",
        ),
    ]);
    for host in ["node", "bun"] {
        let output = command(root.path())
            .args(["--host", host, "--reporter", "json"])
            .output()
            .unwrap();
        assert!(!output.status.success(), "{}", text(&output));
        let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        let error = report["cases"][0]["error"].as_str().expect("failure");
        assert!(error.contains("suite.test.tg:3:5"), "{error}");
        assert!(
            !error.contains("crash.tg") && !error.contains("outside"),
            "{error}"
        );
    }
}
