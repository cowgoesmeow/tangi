use std::fs;
use std::path::Path;
use std::process::{Command, Output};

const SOURCE: &str = "export fn value(): number { 1 }\n";
const INVALID: &str = "export fn value(): number { \"wrong\" }\n";

fn put(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn run(root: &Path, args: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_tangi"));
    command.current_dir(root).args(args);
    // These deployment regressions exercise the explicit standalone contract.
    // Default mixed-app behavior is covered in dependency_modes.rs.
    if args.windows(2).any(|pair| pair == ["--emit", "js"])
        && !args.contains(&"--dependencies")
        && !args.contains(&"--emit-stdout")
        && !args.contains(&"--module-json")
    {
        command.args(["--dependencies", "emit"]);
    }
    command.output().unwrap()
}

fn success(root: &Path, args: &[&str]) -> Output {
    let output = run(root, args);
    assert!(output.status.success(), "{args:?}: {output:?}");
    output
}

#[test]
fn mixed_project_generates_sibling_modules_and_prunes_only_owned_outputs() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    put(
        root,
        "package.json",
        r#"{"tangi":{"source":"src/tangi","rootDir":"src/tangi","outDir":"src/generated"}}"#,
    );
    put(root, "src/tangi/value.tg", SOURCE);
    put(root, "src/generated/custom.ts", "export const offset = 2;");
    put(
        root,
        "src/index.ts",
        "import {value} from './generated/value'; import {offset} from './generated/custom'; console.log(value() + offset);",
    );
    success(root, &["build"]);
    let result = Command::new("bun")
        .current_dir(root)
        .arg("src/index.ts")
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    assert_eq!(result.stdout, b"3\n");
    let generated = root.join("src/generated");
    assert!(generated.join("value.d.tg.ts").is_file());
    put(
        root,
        "src/tangi/custom.ts",
        "export const offset: number = 40;",
    );
    put(
        root,
        "src/tangi/value.tg",
        "import { offset } from \"./custom\"\nexport fn value(): number { offset }\n",
    );
    success(root, &["build"]);
    let result = Command::new("bun")
        .current_dir(root)
        .arg("src/index.ts")
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    assert_eq!(result.stdout, b"42\n");
    fs::rename(
        root.join("src/tangi/value.tg"),
        root.join("src/tangi/next.tg"),
    )
    .unwrap();
    success(root, &["build"]);
    assert!(!generated.join("value.ts").exists());
    assert!(!generated.join("value.d.tg.ts").exists());
    assert!(generated.join("next.ts").is_file());
    assert!(generated.join("custom.ts").is_file());
    success(root, &["build", "--root-dir", "."]);
    assert!(generated.join("src/tangi/next.ts").is_file());
    for bad in ["..", "/tmp", "src/generated", ""] {
        put(
            root,
            "package.json",
            &format!(r#"{{"tangi":{{"source":"src/tangi","rootDir":"{bad}"}}}}"#),
        );
        assert!(!run(root, &["build"]).status.success(), "{bad}");
    }
}

#[test]
fn warm_checks_reject_changed_or_missing_dependencies_and_recover() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    put(root, "package.json", "{}");
    put(root, "src/leaf.tg", SOURCE);
    put(
        root,
        "src/main.tg",
        "import { value } from \"./leaf\"\nexport fn answer(): number { value() }\n",
    );
    let args = ["check", "src/main.tg"];
    success(root, &args);
    success(root, &args);
    put(
        root,
        "src/leaf.tg",
        "export fn value(): string { \"changed\" }\n",
    );
    let changed = run(root, &args);
    assert!(!changed.status.success(), "{changed:?}");
    assert!(
        String::from_utf8_lossy(&changed.stderr).contains("number"),
        "{changed:?}"
    );
    put(root, "src/leaf.tg", SOURCE);
    success(root, &args);
    fs::remove_file(root.join("src/leaf.tg")).unwrap();
    assert!(!run(root, &args).status.success());
    put(root, "src/leaf.tg", SOURCE);
    success(root, &args);
    put(root, "src/main.tg", INVALID);
    assert!(!run(root, &args).status.success());
}

#[test]
fn repeated_builds_validate_inputs_and_owned_outputs() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    put(root, "src/main.tg", SOURCE);
    let args = ["build", "src"];
    success(root, &args);
    let stamp = fs::read_dir(root.join(".tangi/cache"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let initial = fs::read(&stamp).unwrap();
    let held = fs::File::open(&stamp).unwrap();
    held.set_modified(std::time::SystemTime::UNIX_EPOCH)
        .unwrap();
    let modified = held.metadata().unwrap().modified().unwrap();
    drop(held);
    success(root, &args);
    assert_eq!(fs::metadata(&stamp).unwrap().modified().unwrap(), modified);
    let declaration = root.join(".tangi/src/main.d.tg.ts");
    fs::remove_file(&declaration).unwrap();
    success(root, &args);
    assert!(declaration.is_file());
    fs::write(&stamp, b"broken").unwrap();
    success(root, &args);
    assert_eq!(fs::read(&stamp).unwrap(), initial);
    put(root, "package.json", "{}");
    success(root, &args);
    assert_ne!(fs::read(&stamp).unwrap(), initial);
    put(root, "src/main.tg", INVALID);
    assert!(!run(root, &args).status.success());
    put(root, "src/main.tg", SOURCE);
    success(root, &args);
    let source_modified = fs::metadata(root.join("src/main.tg"))
        .unwrap()
        .modified()
        .unwrap();
    put(root, "src/main.tg", &SOURCE.replace('1', "2"));
    fs::File::open(root.join("src/main.tg"))
        .unwrap()
        .set_modified(source_modified)
        .unwrap();
    success(root, &args);
    assert!(
        fs::read_to_string(root.join(".tangi/src/main.ts"))
            .unwrap()
            .contains("2")
    );
    let original = fs::read_to_string(&declaration).unwrap();
    let modified = fs::metadata(&declaration).unwrap().modified().unwrap();
    let tampered = original.replacen("number", "string", 1);
    assert_ne!(original, tampered);
    assert_eq!(original.len(), tampered.len());
    fs::write(&declaration, &tampered).unwrap();
    fs::File::open(&declaration)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    assert!(!run(root, &args).status.success());
    assert_eq!(fs::read_to_string(declaration).unwrap(), tampered);
}

#[test]
fn standalone_incremental_build_preserves_outputs_and_recovers_from_errors() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    put(root, "src/leaf.tg", SOURCE);
    put(
        root,
        "src/main.tg",
        "import { value } from \"./leaf\"\nexport fn answer(): number { value() }\n",
    );
    let args = ["build", "src", "--emit", "js", "--out-dir", "dist"];
    success(root, &args);
    let outputs = ["main.js", "main.d.ts", "main.js.map", "leaf.d.ts"];
    for file in outputs {
        fs::File::open(root.join("dist").join(file))
            .unwrap()
            .set_modified(std::time::SystemTime::UNIX_EPOCH)
            .unwrap();
    }
    let main = fs::read(root.join("dist/main.js.map")).unwrap();
    let leaf = fs::read(root.join("dist/leaf.js.map")).unwrap();
    let warm = success(
        root,
        &[
            "build",
            "src",
            "--emit",
            "js",
            "--out-dir",
            "dist",
            "--timings=json",
        ],
    );
    let timings: serde_json::Value = serde_json::from_slice(&warm.stderr).unwrap();
    for phase in ["parse", "resolve", "check", "codegen", "emit"] {
        assert_eq!(timings["phases_ms"][phase], 0.0, "{phase}: {timings}");
    }
    put(root, "src/leaf.tg", &SOURCE.replace('1', "42"));
    success(root, &args);
    for file in outputs {
        assert_eq!(
            fs::metadata(root.join("dist").join(file))
                .unwrap()
                .modified()
                .unwrap(),
            std::time::SystemTime::UNIX_EPOCH,
            "{file}"
        );
    }
    assert!(
        fs::read_to_string(root.join("dist/leaf.js"))
            .unwrap()
            .contains("42")
    );
    assert_ne!(fs::read(root.join("dist/leaf.js.map")).unwrap(), leaf);
    assert_eq!(fs::read(root.join("dist/main.js.map")).unwrap(), main);
    put(
        root,
        "src/main.tg",
        "import { value } from \"./leaf\"\nexport fn answer(): number { value() + 1 }\n",
    );
    success(root, &args);
    assert!(
        fs::read_to_string(root.join("dist/main.js"))
            .unwrap()
            .contains("value() + 1")
    );
    let main = fs::read(root.join("dist/main.js.map")).unwrap();
    put(root, "src/leaf.tg", INVALID);
    assert!(!run(root, &args).status.success());
    assert!(
        fs::read_to_string(root.join("dist/leaf.js"))
            .unwrap()
            .contains("42")
    );
    put(
        root,
        "src/leaf.tg",
        "export fn value(): string { \"changed\" }\n",
    );
    assert!(!run(root, &args).status.success());
    put(root, "src/leaf.tg", SOURCE);
    success(root, &args);
    fs::remove_file(root.join("dist/main.js.map")).unwrap();
    success(root, &args);
    assert_eq!(fs::read(root.join("dist/main.js.map")).unwrap(), main);
}

#[test]
fn configured_repeats_recheck_source_config_deletion_and_ineligible_transitions() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    put(root, "package.json", "{}");
    put(root, "src/main.tg", SOURCE);
    put(root, "src/other.tg", SOURCE);
    let config = r#"{"compilerOptions":{"strict":true,"target":"es2022","rootDir":"src"}}"#;
    put(root, "tsconfig.json", config);
    let args = [
        "build",
        "--emit",
        "js",
        "--out-dir",
        "dist",
        "--timings=json",
    ];
    let build = || {
        let output = success(root, &args);
        serde_json::from_slice::<serde_json::Value>(&output.stderr).unwrap()
    };
    let assert_hit = |timings: serde_json::Value| {
        for phase in ["parse", "check", "codegen", "emit"] {
            assert_eq!(timings["phases_ms"][phase], 0.0, "{timings}");
        }
    };
    build();
    assert_hit(build());
    put(root, "tsconfig.json", &config.replace("es2022", "es2020"));
    assert!(build()["phases_ms"]["emit"].as_f64().unwrap() > 0.0);
    assert_hit(build());
    fs::remove_file(root.join("tsconfig.json")).unwrap();
    assert!(build()["phases_ms"]["emit"].as_f64().unwrap() > 0.0);
    assert_hit(build());
    put(root, "tsconfig.json", config);
    build();
    assert_hit(build());
    put(root, "src/main.tg", INVALID);
    assert!(!run(root, &args).status.success());
    assert!(root.join("dist/main.js").is_file());
    put(root, "src/main.tg", SOURCE);
    build();
    fs::remove_file(root.join("src/other.tg")).unwrap();
    build();
    assert!(!root.join("dist/other.js").exists());
    assert_hit(build());
    put(root, "base.json", r#"{"compilerOptions":{"strict":true}}"#);
    put(
        root,
        "tsconfig.json",
        r#"{"extends":"./base.json","compilerOptions":{"rootDir":"src"}}"#,
    );
    for _ in 0..2 {
        assert!(build()["phases_ms"]["emit"].as_f64().unwrap() > 0.0);
    }
    put(root, "base.json", "invalid");
    assert!(!run(root, &args).status.success());
    put(root, "tsconfig.json", config);
    build();
    assert_hit(build());
    put(root, "tangi.jsonc", "invalid");
    assert!(!run(root, &args).status.success());
}

#[test]
fn parent_relative_incremental_build_rechecks_shared_dependency_changes() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    put(root, "package.json", "{}");
    put(root, "src/leaf.tg", SOURCE);
    put(
        root,
        "src/nested/main.tg",
        "import { value } from \"../leaf\"\nexport fn answer(): number { value() }\n",
    );
    let args = ["build", "src", "--out-dir", "out", "--timings=json"];
    success(root, &args);
    let warm = success(root, &args);
    let timings: serde_json::Value = serde_json::from_slice(&warm.stderr).unwrap();
    for phase in ["parse", "resolve", "check", "codegen", "emit"] {
        assert_eq!(timings["phases_ms"][phase], 0.0, "{timings}");
    }
    put(root, "src/leaf.tg", &SOURCE.replace('1', "42"));
    success(root, &args);
    assert!(
        fs::read_to_string(root.join("out/src/leaf.ts"))
            .unwrap()
            .contains("42")
    );
    let previous = fs::read(root.join("out/src/nested/main.ts")).unwrap();
    put(
        root,
        "src/leaf.tg",
        "export fn value(): string { \"changed\" }\n",
    );
    assert!(!run(root, &args).status.success());
    assert_eq!(
        fs::read(root.join("out/src/nested/main.ts")).unwrap(),
        previous
    );
    put(root, "src/leaf.tg", SOURCE);
    success(root, &args);
}

#[test]
fn warm_build_renames_dependencies_and_invalidates_changed_configuration() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    put(root, "package.json", "{}");
    put(root, "src/leaf.tg", SOURCE);
    put(
        root,
        "src/main.tg",
        "import { value } from \"./leaf\"\nexport fn answer(): number { value() }\n",
    );
    let args = ["build", "src", "--emit", "js", "--out-dir", "dist"];
    success(root, &args);
    success(root, &args);
    let previous = fs::read(root.join("dist/main.js")).unwrap();
    fs::rename(root.join("src/leaf.tg"), root.join("src/renamed.tg")).unwrap();
    assert!(!run(root, &args).status.success());
    assert_eq!(fs::read(root.join("dist/main.js")).unwrap(), previous);
    put(
        root,
        "src/main.tg",
        "import { value } from \"./renamed\"\nexport fn answer(): number { value() }\n",
    );
    success(root, &args);
    for extension in ["js", "d.ts", "js.map"] {
        assert!(!root.join(format!("dist/leaf.{extension}")).exists());
        assert!(root.join(format!("dist/renamed.{extension}")).is_file());
    }
    let previous = fs::read(root.join("dist/main.js")).unwrap();
    put(root, "tsconfig.json", "{ invalid");
    assert!(!run(root, &args).status.success());
    assert_eq!(fs::read(root.join("dist/main.js")).unwrap(), previous);
    put(
        root,
        "tsconfig.json",
        r#"{"compilerOptions":{"strict":true}}"#,
    );
    success(root, &args);
    fs::remove_file(root.join("src/renamed.tg")).unwrap();
    put(root, "src/main.tg", SOURCE);
    success(root, &args);
    for extension in ["js", "d.ts", "js.map"] {
        assert!(!root.join(format!("dist/renamed.{extension}")).exists());
    }
}

#[test]
fn parent_traversal_rechecks_external_siblings_of_project_index() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("app");
    put(&root, "package.json", "{}");
    put(&root, "index.tg", SOURCE);
    put(
        &root,
        "main.tg",
        "import { value } from \"../app\"\nexport fn answer(): number { value() }\n",
    );
    let args = ["build", ".", "--emit", "js", "--out-dir", "dist"];
    success(&root, &args);
    let previous = fs::read(root.join("dist/main.js")).unwrap();
    let emitted = std::str::from_utf8(&previous).unwrap();
    assert!(emitted.contains("\"./index.js\""), "{emitted}");
    put(tmp.path(), "app.ts", "export const value = () => 2;");
    let warm = run(&root, &args);
    assert!(!warm.status.success(), "{warm:?}");
    assert_eq!(fs::read(root.join("dist/main.js")).unwrap(), previous);
    let fresh = run(&root, &["build", ".", "--emit", "js", "--out-dir", "clean"]);
    assert!(!fresh.status.success(), "{fresh:?}");
    assert_eq!(warm.stderr, fresh.stderr);
}

#[cfg(unix)]
#[test]
fn parent_traversal_rechecks_hidden_intermediate_symlink_changes() {
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    put(root, "package.json", "{}");
    put(root, "src/leaf.tg", SOURCE);
    put(
        root,
        "src/alternate/leaf.tg",
        "export fn value(): string { \"wrong\" }\n",
    );
    put(
        root,
        "src/nested/main.tg",
        "import { value } from \"../.scratch/sub/../../leaf\"\nexport fn answer(): number { value() }\n",
    );
    let traversed = root.join("src/.scratch/sub");
    fs::create_dir_all(&traversed).unwrap();
    fs::create_dir_all(root.join("src/alternate/a/b")).unwrap();
    let args = ["build", "src", "--out-dir", "out"];
    success(root, &args);
    success(root, &args);
    let previous = fs::read(root.join("out/src/nested/main.ts")).unwrap();
    fs::remove_dir(&traversed).unwrap();
    symlink("../alternate/a/b", &traversed).unwrap();
    let warm = run(root, &args);
    assert!(!warm.status.success(), "{warm:?}");
    assert_eq!(
        fs::read(root.join("out/src/nested/main.ts")).unwrap(),
        previous
    );
    fs::remove_dir_all(root.join(".tangi/cache")).unwrap();
    let fresh = run(root, &args);
    assert!(!fresh.status.success(), "{fresh:?}");
    assert_eq!(warm.stderr, fresh.stderr);
    fs::remove_file(traversed).unwrap();
    fs::create_dir_all(root.join("src/.scratch/sub")).unwrap();
    success(root, &args);
}

#[test]
fn standalone_build_rechecks_dot_prefixed_siblings() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    put(root, "src/.api.tg", SOURCE);
    put(
        root,
        "src/main.tg",
        "import { value } from \"./.api\"\nexport fn answer(): number { value() }\n",
    );
    let args = ["build", "src", "--emit", "js", "--out-dir", "dist"];
    success(root, &args);
    put(root, "src/.api.ts", "export const value = () => 2;");
    let failed = run(root, &args);
    assert!(!failed.status.success(), "{failed:?}");
    assert!(String::from_utf8_lossy(&failed.stderr).contains(".api"));
}

#[test]
fn large_repeat_build_restores_missing_outputs_but_preserves_manual_edits() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for i in 0..131 {
        put(root, &format!("src/m{i:03}.tg"), SOURCE);
    }
    let args = ["build", "src", "--out-dir", "out", "--timings=json"];
    success(root, &args);
    let warm = success(root, &args);
    let timings: serde_json::Value = serde_json::from_slice(&warm.stderr).unwrap();
    assert_eq!(timings["phases_ms"]["emit"], 0.0);
    let last = root.join("out/src/m130.ts");
    let expected = fs::read(&last).unwrap();
    fs::remove_file(&last).unwrap();
    success(root, &args);
    assert_eq!(fs::read(&last).unwrap(), expected);
    fs::write(&last, vec![b'x'; expected.len()]).unwrap();
    let failed = run(root, &args);
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("owned output was modified"));
    assert_eq!(fs::read(&last).unwrap(), vec![b'x'; expected.len()]);
}

#[test]
fn standalone_cache_ignores_unrelated_typescript_and_rejects_forged_code() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    put(root, "src/main.tg", SOURCE);
    put(root, "main.ts", "this is unrelated TypeScript");
    put(root, "vite.config.ts", "this is an unrelated config");
    put(root, "fixtures/deep/broken.tg", INVALID);
    put(root, "out-other/old.js", "old output");
    let args = [
        "build",
        "src",
        "--emit",
        "js",
        "--out-dir",
        "dist",
        "--timings=json",
    ];
    success(root, &args);
    let warm = success(root, &args);
    let timings: serde_json::Value = serde_json::from_slice(&warm.stderr).unwrap();
    assert_eq!(timings["phases_ms"]["check"], 0.0);
    assert_eq!(timings["phases_ms"]["emit"], 0.0);
    let stamp = fs::read_dir(root.join(".tangi/cache"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("standalone-")
        })
        .unwrap();
    let original = fs::read(root.join("dist/main.js")).unwrap();
    let outside = root.join("not-an-output.js");
    fs::write(
        &stamp,
        serde_json::to_vec(&serde_json::json!({
            "revision": {"emission": {"outputs": {
                "../not-an-output.js": "forged code"
            }}}
        }))
        .unwrap(),
    )
    .unwrap();
    success(root, &args);
    assert!(!outside.exists());
    assert_eq!(fs::read(root.join("dist/main.js")).unwrap(), original);
    for file in ["main.js", "main.d.ts", "main.js.map"] {
        let output = root.join("dist").join(file);
        let original = fs::read(&output).unwrap();
        fs::write(&output, "modified output").unwrap();
        assert!(!run(root, &args).status.success(), "{file}");
        assert_eq!(fs::read_to_string(&output).unwrap(), "modified output");
        fs::write(output, original).unwrap();
    }
}

#[cfg(unix)]
#[test]
fn standalone_build_rechecks_imports_when_a_directory_link_moves() {
    check_retargeted_link("alias", "");
    check_retargeted_link("links/alias", "../");
}

#[cfg(unix)]
fn check_retargeted_link(link: &str, prefix: &str) {
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    put(root, "package.json", "{}");
    put(root, "v1/api.tg", SOURCE);
    put(
        root,
        "v2/api.tg",
        "export fn value(): string { \"wrong\" }\n",
    );
    put(
        root,
        "main.tg",
        &format!(
            "import {{ value }} from \"./{link}/api\"\nexport fn result(): number {{ value() }}\n"
        ),
    );
    let alias = root.join(link);
    fs::create_dir_all(alias.parent().unwrap()).unwrap();
    symlink(format!("{prefix}v1"), &alias).unwrap();
    success(root, &["build"]);
    success(root, &["build"]);
    fs::remove_file(&alias).unwrap();
    symlink(format!("{prefix}v2"), &alias).unwrap();
    let failed = run(root, &["build"]);
    assert!(!failed.status.success());
    assert!(
        String::from_utf8_lossy(&failed.stderr).contains("string"),
        "{failed:?}"
    );
}

#[cfg(unix)]
#[test]
fn standalone_build_never_replaces_or_unlinks_symlink_cache_paths() {
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    put(root, "src/main.tg", SOURCE);
    let args = ["build", "src", "--emit", "js", "--out-dir", "dist"];
    success(root, &args);
    let stamp = fs::read_dir(root.join(".tangi/cache"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("standalone-")
        })
        .unwrap();
    let outside = tempfile::tempdir().unwrap();
    let sentinel = outside.path().join("sentinel");
    fs::write(&sentinel, "untouched").unwrap();
    fs::remove_file(&stamp).unwrap();
    symlink(&sentinel, &stamp).unwrap();
    success(root, &args);
    put(root, "src/main.tg", INVALID);
    assert!(!run(root, &args).status.success());
    assert!(
        fs::symlink_metadata(&stamp)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(fs::read_to_string(&sentinel).unwrap(), "untouched");
    fs::remove_dir_all(root.join(".tangi/cache")).unwrap();
    symlink(outside.path(), root.join(".tangi/cache")).unwrap();
    put(root, "src/main.tg", SOURCE);
    success(root, &args);
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 1);
    assert_eq!(fs::read_to_string(sentinel).unwrap(), "untouched");
}

#[test]
fn standalone_implicit_empty_input_remains_an_error() {
    let tmp = tempfile::tempdir().unwrap();
    put(tmp.path(), "package.json", "{}");
    assert!(!run(tmp.path(), &["build"]).status.success());
    assert!(!tmp.path().join(".tangi").exists());
}

#[test]
fn standalone_cache_binds_module_records_to_their_outputs() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    put(root, "src/main.tg", SOURCE);
    let args = ["build", "src", "--emit", "js", "--out-dir", "dist"];
    success(root, &args);
    let stamp = fs::read_dir(root.join(".tangi/cache"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("standalone-")
        })
        .unwrap();
    let before = fs::read(&stamp).unwrap();
    let javascript = fs::read(root.join("dist/main.js")).unwrap();
    let map = fs::read(root.join("dist/main.js.map")).unwrap();
    put(root, "src/main.tg", &SOURCE.replace('1', "42"));
    success(root, &args);
    let mut mixed = fs::read(&stamp).unwrap();
    assert_eq!(&mixed[..8], &before[..8]);
    mixed[16..].copy_from_slice(&before[16..]);
    fs::write(stamp, mixed).unwrap();
    put(root, "src/main.tg", SOURCE);
    success(root, &args);
    assert_eq!(fs::read(root.join("dist/main.js")).unwrap(), javascript);
    assert_eq!(fs::read(root.join("dist/main.js.map")).unwrap(), map);
}

#[test]
fn standalone_cache_rechecks_new_competing_directory_indexes() {
    #[cfg(unix)]
    let cases = ["file", "file-symlink", "directory-symlink"];
    #[cfg(not(unix))]
    let cases = ["file"];
    for case in cases {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let external = tempfile::tempdir().unwrap();
        put(root, "package.json", "{}");
        put(root, "src/api.tg", SOURCE);
        put(
            root,
            "src/main.tg",
            "import { value } from \"./api\"\nexport fn answer(): number { value() }\n",
        );
        #[cfg(unix)]
        if case == "directory-symlink" {
            std::os::unix::fs::symlink(external.path(), root.join("src/api")).unwrap();
        }
        if case != "directory-symlink" {
            fs::create_dir(root.join("src/api")).unwrap();
        }
        #[cfg(unix)]
        if case == "file-symlink" {
            std::os::unix::fs::symlink(
                external.path().join("peer.ts"),
                root.join("src/api/index.ts"),
            )
            .unwrap();
        }
        let args = ["build", "--emit", "js", "--out-dir", "dist"];
        success(root, &args);
        let warm = success(
            root,
            &[
                "build",
                "--emit",
                "js",
                "--out-dir",
                "dist",
                "--timings=json",
            ],
        );
        let timings: serde_json::Value = serde_json::from_slice(&warm.stderr).unwrap();
        assert_eq!(timings["phases_ms"]["emit"], 0.0, "{case}");
        let javascript = fs::read(root.join("dist/main.js")).unwrap();
        let peer = "export function value(): number { return 42; }\n";
        match case {
            "file" => put(root, "src/api/index.ts", peer),
            "directory-symlink" => put(external.path(), "index.ts", peer),
            #[cfg(unix)]
            "file-symlink" => put(external.path(), "peer.ts", peer),
            _ => unreachable!(),
        }
        let incremental = run(root, &args);
        assert!(!incremental.status.success(), "{case}: {incremental:?}");
        assert_eq!(fs::read(root.join("dist/main.js")).unwrap(), javascript);
        fs::remove_dir_all(root.join(".tangi/cache")).unwrap();
        let clean = run(root, &args);
        assert!(!clean.status.success(), "{case}: {clean:?}");
        assert_eq!(incremental.stderr, clean.stderr, "{case}");
    }
}

#[test]
fn repeated_ts_build_rechecks_directory_declaration_shadowing() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    put(
        root,
        "src/main.tg",
        "import { value } from \"./api\"\nexport const answer = value()\n",
    );
    put(root, "src/api/index.tg", SOURCE);
    let args = ["build", "src"];
    success(root, &args);
    let declaration = root.join(".tangi/src/main.d.tg.ts");
    let initial = fs::read_to_string(&declaration).unwrap();
    assert!(initial.contains("number"), "{initial}");
    put(
        root,
        "src/api.d.ts",
        "export declare function value(): string;\n",
    );
    success(root, &args);
    let warm = fs::read_to_string(&declaration).unwrap();
    assert!(warm.contains("string"), "{warm}");
    if root.join(".tangi/cache").exists() {
        fs::remove_dir_all(root.join(".tangi/cache")).unwrap();
    }
    success(root, &args);
    assert_eq!(fs::read_to_string(&declaration).unwrap(), warm);
    fs::remove_file(root.join("src/api.d.ts")).unwrap();
    success(root, &args);
    assert_eq!(fs::read_to_string(&declaration).unwrap(), initial);
}

#[test]
fn repeated_js_build_rechecks_compact_reference_directives() {
    for prefix in ["  ///", "  ///\t", "\u{feff}/// "] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        put(
            root,
            "src/main.tg",
            "import { value } from \"./peer\"\nexport fn answer(): number { value() }\n",
        );
        put(
            root,
            "src/peer.ts",
            &format!(
                "{prefix}<reference path=\"./ambient.d.ts\" />\nexport function value(): number {{ return ambient; }}\n"
            ),
        );
        put(root, "src/ambient.d.ts", "declare const ambient: number;\n");
        let args = ["build", "src", "--emit", "js", "--out-dir", "dist"];
        success(root, &args);
        let initial = fs::read(root.join("dist/peer.js")).unwrap();
        put(root, "src/ambient.d.ts", "declare const ambient: string;\n");
        let warm = run(root, &args);
        assert!(!warm.status.success(), "{warm:?}");
        assert!(
            String::from_utf8_lossy(&warm.stderr).contains("TS2322"),
            "{warm:?}"
        );
        assert_eq!(fs::read(root.join("dist/peer.js")).unwrap(), initial);
        if root.join(".tangi/cache").exists() {
            fs::remove_dir_all(root.join(".tangi/cache")).unwrap();
        }
        let cold = run(root, &args);
        assert!(!cold.status.success(), "{cold:?}");
        assert!(
            String::from_utf8_lossy(&cold.stderr).contains("TS2322"),
            "{cold:?}"
        );
        assert_eq!(fs::read(root.join("dist/peer.js")).unwrap(), initial);
        put(root, "src/ambient.d.ts", "declare const ambient: number;\n");
        success(root, &args);
        assert_eq!(fs::read(root.join("dist/peer.js")).unwrap(), initial);
    }
}

#[test]
fn repeated_mixed_build_observes_installed_library_changes() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    put(
        root,
        "src/main.tg",
        "import { value } from \"./peer\"\nexport fn answer(): number { value() }\n",
    );
    put(
        root,
        "src/peer.ts",
        "export function value(): number { return 1; }\nexport const extra = flavour();\n",
    );
    let lib = root.join("node_modules/typescript/lib");
    fs::create_dir_all(&lib).unwrap();
    let installed = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../node_modules/typescript/lib");
    for entry in fs::read_dir(installed).unwrap() {
        let file = entry.unwrap();
        if file.file_name().to_string_lossy().ends_with(".d.ts") {
            fs::copy(file.path(), lib.join(file.file_name())).unwrap();
        }
    }
    let es5 = lib.join("lib.es5.d.ts");
    let original = fs::read_to_string(&es5).unwrap();
    for ty in ["number", "string"] {
        fs::write(
            &es5,
            format!("{original}\ndeclare function flavour(): {ty};\n"),
        )
        .unwrap();
        success(root, &["build", "src", "--emit", "js", "--out-dir", "dist"]);
        let output = fs::read_to_string(root.join("dist/peer.d.ts")).unwrap();
        assert!(output.contains(&format!("extra: {ty}")), "{output}");
    }
}

#[test]
fn repeated_mixed_builds_follow_transitive_peers_and_resolution_changes() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    put(
        root,
        "src/main.tg",
        "import { value } from \"./peer\"\nexport fn answer(): number { value() }\n",
    );
    put(root, "src/peer.ts", "export { value } from './leaf.js';\n");
    put(
        root,
        "src/leaf.ts",
        "export function value(): number { return 1; }\n",
    );
    let args = ["build", "src", "--emit", "js", "--out-dir", "dist"];
    success(root, &args);
    let stamps: Vec<_> = fs::read_dir(root.join(".tangi/cache"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(stamps.len(), 1);
    let stamp = &stamps[0];
    let held = fs::File::open(stamp).unwrap();
    held.set_modified(std::time::SystemTime::UNIX_EPOCH)
        .unwrap();
    let modified = held.metadata().unwrap().modified().unwrap();
    drop(held);
    success(root, &args);
    assert_eq!(fs::metadata(stamp).unwrap().modified().unwrap(), modified);
    put(
        root,
        "src/leaf.ts",
        "export function value(): number { return 42; }\n",
    );
    success(root, &args);
    let intact = fs::read(stamp).unwrap();
    fs::write(stamp, [intact.as_slice(), b"trailing"].concat()).unwrap();
    success(root, &args);
    assert_eq!(fs::read(stamp).unwrap(), intact);
    let artifacts: Vec<_> = ["main", "peer", "leaf"]
        .into_iter()
        .flat_map(|stem| ["js", "js.map", "d.ts", "d.ts.map"].map(|ext| format!("{stem}.{ext}")))
        .collect();
    let snapshot = || {
        artifacts
            .iter()
            .map(|name| fs::read(root.join("dist").join(name)).unwrap())
            .collect::<Vec<_>>()
    };
    let incremental = snapshot();
    assert!(
        fs::read_to_string(root.join("dist/leaf.js"))
            .unwrap()
            .contains("42")
    );
    fs::remove_dir_all(root.join(".tangi/cache")).unwrap();
    success(root, &args);
    assert_eq!(snapshot(), incremental);
    fs::remove_file(root.join("dist/peer.js.map")).unwrap();
    success(root, &args);
    assert!(root.join("dist/peer.js.map").is_file());
    put(root, "src/leaf.tg", SOURCE);
    assert!(!run(root, &args).status.success());
    fs::remove_file(root.join("src/leaf.tg")).unwrap();
    fs::remove_file(root.join("src/leaf.ts")).unwrap();
    assert!(!run(root, &args).status.success());
    put(
        root,
        "src/leaf.ts",
        "export function value(): string { return 'bad'; }\n",
    );
    assert!(!run(root, &args).status.success());
    assert_eq!(snapshot(), incremental);
    put(
        root,
        "src/leaf.ts",
        "export function value(): number { return 'bad'; }\n",
    );
    put(
        root,
        "tsconfig.json",
        r#"{"compilerOptions":{"strict":true,"noEmitOnError":true}}"#,
    );
    assert!(!run(root, &args).status.success());
    assert_eq!(snapshot(), incremental);
}

#[test]
fn package_formatting_changes_only_the_selected_tangi_sources() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    put(root, "package.json", r#"{"tangi":{"source":"lib"}}"#);
    put(root, "lib/child/package.json", "{}");
    let raw = "export fn value(): number {1}\n";
    for path in ["lib/main.tg", "lib/child/other.tg", "src/other.tg"] {
        put(root, path, raw);
    }
    let cwd = root.join("src");
    assert!(!run(&cwd, &["fmt", "--check"]).status.success());
    success(&cwd, &["fmt"]);
    success(&cwd, &["fmt", "--check"]);
    assert_ne!(fs::read_to_string(root.join("lib/main.tg")).unwrap(), raw);
    for path in ["lib/child/other.tg", "src/other.tg"] {
        assert_eq!(fs::read_to_string(root.join(path)).unwrap(), raw);
    }
}

#[test]
fn formatting_check_fails_for_skipped_files_without_writing() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let broken = "export const broken = (\n";
    let raw = "export fn value(): number {1}\n";
    put(root, "bad.tg", broken);
    for count in 0..=1 {
        if count == 1 {
            put(root, "main.tg", raw);
        }
        let output = run(root, &["fmt", "--check", "."]);
        assert!(!output.status.success());
        let err = String::from_utf8_lossy(&output.stderr);
        assert!(err.contains("bad.tg"), "{err}");
        assert!(err.contains("bad.tg:2:1: parse error:"), "{err}");
        assert!(err.contains("fix the syntax error"), "{err}");
        assert!(err.contains("file left unchanged"), "{err}");
        assert!(err.contains(&format!(
            "{count} file(s) would be reformatted, 1 file(s) skipped"
        )));
    }
    assert_eq!(fs::read_to_string(root.join("main.tg")).unwrap(), raw);
    assert!(!run(root, &["fmt", "."]).status.success());
    assert_eq!(fs::read_to_string(root.join("bad.tg")).unwrap(), broken);
}

#[test]
fn formatting_reports_unsafe_comment_location_without_writing() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let source = "\nconst x = 1 /* middle */ + 2\n";
    put(root, "comment.tg", source);
    for args in [vec!["fmt", "--check", "."], vec!["fmt", "."]] {
        let output = run(root, &args);
        assert!(!output.status.success());
        let err = String::from_utf8_lossy(&output.stderr);
        assert!(
            err.contains("comment.tg:2:13: unsafe comment change:"),
            "{err}"
        );
        assert!(!err.contains("parse error"), "{err}");
        assert!(err.contains("move the comment to its own line"), "{err}");
        assert_eq!(fs::read_to_string(root.join("comment.tg")).unwrap(), source);
    }
}

#[test]
fn formatting_private_storage_r1_control_preserves_check_and_idempotence() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let source = "#[class]\nexport struct Counter { private values: Array<number> = [] }\nimpl Counter { export fn size(self): number { self.values.length } }\n";
    put(root, "private.tg", source);
    success(root, &["check", "private.tg"]);
    assert!(
        !run(root, &["fmt", "--check", "private.tg"])
            .status
            .success()
    );
    assert_eq!(fs::read_to_string(root.join("private.tg")).unwrap(), source);
    success(root, &["fmt", "private.tg"]);
    let formatted = fs::read_to_string(root.join("private.tg")).unwrap();
    assert!(
        formatted.contains("private values: Array<number> = []"),
        "{formatted}"
    );
    success(root, &["check", "private.tg"]);
    success(root, &["fmt", "--check", "private.tg"]);
    success(root, &["fmt", "private.tg"]);
    assert_eq!(
        fs::read_to_string(root.join("private.tg")).unwrap(),
        formatted
    );
}

#[test]
fn formatting_type_test_bindings_ignores_only_their_generated_offsets() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let source = "fn lead():boolean{true}\nfn classify(value:unknown):boolean{match value{is string->true,_->false}}\n";
    put(root, "patterns.tg", source);
    let check = run(root, &["fmt", "--check", "patterns.tg"]);
    assert!(!check.status.success());
    assert!(!String::from_utf8_lossy(&check.stderr).contains("unsafe program change"));
    assert_eq!(
        fs::read_to_string(root.join("patterns.tg")).unwrap(),
        source
    );
    success(root, &["fmt", "patterns.tg"]);
    let formatted = fs::read_to_string(root.join("patterns.tg")).unwrap();
    assert!(formatted.contains("is string -> true"), "{formatted}");
    success(root, &["fmt", "--check", "patterns.tg"]);
    assert_eq!(
        fs::read_to_string(root.join("patterns.tg")).unwrap(),
        formatted
    );
}

#[test]
fn formatting_overload_signatures_preserves_semicolons_and_contract_comments() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let source = "/// count contract\nexport fn choose(kind:\"count\"):number; // count\n\
                  /// label contract\nexport fn choose(kind:\"label\"):string;\n\
                  export fn choose(kind){match kind{\"count\"->1,_->\"label\"}}\n";
    put(root, "overloads.tg", source);
    let output = run(root, &["fmt", "--check", "overloads.tg"]);
    assert!(!output.status.success());
    assert!(!String::from_utf8_lossy(&output.stderr).contains("unsafe program change"));
    assert_eq!(
        fs::read_to_string(root.join("overloads.tg")).unwrap(),
        source
    );
    success(root, &["fmt", "overloads.tg"]);
    let formatted = fs::read_to_string(root.join("overloads.tg")).unwrap();
    assert!(
        formatted.contains("export fn choose(kind: \"count\"): number; // count"),
        "{formatted}"
    );
    assert!(
        formatted.contains("export fn choose(kind: \"label\"): string;"),
        "{formatted}"
    );
    assert!(formatted.contains("/// count contract"), "{formatted}");
    assert!(formatted.contains("/// label contract"), "{formatted}");
    success(root, &["fmt", "--check", "overloads.tg"]);
    assert_eq!(
        fs::read_to_string(root.join("overloads.tg")).unwrap(),
        formatted
    );
}

#[test]
fn input_errors_identify_the_path_and_suggest_a_concrete_fix() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    put(root, "notes.txt", "not a Tangi module");
    fs::create_dir(root.join("empty")).unwrap();
    for (input, message, suggestion, commands) in [
        (
            "absent.tg",
            "does not exist",
            "pass an existing .tg file",
            &["check", "fmt", "build"][..],
        ),
        (
            "notes.txt",
            "not a .tg file",
            "ending in .tg",
            &["check", "fmt", "build"][..],
        ),
        // Explicit empty builds are allowed so they can prune old output.
        (
            "empty",
            "no .tg files found",
            "directory containing Tangi sources",
            &["check", "fmt"][..],
        ),
    ] {
        for command in commands {
            let output = run(root, &[command, input]);
            assert!(!output.status.success());
            let err = String::from_utf8_lossy(&output.stderr);
            assert!(err.contains(input), "{err}");
            assert!(err.contains(message), "{err}");
            assert!(err.contains(suggestion), "{err}");
        }
    }
    put(root, "package.json", r#"{"tangi":{"source":"empty"}}"#);
    let output = run(root, &["check"]);
    assert!(!output.status.success());
    let err = String::from_utf8_lossy(&output.stderr);
    assert!(err.contains("tangi.source in package.json"), "{err}");
}

#[test]
fn invalid_settings_report_the_key_and_explicit_flags_override_it() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    put(root, "src/main.tg", SOURCE);
    for (field, invalid, flag, value) in [
        ("emit", r#""invalid""#, "--emit", "ts"),
        ("outDir", "false", "--out-dir", "generated"),
    ] {
        put(
            root,
            "package.json",
            &format!(r#"{{"tangi":{{"{field}":{invalid}}}}}"#),
        );
        let output = run(root, &["build"]);
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains(&format!("tangi.{field}")));
        success(root, &["build", flag, value]);
    }
    assert!(root.join("generated/src/main.ts").is_file());
}

#[test]
fn nested_package_commands_ignore_siblings_children_and_generated_trees() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    put(root, "package.json", "{}");
    put(root, "sibling/bad.tg", INVALID);
    put(
        root,
        "app/src/defaults_nested_case.tg",
        "test \"package defaults\" { assert true }\n",
    );
    put(root, "app/package.json", "{}");
    put(root, "app/src/main.tg", SOURCE);
    for path in [
        "app/src/child/bad.tg",
        "app/src/node_modules/bad.tg",
        "app/src/target/bad.tg",
        "app/src/.hidden/bad.tg",
    ] {
        put(root, path, INVALID);
    }
    put(root, "app/src/child/package.json", "{}");
    fs::create_dir_all(root.join("app/tools/nested")).unwrap();
    let cwd = root.join("app/tools/nested");
    success(&cwd, &["check"]);
    let tests = success(&cwd, &["test"]);
    assert!(String::from_utf8_lossy(&tests.stdout).contains("all passed"));
    success(&cwd, &["build"]);
    assert!(root.join("app/.tangi/src/main.ts").is_file());
    assert!(!cwd.join(".tangi").exists());
    assert!(!root.join("app/.tangi/src/child/bad.ts").exists());
    assert!(!root.join(".tangi").exists());
    assert!(!run(&cwd, &["check", "../../src/child"]).status.success());
}

#[test]
fn implicit_build_prunes_stale_files_but_keeps_skipped_package_ownership() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    put(root, "package.json", "{}");
    put(root, "src/main.tg", SOURCE);
    put(root, "src/stale.tg", SOURCE);
    put(root, "src/child/package.json", "{}");
    put(root, "src/child/api.tg", SOURCE);
    success(root, &["build", "src"]);
    let child = root.join(".tangi/src/child/api.ts");
    let original = fs::read(&child).unwrap();
    fs::remove_file(root.join("src/stale.tg")).unwrap();
    put(root, "src/child/api.tg", INVALID);
    success(root, &["build"]);
    assert!(!root.join(".tangi/src/stale.ts").exists());
    assert_eq!(fs::read(&child).unwrap(), original);
    assert!(root.join(".tangi/src/child/api.d.tg.ts").is_file());
    // The child's next explicit build must still own its files.
    put(root, "src/child/api.tg", &SOURCE.replace('1', "2"));
    success(root, &["build", "src/child"]);
    assert_ne!(fs::read(&child).unwrap(), original);
    success(root, &["build"]);
    assert!(child.is_file());
}

#[test]
fn nested_js_build_resolves_transitive_imports_beside_their_source() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    put(
        root,
        "package.json",
        r#"{"type":"module","tangi":{"emit":"js"}}"#,
    );
    put(
        root,
        "src/main.tg",
        "import { answer } from \"../lib/api\"\nexport fn run(): number { answer() }\n",
    );
    put(
        root,
        "lib/api.tg",
        "import { value } from \"./value\"\nexport fn answer(): number { value() }\n",
    );
    put(root, "lib/value.tg", SOURCE);
    let cwd = root.join("tools/nested");
    fs::create_dir_all(&cwd).unwrap();
    success(&cwd, &["build", "--root-dir", "."]);
    let result = Command::new("node")
        .current_dir(root)
        .args([
            "--input-type=module",
            "-e",
            "import { run } from './.tangi/src/main.js'; console.log(run())",
        ])
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    assert_eq!(result.stdout, b"1\n");
}

#[test]
fn package_settings_override_tsconfig_and_cli_overrides_package_settings() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    put(
        root,
        "package.json",
        r#"{"tangi":{"source":"lib","outDir":"generated","emit":"js"}}"#,
    );
    put(
        root,
        "tsconfig.json",
        r#"{"compilerOptions":{"rootDir":"tsroot","outDir":"ts-output"}}"#,
    );
    put(root, "lib/main.tg", SOURCE);
    put(root, "tsroot/bad.tg", INVALID);
    put(root, "src/bad.tg", INVALID);
    put(root, "tools/manual.tg", SOURCE);
    let cwd = root.join("tools");
    success(&cwd, &["check"]);
    success(&cwd, &["build"]);
    for name in ["main.js", "main.d.ts", "main.js.map"] {
        assert!(root.join("generated").join(name).is_file(), "{name}");
    }
    assert!(!root.join("generated/main.ts").exists());
    assert!(!root.join("ts-output").exists());
    success(
        &cwd,
        &[
            "build",
            "manual.tg",
            "--emit",
            "ts",
            "--out-dir",
            "explicit",
        ],
    );
    assert!(cwd.join("explicit/manual.ts").is_file());
    assert!(!cwd.join("explicit/manual.js").exists());
    success(&cwd, &["check", "manual.tg"]);
    success(&cwd, &["test", "manual.tg"]);
}

#[test]
fn root_dir_then_src_then_package_root_supply_implicit_sources() {
    for (config, source) in [
        (
            Some(r#"{"compilerOptions":{"rootDir":"code","outDir":"ignored"}}"#),
            "code/main.tg",
        ),
        (None, "src/main.tg"),
        (None, "main.tg"),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        // A legacy package entry is not project configuration.
        put(root, "package.json", r#"{"tangi":"missing-entry.tg"}"#);
        if let Some(config) = config {
            put(root, "tsconfig.json", config);
            put(root, "src/bad.tg", INVALID);
        }
        put(root, source, SOURCE);
        fs::create_dir_all(root.join("tools/nested")).unwrap();
        success(&root.join("tools/nested"), &["build"]);
        assert!(
            root.join(".tangi")
                .join(source)
                .with_extension("ts")
                .is_file()
        );
        assert!(!root.join("ignored").exists());
    }
}

#[test]
fn warnings_are_visible_without_failing_the_command() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    put(root, "package.json", "{}");
    put(
        root,
        "src/main.tg",
        "const unused = 42\ntest \"ok\" { assert true }\n",
    );
    for command in ["check", "check", "doctor", "build", "test"] {
        let output = success(root, &[command]);
        let err = String::from_utf8_lossy(&output.stderr);
        assert_eq!(
            err.matches("unused variable").count(),
            1,
            "{command}: {err}"
        );
    }
    put(
        root,
        "src/main.tg",
        "const unused = 42\ntest \"bad\" { assert missing }\n",
    );
    for command in ["check", "doctor", "build", "test"] {
        let output = run(root, &[command]);
        assert!(!output.status.success(), "{command}");
        let err = String::from_utf8_lossy(&output.stderr);
        assert!(
            err.contains("missing") && err.contains("unused variable"),
            "{command}: {err}"
        );
    }
}

#[test]
fn tsconfig_is_boundary_without_a_package_and_flat_directory_needs_no_config() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    put(
        root,
        "project/tsconfig.json",
        r#"{"compilerOptions":{"rootDir":"code"}}"#,
    );
    put(root, "project/code/main.tg", SOURCE);
    put(root, "outside.tg", INVALID);
    fs::create_dir_all(root.join("project/tools/nested")).unwrap();
    success(&root.join("project/tools/nested"), &["build"]);
    assert!(root.join("project/.tangi/code/main.ts").is_file());
    let flat = tempfile::tempdir().unwrap();
    put(flat.path(), "main.tg", SOURCE);
    success(flat.path(), &["check"]);
    success(flat.path(), &["test"]);
    success(flat.path(), &["build"]);
    assert!(flat.path().join(".tangi/main.ts").is_file());
}

#[test]
fn invalid_package_setting_paths_fail_without_writing_outputs() {
    for (field, value) in [
        ("source", "../outside"),
        ("source", "/tmp/tangi-outside"),
        ("outDir", "../outside"),
        ("outDir", "/tmp/tangi-outside"),
        ("outDir", "."),
        ("outDir", "src/.."),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        put(
            root,
            "package.json",
            &format!(r#"{{"tangi":{{"{field}":"{value}"}}}}"#),
        );
        put(root, "src/main.tg", SOURCE);
        let output = run(root, &["build"]);
        assert!(!output.status.success(), "{field}={value}: {output:?}");
        assert!(!root.join(".tangi").exists());
        assert!(!root.join("src/main.ts").exists());
    }
}

#[test]
fn default_check_failure_recovers_and_default_js_build_replaces_output() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    put(
        root,
        "package.json",
        r#"{"tangi":{"emit":"js","outDir":"dist"}}"#,
    );
    put(root, "src/main.tg", INVALID);
    assert!(!run(root, &["check"]).status.success());
    assert!(!run(root, &["build"]).status.success());
    assert!(!root.join("dist/main.js").exists());
    put(root, "src/main.tg", SOURCE);
    success(root, &["check"]);
    success(root, &["build"]);
    assert!(root.join("dist/main.js").is_file());
    assert!(root.join("dist/main.d.ts").is_file());
}

#[test]
fn shared_tsconfig_does_not_redirect_member_or_cross_nested_boundaries() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    put(
        root,
        "tsconfig.json",
        r#"{"compilerOptions":{"rootDir":"workspace-src"}}"#,
    );
    put(root, "member/package.json", "{}");
    put(root, "member/src/main.tg", SOURCE);
    put(root, "member/child/package.json", "{}");
    put(root, "member/child/src/main.tg", SOURCE);
    let member = root.join("member");
    success(&member, &["check"]);
    for key in ["source", "outDir"] {
        put(
            &member,
            "package.json",
            &format!(r#"{{"tangi":{{"{key}":"child/src"}}}}"#),
        );
        let failed = run(&member, &["build"]);
        assert!(!failed.status.success());
        assert!(String::from_utf8_lossy(&failed.stderr).contains("package boundary"));
    }
    assert!(!member.join("child/src/src/main.ts").exists());
}

#[test]
fn single_file_protocols_still_require_a_file() {
    let tmp = tempfile::tempdir().unwrap();
    put(tmp.path(), "src/main.tg", SOURCE);
    for flag in ["--emit-stdout", "--module-json"] {
        let output = run(tmp.path(), &["build", flag]);
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
    }
    assert!(!tmp.path().join(".tangi").exists());
}

#[test]
fn js_single_file_strips_its_parent_and_explicit_roots_apply_to_both_emit_modes() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    put(root, "package.json", "{}");
    put(root, "src/nested/main.tg", SOURCE);
    for (emit, extension) in [("js", "js"), ("ts", "ts")] {
        success(
            root,
            &[
                "build",
                "src/nested/main.tg",
                "--emit",
                emit,
                "--out-dir",
                emit,
            ],
        );
        let default_path = if emit == "js" {
            "main.js"
        } else {
            "src/nested/main.ts"
        };
        assert!(root.join(emit).join(default_path).is_file());
        success(
            root,
            &[
                "build",
                "src/nested/main.tg",
                "--emit",
                emit,
                "--root-dir",
                "src",
                "--out-dir",
                "rooted",
            ],
        );
        assert!(
            root.join(format!("rooted/nested/main.{extension}"))
                .is_file()
        );
        success(
            root,
            &[
                "build",
                "src",
                "--emit",
                emit,
                "--root-dir",
                ".",
                "--out-dir",
                "legacy",
            ],
        );
        assert!(
            root.join(format!("legacy/src/nested/main.{extension}"))
                .is_file()
        );
    }
}

#[test]
fn explicit_root_is_relative_to_invocation_not_the_nearest_package() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    put(root, "package.json", "{}");
    put(root, "tools/src/main.tg", SOURCE);
    success(
        &root.join("tools"),
        &[
            "build",
            "src",
            "--emit",
            "js",
            "--root-dir",
            ".",
            "--out-dir",
            "dist",
        ],
    );
    assert!(root.join("tools/dist/src/main.js").is_file());
    assert!(!root.join("dist").exists());
}

#[test]
fn single_file_js_build_keeps_type_only_declaration_dependencies() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    put(root, "package.json", "{}");
    put(root, "types.tg", "export struct Shape { width: number }\n");
    put(
        root,
        "main.tg",
        "import { Shape } from \"./types\"\nexport fn identity(value: Shape): Shape { value }\n",
    );
    success(
        root,
        &["build", "main.tg", "--emit", "js", "--out-dir", "dist"],
    );
    let types = fs::read_to_string(root.join("dist/types.d.ts")).unwrap();
    assert!(types.contains("width"), "{types}");
    let main = fs::read_to_string(root.join("dist/main.d.ts")).unwrap();
    assert!(main.contains("./types.js"), "{main}");
}

#[test]
fn cached_js_build_follows_dependency_edits_and_rechecks_ambiguity() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    put(root, "package.json", "{}");
    put(root, "src/api.tg", SOURCE);
    put(
        root,
        "src/main.tg",
        "import { value } from \"./api\"\nexport fn run(): number { value() }\n",
    );
    let args = ["build", "src", "--emit", "js", "--out-dir", "dist"];
    success(root, &args);
    assert!(root.join(".tangi/cache").is_dir());
    success(root, &args);
    put(root, "src/api.tg", &SOURCE.replace('1', "42"));
    success(root, &args);
    let output = fs::read_to_string(root.join("dist/api.js")).unwrap();
    assert!(output.contains("42"));
    put(root, "src/api.ts", "export const value = () => 10;");
    assert!(!run(root, &args).status.success());
    assert_eq!(
        fs::read_to_string(root.join("dist/api.js")).unwrap(),
        output
    );
}

#[test]
fn js_transitive_graph_escape_preserves_output_and_recovers_with_a_wider_root() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    put(root, "package.json", "{}");
    put(
        root,
        "src/main.tg",
        "import { value } from \"./api\"\nexport fn run(): number { value() }\n",
    );
    put(root, "src/api.tg", SOURCE);
    success(root, &["build", "src", "--emit", "js", "--out-dir", "dist"]);
    let before = fs::read(root.join("dist/main.js")).unwrap();
    put(
        root,
        "src/api.tg",
        "import { value } from \"../shared/value\"\nexport fn value_again(): number { value() }\n",
    );
    put(
        root,
        "src/main.tg",
        "import { value_again } from \"./api\"\nexport fn run(): number { value_again() }\n",
    );
    put(root, "shared/value.tg", SOURCE);
    let failed = run(root, &["build", "src", "--emit", "js", "--out-dir", "dist"]);
    assert!(!failed.status.success(), "{failed:?}");
    assert_eq!(fs::read(root.join("dist/main.js")).unwrap(), before);
    assert!(!root.join("dist/shared/value.js").exists());
    success(
        root,
        &[
            "build",
            "src",
            "--emit",
            "js",
            "--root-dir",
            ".",
            "--out-dir",
            "dist",
        ],
    );
    assert!(root.join("dist/src/main.js").is_file());
    assert!(root.join("dist/shared/value.js").is_file());
}

#[test]
fn root_override_rejects_sources_outside_it_without_publishing() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    put(root, "package.json", "{}");
    put(root, "src/main.tg", SOURCE);
    put(root, "other/keep.tg", SOURCE);
    for emit in ["js", "ts"] {
        let failed = run(
            root,
            &[
                "build",
                "src",
                "--emit",
                emit,
                "--root-dir",
                "other",
                "--out-dir",
                "dist",
            ],
        );
        assert!(!failed.status.success(), "{failed:?}");
        assert!(!root.join("dist").exists());
    }
}
