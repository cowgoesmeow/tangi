use std::fs;
use std::time::Instant;

use floe_core::build::PackageCompiler;
use floe_core::parser::Parser;

const MAIN: &str = "import { value } from \"./dep\"\nexport let run() -> number = { value() }\n";
const NUMBER: &str = "export let value() -> number = { 1 }\n";
const STRING: &str = "export let value() -> string = { \"x\" }\n";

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
        assert_eq!(
            (a.diagnostics, a.code, a.dts),
            (b.diagnostics, b.code, b.dts)
        );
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
            (actual.diagnostics, actual.code, actual.dts),
            (clean.diagnostics, clean.code, clean.dts)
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
            let pass = project.analyse_parsed(&path, program, |_| None);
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
    assert!(!bare.dts.contains("Todo__display"), "{}", bare.dts);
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
