use std::fs;
use std::time::Instant;

use tangi_core::build::PackageCompiler;
use tangi_core::parser::Parser;

const MAIN: &str = "import { value } from \"./dep\"\nexport fn run(): number { value() }\n";
const NUMBER: &str = "export fn value(): number { 1 }\n";
const STRING: &str = "export fn value(): string { \"x\" }\n";

#[cfg(feature = "native")]
#[test]
fn configured_checks_isolate_shared_and_targeted_files_across_edits() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("tangi.jsonc"),
        r#"{
        // Custom names are intentional.
        "environments": {"web":"browser", "portable":"es",},
    }"#,
    )
    .unwrap();
    let compiler = PackageCompiler::new(root.into()).in_revision();
    let source = "export fn title(): string { document.title }";
    let web = root.join("title.web.tg");
    let shared = root.join("title.tg");
    for path in [&web, &shared, &web] {
        let errors = compiler.check_file(path, source);
        if path == &web {
            assert!(errors.is_empty(), "{errors:?}");
        } else {
            assert!(
                errors
                    .iter()
                    .any(|d| d.message.contains("portable") && d.message.contains("document")),
                "{errors:?}"
            );
        }
    }
    let diagnostics = compiler.check_file(&shared, "export const x = absentName");
    assert_eq!(
        diagnostics
            .iter()
            .filter(|d| d.message.contains("absentName"))
            .count(),
        1
    );
}

#[test]
fn invalid_jsonc_blocks_check_and_build_without_inheriting_workspace_globals() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let app = root.join("child");
    fs::create_dir_all(app.join("src")).unwrap();
    fs::write(app.join("package.json"), "{}").unwrap();
    fs::write(root.join("tangi.jsonc"), r#"{"runtime":"es"}"#).unwrap();
    assert_eq!(tangi_core::find_project_dir(&app.join("src")), app);
    fs::write(app.join("tangi.jsonc"), r#"{"runtime":"browser"} /*"#).unwrap();
    let compiler = PackageCompiler::new(app.clone());
    let file = app.join("src/main.tg");
    let errors = compiler.check_file(&file, NUMBER);
    assert!(
        errors.iter().any(|d| d.message.contains("tangi.jsonc")),
        "{errors:?}"
    );
    assert!(compiler.compile_file(&file, NUMBER.into()).has_errors());
}

#[cfg(feature = "native")]
#[test]
fn launcher_only_typescript_does_not_hide_bundled_libraries() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir_all(root.join("node_modules/typescript/lib")).unwrap();
    fs::write(
        root.join("base.json"),
        r#"{"compilerOptions":{"lib":["es2022"],"types":[]}}"#,
    )
    .unwrap();
    fs::write(root.join("tsconfig.json"), r#"{"extends":"./base.json"}"#).unwrap();
    fs::write(
        root.join("sdk.ts"),
        "export const data: Pick<{name:string}, 'name'> = {name:'a'};",
    )
    .unwrap();
    let compiler = PackageCompiler::new(root.into()).in_revision();
    let file = root.join("main.tg");
    let diagnostics = compiler.check_file(
        &file,
        "import trusted { data } from \"./sdk\"\nexport fn label(): string { data.name }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let errors = compiler.check_file(&file, "export fn title(): string { document.title }");
    assert!(
        errors.iter().any(|d| d.message.contains("document")),
        "{errors:?}"
    );
}

#[test]
fn cached_checks_and_emission_agree_with_clean_edits() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let main = root.join("main.tg");
    let dep = root.join("dep.tg");
    fs::write(&main, MAIN).unwrap();
    let cached = || PackageCompiler::new(root.into()).with_cache(root.join("cache"));
    let warm = cached();
    for (i, update) in [Some(NUMBER), Some(NUMBER), Some(STRING), None, Some(NUMBER)]
        .into_iter()
        .enumerate()
    {
        match update {
            Some(text) => fs::write(&dep, text).unwrap(),
            None => fs::remove_file(&dep).unwrap(),
        }
        let clean = PackageCompiler::new(root.into());
        let diagnostics = clean.check_file(&main, MAIN);
        assert_eq!(warm.check_file(&main, MAIN), diagnostics);
        assert_eq!(cached().check_file(&main, MAIN), diagnostics);
        if i == 0 {
            assert!(diagnostics.is_empty(), "{diagnostics:?}");
            assert!(cached().cached_imports(&main, MAIN).is_some());
        } else if i == 2 {
            assert!(!diagnostics.is_empty());
        }
        let a = warm.compile_file(&main, MAIN.into());
        let b = clean.compile_file(&main, MAIN.into());
        assert_eq!((a.diagnostics, a.code), (b.diagnostics, b.code));
    }
    for input in ["tsconfig.json", "package.json", "bun.lock"] {
        fs::write(root.join(input), "{}").unwrap();
        assert!(cached().cached_imports(&main, MAIN).is_none());
        assert!(cached().check_file(&main, MAIN).is_empty());
    }
}

#[test]
fn reused_queries_match_clean_calls_across_success_error_and_recovery() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("lib.ts"),
        "export function twice(n: number): number { return n*2 }",
    )
    .unwrap();
    let warm = PackageCompiler::new(root.into()).in_revision();
    let path = root.join("main.tg");
    for arg in ["1", "\"bad\"", "2", "2"] {
        let source = format!(
            "import trusted {{ twice }} from \"./lib\"\nexport fn go(): number {{ twice({arg}) }}\n"
        );
        let actual = warm.compile_file(&path, source.clone());
        let clean = PackageCompiler::new(root.into()).compile_file(&path, source);
        assert_eq!(
            actual.has_errors(),
            arg == "\"bad\"",
            "{:?}",
            actual.diagnostics
        );
        assert_eq!(
            (actual.diagnostics, actual.code),
            (clean.diagnostics, clean.code)
        );
    }
}

// Compare the single-entry build, not just parsing or cache lookups. A
// revision can reuse TSRS across editor buffers, never across disk changes.
#[test]
fn mixed_graph_matches_clean_builds() {
    compare_mixed_graph(1);
}

#[test]
#[ignore = "manual task 27 mixed graph profile"]
fn profile_mixed_graph() {
    compare_mixed_graph(20);
}

fn compare_mixed_graph(rounds: usize) {
    use std::collections::BTreeMap;
    use std::fmt::Write;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let entry = root.join("main.tg");
    let dep = root.join("dep.tg");
    let foreign = root.join("sdk.ts");
    let sdk = "export function inc(x: number): number { return x + 1; }";
    fs::write(&foreign, sdk).unwrap();
    let mut imports =
        String::from("import trusted { inc } from \"./sdk\"\nimport { value } from \"./dep\"\n");
    let mut sum = String::from("value()");
    for i in 0..16 {
        fs::write(
            root.join(format!("n{i}.tg")),
            format!("export fn n{i}(): number {{ {i} }}\n"),
        )
        .unwrap();
        writeln!(imports, "import {{ n{i} }} from \"./n{i}\"").unwrap();
        write!(sum, " + n{i}()").unwrap();
    }
    let mut timings = BTreeMap::<_, Vec<_>>::new();
    let mut compare = |case, compiler: Option<&PackageCompiler>, input: &str, errors| {
        let t = Instant::now();
        let fresh;
        let project = match compiler {
            Some(p) => p,
            None => {
                fresh = PackageCompiler::new(root.into()).with_cache(root.join("cache"));
                &fresh
            }
        };
        let actual = project.compile_file(&entry, input.into());
        timings
            .entry(case)
            .or_default()
            .push(t.elapsed().as_micros());
        let clean = PackageCompiler::new(root.into()).compile_file(&entry, input.into());
        assert_eq!(
            actual.has_errors(),
            errors,
            "{case}: {:?}",
            actual.diagnostics
        );
        assert_eq!(actual.dependencies, clean.dependencies, "{case}");
        assert_eq!(
            (actual.code, actual.diagnostics),
            (clean.code, clean.diagnostics),
            "{case}"
        );
    };
    for round in 0..rounds {
        let source = format!("{imports}export fn run(): number {{ inc({round}) + {sum} }}\n");
        fs::write(&dep, NUMBER).unwrap();
        compare("cold", None, &source, false);
        let revision = PackageCompiler::new(root.into()).in_revision();
        revision.compile_file(&entry, source.replace("inc(", "inc(1 + "));
        compare("edit", Some(&revision), &source, false);
        drop(revision);
        let disk = PackageCompiler::new(root.into());
        compare("prime", Some(&disk), &source, false);
        fs::write(&dep, STRING).unwrap();
        compare("export", Some(&disk), &source, true);
        fs::remove_file(&dep).unwrap();
        compare("delete", Some(&disk), &source, true);
        fs::write(&dep, NUMBER).unwrap();
        fs::write(
            &foreign,
            sdk.replace("number", "string").replace("x + 1", "x"),
        )
        .unwrap();
        compare("foreign", Some(&disk), &source, true);
        fs::write(&foreign, sdk).unwrap();
        fs::write(
            root.join("tsconfig.json"),
            format!(
                "{{\"compilerOptions\":{{\"strict\":{},\"types\":[]}}}}",
                round % 2 == 0
            ),
        )
        .unwrap();
        compare("config", None, &source, false);
        fs::write(root.join("bun.lock"), format!(r#"{{"lockfileVersion":1,"workspaces":{{"":{{"name":"mixed-{round}"}}}},"packages":{{}}}}"#)).unwrap();
        compare("lock", None, &source, false);
    }
    if rounds == 1 {
        return;
    }
    for (name, mut samples) in timings {
        samples.sort_unstable();
        eprintln!(
            "{name} n={} p50={}us p95={}us",
            samples.len(),
            samples[rounds.div_ceil(2) - 1],
            samples[(rounds * 95).div_ceil(100) - 1]
        );
    }
    #[cfg(target_os = "linux")]
    if let Ok(status) = fs::read_to_string("/proc/self/status") {
        eprintln!(
            "{}",
            status
                .lines()
                .find(|line| line.starts_with("VmHWM:"))
                .unwrap()
        );
    }
}

#[test]
#[ignore = "manual task 10 microprofile; no wall-clock assertions"]
fn profile_revision() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("dep.tg"), NUMBER).unwrap();
    fs::write(
        root.join("lib.ts"),
        "export function twice(n: number): number { return n*2 }",
    )
    .unwrap();
    let path = root.join("main.tg");
    let native = "import trusted { twice } from \"./lib\"\nexport fn go(): number { twice(1) }\n";
    for (name, source, reuse) in [
        ("Tangi + local import", MAIN, true),
        ("TSRS new", native, false),
        ("TSRS update", native, true),
    ] {
        let project = PackageCompiler::new(root.into());
        let project = if reuse {
            project.in_revision()
        } else {
            project
        };
        let mut totals = [0; 2];
        for i in 0..6 {
            let text = source.replace("twice(1)", &format!("twice({i})"));
            let t = Instant::now();
            let program = Parser::new(&text).parse_program().unwrap();
            let parsed = t.elapsed();
            let pass = project.analyse_parsed(&path, &text, program, |_| None);
            let analysis = t.elapsed() - parsed;
            assert!(
                pass.analysed.diagnostics.is_empty(),
                "{:?}",
                pass.analysed.diagnostics
            );
            if i > 0 {
                totals[0] += parsed.as_micros();
                totals[1] += analysis.as_micros();
            }
        }
        eprintln!(
            "{name}: parse {} us, resolve + analyse {} us",
            totals[0] / 5,
            totals[1] / 5
        );
    }
}

#[test]
fn diamond_imports_deduplicate_the_definition_not_the_import_route() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let definitions = "export struct Todo { text: string }\nexport trait Display { fn display(self): string }\nimpl Display for Todo { fn display(self): string { self.text } }\n";
    fs::write(root.join("types.tg"), definitions).unwrap();
    let other = root.join("other.tg");
    fs::write(
        &other,
        "import { Todo } from \"./types\"\nexport struct Another { item: Todo }\n",
    )
    .unwrap();
    let compiler = PackageCompiler::new(root.into());
    let main = root.join("main.tg");
    let source = "import { Display, Todo } from \"./types\"\nimport { Another } from \"./other\"\nexport fn unwrap(item: Another): Todo { item.item }\n";
    let diagnostics = compiler.check_file(&main, source);
    assert!(
        diagnostics
            .iter()
            .all(|d| d.severity != tangi_core::diagnostic::Severity::Error),
        "{diagnostics:?}"
    );
    let bare = compiler.compile_file(&main, "import from \"./other\"\n".into());
    assert!(!bare.has_errors(), "{:?}", bare.diagnostics);
    assert!(!bare.code.contains("Todo__display"), "{}", bare.code);
    fs::write(
        &other,
        format!("{definitions}export struct Another {{ item: Todo }}\n"),
    )
    .unwrap();
    let diagnostics = compiler.check_file(&main, source);
    assert!(
        diagnostics
            .iter()
            .any(|d| d.code.as_deref() == Some("E056")),
        "{diagnostics:?}"
    );
}

const CONSTANT_MAIN: &str =
    "import { value } from \"./dep\"\nexport const result: number = value\n";
const CONSTANT_NUMBER: &str = "export const value: number = 1\n";
const CONSTANT_STRING: &str = "export const value: string = \"x\"\n";

#[test]
fn warm_independent_checks_do_not_hide_source_or_configuration_errors() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let path = root.join("main.tg");
    let warm = PackageCompiler::new(root.into()).in_revision();
    assert!(warm.check_file(&path, CONSTANT_NUMBER).is_empty());
    assert!(warm.check_file(&path, CONSTANT_NUMBER).is_empty());
    let invalid = "export const value: number = \"not a number\"\n";
    let errors = warm.check_file(&path, invalid);
    assert!(!errors.is_empty());
    assert_eq!(
        errors,
        PackageCompiler::new(root.into()).check_file(&path, invalid)
    );
    assert!(warm.check_file(&path, CONSTANT_NUMBER).is_empty());
    fs::write(root.join("tangi.jsonc"), "{invalid").unwrap();
    let warm = warm.next_revision();
    assert!(!warm.check_file(&path, CONSTANT_NUMBER).is_empty());
}

#[test]
fn warm_checks_observe_dependency_edits_deletion_and_recovery() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let path = root.join("main.tg");
    let dep = root.join("dep.tg");
    let mut warm = PackageCompiler::new(root.into()).in_revision();
    for update in [
        Some(CONSTANT_NUMBER),
        Some(CONSTANT_NUMBER),
        Some(CONSTANT_STRING),
        None,
        Some(CONSTANT_NUMBER),
    ] {
        match update {
            Some(source) => fs::write(&dep, source).unwrap(),
            None => fs::remove_file(&dep).unwrap(),
        }
        for _ in 0..2 {
            let expected = PackageCompiler::new(root.into()).check_file(&path, CONSTANT_MAIN);
            assert_eq!(warm.check_file(&path, CONSTANT_MAIN), expected);
        }
        warm = warm.next_revision();
    }
}

#[test]
fn warm_checks_rediscover_new_preferred_module_and_configuration() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("dep")).unwrap();
    fs::write(root.join("dep/index.tg"), CONSTANT_NUMBER).unwrap();
    let path = root.join("main.tg");
    let warm = PackageCompiler::new(root.into()).in_revision();
    assert!(warm.check_file(&path, CONSTANT_MAIN).is_empty());
    assert!(warm.check_file(&path, CONSTANT_MAIN).is_empty());
    fs::write(root.join("dep.tg"), CONSTANT_STRING).unwrap();
    let errors = warm.check_file(&path, CONSTANT_MAIN);
    assert!(!errors.is_empty());
    assert_eq!(
        errors,
        PackageCompiler::new(root.into()).check_file(&path, CONSTANT_MAIN)
    );
    fs::write(root.join("dep.tg"), CONSTANT_NUMBER).unwrap();
    assert!(warm.check_file(&path, CONSTANT_MAIN).is_empty());
    fs::write(root.join("tangi.jsonc"), "{invalid").unwrap();
    let warm = warm.next_revision();
    let errors = warm.check_file(&path, CONSTANT_MAIN);
    assert!(
        errors
            .iter()
            .any(|error| error.message.contains("tangi.jsonc"))
    );
}

#[cfg(unix)]
#[test]
fn warm_checks_rediscover_retargeted_dependency_symlinks() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("number.tg"), CONSTANT_NUMBER).unwrap();
    fs::write(root.join("string.tg"), CONSTANT_STRING).unwrap();
    let link = root.join("dep.tg");
    std::os::unix::fs::symlink(root.join("number.tg"), &link).unwrap();
    let path = root.join("main.tg");
    let warm = PackageCompiler::new(root.into()).in_revision();
    assert!(warm.check_file(&path, CONSTANT_MAIN).is_empty());
    assert!(warm.check_file(&path, CONSTANT_MAIN).is_empty());
    fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(root.join("string.tg"), &link).unwrap();
    let errors = warm.check_file(&path, CONSTANT_MAIN);
    assert!(!errors.is_empty());
    assert_eq!(
        errors,
        PackageCompiler::new(root.into()).check_file(&path, CONSTANT_MAIN)
    );
}

#[cfg(unix)]
fn check_swapped_dependency_symlinks(transitive: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("number.tg"), CONSTANT_NUMBER).unwrap();
    fs::write(root.join("string.tg"), CONSTANT_STRING).unwrap();
    let (left, right) = if transitive {
        fs::write(root.join("left.tg"), "export { value } from \"./a\"\n").unwrap();
        fs::write(root.join("right.tg"), "export { value } from \"./b\"\n").unwrap();
        ("left", "right")
    } else {
        ("a", "b")
    };
    let source = format!(
        "import {{ value as a }} from \"./{left}\"\n\
         import {{ value as b }} from \"./{right}\"\n\
         export const first: number = a\n\
         export const second: string = b\n"
    );
    let path = root.join("main.tg");
    let mut warm = PackageCompiler::new(root.into()).in_revision();
    for (iteration, swapped) in [false, true, false, true].into_iter().enumerate() {
        let targets = if swapped {
            ["string.tg", "number.tg"]
        } else {
            ["number.tg", "string.tg"]
        };
        for (link, target) in ["a.tg", "b.tg"].into_iter().zip(targets) {
            let link = root.join(link);
            if iteration != 0 {
                fs::remove_file(&link).unwrap();
            }
            std::os::unix::fs::symlink(root.join(target), link).unwrap();
        }
        let expected = PackageCompiler::new(root.into()).check_file(&path, &source);
        assert_eq!(expected.is_empty(), !swapped, "{expected:?}");
        for _ in 0..2 {
            assert_eq!(warm.check_file(&path, &source), expected);
        }
        if iteration == 2 {
            warm = warm.next_revision();
        }
    }
}

#[cfg(unix)]
#[test]
fn warm_checks_observe_direct_symlink_target_swaps() {
    check_swapped_dependency_symlinks(false);
}

#[cfg(unix)]
#[test]
fn warm_checks_observe_transitive_symlink_target_swaps() {
    check_swapped_dependency_symlinks(true);
}

#[test]
#[ignore = "focused 50-file warm-check and dependency payload measurement"]
fn profile_warm_checks_and_dependency_payload() {
    use tangi_core::parser::ast::{ExprKind, ItemKind};
    use tangi_core::resolve::ImportedFunction;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("dep.tg"), CONSTANT_NUMBER).unwrap();
    for shared in [false, true] {
        let source = if shared {
            CONSTANT_MAIN
        } else {
            CONSTANT_NUMBER
        };
        let files: Vec<_> = (0..50)
            .map(|i| root.join(format!("module-{i}.tg")))
            .collect();
        let mut compiler = PackageCompiler::new(root.into()).in_revision();
        for file in &files {
            assert!(compiler.check_file(file, source).is_empty());
        }
        let mut baseline = Vec::new();
        let mut warm = Vec::new();
        for _ in 0..5 {
            compiler = compiler.next_revision();
            let start = Instant::now();
            for file in &files {
                assert!(
                    compiler
                        .analyse_path(file, source)
                        .unwrap()
                        .analysed
                        .diagnostics
                        .is_empty()
                );
            }
            baseline.push(start.elapsed().as_micros());
            let start = Instant::now();
            for file in &files {
                assert!(compiler.check_file(file, source).is_empty());
            }
            warm.push(start.elapsed().as_micros());
        }
        baseline.sort_unstable();
        warm.sort_unstable();
        eprintln!(
            "50 files shared={shared}: analysis p50={}us; warm p50={}us; samples={warm:?}",
            baseline[2], warm[2]
        );
    }
    let program = Parser::new(NUMBER).parse_program().unwrap();
    let ItemKind::Function(mut function) = program.items.into_iter().next().unwrap().kind else {
        unreachable!();
    };
    function.body.kind = ExprKind::String("dependency payload".repeat(8192));
    let full = serde_json::to_vec(&function).unwrap().len();
    let signature = serde_json::to_vec(&ImportedFunction::from(&function))
        .unwrap()
        .len();
    eprintln!(
        "dependency callable serialized bytes: implementation={full}; signature={signature}; 50 consumers={} -> {}",
        full * 50,
        signature * 50
    );
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "isolated 50-consumer dependency memory microprofile"]
fn profile_dependency_memory() {
    use tangi_core::parser::ast::{ExprKind, ItemKind};
    use tangi_core::resolve::ImportedFunction;

    let Ok(mode) = std::env::var("TANGI_DEPENDENCY_PROFILE") else {
        for mode in ["implementation", "signature"] {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--ignored",
                    "--exact",
                    "profile_dependency_memory",
                    "--nocapture",
                ])
                .env("TANGI_DEPENDENCY_PROFILE", mode)
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
            eprintln!("{}", String::from_utf8_lossy(&output.stdout));
        }
        return;
    };
    let program = Parser::new(NUMBER).parse_program().unwrap();
    let ItemKind::Function(mut function) = program.items.into_iter().next().unwrap().kind else {
        unreachable!();
    };
    function.body.kind = ExprKind::String("dependency payload".repeat(8192));
    let rss = || {
        fs::read_to_string("/proc/self/status")
            .unwrap()
            .lines()
            .find_map(|line| line.strip_prefix("VmRSS:"))
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap()
            .parse::<usize>()
            .unwrap()
    };
    let before = rss();
    let declarations = match mode.as_str() {
        "implementation" => (
            Some((0..50).map(|_| function.clone()).collect::<Vec<_>>()),
            None,
        ),
        "signature" => (
            None,
            Some(
                (0..50)
                    .map(|_| ImportedFunction::from(&function))
                    .collect::<Vec<_>>(),
            ),
        ),
        _ => panic!("unknown profile mode"),
    };
    let after = rss();
    println!(
        "50 dependency consumers {mode}: RSS {before} -> {after} KiB; delta={} KiB",
        after.saturating_sub(before)
    );
    std::hint::black_box(declarations);
}

#[test]
fn warm_diamond_checks_observe_transitive_churn_and_cycles() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let main = root.join("main.tg");
    let source = "import { value as a } from \"./left\"\n\
                  import { value as b } from \"./right\"\n\
                  export const total: number = a + b\n";
    for branch in ["left", "right"] {
        fs::write(
            root.join(format!("{branch}.tg")),
            "export { value } from \"./dep\"\n",
        )
        .unwrap();
    }
    let warm = PackageCompiler::new(root.into()).in_revision();
    for dependency in [
        CONSTANT_NUMBER,
        CONSTANT_NUMBER,
        CONSTANT_STRING,
        "import { value as recursive } from \"./left\"\nexport const value: number = recursive\n",
        CONSTANT_NUMBER,
    ] {
        fs::write(root.join("dep.tg"), dependency).unwrap();
        let expected = PackageCompiler::new(root.into()).check_file(&main, source);
        assert_eq!(
            expected.is_empty(),
            dependency == CONSTANT_NUMBER,
            "{expected:?}"
        );
        for _ in 0..2 {
            assert_eq!(warm.check_file(&main, source), expected);
        }
    }
}
