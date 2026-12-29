use std::path::Path;
use std::process::{Command, Output};

fn check(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root)
        .arg("check")
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn migrate_declarations_without_rewriting_types_patterns_comments_or_literals() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("main.tg");
    let old = r#"// let old() -> number = { 1 }
export let id<T>(x: T) -> T = x // keep this comment
export let label = "let x = 1"
export let run(f: (number) -> number) -> number = {
    let inc = (n: number) -> n + 1
    match true { true -> inc(f(2)), false -> 0 }
}
"#;
    std::fs::write(&path, old).unwrap();
    assert!(!check(root.path(), &["main.tg"]).status.success());
    for args in [
        &["main.tg", "--fix", "--dry-run"][..],
        &["main.tg", "--fix"],
    ] {
        let output = check(root.path(), args);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        if args.contains(&"--dry-run") {
            assert_eq!(std::fs::read_to_string(&path).unwrap(), old);
        }
    }
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        old.replace(
            "export let id<T>(x: T) -> T = x",
            "export fn id<T>(x: T): T { x }"
        )
        .replace("export let label", "export const label")
        .replace("export let run", "export fn run")
        .replace("number) -> number = {", "number): number {")
        .replace("let inc", "const inc")
        .replace("(n: number) ->", "(n: number) =>")
    );
}

#[test]
fn migrate_standalone_test_bindings() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("main.test.tg");
    let old = r#"test "one" { let n = 1 assert n == 1 }"#;
    std::fs::write(&path, old).unwrap();
    let output = check(root.path(), &["main.test.tg", "--fix"]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        std::fs::read_to_string(path).unwrap(),
        old.replace("let n", "const n")
    );
}

#[test]
fn preview_preserves_source_then_applies_checked_spelling_and_plain_try() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("main.tg");
    let source = "// λ😀 keep\nconst count = 1\nconst answer = coun + 1\nfn value(): Option<number> { Some(1?) }\n";
    std::fs::write(&path, source).unwrap();
    let preview = check(root.path(), &["main.tg", "--fix", "--dry-run"]);
    assert!(
        preview.status.success(),
        "{}",
        String::from_utf8_lossy(&preview.stderr)
    );
    assert!(String::from_utf8_lossy(&preview.stdout).contains("Replace with `count`"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
    assert!(!root.path().join(".tangi").exists());
    let applied = check(root.path(), &["main.tg", "--fix"]);
    assert!(
        applied.status.success(),
        "{}",
        String::from_utf8_lossy(&applied.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        source.replace("coun +", "count +").replace("1?", "1")
    );
    assert!(check(root.path(), &["main.tg"]).status.success());
}

#[test]
fn transposed_spelling_is_actionable_but_ties_and_invalid_calls_are_not() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("main.tg");
    let source = "// λ😀 keep\nconst count = 1\nconst answer = coutn + 1\n";
    std::fs::write(&path, source).unwrap();
    let diagnostic = check(root.path(), &["main.tg"]);
    assert!(!diagnostic.status.success());
    assert!(String::from_utf8_lossy(&diagnostic.stderr).contains("did you mean `count`?"));
    let preview = check(root.path(), &["main.tg", "--fix", "--dry-run"]);
    assert!(
        preview.status.success(),
        "{}",
        String::from_utf8_lossy(&preview.stderr)
    );
    assert!(String::from_utf8_lossy(&preview.stdout).contains("Replace with `count`"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
    let applied = check(root.path(), &["main.tg", "--fix"]);
    assert!(
        applied.status.success(),
        "{}",
        String::from_utf8_lossy(&applied.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        source.replace("coutn", "count")
    );
    for source in [
        "const count = 1\nconst couth = 2\nconst answer = coutn\n",
        "const count = 1\nconst answer = coutn(1)\n",
    ] {
        std::fs::write(&path, source).unwrap();
        assert!(!check(root.path(), &["main.tg", "--fix"]).status.success());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
    }
}

#[test]
fn record_field_corrections_are_receiver_scoped_and_checked() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("main.tg");
    let source = "// λ😀 keep\nstruct Stats { count: number }\nconst stats = Stats { count: 1 }\nconst answer = stats.coutn + 1\n";
    std::fs::write(&path, source).unwrap();
    let diagnostic = check(root.path(), &["main.tg"]);
    assert!(String::from_utf8_lossy(&diagnostic.stderr).contains("did you mean field `count`?"));
    let preview = check(root.path(), &["main.tg", "--fix", "--dry-run"]);
    assert!(
        preview.status.success(),
        "{}",
        String::from_utf8_lossy(&preview.stderr)
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
    let applied = check(root.path(), &["main.tg", "--fix"]);
    assert!(
        applied.status.success(),
        "{}",
        String::from_utf8_lossy(&applied.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        source.replace(".coutn", ".count")
    );
    for source in [
        "struct Stats { count: number, couth: number }\nconst stats = Stats { count: 1, couth: 2 }\nconst answer = stats.coutn\n",
        "struct Stats { total: number }\nstruct Other { count: number }\nconst stats = Stats { total: 1 }\nconst answer = stats.coutn\n",
        "struct Stats { count: number }\nconst stats = Stats { count: 1 }\nconst answer = stats.coutn(1)\n",
    ] {
        std::fs::write(&path, source).unwrap();
        assert!(!check(root.path(), &["main.tg", "--fix"]).status.success());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
    }
}

#[test]
fn unique_import_is_added_but_ambiguous_imports_are_not() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join("helper.tg"),
        "export fn useful(): number { 1 }\n",
    )
    .unwrap();
    let path = root.path().join("main.tg");
    let source = "// keep\nconst answer = useful()\n";
    std::fs::write(&path, source).unwrap();
    let applied = check(root.path(), &[".", "--fix"]);
    assert!(
        applied.status.success(),
        "{}",
        String::from_utf8_lossy(&applied.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        format!("import {{ useful }} from \"./helper.tg\"\n{source}")
    );
    std::fs::write(
        root.path().join("other.tg"),
        "export fn useful(): number { 2 }\n",
    )
    .unwrap();
    std::fs::write(&path, source).unwrap();
    assert!(!check(root.path(), &[".", "--fix"]).status.success());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
}

#[test]
fn semantic_choices_and_invalid_candidates_preserve_originals() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("main.tg");
    for source in [
        "const count = 1\nconst answer = coun(1)\n",
        "const count = 1\nconst coin = 2\nconst answer = coun\n",
        "fn greet(): number { \"hello\" }\n",
        "fn choose(value: boolean): number { match value { true -> 1 } }\n",
        "fn count(): number { Some(1)? }\n",
    ] {
        std::fs::write(&path, source).unwrap();
        let output = check(root.path(), &["main.tg", "--fix"]);
        assert!(!output.status.success(), "unexpected fix for {source}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
    }
}

#[test]
fn fixes_on_multiple_files_do_not_invalidate_their_own_snapshot() {
    let root = tempfile::tempdir().unwrap();
    for name in ["first.tg", "second.tg"] {
        std::fs::write(
            root.path().join(name),
            "const count = 1\nconst answer = coun\n",
        )
        .unwrap();
    }
    let output = check(root.path(), &[".", "--fix"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    for name in ["first.tg", "second.tg"] {
        assert_eq!(
            std::fs::read_to_string(root.path().join(name)).unwrap(),
            "const count = 1\nconst answer = count\n"
        );
    }
}

#[test]
fn exact_import_competing_with_local_spelling_requires_intent() {
    let root = tempfile::tempdir().unwrap();
    let source = "const count = 1\nconst answer = coun\n";
    let path = root.path().join("main.tg");
    std::fs::write(&path, source).unwrap();
    std::fs::write(root.path().join("helper.tg"), "export const coun = 2\n").unwrap();
    let output = check(root.path(), &[".", "--fix"]);
    assert!(!output.status.success());
    assert_eq!(std::fs::read_to_string(path).unwrap(), source);
    assert!(String::from_utf8_lossy(&output.stderr).contains("Choose spelling or import"));
}

#[test]
fn combined_import_cycle_is_rejected_even_during_preview() {
    let root = tempfile::tempdir().unwrap();
    let sources = [
        ("a.tg", "export fn alpha(): number { bravo() }\n"),
        ("b.tg", "export fn bravo(): number { alpha() }\n"),
    ];
    for (name, source) in sources {
        std::fs::write(root.path().join(name), source).unwrap();
    }
    for args in [&[".", "--fix", "--dry-run"][..], &[".", "--fix"][..]] {
        let output = check(root.path(), args);
        assert!(!output.status.success());
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("combined correction plan is invalid")
        );
        for (name, source) in sources {
            assert_eq!(
                std::fs::read_to_string(root.path().join(name)).unwrap(),
                source
            );
        }
    }
}

#[test]
fn tied_spellings_block_an_otherwise_unique_import() {
    let root = tempfile::tempdir().unwrap();
    let source = "const count = 1\nconst coin = 2\nconst answer = coun\n";
    let path = root.path().join("main.tg");
    std::fs::write(&path, source).unwrap();
    std::fs::write(root.path().join("helper.tg"), "export const coun = 2\n").unwrap();
    let output = check(root.path(), &[".", "--fix"]);
    assert!(!output.status.success());
    assert_eq!(std::fs::read_to_string(path).unwrap(), source);
    assert!(String::from_utf8_lossy(&output.stderr).contains("Resolve ambiguous spelling"));
}

#[test]
fn callable_reexports_are_importable_and_participate_in_ambiguity() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join("leaf.tg"),
        "export fn shared(): number { 1 }\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join("facade.tg"),
        "export { shared as renamed } from \"./leaf\"\n",
    )
    .unwrap();
    let path = root.path().join("main.tg");
    let source = "const answer = renamed()\n";
    std::fs::write(&path, source).unwrap();
    let output = check(root.path(), &[".", "--fix"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        format!("import {{ renamed }} from \"./facade.tg\"\n{source}")
    );
    std::fs::write(&path, source).unwrap();
    std::fs::write(
        root.path().join("direct.tg"),
        "export fn renamed(): number { 2 }\n",
    )
    .unwrap();
    assert!(!check(root.path(), &[".", "--fix"]).status.success());
    assert_eq!(std::fs::read_to_string(path).unwrap(), source);
}

#[cfg(unix)]
#[test]
fn fifo_source_is_rejected_without_opening_it() {
    use std::time::{Duration, Instant};
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("z_input.tg");
    std::fs::write(
        root.path().join("a.tg"),
        "import { blocked } from \"./z_input\"\nconst answer = blocked\n",
    )
    .unwrap();
    assert!(
        Command::new("mkfifo")
            .arg(&path)
            .status()
            .unwrap()
            .success()
    );
    let mut child = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root.path())
        .args(["check", ".", "--fix", "--dry-run"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if child.try_wait().unwrap().is_some() {
            break;
        }
        if Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("fix preview blocked opening a FIFO source");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let output = child.wait_with_output().unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("refusing non-regular source"));
}

#[test]
fn import_cannot_resolve_another_occurrences_spelling_choice() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("main.tg");
    for (export, call) in [
        ("export const coun = 2\n", ""),
        ("export fn coun(): number { 2 }\n", "()"),
    ] {
        std::fs::write(root.path().join("helper.tg"), export).unwrap();
        for params in ["count: number", "count: number, coin: number"] {
            let first = format!("fn first({params}): number {{ coun{call} }}\n");
            let second = format!("fn second(): number {{ coun{call} }}\n");
            for source in [format!("{first}{second}"), format!("{second}{first}")] {
                std::fs::write(&path, &source).unwrap();
                for args in [&[".", "--fix", "--dry-run"][..], &[".", "--fix"][..]] {
                    let output = check(root.path(), args);
                    assert!(!output.status.success());
                    assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
                    assert!(!String::from_utf8_lossy(&output.stdout).contains("Import `coun`"));
                }
            }
        }
    }
}

#[test]
fn environment_prefixed_fixes_preserve_preview_and_apply_all_corrections() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join("tangi.jsonc"),
        r#"{"environments":{"server":"es","client":"es"}}"#,
    )
    .unwrap();
    std::fs::write(
        root.path().join("helper.tg"),
        "export fn useful(): number { 2 }\n",
    )
    .unwrap();
    let path = root.path().join("main.server.tg");
    let source = "const count = 1\nconst answer = coun + useful()\nfn wrapped(): Option<number> { Some(1?) }\n";
    std::fs::write(&path, source).unwrap();
    let preview = check(root.path(), &[".", "--fix", "--dry-run"]);
    assert!(
        preview.status.success(),
        "{}",
        String::from_utf8_lossy(&preview.stderr)
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
    let applied = check(root.path(), &[".", "--fix"]);
    assert!(
        applied.status.success(),
        "{}",
        String::from_utf8_lossy(&applied.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        format!(
            "import {{ useful }} from \"./helper.tg\"\n{}",
            source.replace("coun +", "count +").replace("1?", "1")
        )
    );
}

#[test]
fn quoted_boolean_fix_preserves_other_strings() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("main.tg");
    let source = r#"const label = if "false" { "true" } else { "false" }"#;
    std::fs::write(&path, source).unwrap();
    let applied = check(root.path(), &["main.tg", "--fix"]);
    assert!(applied.status.success(), "{applied:?}");
    assert_eq!(
        std::fs::read_to_string(path).unwrap(),
        source.replacen("\"false\"", "false", 1)
    );
}

#[test]
fn valid_option_propagation_is_not_removed_after_dependency_changes() {
    let root = tempfile::tempdir().unwrap();
    let dependency = root.path().join("dependency.tg");
    std::fs::write(&dependency, "export fn value(): number { 1 }\n").unwrap();
    let path = root.path().join("main.tg");
    let source = "import { value } from \"./dependency.tg\"\nfn run(): Option<number> { const x = value()?\nSome(1) }\n";
    std::fs::write(&path, source).unwrap();
    let preview = check(root.path(), &["main.tg", "--fix", "--dry-run"]);
    assert!(
        preview.status.success(),
        "{}",
        String::from_utf8_lossy(&preview.stderr)
    );
    assert!(String::from_utf8_lossy(&preview.stdout).contains("Remove `?`"));
    std::fs::write(&dependency, "export fn value(): Option<number> { None }\n").unwrap();
    let output = check(root.path(), &["main.tg", "--fix"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(std::fs::read_to_string(path).unwrap(), source);
}

#[test]
fn foreign_record_keys_and_partial_projections_are_not_fixed() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("main.tg");
    for (definition, source) in [
        (
            "export function stats(): { rate: number; 'rate-2024': number } { return { rate: 1, 'rate-2024': 2 }; }\n",
            "import { stats } from \"./stats.ts\"\nfn run(): number { const value = stats()\nvalue.rate + value.rate2024 }\n",
        ),
        (
            "export function stats(): { count: number; couth: number } { return { count: 1, couth: 2 }; }\n",
            "import { stats } from \"./stats.ts\"\nfn run(): number { const value = stats()\nvalue.count + value.coutn }\n",
        ),
    ] {
        std::fs::write(root.path().join("stats.ts"), definition).unwrap();
        std::fs::write(&path, source).unwrap();
        for args in [
            &["main.tg", "--fix", "--dry-run"][..],
            &["main.tg", "--fix"][..],
        ] {
            let output = check(root.path(), args);
            assert!(!output.status.success());
            assert!(
                String::from_utf8_lossy(&output.stderr).contains("has no field"),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(!String::from_utf8_lossy(&output.stdout).contains("Replace field"));
            assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
        }
    }
}
