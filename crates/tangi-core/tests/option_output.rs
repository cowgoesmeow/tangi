use std::process::Command;
use tangi_core::{
    checker::{self, Checker},
    codegen::Codegen,
    diagnostic::Severity,
    parser::Parser,
};

fn run(source: &str, driver: &str) -> String {
    let program = Parser::new(source).parse_program().expect("parse");
    let (diagnostics, types, invalid, shadowed) = Checker::new().check_full(&program);
    assert!(
        diagnostics.iter().all(|d| d.severity != Severity::Error),
        "{diagnostics:?}"
    );
    let typed = checker::lower_to_typed(program, &types, &invalid, &shadowed, &Default::default());
    let emitted = Codegen::new().preview_lowering(&typed);
    assert!(emitted.diagnostics.is_empty(), "{:?}", emitted.diagnostics);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("output.ts");
    std::fs::write(&path, &emitted.code).unwrap();
    let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules/typescript/bin/tsc");
    let checked = Command::new("bun")
        .arg(tsc)
        .args([
            "--strict",
            "--noEmit",
            "--skipLibCheck",
            "--target",
            "ES2022",
            "--module",
            "ESNext",
        ])
        .arg(&path)
        .output()
        .expect("TypeScript required");
    assert!(
        checked.status.success(),
        "{}{}\n{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr),
        emitted.code
    );
    std::fs::write(&path, format!("{}\n{driver}", emitted.code)).unwrap();
    let result = Command::new("bun")
        .arg(path)
        .output()
        .expect("Bun required");
    assert!(
        result.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&result.stderr),
        emitted.code
    );
    emitted.code
}

#[test]
fn safe_lazy_option_and_boolean_defaults_need_no_capture() {
    let code = run(
        r#"
export fn lazy(next: () -> Option<number>, fallback: () -> number): number {
    Option.unwrapOrElse(next(), fallback)
}
export fn guarded(next: () -> boolean, fallback: () -> number): number {
    Bool.guard(next(), 7, fallback)
}
export fn alternative(next: () -> Option<number>, fallback: Option<number>): Option<number> {
    Option.or(next(), fallback)
}
export fn alternativeLazy(next: () -> Option<number>, fallback: () -> Option<number>): Option<number> {
    Option.orElse(next(), fallback)
}
"#,
        r#"
let reads = 0;
let fallbacks = 0;
const fallback = () => { fallbacks++; return 11; };
for (const value of [0, 3, undefined]) {
    const actual = lazy(() => { reads++; return value; }, fallback);
    if (actual !== (value === undefined ? 11 : value)) throw Error('option value');
}
if (reads !== 3 || fallbacks !== 1) throw Error('option evaluation count');
if (guarded(() => false, fallback) !== 7 || fallbacks !== 1) throw Error('false guard');
if (guarded(() => true, fallback) !== 11 || fallbacks !== 2) throw Error('true guard');
if (alternative(() => 0, 8) !== 0 || alternative(() => undefined, 8) !== 8) throw Error('option alternative');
if (alternativeLazy(() => 0, () => { throw Error('eager alternative'); }) !== 0) throw Error('present alternative');
if (alternativeLazy(() => undefined, () => undefined) !== undefined) throw Error('absent alternative');
"#,
    );
    assert!(code.contains("??"), "{code}");
    assert!(!code.contains("$pipe") && !code.contains("$arg"), "{code}");
}

#[test]
fn nullable_payloads_eager_defaults_and_callback_factories_keep_their_effects() {
    run(
        r#"
export fn nullable(next: () -> Option<number | null>, fallback: () -> number | null): number | null {
    Option.unwrapOrElse(next(), fallback)
}
export fn eager(next: () -> Option<number>, fallback: () -> number): number {
    Option.unwrapOr(next(), fallback())
}
export fn factory(next: () -> Option<number>, make: () -> (() -> number)): number {
    Option.unwrapOrElse(next(), make())
}
export fn booleanFactory(next: () -> boolean, make: () -> (() -> number)): number {
    Bool.guard(next(), 7, make())
}
export fn mutableDefault(): number {
    let fallback = 1
    const next = () => {
        fallback = 9
        Some(4)
    }
    Option.unwrapOr(next(), fallback)
}
"#,
        r#"
let log = [];
const fallback = () => { log.push('fallback'); return 12; };
if (nullable(() => null, fallback) !== null || log.length) throw Error('null payload collapsed');
if (nullable(() => undefined, fallback) !== 12 || log.join() !== 'fallback') throw Error('absent fallback');
log = [];
if (eager(() => { log.push('input'); return 5; }, fallback) !== 5 || log.join() !== 'input,fallback') throw Error('eager fallback');
const failure = {};
try { eager(() => 5, () => { throw failure; }); throw Error('missing throw'); } catch (error) { if (error !== failure) throw error; }
log = [];
const make = () => { log.push('factory'); return () => { log.push('call'); return 13; }; };
if (factory(() => 5, make) !== 5 || log.join() !== 'factory') throw Error('eager callback factory');
log = [];
if (factory(() => undefined, make) !== 13 || log.join() !== 'factory,call') throw Error('lazy callback');
log = [];
if (booleanFactory(() => false, make) !== 7 || log.join() !== 'factory') throw Error('boolean callback factory');
if (mutableDefault() !== 4) throw Error('mutable default');
"#,
    );
}

#[test]
fn optimized_boolean_guards_keep_expression_and_condition_grouping() {
    run(
        r#"
export fn arithmetic(next: () -> boolean, fallback: () -> number): number {
    Bool.guard(next(), 7, fallback) + 1
}
export fn condition(first: () -> boolean, second: () -> boolean, fallback: () -> number): number {
    Bool.guard(first() || second(), 7, fallback) * 2
}
"#,
        r#"
let calls = 0;
const fallback = () => { calls++; return 11; };
if (arithmetic(() => true, fallback) !== 12 || calls !== 1) throw Error('true arithmetic grouping');
if (arithmetic(() => false, fallback) !== 8 || calls !== 1) throw Error('false arithmetic grouping');
if (condition(() => true, () => { throw Error('eager condition'); }, fallback) !== 22 || calls !== 2) throw Error('true condition grouping');
if (condition(() => false, () => false, fallback) !== 14 || calls !== 2) throw Error('false condition grouping');
"#,
    );
}
