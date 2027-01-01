use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn check(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root)
        .arg("check")
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn return_fix_preview_apply_and_second_fix_share_the_same_edit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("main.tg");
    let source = "// λ preserve\nexport fn increment(value: number) { value + 1 }\nconst result = increment(4)\n";
    fs::write(&path, source).unwrap();
    let warning = check(dir.path(), &["main.tg"]);
    assert!(warning.status.success(), "{warning:?}");
    assert!(String::from_utf8_lossy(&warning.stderr).contains("W012"));
    let preview = check(dir.path(), &["main.tg", "--fix", "--dry-run"]);
    assert!(preview.status.success(), "{preview:?}");
    assert!(String::from_utf8_lossy(&preview.stdout).contains("Add public return annotation"));
    assert_eq!(fs::read_to_string(&path).unwrap(), source);
    let applied = check(dir.path(), &["main.tg", "--fix"]);
    assert!(applied.status.success(), "{applied:?}");
    let expected = source.replace("number) {", "number): number {");
    assert_eq!(fs::read_to_string(&path).unwrap(), expected);
    let second = check(dir.path(), &["main.tg", "--fix"]);
    assert!(second.status.success(), "{second:?}");
    assert!(!String::from_utf8_lossy(&second.stdout).contains("Add public return annotation"));
    assert_eq!(fs::read_to_string(&path).unwrap(), expected);
}

#[test]
fn unsafe_inferred_signature_is_explained_without_changing_source() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("main.tg");
    let source = "export fn identity(value) { value }\nconst numberValue = identity(1)\nconst stringValue = identity(\"one\")\n";
    fs::write(&path, source).unwrap();
    let output = check(dir.path(), &["main.tg", "--fix"]);
    assert!(output.status.success(), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stderr).contains("withheld"));
    assert_eq!(fs::read_to_string(&path).unwrap(), source);
}

#[test]
fn project_lint_level_inheritance_and_source_overrides_are_shared_with_check() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("base.jsonc"),
        r#"{"runtime":"es","lints":{"missing-public-return":"deny","sensitive-logging":"allow"}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("tangi.jsonc"),
        r#"{"extends":"./base.jsonc","lints":{"known-unhandled-exception":"warn"}}"#,
    )
    .unwrap();
    let path = dir.path().join("main.tg");
    let source = "export fn increment(value: number) { value + 1 }\n";
    fs::write(&path, source).unwrap();
    let denied = check(dir.path(), &["main.tg"]);
    assert!(!denied.status.success(), "{denied:?}");
    assert!(String::from_utf8_lossy(&denied.stderr).contains("W012"));
    fs::write(
        &path,
        format!("// tangi-lint-next-line: missing-public-return=allow\n{source}"),
    )
    .unwrap();
    let allowed = check(dir.path(), &["main.tg"]);
    assert!(allowed.status.success(), "{allowed:?}");
    assert!(!String::from_utf8_lossy(&allowed.stderr).contains("W012"));
}
