use std::fs;
use std::time::Instant;

use floe_core::build::PackageCompiler;
use floe_core::parser::Parser;

const MAIN: &str = "import { value } from \"./dep\"\nexport let run() -> number = { value() }\n";
const NUMBER: &str = "export let value() -> number = { 1 }\n";
const STRING: &str = "export let value() -> string = { \"x\" }\n";

#[cfg(feature = "native")]
#[test]
fn configured_checks_isolate_shared_and_targeted_files_across_edits() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("floe.jsonc"),
        r#"{
        // Custom names are intentional.
        "environments": {"web":"browser", "portable":"es",},
    }"#,
    )
    .unwrap();
    let compiler = PackageCompiler::new(root.into()).in_revision();
    let source = "export let title() -> string = { document.title }";
    let web = root.join("title.web.fl");
    let shared = root.join("title.fl");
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
    let diagnostics = compiler.check_file(&shared, "export let x = absentName");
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
    fs::write(root.join("floe.jsonc"), r#"{"runtime":"es"}"#).unwrap();
    assert_eq!(floe_core::find_project_dir(&app.join("src")), app);
    fs::write(app.join("floe.jsonc"), r#"{"runtime":"browser"} /*"#).unwrap();
    let compiler = PackageCompiler::new(app.clone());
    let file = app.join("src/main.fl");
    let errors = compiler.check_file(&file, NUMBER);
    assert!(
        errors.iter().any(|d| d.message.contains("floe.jsonc")),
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
    let file = root.join("main.fl");
    let diagnostics = compiler.check_file(
        &file,
        "import trusted { data } from \"./sdk\"\nexport let label() -> string = { data.name }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let errors = compiler.check_file(&file, "export let title() -> string = { document.title }");
    assert!(
        errors.iter().any(|d| d.message.contains("document")),
        "{errors:?}"
    );
}

#[test]
fn cached_checks_and_emission_agree_with_clean_edits() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let main = root.join("main.fl");
    let dep = root.join("dep.fl");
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
    let path = root.join("main.fl");
    for arg in ["1", "\"bad\"", "2", "2"] {
        let source = format!(
            "import trusted {{ twice }} from \"./lib\"\nexport let go() -> number = {{ twice({arg}) }}\n"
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
    let entry = root.join("main.fl");
    let dep = root.join("dep.fl");
    let foreign = root.join("sdk.ts");
    let sdk = "export function inc(x: number): number { return x + 1; }";
    fs::write(&foreign, sdk).unwrap();
    let mut imports =
        String::from("import trusted { inc } from \"./sdk\"\nimport { value } from \"./dep\"\n");
    let mut sum = String::from("value()");
    for i in 0..16 {
        fs::write(
            root.join(format!("n{i}.fl")),
            format!("export let n{i}() -> number = {{ {i} }}\n"),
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
        let source = format!("{imports}export let run() -> number = {{ inc({round}) + {sum} }}\n");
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
    fs::write(root.join("dep.fl"), NUMBER).unwrap();
    fs::write(
        root.join("lib.ts"),
        "export function twice(n: number): number { return n*2 }",
    )
    .unwrap();
    let path = root.join("main.fl");
    let native =
        "import trusted { twice } from \"./lib\"\nexport let go() -> number = { twice(1) }\n";
    for (name, source, reuse) in [
        ("Floe + local import", MAIN, true),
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
    let definitions = "export type Todo = { text: string }\nexport trait Display { let display(self) -> string }\nimpl Display for Todo { let display(self) -> string = { self.text } }\n";
    fs::write(root.join("types.fl"), definitions).unwrap();
    let other = root.join("other.fl");
    fs::write(
        &other,
        "import { Todo } from \"./types\"\nexport type Another = { item: Todo }\n",
    )
    .unwrap();
    let compiler = PackageCompiler::new(root.into());
    let main = root.join("main.fl");
    let source = "import { Display, Todo } from \"./types\"\nimport { Another } from \"./other\"\nexport let unwrap(item: Another) -> Todo = { item.item }\n";
    let diagnostics = compiler.check_file(&main, source);
    assert!(
        diagnostics
            .iter()
            .all(|d| d.severity != floe_core::diagnostic::Severity::Error),
        "{diagnostics:?}"
    );
    let bare = compiler.compile_file(&main, "import from \"./other\"\n".into());
    assert!(!bare.has_errors(), "{:?}", bare.diagnostics);
    assert!(!bare.code.contains("Todo__display"), "{}", bare.code);
    fs::write(
        &other,
        format!("{definitions}export type Another = {{ item: Todo }}\n"),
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
