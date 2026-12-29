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
fn immutable_leading_operands_and_placeholders_emit_direct_composition() {
    let code = run(
        r#"
fn combine(first: number, second: number, third: number): number { first * 100 + second * 10 + third }
fn same<T>(left: T, right: T): T { right }
export fn direct(next: () -> number, leading: number): number {
    next() |> combine(leading, _, 3)
}
export fn partial(leading: number): (number) -> number { combine(leading, _, 3) }
export fn generic<T>(value: T): (T) -> T {
    same(value, _)
}
"#,
        r#"
let reads = 0;
if (direct(() => { reads++; return 2; }, 1) !== 123 || reads !== 1) throw Error('direct pipe');
if (partial(4)(5) !== 453) throw Error('partial call');
const identity = {};
if (generic(identity)(identity) !== identity) throw Error('generic identity');
"#,
    );
    assert!(
        !code.contains("$pipe") && !code.contains("$fn") && !code.contains("$arg"),
        "{code}"
    );
}

#[test]
fn effectful_leading_operands_mutable_reads_receivers_and_factories_stay_ordered() {
    run(
        r#"
struct Api { call: (number, number) -> number }
fn pair(first: number, second: number): number { first * 10 + second }
export fn ordered(next: () -> number, leading: () -> number): number { next() |> pair(leading(), _) }
export fn mutableLeading(): number {
    let value = 1
    const next = () => {
        value = 2
        3
    }
    next() |> pair(value, _)
}
export fn mutablePipe(): number {
    let value = 1
    const leading = () => {
        value = 2
        3
    }
    value |> pair(leading(), _)
}
export fn mutablePartial(): number {
    let value = 1
    const bound = pair(value, _)
    value = 2
    bound(3)
}
export fn callbackFactory(make: () -> ((number, number) -> number), next: () -> number): number {
    next() |> make()(10, _)
}
export fn receiver(api: Api, next: () -> number): number {
    next() |> api.call(10, _)
}
export fn methodPartial(api: Api): (number) -> number {
    api.call(10, _)
}
"#,
        r#"
let log = [];
if (ordered(() => { log.push('pipe'); return 2; }, () => { log.push('leading'); return 1; }) !== 12 || log.join() !== 'pipe,leading') throw Error('pipe order');
const failure = {};
log = [];
try { ordered(() => { throw failure; }, () => { log.push('leading'); return 1; }); throw Error('missing throw'); } catch (error) { if (error !== failure || log.length) throw Error('throw order'); }
if (mutablePipe() !== 31) throw Error('mutable pipe read moved');
if (mutableLeading() !== 23) throw Error('mutable leading read advanced');
if (mutablePartial() !== 13) throw Error('mutable partial read delayed');
log = [];
const make = () => { log.push('factory'); return (a, b) => { log.push('call'); return a + b; }; };
if (callbackFactory(make, () => { log.push('pipe'); return 2; }) !== 12 || log.join() !== 'pipe,factory,call') throw Error('callee factory');
const api = { base: 100, call(a, b) { if (this !== api) throw Error('receiver identity'); return this.base + a + b; } };
if (receiver(api, () => 2) !== 112 || methodPartial(api)(3) !== 113) throw Error('receiver value');
let gets = 0;
const getterApi = { base: 20, get call() { gets++; return function(a, b) { if (this !== getterApi) throw Error('getter receiver'); return this.base + a + b; }; } };
const captured = methodPartial(getterApi);
if (gets !== 1 || captured(2) !== 32 || captured(3) !== 33 || gets !== 1) throw Error('getter evaluation count');
"#,
    );
}

#[test]
fn partials_preserve_nontrivial_types_source_names_and_delayed_callee_identity() {
    run(
        r#"
fn pair(first: number, second: number): number { first * 10 + second }
fn plus(first: number, second: number): number { first + second }
fn minus(first: number, second: number): number { first - second }
fn pass(value: Settable<number>): Settable<number> { value }
export fn nontrivial(): (Settable<number>) -> Settable<number> { pass(_) }
struct Box<T> { value: T }
fn passGeneric<T>(witness: T, value: Settable<Box<T>>): Settable<Box<T>> { value }
export fn nontrivialGeneric<T>(value: T): (Settable<Box<T>>) -> Settable<Box<T>> { passGeneric(value, _) }
export fn argumentCollision($hole0: number): (number) -> number { pair(_, $hole0) }
export fn calleeCollision($hole0: (number, number) -> number): (number) -> number { $hole0(_, 10) }
export fn generatedNames($arg0: number, $fn: number, $pipe: number): (number) -> number {
    const value = pair($arg0, $fn) + $pipe
    pair(_, value)
}
export fn mutableCallee(): number {
    let current = plus
    const bound = current(_, 10)
    current = minus
    bound(3)
}
"#,
        r#"
const partial = nontrivial();
for (const value of [undefined, null, 0, 7]) if (partial(value) !== value) throw Error('Settable identity');
const identity = {};
const box = { value: identity };
const genericPartial = nontrivialGeneric(identity);
for (const value of [undefined, null, box]) if (genericPartial(value) !== value) throw Error('generic Settable identity');
if (argumentCollision(7)(3) !== 37) throw Error('argument shadowing');
if (calleeCollision((left, right) => left + right)(3) !== 13) throw Error('callee shadowing');
if (generatedNames(1, 2, 3)(4) !== 55) throw Error('generated source names');
if (mutableCallee() !== 13) throw Error('callee identity delayed');
"#,
    );
}

#[cfg(feature = "native")]
#[test]
fn live_import_reads_and_callee_identity_follow_source_invocation_order() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("sdk.ts"), r#"
export let leading = 1;
export let current = (left: number, right: number): number => left + right;
export function reset(): void { leading = 1; current = (left, right) => left + right; }
export function replace(): number { current = (left, right) => left - right; leading = 2; return 3; }
"#).unwrap();
    let source = r#"
import trusted { leading, current, replace } from "./sdk"
fn pair(first: number, second: number): number { first * 10 + second }
export fn partialImport(): number {
    const bound = current(_, 10)
    replace()
    bound(3)
}
export fn pipeImport(): number { replace() |> current(10, _) }
export fn leadingImport(): number { replace() |> pair(leading, _) }
"#;
    let compiled = tangi_core::build::PackageCompiler::new(dir.path().to_owned())
        .in_revision()
        .compile_file(&dir.path().join("main.tg"), source.to_owned());
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
    let main = dir.path().join("main.ts");
    std::fs::write(&main, &compiled.code).unwrap();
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
            "--moduleResolution",
            "bundler",
        ])
        .arg(&main)
        .output()
        .expect("TypeScript required");
    assert!(
        checked.status.success(),
        "{}{}\n{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr),
        compiled.code
    );
    let driver = dir.path().join("driver.ts");
    std::fs::write(
        &driver,
        r#"
import { reset } from './sdk.ts';
import { partialImport, pipeImport, leadingImport } from './main.ts';
reset();
if (partialImport() !== 13) throw Error('partial live callee identity');
reset();
if (pipeImport() !== 7) throw Error('pipe before live callee read');
reset();
if (leadingImport() !== 23) throw Error('pipe before live leading read');
"#,
    )
    .unwrap();
    let result = Command::new("bun")
        .arg(driver)
        .output()
        .expect("Bun required");
    assert!(
        result.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&result.stderr),
        compiled.code
    );
}

#[test]
fn collect_guarded_local_callees_are_captured_before_partial_application() {
    run(
        r#"
export fn gathered(next: () -> Result<number, string>, effect: ((number) -> number) -> ()): Result<number, Array<string>> {
    collect {
        const value = next()?
        fn add(a: number, b: number): number { value + a + b }
        const bound = add(1, _)
        effect(bound)
        0
    }
}
"#,
        r#"
let calls = 0;
const observe = bound => { calls++; if (bound(3) !== 6) throw Error('wrong sum'); };
const failure = gathered(() => ({ ok: false, error: 'failed' }), observe);
if (failure.ok || failure.error.length !== 1 || calls) throw Error('failed callee escaped');
const success = gathered(() => ({ ok: true, value: 2 }), observe);
if (!success.ok || calls !== 1) throw Error('missing effect');
"#,
    );
}

#[test]
fn pipe_input_runs_before_guarded_collect_reads() {
    run(
        r#"
fn pair(first: number, second: number): number { first * 10 + second }
export fn gathered(next: () -> Result<number, string>, effect: () -> number): Result<number, Array<string>> {
    collect {
        const value = next()?
        effect() |> pair(value, _)
        0
    }
}
"#,
        r#"
let calls = 0;
const effect = () => { calls++; return 3; };
const failure = gathered(() => ({ ok: false, error: 'failed' }), effect);
if (failure.ok || failure.error.length !== 1 || calls !== 1) throw Error('skipped pipe input');
const success = gathered(() => ({ ok: true, value: 2 }), effect);
if (!success.ok || success.value !== 0 || calls !== 2) throw Error('repeated pipe input');
"#,
    );
}

#[test]
fn partials_in_collect_eagerly_check_all_captured_dependencies() {
    run(
        r#"
fn pair(first: number, second: number): number { first * 10 + second }
export fn gathered(next: () -> Result<number, string>, effect: ((number) -> number) -> ()): Result<number, Array<string>> {
    collect {
        const value = next()?
        const bound = pair(value, _)
        effect(bound)
        0
    }
}
"#,
        r#"
let effects = 0;
const failure = gathered(() => ({ ok: false, error: 'failed' }), () => { effects++; throw Error('dependent effect ran'); });
if (failure.ok || failure.error.length !== 1 || failure.error[0] !== 'failed' || effects !== 0) throw Error('failed dependency');
const success = gathered(() => ({ ok: true, value: 2 }), bound => { effects++; if (bound(3) !== 23) throw Error('captured input'); });
if (!success.ok || success.value !== 0 || effects !== 1) throw Error('successful dependency');
"#,
    );
}
