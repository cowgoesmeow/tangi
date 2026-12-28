use floe_core::{checker::{self, Checker}, codegen::Codegen, diagnostic::Severity, parser::Parser};
use std::process::Command;

fn run(source: &str, driver: &str) -> String {
    let program = Parser::new(source).parse_program().expect("parse");
    let (diagnostics, types, invalid, shadowed) = Checker::new().check_full(&program);
    assert!(diagnostics.iter().all(|d| d.severity != Severity::Error), "{diagnostics:?}");
    let typed = checker::lower_to_typed(program, &types, &invalid, &shadowed, &Default::default());
    let emitted = Codegen::new().preview_lowering(&typed);
    assert!(emitted.diagnostics.is_empty(), "{:?}", emitted.diagnostics);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("output.ts");
    std::fs::write(&path, &emitted.code).unwrap();
    let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules/typescript/bin/tsc");
    let checked = Command::new("bun").arg(tsc)
        .args(["--strict", "--noEmit", "--skipLibCheck", "--target", "ES2022", "--module", "ESNext"])
        .arg(&path).output().expect("TypeScript required");
    assert!(checked.status.success(), "{}{}\n{}", String::from_utf8_lossy(&checked.stdout), String::from_utf8_lossy(&checked.stderr), emitted.code);
    std::fs::write(&path, format!("{}\n{driver}", emitted.code)).unwrap();
    let result = Command::new("bun").arg(path).output().expect("Bun required");
    assert!(result.status.success(), "{}\n{}", String::from_utf8_lossy(&result.stderr), emitted.code);
    emitted.code
}

#[test]
fn immutable_leading_operands_and_placeholders_emit_direct_composition() {
    let code = run(r#"
fn combine(first: number, second: number, third: number): number { first * 100 + second * 10 + third }
fn same<T>(left: T, right: T): T { right }
export fn direct(next: () -> number, leading: number): number {
    next() |> combine(leading, _, 3)
}
export fn partial(leading: number): (number) -> number { combine(leading, _, 3) }
export fn generic<T>(value: T): (T) -> T {
    same(value, _)
}
"#, r#"
let reads = 0;
if (direct(() => { reads++; return 2; }, 1) !== 123 || reads !== 1) throw Error('direct pipe');
if (partial(4)(5) !== 453) throw Error('partial call');
const identity = {};
if (generic(identity)(identity) !== identity) throw Error('generic identity');
"#);
    assert!(!code.contains("$pipe") && !code.contains("$fn") && !code.contains("$arg"), "{code}");
}

#[test]
fn effectful_leading_operands_mutable_reads_receivers_and_factories_stay_ordered() {
    run(r#"
type Api = { call: (number, number) -> number }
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
"#, r#"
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
"#);
}
