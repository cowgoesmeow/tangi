use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

const SOURCE: &str = "export struct Todo {\n    id: string,\n}\n";
const EDITED: &str = "export struct Todo {\n    done: boolean,\n}\n";

struct Watch {
    child: Child,
    stderr: tempfile::NamedTempFile,
    lines: Receiver<String>,
}

impl Watch {
    fn start(root: &Path, scope: &str, output: &str) -> Self {
        Self::with_args(root, &["watch", scope, "--out-dir", output])
    }

    fn with_args(root: &Path, args: &[&str]) -> Self {
        let watch = Self::start_with_diagnostics(root, args);
        watch.stderr.as_file().set_len(0).unwrap();
        watch
    }

    fn start_with_diagnostics(root: &Path, args: &[&str]) -> Self {
        let stderr = tempfile::NamedTempFile::new().unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_tangi"))
            .current_dir(root)
            .args(args)
            .stdout(Stdio::piped())
            .stderr(
                std::fs::OpenOptions::new()
                    .append(true)
                    .open(stderr.path())
                    .unwrap(),
            )
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                if tx.send(line.unwrap()).is_err() {
                    break;
                }
            }
        });
        let watch = Self {
            child,
            lines,
            stderr,
        };
        watch.until("watching ");
        watch
    }

    fn until(&self, marker: &str) {
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        let mut observed = Vec::new();
        loop {
            let line = self
                .lines
                .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
                .unwrap_or_else(|error| {
                    panic!(
                        "watch did not reach {marker:?}: {error}; stdout: {observed:?}; stderr: {}",
                        std::fs::read_to_string(self.stderr.path()).unwrap()
                    )
                });
            if line.contains(marker) {
                return;
            }
            observed.push(line);
        }
    }

    fn rebuilt(&self) {
        self.until("watch build complete");
    }

    fn same_diagnostics(&self, root: &Path, args: &[&str]) {
        let clean = Command::new(env!("CARGO_BIN_EXE_tangi"))
            .current_dir(root)
            .args(args)
            .output()
            .unwrap();
        assert!(!clean.status.success());
        let diagnostics = |bytes: &[u8]| {
            String::from_utf8_lossy(bytes)
                .lines()
                // Compiler summaries differ between CLI and watch. Keep every
                // actual diagnostic, including later packages in the batch.
                .filter(|line| !line.starts_with("Error:") && !line.starts_with("  error"))
                .collect::<Vec<_>>()
                .join("\n")
        };
        let expected = diagnostics(&clean.stderr);
        assert!(expected.contains("Error:"), "{expected}");
        assert_eq!(
            diagnostics(&std::fs::read(self.stderr.path()).unwrap()),
            expected
        );
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn check_and_test_watch_share_existing_hosts_and_recover_independently() {
    use std::fs;
    for host in ["node", "bun"] {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        fs::create_dir(root.join("src")).unwrap();
        fs::create_dir(root.join("tests")).unwrap();
        fs::write(root.join("package.json"), r#"{"type":"module"}"#).unwrap();
        let source = root.join("src/value.tg");
        let good = "export fn value(): number { 1 }\n";
        fs::write(&source, good).unwrap();
        fs::write(
            root.join("tests/value.tg"),
            "import { value } from \"../src/value\"\ntest \"value\" { assert value() == 1 }\n",
        )
        .unwrap();
        let started = std::time::Instant::now();
        let check = Watch::with_args(root, &["check", "--watch"]);
        let tests = Watch::with_args(root, &["test", "--watch", "--host", host]);
        let startup = started.elapsed();
        let edits = std::time::Instant::now();
        fs::write(&source, "export fn value(): number { \"invalid\" }\n").unwrap();
        check.until("watch check failed");
        tests.until("watch test failed");
        fs::write(&source, good).unwrap();
        check.until("watch check complete");
        tests.until("watch test complete");
        fs::write(&source, "export fn value(): number { 2 }\n").unwrap();
        check.until("watch check complete");
        tests.until("watch test failed");
        fs::write(&source, good).unwrap();
        check.until("watch check complete");
        tests.until("watch test complete");
        eprintln!(
            "{host}: separate check/test watchers startup {startup:?}; four paired error/recovery edits {:?}",
            edits.elapsed()
        );
    }
}

#[test]
fn commonjs_static_requests_and_declaration_only_edges_invalidate_watch() {
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("package.json"), r#"{"type":"module"}"#).unwrap();
    fs::write(
        root.join("src/main.tg"),
        "import { compute } from \"./loader.cjs\"\nexport fn answer(): number { compute(21) }\n",
    )
    .unwrap();
    fs::write(root.join("src/loader.cjs"), "exports.compute = n => n + module.require('./member.cjs').value + require(`./template.cjs`).value;\n").unwrap();
    fs::write(root.join("src/loader.d.cts"), "import type { Input } from './options.cjs';\nexport declare function compute(n: Input): number;\n").unwrap();
    let options = root.join("src/options.d.cts");
    fs::write(&options, "export type Input = number;\n").unwrap();
    fs::write(root.join("src/member.cjs"), "exports.value = 1;\n").unwrap();
    fs::write(root.join("src/template.cjs"), "exports.value = 2;\n").unwrap();
    let watch = Watch::with_args(
        root,
        &[
            "watch",
            "src",
            "--emit",
            "js",
            "--dependencies",
            "emit",
            "--out-dir",
            "dist",
        ],
    );
    assert!(root.join("dist/options.d.cts").is_file());
    assert!(!root.join("dist/options.cjs").exists());
    for (file, value, expected) in [("member.cjs", 10, "33"), ("template.cjs", 20, "51")] {
        fs::write(
            root.join("src").join(file),
            format!("exports.value = {value};\n"),
        )
        .unwrap();
        watch.rebuilt();
        let run = Command::new("node")
            .current_dir(root)
            .args([
                "--input-type=module",
                "-e",
                "import { answer } from './dist/main.js'; console.log(answer());",
            ])
            .output()
            .unwrap();
        assert!(run.status.success(), "{run:?}");
        assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), expected);
    }
    fs::write(&options, "export type Input = string;\n").unwrap();
    watch.until("watch build failed");
    fs::write(&options, "export type Input = number;\n").unwrap();
    watch.rebuilt();
    assert_eq!(
        fs::read_to_string(root.join("dist/options.d.cts")).unwrap(),
        "export type Input = number;\n"
    );
}

#[test]
fn commonjs_nested_runtime_and_companion_edits_invalidate_watch() {
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("src/native/nested")).unwrap();
    fs::create_dir_all(root.join("src/app")).unwrap();
    fs::write(root.join("package.json"), r#"{"type":"module"}"#).unwrap();
    fs::write(
        root.join("src/app/main.tg"),
        "import { twice } from \"../native/index.cjs\"\nexport fn answer(): number { twice(21) }\n",
    )
    .unwrap();
    fs::write(root.join("src/native/index.cjs"), "try { require('./probe.wasi.cjs'); } catch {}\nexports.twice = n => n * require('./nested/factor.cjs').factor;\nif (false) require(process.env.BINDING);\n").unwrap();
    fs::write(
        root.join("src/native/index.d.cts"),
        "export declare function twice(n: number): number;\n",
    )
    .unwrap();
    let factor = root.join("src/native/nested/factor.cjs");
    fs::write(&factor, "exports.factor = 2;\n").unwrap();
    let watch = Watch::with_args(
        root,
        &[
            "watch",
            "src",
            "--emit",
            "js",
            "--dependencies",
            "emit",
            "--out-dir",
            "dist",
        ],
    );
    assert!(root.join("dist/native/index.d.cts").is_file());
    fs::write(&factor, "exports.factor = 3;\n").unwrap();
    watch.rebuilt();
    let run = Command::new("node")
        .current_dir(root)
        .args([
            "--input-type=module",
            "-e",
            "import { answer } from './dist/app/main.js'; console.log(answer());",
        ])
        .output()
        .unwrap();
    assert!(run.status.success(), "{run:?}");
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "63");
    fs::write(
        root.join("src/native/index.d.cts"),
        "export declare function twice(n: string): number;\n",
    )
    .unwrap();
    watch.until("watch build failed");
    fs::write(
        root.join("src/native/index.d.cts"),
        "export declare function twice(n: number): number;\n",
    )
    .unwrap();
    watch.rebuilt();
    assert_eq!(
        fs::read_to_string(root.join("dist/native/nested/factor.cjs")).unwrap(),
        "exports.factor = 3;\n"
    );
    let optional = root.join("src/native/probe.wasi.cjs");
    fs::write(&optional, "exports.available = true;\n").unwrap();
    watch.rebuilt();
    assert_eq!(
        fs::read_to_string(root.join("dist/native/probe.wasi.cjs")).unwrap(),
        "exports.available = true;\n"
    );
    fs::remove_file(optional).unwrap();
    watch.rebuilt();
    assert!(!root.join("dist/native/probe.wasi.cjs").exists());
}

// Inline map paths are relative to each output file. Compare their resolved
// source URLs and every other field, including mappings and embedded content.
fn emitted_file(path: &Path) -> Option<(String, Option<serde_json::Value>)> {
    let source = match std::fs::read_to_string(path) {
        Ok(source) => source,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(error) => panic!("{}: {error}", path.display()),
    };
    let Some((code, trailer)) = source.rsplit_once("//# sourceMappingURL=data:application/json;")
    else {
        return Some((source, None));
    };
    let (encoding, bytes) = trailer.trim_end().split_once("base64,").unwrap();
    let decoded = base64_simd::STANDARD.decode_to_vec(bytes).unwrap();
    let mut map: serde_json::Value = serde_json::from_slice(&decoded).unwrap();
    let base = url::Url::from_file_path(path).unwrap();
    for name in map["sources"].as_array_mut().unwrap() {
        *name = base
            .join(name.as_str().unwrap())
            .unwrap()
            .to_string()
            .into();
    }
    Some((format!("{code}{encoding}"), Some(map)))
}

fn assert_clean(root: &Path, scope: &str, output: &str, names: &[&str]) {
    let clean = tempfile::tempdir().unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root)
        .args(["build", scope, "--out-dir"])
        .arg(clean.path())
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    for name in names {
        assert_eq!(
            emitted_file(&root.join(output).join(name)),
            emitted_file(&clean.path().join(name)),
            "{name}"
        );
    }
}

#[cfg(unix)]
#[test]
fn linked_source_edits_deletion_and_recovery_match_clean_builds() {
    use std::fs;
    let tmp = tempfile::tempdir().unwrap();
    let app = tmp.path().join("app");
    let lib = tmp.path().join("lib");
    fs::create_dir_all(app.join("node_modules")).unwrap();
    fs::create_dir_all(lib.join("src")).unwrap();
    std::os::unix::fs::symlink(&lib, app.join("node_modules/shared")).unwrap();
    fs::write(
        lib.join("package.json"),
        r#"{"exports":{"tangi":"./src/index.tg"}}"#,
    )
    .unwrap();
    let source = lib.join("src/index.tg");
    let valid = "export fn value(): number { 42 }";
    fs::write(&source, r#"export fn value(): string { "no" }"#).unwrap();
    fs::write(
        app.join("main.tg"),
        "import { value } from \"shared\"\nexport fn answer(): number { value() }\n",
    )
    .unwrap();
    let watch = Watch::start(&app, "main.tg", ".tangi");
    assert!(!app.join(".tangi/main.ts").exists());
    fs::write(&source, valid).unwrap();
    watch.rebuilt();
    fs::write(&source, "export fn value(): string { \"no\" }").unwrap();
    watch.until("watch build failed");
    fs::remove_file(&source).unwrap();
    watch.until("watch build failed");
    fs::write(&source, valid).unwrap();
    watch.rebuilt();
    fs::remove_dir_all(lib.join("src")).unwrap();
    watch.until("watch build failed");
    fs::create_dir(lib.join("src")).unwrap();
    fs::write(&source, valid).unwrap();
    watch.rebuilt();
    // Recovery alone might come from the parent directory's creation event.
    fs::write(&source, r#"export fn value(): string { "no" }"#).unwrap();
    watch.until("watch build failed");
    fs::write(&source, valid).unwrap();
    watch.rebuilt();
    assert_clean(&app, "main.tg", ".tangi", &["main.ts", "main.d.tg.ts"]);
}

#[test]
fn semantic_dependency_failures_keep_the_last_build_in_both_modes() {
    use std::{collections::BTreeMap, fs};

    let cases: BTreeMap<String, String> =
        serde_json::from_str(include_str!("fixtures/semantic_edits.json")).unwrap();
    for mode in ["ts", "js"] {
        let project = tempfile::tempdir().unwrap();
        let root = project.path();
        fs::write(root.join("package.json"), r#"{"type":"module"}"#).unwrap();
        let src = root.join("src");
        fs::create_dir(&src).unwrap();
        let dep = src.join("dep.tg");
        fs::write(&dep, "export fn value(): boolean { true }\n").unwrap();
        for (name, body) in &cases {
            fs::write(
                src.join(format!("{name}.tg")),
                format!("import {{ value }} from \"./dep\"\n{body}\n"),
            )
            .unwrap();
        }
        let args = ["build", "src", "--emit", mode, "--out-dir", "clean"];
        let watch = Watch::with_args(root, &["watch", "src", "--emit", mode, "--out-dir", "dist"]);
        let snapshot = |out: &str| {
            let mut files = BTreeMap::new();
            let dir = root.join(out);
            let (base, extensions): (_, &[&str]) = if mode == "ts" {
                (dir.join("src"), &["ts", "d.tg.ts"])
            } else {
                (dir, &["js", "d.ts", "js.map"])
            };
            for name in cases.keys().map(String::as_str).chain(["dep"]) {
                for ext in extensions {
                    let file = format!("{name}.{ext}");
                    // Sibling output directories keep map paths identical.
                    let contents = fs::read(base.join(&file)).unwrap();
                    files.insert(file, contents);
                }
            }
            files
        };
        let before = snapshot("dist");
        fs::write(&dep, "export fn value(): number { 1 }\n").unwrap();
        watch.until("watch build failed");
        watch.same_diagnostics(root, &args);
        assert_eq!(snapshot("dist"), before);
        fs::write(&dep, "export fn value(): boolean { false }\n").unwrap();
        watch.rebuilt();
        let clean = Command::new(env!("CARGO_BIN_EXE_tangi"))
            .current_dir(root)
            .args(args)
            .output()
            .unwrap();
        assert!(clean.status.success(), "{clean:?}");
        let repaired = snapshot("dist");
        assert_ne!(before, repaired);
        assert_eq!(repaired, snapshot("clean"));
    }
}

#[test]
fn actual_notify_edits_creation_and_deletion_match_clean_builds() {
    for output in [".tangi", "generated", "."] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("package.json"), "{}").unwrap();
        std::fs::create_dir(root.join("src")).unwrap();
        std::fs::write(root.join("src/todo.tg"), SOURCE).unwrap();
        let watch = Watch::start(root, "src", output);
        std::fs::write(root.join("src/todo.tg"), EDITED).unwrap();
        watch.rebuilt();
        assert_clean(root, "src", output, &["src/todo.ts", "src/todo.d.tg.ts"]);
        std::fs::write(root.join("src/added.tg"), SOURCE).unwrap();
        watch.rebuilt();
        assert_clean(root, "src", output, &["src/added.ts", "src/todo.ts"]);
        std::fs::remove_file(root.join("src/todo.tg")).unwrap();
        watch.rebuilt();
        assert_clean(
            root,
            "src",
            output,
            &["src/todo.ts", "src/todo.d.tg.ts", "src/added.ts"],
        );
    }
}

#[test]
fn single_file_watch_rebuilds_for_project_inputs_and_publishes_deletion() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(root.join("package.json"), "{}").unwrap();
    std::fs::write(root.join("main.tg"), SOURCE).unwrap();
    let watch = Watch::start(root, "main.tg", ".tangi");
    for (name, contents) in [
        ("dependency.tg", SOURCE),
        ("local.ts", "export type Local = string;"),
        ("local.d.ts", "export declare const local: string;"),
        ("base.json", "{}"),
        ("tsconfig.json", "{}"),
        ("package.json", "{\"private\":true}"),
        ("bun.lock", "{}"),
    ] {
        std::fs::write(root.join(name), contents).unwrap();
        watch.rebuilt();
        assert_clean(root, "main.tg", ".tangi", &["main.ts", "main.d.tg.ts"]);
    }
    std::fs::remove_file(root.join("main.tg")).unwrap();
    watch.rebuilt();
    assert!(!root.join(".tangi/main.ts").exists());
    assert!(!root.join(".tangi/main.d.tg.ts").exists());
}

#[test]
fn a_save_rebuilds_while_unrelated_writes_continue() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(root.join("package.json"), "{}").unwrap();
    std::fs::write(root.join("main.tg"), SOURCE).unwrap();
    let watch = Watch::start(root, "main.tg", ".tangi");
    std::fs::write(root.join("next.tmp"), EDITED).unwrap();
    std::fs::rename(root.join("next.tmp"), root.join("main.tg")).unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        std::fs::write(root.join("activity.log"), "busy").unwrap();
        match watch.lines.recv_timeout(Duration::from_millis(4)) {
            Ok(line) if line.contains("watch build complete") => break,
            Err(mpsc::RecvTimeoutError::Disconnected) => panic!("watch exited"),
            _ => assert!(std::time::Instant::now() < deadline, "save starved"),
        }
    }
    assert_clean(root, "main.tg", ".tangi", &["main.ts", "main.d.tg.ts"]);
}

#[test]
fn generated_outputs_and_transient_probes_do_not_trigger_rebuilds() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(root.join("package.json"), "{}").unwrap();
    std::fs::write(root.join("main.tg"), SOURCE).unwrap();
    let watch = Watch::start(root, "main.tg", ".");
    std::fs::write(root.join("main.ts"), "// generated output touched").unwrap();
    std::fs::create_dir_all(root.join(".tangi/cache")).unwrap();
    std::fs::write(root.join(".tangi/cache/probe.ts"), "export {};").unwrap();
    std::fs::write(root.join(".tangi-foreign.ts"), "export {};").unwrap();
    assert!(matches!(
        watch.lines.recv_timeout(Duration::from_millis(250)),
        Err(mpsc::RecvTimeoutError::Timeout)
    ));
}

#[test]
fn dependency_outside_single_file_scope_updates_consumer_declarations() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(root.join("package.json"), "{}").unwrap();
    std::fs::write(
        root.join("dependency.tg"),
        "export fn value(): number { 1 }\n",
    )
    .unwrap();
    std::fs::write(
        root.join("main.tg"),
        "import { value } from \"./dependency\"\nexport fn run(): number { value() }\n",
    )
    .unwrap();
    let watch = Watch::start(root, "main.tg", ".tangi");
    let before = std::fs::read(root.join(".tangi/main.d.tg.ts")).unwrap();
    // The emitter requires annotations for stable public return types. The
    // consumer now requires a string, but its dependency still returns a number.
    std::fs::write(
        root.join("main.tg"),
        "import { value } from \"./dependency\"\nexport fn run(): string { value() }\n",
    )
    .unwrap();
    watch.until("watch build failed");
    let clean = tempfile::tempdir().unwrap();
    let failed = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root)
        .args(["build", "main.tg", "--out-dir"])
        .arg(clean.path())
        .output()
        .unwrap();
    assert!(!failed.status.success());
    assert_eq!(
        before,
        std::fs::read(root.join(".tangi/main.d.tg.ts")).unwrap()
    );
    // Fix only the dependency. The recovered build must publish the new API.
    std::fs::write(
        root.join("dependency.tg"),
        "export fn value(): string { \"changed\" }\n",
    )
    .unwrap();
    watch.rebuilt();
    assert_ne!(
        before,
        std::fs::read(root.join(".tangi/main.d.tg.ts")).unwrap()
    );
    assert_clean(root, "main.tg", ".tangi", &["main.ts", "main.d.tg.ts"]);
}

#[test]
fn js_watch_keeps_the_last_graph_then_replaces_maps_and_prunes() {
    use std::fs;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("package.json"), r#"{"type":"module"}"#).unwrap();
    let main = root.join("src/main.tg");
    let other = root.join("src/other.tg");
    fs::write(&main, "export fn run(): number { 1 }\n").unwrap();
    fs::write(&other, SOURCE).unwrap();
    let watch = Watch::with_args(root, &["watch", "src", "--emit", "js", "--out-dir", "dist"]);
    let names = [
        "main.js",
        "main.d.ts",
        "main.js.map",
        "other.js",
        "other.d.ts",
        "other.js.map",
    ];
    let snapshot = || names.map(|name| fs::read(root.join("dist").join(name)).ok());
    let before = snapshot();
    assert!(before.iter().all(Option::is_some));
    let unchanged = || {
        names
            .into_iter()
            .chain([".tangi-manifest.json"])
            .map(|name| {
                let path = root.join("dist").join(name);
                (
                    fs::read(&path).unwrap(),
                    fs::metadata(path).unwrap().modified().unwrap(),
                )
            })
            .collect::<Vec<_>>()
    };
    let last_good = unchanged();
    assert_eq!(run_javascript(root, "./dist/main.js"), "1");
    fs::write(&main, "export fn run(): number { \"no\" }\n").unwrap();
    watch.until("watch build failed");
    watch.same_diagnostics(
        root,
        &["build", "src", "--emit", "js", "--out-dir", "clean"],
    );
    fs::remove_file(other).unwrap();
    watch.until("watch build failed");
    assert_eq!(snapshot(), before);
    assert_eq!(unchanged(), last_good);
    assert_eq!(run_javascript(root, "./dist/main.js"), "1");
    fs::write(&main, "\nexport fn run(): string { \"updated\" }\n").unwrap();
    watch.rebuilt();
    let after = snapshot();
    for i in 0..3 {
        assert_ne!(before[i], after[i]);
        assert!(after[i + 3].is_none());
    }
    assert_eq!(run_javascript(root, "./dist/main.js"), "updated");
    let clean = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root)
        .args(["build", "src", "--emit", "js", "--out-dir", "clean"])
        .output()
        .unwrap();
    assert!(clean.status.success(), "{clean:?}");
    assert_eq!(
        after,
        names.map(|name| fs::read(root.join("clean").join(name)).ok())
    );
}

#[cfg(unix)]
#[test]
fn check_watch_tracks_external_inputs_and_recovers_without_writes() {
    use std::fs;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let app = root.join("app");
    let lib = root.join("lib");
    fs::create_dir_all(app.join("node_modules")).unwrap();
    fs::create_dir(app.join("src")).unwrap();
    fs::create_dir(&lib).unwrap();
    fs::create_dir(root.join("config")).unwrap();
    fs::write(root.join("bun.lock"), "{}").unwrap();
    fs::write(root.join("config/base.json"), "{}").unwrap();
    fs::write(
        app.join("tsconfig.json"),
        r#"{"extends":"../config/base.json"}"#,
    )
    .unwrap();
    fs::write(
        lib.join("package.json"),
        r#"{"name":"shared","exports":{"types":"./index.d.ts","import":"./index.js"}}"#,
    )
    .unwrap();
    std::os::unix::fs::symlink(&lib, app.join("node_modules/shared")).unwrap();
    let declaration = lib.join("index.d.ts");
    let valid = "export declare function value(): number;";
    fs::write(&declaration, valid).unwrap();
    fs::write(
        app.join("src/main.tg"),
        "import { value } from \"shared\"\nexport fn run(): number { value() }\n",
    )
    .unwrap();
    let watch = Watch::with_args(&app, &["check", "src", "--watch"]);
    for input in ["config/base.json", "bun.lock"] {
        fs::write(root.join(input), "{ }\n").unwrap();
        watch.until("watch check complete");
    }
    fs::write(&declaration, "export declare function value(): string;").unwrap();
    watch.until("watch check failed");
    assert!(!app.join(".tangi").exists());
    watch.same_diagnostics(&app, &["check", "src"]);
    fs::write(&declaration, valid).unwrap();
    watch.until("watch check complete");
    assert!(!app.join(".tangi").exists());
}

#[cfg(unix)]
#[test]
fn check_watch_reloads_inherited_jsonc_profiles() {
    let tmp = tempfile::tempdir().unwrap();
    let app = tmp.path().join("app");
    std::fs::create_dir_all(app.join("src")).unwrap();
    let base = tmp.path().join("profile.jsonc");
    let browser = "{ // browser globals\n \"runtime\":\"browser\", }";
    std::fs::write(&base, browser).unwrap();
    std::fs::write(app.join("tangi.jsonc"), r#"{"extends":"../profile.jsonc"}"#).unwrap();
    std::fs::write(
        app.join("src/main.tg"),
        "export fn title(): string { document.title }",
    )
    .unwrap();
    let watch = Watch::with_args(&app, &["check", "src", "--watch"]);
    std::fs::write(&base, r#"{"runtime":"es"}"#).unwrap();
    watch.until("watch check failed");
    watch.same_diagnostics(&app, &["check", "src"]);
    std::fs::write(&base, browser).unwrap();
    watch.until("watch check complete");
}

#[test]
fn selected_hidden_sources_receive_edits_in_build_and_check_watch() {
    use std::fs;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir_all(root.join(".internal/src")).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"tangi":{"source":".internal/src"}}"#,
    )
    .unwrap();
    let file = root.join(".internal/src/main.tg");
    fs::write(&file, SOURCE).unwrap();
    let build = Watch::with_args(root, &["watch"]);
    fs::write(&file, EDITED).unwrap();
    build.rebuilt();
    let output = root.join(".tangi/.internal/src/main.ts");
    assert!(fs::read_to_string(output).unwrap().contains("done"));
    drop(build);

    let check = Watch::with_args(root, &["check", ".internal/src/main.tg", "--watch"]);
    fs::write(&file, r#"export fn value(): number { "wrong" }"#).unwrap();
    check.until("watch check failed");
    fs::write(&file, SOURCE).unwrap();
    check.until("watch check complete");
}

#[test]
fn no_path_watch_uses_package_settings_and_recovers_in_its_startup_scope() {
    use std::fs;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir_all(root.join("lib/child")).unwrap();
    fs::create_dir_all(root.join("tools/nested")).unwrap();
    fs::create_dir(root.join("alternate")).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"tangi":{"source":"lib","outDir":"dist","emit":"js"}}"#,
    )
    .unwrap();
    fs::write(root.join("lib/child/package.json"), "{}").unwrap();
    let invalid = "export fn run(): number { \"wrong\" }\n";
    fs::write(root.join("lib/child/bad.tg"), invalid).unwrap();
    fs::write(root.join("alternate/bad.tg"), invalid).unwrap();
    let main = root.join("lib/main.tg");
    fs::write(&main, "export fn run(): number { 1 }\n").unwrap();
    let watch = Watch::with_args(&root.join("tools/nested"), &["watch"]);
    let names = ["main.js", "main.d.ts", "main.js.map"];
    let snapshot = || names.map(|name| fs::read(root.join("dist").join(name)).ok());
    let before = snapshot();
    assert!(before.iter().all(Option::is_some));
    assert!(!root.join("dist/child/bad.js").exists());
    fs::write(&main, invalid).unwrap();
    watch.until("watch build failed");
    assert_eq!(snapshot(), before);
    fs::write(&main, "export fn run(): string { \"recovered\" }\n").unwrap();
    watch.rebuilt();
    let recovered = snapshot();
    assert!(recovered.iter().all(Option::is_some));
    assert_ne!(before, recovered);

    // Settings select the session once; changing them must not redirect output
    // or replace the active source tree.
    fs::write(
        root.join("package.json"),
        r#"{"tangi":{"source":"alternate","outDir":"elsewhere","emit":"ts"}}"#,
    )
    .unwrap();
    watch.rebuilt();
    fs::write(&main, "export fn run(): boolean { true }\n").unwrap();
    watch.rebuilt();
    assert_ne!(snapshot(), recovered);
    assert!(!root.join("elsewhere").exists());
    assert!(!root.join("tools/nested/.tangi").exists());
}

#[test]
fn no_path_check_watch_resolves_package_root_and_recovers_without_emitting() {
    use std::fs;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir_all(root.join("app/src/child")).unwrap();
    fs::create_dir_all(root.join("app/tools/nested")).unwrap();
    fs::create_dir_all(root.join("sibling")).unwrap();
    fs::write(root.join("package.json"), "{}").unwrap();
    fs::write(root.join("app/package.json"), "{}").unwrap();
    fs::write(root.join("app/src/child/package.json"), "{}").unwrap();
    let invalid = "export fn run(): number { \"wrong\" }\n";
    fs::write(root.join("sibling/bad.tg"), invalid).unwrap();
    fs::write(root.join("app/src/child/bad.tg"), invalid).unwrap();
    let main = root.join("app/src/main.tg");
    fs::write(&main, SOURCE).unwrap();
    let watch = Watch::with_args(&root.join("app/tools/nested"), &["check", "--watch"]);
    assert!(!root.join("app/.tangi").exists());
    fs::write(&main, invalid).unwrap();
    watch.until("watch check failed");
    assert!(!root.join("app/.tangi").exists());
    fs::write(&main, EDITED).unwrap();
    watch.until("watch check complete");
    assert!(!root.join("app/.tangi").exists());
    assert!(!root.join("app/tools/nested/.tangi").exists());
}

#[test]
fn js_watch_transitive_root_escape_keeps_last_output_and_recovers() {
    use std::fs;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::create_dir(root.join("shared")).unwrap();
    fs::write(root.join("package.json"), "{}").unwrap();
    fs::write(
        root.join("src/main.tg"),
        "import { value } from \"./api\"\nexport fn run(): number { value() }\n",
    )
    .unwrap();
    let api = root.join("src/api.tg");
    let valid = "export fn value(): number { 1 }\n";
    fs::write(&api, valid).unwrap();
    fs::write(root.join("shared/value.tg"), valid).unwrap();
    let watch = Watch::with_args(root, &["watch", "src", "--emit", "js"]);
    let output = root.join(".tangi/main.js");
    let before = fs::read(&output).unwrap();
    fs::write(
        &api,
        "import { value as shared } from \"../shared/value\"\nexport fn value(): number { shared() }\n",
    )
    .unwrap();
    let clean = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root)
        .args(["build", "src", "--emit", "js", "--out-dir", "clean"])
        .output()
        .unwrap();
    assert!(
        !clean.status.success(),
        "clean unexpectedly succeeded: {}",
        String::from_utf8_lossy(&clean.stderr)
    );
    watch.until("watch build failed");
    assert_eq!(fs::read(&output).unwrap(), before);
    assert!(!root.join(".tangi/shared/value.js").exists());
    fs::write(&api, "export fn value(): number { 2 }\n").unwrap();
    watch.rebuilt();
    assert!(output.is_file());
    assert!(
        fs::read_to_string(root.join(".tangi/api.js"))
            .unwrap()
            .contains('2')
    );
}

#[test]
fn js_single_file_watch_respects_explicit_root_for_edits_and_deletion() {
    use std::fs;
    for (root_args, path) in [
        (Vec::<&str>::new(), ".tangi/main.js"),
        (vec!["--root-dir", "."], ".tangi/src/main.js"),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir(root.join("src")).unwrap();
        fs::write(root.join("package.json"), "{}").unwrap();
        let source = root.join("src/main.tg");
        fs::write(&source, "export fn value(): number { 1 }\n").unwrap();
        let mut args = vec!["watch", "src/main.tg", "--emit", "js"];
        args.extend(root_args);
        let watch = Watch::with_args(root, &args);
        let output = root.join(path);
        let before = fs::read(&output).unwrap();
        fs::write(&source, "export fn value(): number { 2 }\n").unwrap();
        watch.rebuilt();
        assert_ne!(fs::read(&output).unwrap(), before);
        fs::remove_file(source).unwrap();
        watch.rebuilt();
        assert!(!output.exists());
        assert!(!output.with_extension("d.ts").exists());
        assert!(!output.with_extension("js.map").exists());
    }
}

#[test]
fn cached_build_and_check_modules_repeat_their_warnings() {
    for args in [vec!["watch", "src"], vec!["check", "src", "--watch"]] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir(root.join("src")).unwrap();
        std::fs::write(root.join("package.json"), "{}").unwrap();
        std::fs::write(
            root.join("src/warnings.tg"),
            "const unused = 1\nexport const value = 2\n",
        )
        .unwrap();
        let other = root.join("src/other.tg");
        std::fs::write(&other, "export const other = 1\n").unwrap();
        let watch = Watch::start_with_diagnostics(root, &args);
        let initial = std::fs::read_to_string(watch.stderr.path()).unwrap();
        assert!(!initial.is_empty(), "fixture must produce a warning");
        std::fs::write(&other, "export const other = 2\n").unwrap();
        watch.until(if args[0] == "watch" {
            "watch build complete"
        } else {
            "watch check complete"
        });
        let repeated = std::fs::read_to_string(watch.stderr.path()).unwrap();
        assert!(repeated.starts_with(&initial));
        assert!(repeated[initial.len()..].contains(&initial), "{repeated}");
    }
}

#[test]
fn opt_in_helpers_survive_watch_edits_and_clean_up_after_opt_out() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir(root.join("src")).unwrap();
    std::fs::write(root.join("src/index.tg"), SOURCE).unwrap();
    let manifest =
        r#"{"type":"module","tangi":{"emit":"js","outDir":"generated","emitHelpers":true}}"#;
    std::fs::write(root.join("package.json"), manifest).unwrap();
    let watch = Watch::with_args(root, &["watch"]);
    let helper = root.join("generated/tangi-helpers.js");
    let declaration = root.join("generated/tangi-helpers.d.ts");
    assert!(helper.exists() && declaration.exists());
    let modified = std::fs::metadata(&helper).unwrap().modified().unwrap();
    std::fs::write(root.join("src/index.tg"), EDITED).unwrap();
    watch.rebuilt();
    assert_eq!(
        modified,
        std::fs::metadata(&helper).unwrap().modified().unwrap()
    );
    std::fs::write(
        root.join("package.json"),
        manifest.replace("\"emitHelpers\":true", "\"emitHelpers\":false"),
    )
    .unwrap();
    watch.rebuilt();
    assert!(!helper.exists() && !declaration.exists());
    assert!(root.join("generated/index.js").exists());
}

fn javascript_tree(root: &Path) -> std::collections::BTreeMap<std::path::PathBuf, Vec<u8>> {
    fn visit(
        base: &Path,
        directory: &Path,
        files: &mut std::collections::BTreeMap<std::path::PathBuf, Vec<u8>>,
    ) {
        for entry in std::fs::read_dir(directory).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if entry.file_type().unwrap().is_dir() {
                visit(base, &path, files);
            } else if path
                .extension()
                .is_some_and(|ext| ext == "js" || ext == "ts" || ext == "map")
            {
                files.insert(
                    path.strip_prefix(base).unwrap().to_owned(),
                    std::fs::read(path).unwrap(),
                );
            }
        }
    }
    let mut files = std::collections::BTreeMap::new();
    visit(root, root, &mut files);
    files
}

fn assert_javascript_clean(root: &Path, scope: &str, output: &str) {
    let destination = tempfile::Builder::new()
        .prefix(".clean-")
        .tempdir_in(root)
        .unwrap();
    let clean = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root)
        .args([
            "build",
            scope,
            "--root-dir",
            ".",
            "--emit",
            "js",
            "--out-dir",
        ])
        .arg(destination.path())
        .output()
        .unwrap();
    assert!(
        clean.status.success(),
        "{}",
        String::from_utf8_lossy(&clean.stderr)
    );
    assert_eq!(
        javascript_tree(&root.join(output)),
        javascript_tree(destination.path())
    );
}

fn run_javascript(root: &Path, request: &str) -> String {
    let script = format!("import {{ run }} from '{request}'; console.log(run());");
    let output = Command::new("node")
        .current_dir(root)
        .args(["--input-type=module", "-e", &script])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

#[test]
fn shared_diamond_reexport_updates_both_packages_without_unrelated_writes() {
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for package in ["a", "b", "unrelated"] {
        fs::create_dir(root.join(package)).unwrap();
        fs::write(
            root.join(package).join("package.json"),
            r#"{"type":"module"}"#,
        )
        .unwrap();
    }
    fs::write(root.join("package.json"), r#"{"type":"module"}"#).unwrap();
    let leaf = root.join("value.tg");
    fs::write(&leaf, "export fn value(): number { 1 }\n").unwrap();
    fs::write(
        root.join("bridge.tg"),
        "export { value } from \"./value\"\n",
    )
    .unwrap();
    fs::write(root.join("a/main.tg"), "import { value } from \"../value\"\nimport { value as forwarded } from \"../bridge\"\nexport fn run(): number { value() + forwarded() }\n").unwrap();
    fs::write(
        root.join("b/main.tg"),
        "import { value } from \"../bridge\"\nexport fn run(): number { value() }\n",
    )
    .unwrap();
    fs::write(
        root.join("unrelated/main.tg"),
        "export fn run(): number { 99 }\n",
    )
    .unwrap();
    let watch = Watch::with_args(
        root,
        &[
            "watch",
            ".",
            "--root-dir",
            ".",
            "--emit",
            "js",
            "--out-dir",
            "dist",
        ],
    );
    assert_javascript_clean(root, ".", "dist");
    let unrelated = ["main.js", "main.d.ts", "main.js.map"].map(|name| {
        let path = root.join("dist/unrelated").join(name);
        (
            fs::read(&path).unwrap(),
            fs::metadata(path).unwrap().modified().unwrap(),
        )
    });
    for (body, a, b) in [
        ("export fn value(): number { 2 }\n", "4", "2"),
        ("export fn value(): number { 3 }\n", "6", "3"),
    ] {
        fs::write(&leaf, body).unwrap();
        watch.rebuilt();
        assert_javascript_clean(root, ".", "dist");
        assert_eq!(run_javascript(root, "./dist/a/main.js"), a);
        assert_eq!(run_javascript(root, "./dist/b/main.js"), b);
        let current = ["main.js", "main.d.ts", "main.js.map"].map(|name| {
            let path = root.join("dist/unrelated").join(name);
            (
                fs::read(&path).unwrap(),
                fs::metadata(path).unwrap().modified().unwrap(),
            )
        });
        assert_eq!(unrelated, current);
        if a == "4" {
            let before = javascript_tree(&root.join("dist"));
            fs::write(&leaf, "export fn value(): string { \"broken\" }\n").unwrap();
            watch.until("watch build failed");
            watch.same_diagnostics(
                root,
                &[
                    "build",
                    ".",
                    "--root-dir",
                    ".",
                    "--emit",
                    "js",
                    "--out-dir",
                    "failed-clean",
                ],
            );
            assert_eq!(javascript_tree(&root.join("dist")), before);
            assert_eq!(run_javascript(root, "./dist/a/main.js"), "4");
            assert_eq!(run_javascript(root, "./dist/b/main.js"), "2");
        }
    }
}

#[test]
fn javascript_watch_replays_renames_deletions_dependencies_config_and_lockfiles() {
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("package.json"), r#"{"type":"module"}"#).unwrap();
    let main = root.join("src/main.tg");
    let original = root.join("src/value.tg");
    let renamed = root.join("src/renamed.tg");
    fs::write(
        &main,
        "import { value } from \"./value\"\nexport fn run(): number { value() }\n",
    )
    .unwrap();
    fs::write(&original, "export fn value(): number { 1 }\n").unwrap();
    let watch = Watch::with_args(
        root,
        &[
            "watch",
            "src",
            "--root-dir",
            ".",
            "--emit",
            "js",
            "--out-dir",
            "dist",
        ],
    );
    fs::rename(&original, &renamed).unwrap();
    fs::write(
        &main,
        "import { value } from \"./renamed\"\nexport fn run(): number { value() }\n",
    )
    .unwrap();
    watch.rebuilt();
    assert_javascript_clean(root, "src", "dist");
    for extension in ["js", "d.ts", "js.map"] {
        assert!(
            !root
                .join("dist/src")
                .join(format!("value.{extension}"))
                .exists()
        );
    }
    let before = javascript_tree(&root.join("dist"));
    let manifest = fs::read(root.join("dist/.tangi-manifest.json")).unwrap();
    fs::remove_file(&renamed).unwrap();
    watch.until("watch build failed");
    watch.same_diagnostics(
        root,
        &[
            "build",
            "src",
            "--root-dir",
            ".",
            "--emit",
            "js",
            "--out-dir",
            ".failed-clean",
        ],
    );
    assert_eq!(javascript_tree(&root.join("dist")), before);
    assert_eq!(
        fs::read(root.join("dist/.tangi-manifest.json")).unwrap(),
        manifest
    );
    fs::write(&renamed, "export fn value(): number { 7 }\n").unwrap();
    watch.rebuilt();
    assert_javascript_clean(root, "src", "dist");
    assert_eq!(run_javascript(root, "./dist/src/main.js"), "7");
    let snapshot = || {
        let files = javascript_tree(&root.join("dist"));
        files
            .into_iter()
            .map(|(name, bytes)| {
                let modified = fs::metadata(root.join("dist").join(&name))
                    .unwrap()
                    .modified()
                    .unwrap();
                (name, bytes, modified)
            })
            .collect::<Vec<_>>()
    };
    let recovered = snapshot();
    for (name, text) in [
        ("tangi.jsonc", r#"{"runtime":"es"}"#),
        ("bun.lock", "{}\n"),
        ("package.json", r#"{"type":"module","private":true}"#),
    ] {
        fs::write(root.join(name), text).unwrap();
        watch.rebuilt();
        assert_javascript_clean(root, "src", "dist");
        assert_eq!(snapshot(), recovered, "{name}");
        assert_eq!(run_javascript(root, "./dist/src/main.js"), "7");
    }
}

#[test]
fn explicit_watch_keeps_startup_source_destination_and_mode_until_restart() {
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for source in ["src", "implicit", "alternate"] {
        fs::create_dir(root.join(source)).unwrap();
    }
    let manifest = root.join("package.json");
    fs::write(
        &manifest,
        r#"{"type":"module","tangi":{"source":"implicit","outDir":"ignored","emit":"ts"}}"#,
    )
    .unwrap();
    let main = root.join("src/main.tg");
    let dependency = root.join("src/dependency.tg");
    fs::write(
        &main,
        "import { value } from \"./dependency\"\nexport fn run(): number { value() }\n",
    )
    .unwrap();
    fs::write(&dependency, "export fn value(): number { 1 }\n").unwrap();
    fs::write(
        root.join("implicit/main.tg"),
        "export fn run(): number { \"invalid\" }\n",
    )
    .unwrap();
    fs::write(
        root.join("alternate/main.tg"),
        "export fn run(): number { 100 }\n",
    )
    .unwrap();
    let watch = Watch::with_args(
        root,
        &[
            "watch",
            "src/main.tg",
            "--root-dir",
            ".",
            "--emit",
            "js",
            "--out-dir",
            "dist",
        ],
    );
    assert_eq!(run_javascript(root, "./dist/src/main.js"), "1");
    assert!(!root.join("ignored").exists());
    fs::write(
        &manifest,
        r#"{"type":"module","tangi":{"source":"alternate","outDir":"elsewhere","emit":"ts"}}"#,
    )
    .unwrap();
    watch.rebuilt();
    assert!(!root.join("elsewhere").exists());
    // Dependency discovery remains live even though output/session settings do not.
    fs::write(&dependency, "export fn value(): number { 9 }\n").unwrap();
    watch.rebuilt();
    assert_eq!(run_javascript(root, "./dist/src/main.js"), "9");
    assert!(!root.join("elsewhere").exists());
    assert!(!root.join("dist/src/main.ts").exists());
    assert_javascript_clean(root, "src/main.tg", "dist");
    drop(watch);

    let restarted = Watch::with_args(root, &["watch"]);
    let clean = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root)
        .args(["build", "--out-dir", ".implicit-clean"])
        .output()
        .unwrap();
    assert!(
        clean.status.success(),
        "{}",
        String::from_utf8_lossy(&clean.stderr)
    );
    for name in ["alternate/main.ts", "alternate/main.d.tg.ts"] {
        assert_eq!(
            emitted_file(&root.join("elsewhere").join(name)),
            emitted_file(&root.join(".implicit-clean").join(name)),
            "{name}"
        );
        assert!(root.join("elsewhere").join(name).is_file());
    }
    assert!(!root.join("elsewhere/alternate/main.js").exists());
    assert_eq!(run_javascript(root, "./dist/src/main.js"), "9");
    drop(restarted);
}

#[test]
fn publication_collision_preserves_foreign_file_manifest_and_last_graph_then_recovers() {
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::create_dir(root.join("dist")).unwrap();
    fs::write(root.join("package.json"), r#"{"type":"module"}"#).unwrap();
    let original = root.join("src/original.tg");
    let renamed = root.join("src/renamed.tg");
    let obsolete = root.join("src/obsolete.tg");
    let foreign = root.join("dist/src/renamed.js");
    fs::create_dir(root.join("dist/src")).unwrap();
    fs::write(&foreign, b"foreign bytes: never compiler-owned\n").unwrap();
    fs::write(&original, "export fn run(): number { 1 }\n").unwrap();
    fs::write(&obsolete, "export fn run(): number { 99 }\n").unwrap();
    let watch = Watch::with_args(
        root,
        &[
            "watch",
            "src",
            "--root-dir",
            ".",
            "--emit",
            "js",
            "--out-dir",
            "dist",
        ],
    );
    let snapshot = || {
        let mut files = javascript_tree(&root.join("dist"));
        files.insert(
            ".tangi-manifest.json".into(),
            fs::read(root.join("dist/.tangi-manifest.json")).unwrap(),
        );
        files
            .into_iter()
            .map(|(name, bytes)| {
                let modified = fs::metadata(root.join("dist").join(&name))
                    .unwrap()
                    .modified()
                    .unwrap();
                (name, bytes, modified)
            })
            .collect::<Vec<_>>()
    };
    let last_good = snapshot();
    fs::rename(&original, &renamed).unwrap();
    fs::remove_file(&obsolete).unwrap();
    watch.until("watch build failed");
    assert!(
        fs::read_to_string(watch.stderr.path())
            .unwrap()
            .contains("non-owned file")
    );
    assert_eq!(snapshot(), last_good);
    assert_eq!(
        fs::read(&foreign).unwrap(),
        b"foreign bytes: never compiler-owned\n"
    );
    assert_eq!(run_javascript(root, "./dist/src/original.js"), "1");
    assert_eq!(run_javascript(root, "./dist/src/obsolete.js"), "99");
    // Both changes are real filesystem events; recovery must not need a restart.
    fs::remove_file(&foreign).unwrap();
    fs::write(&renamed, "\nexport fn run(): string { \"recovered\" }\n").unwrap();
    watch.rebuilt();
    for stem in ["original", "obsolete"] {
        for extension in ["js", "d.ts", "js.map"] {
            assert!(
                !root
                    .join("dist/src")
                    .join(format!("{stem}.{extension}"))
                    .exists()
            );
        }
    }
    assert_javascript_clean(root, "src", "dist");
    assert_eq!(run_javascript(root, "./dist/src/renamed.js"), "recovered");
    assert!(
        fs::read_to_string(root.join("dist/src/renamed.d.ts"))
            .unwrap()
            .contains("string")
    );
    let map: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join("dist/src/renamed.js.map")).unwrap()).unwrap();
    assert!(
        map["sources"]
            .as_array()
            .unwrap()
            .iter()
            .any(|source| source.as_str().unwrap().ends_with("src/renamed.tg"))
    );
}

#[test]
fn preserve_watch_rechecks_hosts_without_copying_their_runtime() {
    use std::fs;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("package.json"), r#"{"type":"module"}"#).unwrap();
    let host = root.join("src/host.ts");
    fs::write(&host, "export const value: number = 42;\n").unwrap();
    fs::write(
        root.join("src/main.tg"),
        "import { value } from \"./host\"\nexport fn run(): number { value }\n",
    )
    .unwrap();
    let watch = Watch::with_args(root, &["watch", "src", "--emit", "js", "--out-dir", "dist"]);
    assert!(!root.join("dist/host.js").exists());
    fs::write(&host, "export const value: string = 'invalid';\n").unwrap();
    watch.until("watch build failed");
    fs::write(&host, "export const value: number = 43;\n").unwrap();
    watch.rebuilt();
    assert!(!root.join("dist/host.js").exists());
    let output = Command::new("bun").current_dir(root)
        .args(["--eval", "import { run } from './dist/main.js'; if (run() !== 43) throw new Error('stale host');"])
        .output().unwrap();
    assert!(output.status.success(), "{output:?}");
}
