use std::path::Path;
use std::process::{Command, Output};

fn check(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_floe"))
        .current_dir(root)
        .arg("check")
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn preview_preserves_source_then_applies_checked_spelling_and_plain_try() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("main.fl");
    let source = "// λ😀 keep\nlet count = 1\nlet answer = coun + 1\nlet value() -> Option<number> = { Some(1?) }\n";
    std::fs::write(&path, source).unwrap();
    let preview = check(root.path(), &["main.fl", "--fix", "--dry-run"]);
    assert!(
        preview.status.success(),
        "{}",
        String::from_utf8_lossy(&preview.stderr)
    );
    assert!(String::from_utf8_lossy(&preview.stdout).contains("Replace with `count`"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
    assert!(!root.path().join(".floe").exists());
    let applied = check(root.path(), &["main.fl", "--fix"]);
    assert!(
        applied.status.success(),
        "{}",
        String::from_utf8_lossy(&applied.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        source.replace("coun +", "count +").replace("1?", "1")
    );
    assert!(check(root.path(), &["main.fl"]).status.success());
}

#[test]
fn unique_import_is_added_but_ambiguous_imports_are_not() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join("helper.fl"),
        "export let useful() -> number = { 1 }\n",
    )
    .unwrap();
    let path = root.path().join("main.fl");
    let source = "// keep\nlet answer = useful()\n";
    std::fs::write(&path, source).unwrap();
    let applied = check(root.path(), &[".", "--fix"]);
    assert!(
        applied.status.success(),
        "{}",
        String::from_utf8_lossy(&applied.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        format!("import {{ useful }} from \"./helper.fl\"\n{source}")
    );
    std::fs::write(
        root.path().join("other.fl"),
        "export let useful() -> number = { 2 }\n",
    )
    .unwrap();
    std::fs::write(&path, source).unwrap();
    assert!(!check(root.path(), &[".", "--fix"]).status.success());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
}

#[test]
fn semantic_choices_and_invalid_candidates_preserve_originals() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("main.fl");
    for source in [
        "let count = 1\nlet answer = coun(1)\n",
        "let count = 1\nlet coin = 2\nlet answer = coun\n",
        "let greet() -> number = { \"hello\" }\n",
        "let choose(value: boolean) -> number = { match value { true -> 1 } }\n",
        "let count() -> number = { Some(1)? }\n",
    ] {
        std::fs::write(&path, source).unwrap();
        let output = check(root.path(), &["main.fl", "--fix"]);
        assert!(!output.status.success(), "unexpected fix for {source}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
    }
}

#[test]
fn fixes_on_multiple_files_do_not_invalidate_their_own_snapshot() {
    let root = tempfile::tempdir().unwrap();
    for name in ["first.fl", "second.fl"] {
        std::fs::write(root.path().join(name), "let count = 1\nlet answer = coun\n").unwrap();
    }
    let output = check(root.path(), &[".", "--fix"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    for name in ["first.fl", "second.fl"] {
        assert_eq!(
            std::fs::read_to_string(root.path().join(name)).unwrap(),
            "let count = 1\nlet answer = count\n"
        );
    }
}

#[test]
fn exact_import_competing_with_local_spelling_requires_intent() {
    let root = tempfile::tempdir().unwrap();
    let source = "let count = 1\nlet answer = coun\n";
    let path = root.path().join("main.fl");
    std::fs::write(&path, source).unwrap();
    std::fs::write(root.path().join("helper.fl"), "export let coun = 2\n").unwrap();
    let output = check(root.path(), &[".", "--fix"]);
    assert!(!output.status.success());
    assert_eq!(std::fs::read_to_string(path).unwrap(), source);
    assert!(String::from_utf8_lossy(&output.stderr).contains("Choose spelling or import"));
}
