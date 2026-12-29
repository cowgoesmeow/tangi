use std::{collections::HashMap, process::Command};
use tangi_core::{
    checker::{self, Checker},
    codegen::Codegen,
    parser::Parser,
};

#[test]
fn tail_matches_preserve_subject_guard_order_scope_and_identity() {
    let source = r#"
const globalThis = 1
export fn moduleNames(flag: boolean) { match flag { true -> globalThis, false -> 2 } }
export fn literal(next: () -> number) { match next() { 1 -> 10, 2 -> 20, _ -> 30 } }
export fn guarded(next: () -> number, guard: (number) -> boolean) {
    match next() { n when guard(n) -> n, n when guard(n + 1) -> n + 10, _ -> 99 }
}
export fn shadow(value: number) { match value { value when value > 0 -> { const other = value + 1 other }, _ -> 0 } }
struct Pair { first: number, second: number }
export fn fields(value: Pair) {
    match value { { first: 1, second: 2 } -> 12, { first: 3 } -> 3, _ -> 0 }
}
struct Boxed { value: number }
export fn identity(next: () -> Boxed) { match true { true -> next(), false -> next() } }
export fn scoped(globalThis: number, Error: number, flag: boolean) { match flag { true -> globalThis, false -> Error } }
export fn switchError(Error: number, x: number) { match x { 1 -> Error, _ -> 0 } }
export fn orderedError(Error: number, x: number) { match x { n when n > 0 -> Error, x -> x } }
export fn wildcardError(Error: number, x: number) { match x { n when n > 0 -> Error, _ -> 0 } }
"#;
    let program = Parser::new(source).parse_program().unwrap();
    let (diagnostics, types, invalid, shadowed) = Checker::new().check_full(&program);
    assert!(
        !diagnostics
            .iter()
            .any(|d| d.severity == tangi_core::diagnostic::Severity::Error),
        "{diagnostics:?}"
    );
    let typed = checker::lower_to_typed(program, &types, &invalid, &shadowed, &HashMap::new());
    let output = Codegen::new().generate_mapped(&typed, std::path::Path::new("match.tg"), source);
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let code = output.code;
    assert!(code.contains("switch (next())"), "{code}");
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("match.ts");
    std::fs::write(&file, format!("{code}\n{}", r#"
if (moduleNames(true) !== 1 || moduleNames(false) !== 2) throw new TypeError("module names");
function assert(value: boolean, message: string) { if (!value) throw TypeError(message); }
let calls = 0;
assert(literal(() => { calls++; return 2; }) === 20 && calls === 1, 'subject once');
const seen: number[] = [];
assert(guarded(() => 4, n => { seen.push(n); return n === 5; }) === 14, 'guard fallthrough');
assert(seen.join(',') === '4,5', 'ordered guards');
assert(shadow(7) === 8 && shadow(-1) === 0, 'shadow subject');
assert(scoped(1, 2, true) === 1 && scoped(1, 2, false) === 2, 'shadowed globals');
assert(switchError(7, 1) === 7 && switchError(7, 2) === 0, 'switch default with Error shadow');
assert(orderedError(7, 1) === 7 && orderedError(7, -2) === -2, 'ordered binding with subject shadow');
assert(wildcardError(7, 1) === 7 && wildcardError(7, -2) === 0, 'ordered wildcard with Error shadow');
const reads: string[] = [];
assert(fields({ get first() { reads.push('first'); return 3; }, get second() { reads.push('second'); return 2; } }) === 3, 'ordered fields');
assert(reads.join(',') === 'first,first', 'short circuit and retry');
const result = { value: 42 };
assert(identity(() => result) === result, 'return identity');
const sentinel = TypeError('sentinel');
try { identity(() => { throw sentinel; }); throw TypeError('missing throw'); }
catch (error) { assert(error === sentinel, 'throw identity'); }
"#)).unwrap();
    let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules/typescript/bin/tsc");
    let checked = Command::new("bun")
        .arg(tsc)
        .args([
            "--strict",
            "--allowUnreachableCode",
            "false",
            "--skipLibCheck",
            "--noEmit",
            "--target",
            "ES2023",
            "--module",
            "esnext",
        ])
        .arg(&file)
        .output()
        .unwrap();
    assert!(
        checked.status.success(),
        "{}{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
    for runtime in ["node", "bun"] {
        let mut command = Command::new(runtime);
        if runtime == "node" {
            command.arg("--experimental-strip-types");
        }
        let output = command.arg(&file).output().unwrap();
        assert!(
            output.status.success(),
            "{runtime}: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
