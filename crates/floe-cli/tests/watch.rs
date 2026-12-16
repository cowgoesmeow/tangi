use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

const SOURCE: &str = "export type Todo = {\n    id: string,\n}\n";
const EDITED: &str = "export type Todo = {\n    done: boolean,\n}\n";

struct Watch {
    child: Child,
    lines: Receiver<String>,
}

impl Watch {
    fn start(root: &Path, scope: &str, output: &str) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_floe"))
            .current_dir(root)
            .args(["watch", scope, "--out-dir", output])
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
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
        let watch = Self { child, lines };
        watch.until("watching ");
        watch
    }

    fn until(&self, marker: &str) {
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        loop {
            let line = self
                .lines
                .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
                .expect("watch did not reach completion before deadline");
            if line.contains(marker) {
                return;
            }
        }
    }

    fn rebuilt(&self) {
        self.until("watch build complete");
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn assert_clean(root: &Path, scope: &str, output: &str, names: &[&str]) {
    let clean = tempfile::tempdir().unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_floe"))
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
            std::fs::read(root.join(output).join(name)).ok(),
            std::fs::read(clean.path().join(name)).ok(),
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
        r#"{"exports":{"floe":"./src/index.fl"}}"#,
    )
    .unwrap();
    let source = lib.join("src/index.fl");
    let valid = "export let value() -> number = { 42 }";
    fs::write(&source, r#"export let value() -> string = { "no" }"#).unwrap();
    fs::write(
        app.join("main.fl"),
        "import { value } from \"shared\"\nexport let answer() -> number = { value() }\n",
    )
    .unwrap();
    let watch = Watch::start(&app, "main.fl", ".floe");
    assert!(!app.join(".floe/main.ts").exists());
    fs::write(&source, valid).unwrap();
    watch.rebuilt();
    fs::write(&source, "export let value() -> string = { \"no\" }").unwrap();
    watch.until("watch build failed");
    fs::remove_file(&source).unwrap();
    watch.until("watch build failed");
    fs::write(&source, valid).unwrap();
    watch.rebuilt();
    assert_clean(&app, "main.fl", ".floe", &["main.ts", "main.d.fl.ts"]);
}

#[test]
fn actual_notify_edits_creation_and_deletion_match_clean_builds() {
    for output in [".floe", "generated", "."] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("package.json"), "{}").unwrap();
        std::fs::create_dir(root.join("src")).unwrap();
        std::fs::write(root.join("src/todo.fl"), SOURCE).unwrap();
        let watch = Watch::start(root, "src", output);
        std::fs::write(root.join("src/todo.fl"), EDITED).unwrap();
        watch.rebuilt();
        assert_clean(root, "src", output, &["src/todo.ts", "src/todo.d.fl.ts"]);
        std::fs::write(root.join("src/added.fl"), SOURCE).unwrap();
        watch.rebuilt();
        assert_clean(root, "src", output, &["src/added.ts", "src/todo.ts"]);
        std::fs::remove_file(root.join("src/todo.fl")).unwrap();
        watch.rebuilt();
        assert_clean(
            root,
            "src",
            output,
            &["src/todo.ts", "src/todo.d.fl.ts", "src/added.ts"],
        );
    }
}

#[test]
fn single_file_watch_rebuilds_for_project_inputs_and_publishes_deletion() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(root.join("package.json"), "{}").unwrap();
    std::fs::write(root.join("main.fl"), SOURCE).unwrap();
    let watch = Watch::start(root, "main.fl", ".floe");
    for (name, contents) in [
        ("dependency.fl", SOURCE),
        ("local.ts", "export type Local = string;"),
        ("local.d.ts", "export declare const local: string;"),
        ("base.json", "{}"),
        ("tsconfig.json", "{}"),
        ("package.json", "{\"private\":true}"),
        ("bun.lock", "{}"),
    ] {
        std::fs::write(root.join(name), contents).unwrap();
        watch.rebuilt();
        assert_clean(root, "main.fl", ".floe", &["main.ts", "main.d.fl.ts"]);
    }
    std::fs::remove_file(root.join("main.fl")).unwrap();
    watch.rebuilt();
    assert!(!root.join(".floe/main.ts").exists());
    assert!(!root.join(".floe/main.d.fl.ts").exists());
}

#[test]
fn generated_outputs_and_transient_probes_do_not_trigger_rebuilds() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(root.join("package.json"), "{}").unwrap();
    std::fs::write(root.join("main.fl"), SOURCE).unwrap();
    let watch = Watch::start(root, "main.fl", ".");
    std::fs::write(root.join("main.ts"), "// generated output touched").unwrap();
    std::fs::create_dir_all(root.join(".floe/cache")).unwrap();
    std::fs::write(root.join(".floe/cache/probe.ts"), "export {};").unwrap();
    std::fs::write(root.join(".floe-foreign.ts"), "export {};").unwrap();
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
        root.join("dependency.fl"),
        "export let value() -> number = { 1 }\n",
    )
    .unwrap();
    std::fs::write(
        root.join("main.fl"),
        "import { value } from \"./dependency\"\nexport let run() -> number = { value() }\n",
    )
    .unwrap();
    let watch = Watch::start(root, "main.fl", ".floe");
    let before = std::fs::read(root.join(".floe/main.d.fl.ts")).unwrap();
    // The emitter requires annotations for stable public return types. The
    // consumer now requires a string, but its dependency still returns a number.
    std::fs::write(
        root.join("main.fl"),
        "import { value } from \"./dependency\"\nexport let run() -> string = { value() }\n",
    )
    .unwrap();
    watch.until("watch build failed");
    let clean = tempfile::tempdir().unwrap();
    let failed = Command::new(env!("CARGO_BIN_EXE_floe"))
        .current_dir(root)
        .args(["build", "main.fl", "--out-dir"])
        .arg(clean.path())
        .output()
        .unwrap();
    assert!(!failed.status.success());
    assert_eq!(
        before,
        std::fs::read(root.join(".floe/main.d.fl.ts")).unwrap()
    );
    // Fix only the dependency. The recovered build must publish the new API.
    std::fs::write(
        root.join("dependency.fl"),
        "export let value() -> string = { \"changed\" }\n",
    )
    .unwrap();
    watch.rebuilt();
    assert_ne!(
        before,
        std::fs::read(root.join(".floe/main.d.fl.ts")).unwrap()
    );
    assert_clean(root, "main.fl", ".floe", &["main.ts", "main.d.fl.ts"]);
}
