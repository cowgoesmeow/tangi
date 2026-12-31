use std::{fs, process::Command};

fn run(source: &str) -> std::process::Output {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("package.json"), "{}").unwrap();
    fs::write(root.path().join("properties.test.tg"), source).unwrap();
    Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root.path())
        .args([
            "test",
            "properties.test.tg",
            "--seed",
            "73",
            "--runs",
            "120",
        ])
        .output()
        .unwrap()
}

#[test]
fn structural_properties_cover_aliases_generic_records_and_payload_enums() {
    let output = run(r#"
struct Box<T> { value: T }
#[derive(Eq)]
enum Flag { Off, On(boolean) }
type Label = string
property "nested boxes" (x: Box<Box<number>>) { assert x.value.value == x.value.value }
property "preserve representations" (box: Box<Option<boolean>>, flags: Array<Flag>, label: Label, n: number, nullable: boolean | null, optionalNullable: Option<boolean | null>,) {
    assert match box.value { None -> true, Some(v) -> Some(v) == box.value }
    assert nullable == null || nullable == true || nullable == false
    assert match optionalNullable { None -> true, Some(v) -> v == null || v == true || v == false }
    assert Array.all(flags, (flag) => match flag { Off -> flag.eq(Off), On(on) -> flag.eq(On(on)) })
    assert String.length(label) >= 0
    assert n >= -9007199254740991 && n <= 9007199254740991
}
"#);
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn counterexamples_are_shrunk_and_replayed_deterministically() {
    let source = r#"property "false booleans" (flag: boolean) { assert flag }"#;
    let first = run(source);
    let second = run(source);
    assert!(!first.status.success());
    assert!(!second.status.success());
    let diagnostic = String::from_utf8_lossy(&first.stderr);
    let replay = String::from_utf8_lossy(&second.stderr);
    let failure = diagnostic
        .lines()
        .find(|line| line.contains("property failed;"))
        .expect("property counterexample diagnostic");
    let repeated = replay
        .lines()
        .find(|line| line.contains("property failed;"))
        .expect("replayed diagnostic");
    assert!(failure.contains("seed=73;"), "{failure}");
    assert!(failure.contains("minimal=[false]"), "{failure}");
    // Runner timing and temporary paths may vary; counterexample data must not.
    let detail = failure.split("property failed;").nth(1).unwrap();
    assert!(repeated.contains(detail), "{failure}\n{repeated}");
}

#[test]
fn arrays_shrink_to_the_empty_counterexample() {
    let output = run(r#"property "not reflexive" (xs: Array<number>) { assert xs != xs }"#);
    assert!(!output.status.success());
    let diagnostic = String::from_utf8_lossy(&output.stderr);
    assert!(diagnostic.contains("minimal=[[]]"), "{diagnostic}");
}

#[test]
fn invalid_sampling_bounds_fail_before_execution() {
    for (flag, value) in [
        ("--runs", "0"),
        ("--runs", "100001"),
        ("--seed", "4294967296"),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_tangi"))
            .args(["test", flag, value])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&output.stderr).contains(flag));
    }
}
