//! Execute conditional lowering in both TypeScript and stripped JavaScript with Bun.
use floe_core::checker::{self, Checker};
use floe_core::codegen::Codegen;
use floe_core::diagnostic::Severity;
use floe_core::parser::Parser;
use std::process::Command;

#[test]
fn conditionals_evaluate_once_and_only_selected_branches_in_both_modes() {
    let source = r#"
fn twice(n: number): number { n * 2 }
export fn dispatch(debug: boolean): number {
    const increment = (n: number) => n + 1
    let handler = twice
    const invoke = () => handler(20)
    if debug { handler = increment } else {}
    invoke()
}
export fn gather(a: Result<number, string>, b: Result<number, string>) {
    let trusted = 0
    collect {
        trusted = a?
        trusted = trusted + b?
        trusted
    }
}
export fn update(next: Option<number>): Option<number> {
    let n = 0
    n = next?
    Some(n + 1)
}
export fn choose(test: (number) -> boolean, branch: (number) -> number) {
    if test(1) { branch(10) } else if test(2) { branch(20) } else { branch(30) }
}
export fn equivalent(test: (number) -> boolean, branch: (number) -> number) {
    match test(1) {
        true -> branch(10),
        false -> match test(2) { true -> branch(20), false -> branch(30) },
    }
}
export fn inverted(flag: boolean) {
    if match flag { true -> false, _ -> true } { 1 } else { 2 }
}
export fn priority(missing: boolean, current: Option<boolean>): number {
    if missing { -1 } else if current |> Option.unwrapOr(false) { 1 } else { 0 }
}
export fn scoped(flag: boolean) {
    2 * (if flag { const value = 3
value + 1 } else { const value = 5
value + 1 })
}
export async fn chooseAsync(first: boolean, test: (number) -> Promise<boolean>, branch: (number) -> Promise<number>) {
    if first { 10 } else if test(2) |> Promise.await {
        const value = branch(20) |> Promise.await
        value
    } else { 30 }
}
export fn fallible(first: Option<number>, second: Option<number>, flag: boolean): Option<number> {
    Some(if flag { first? } else { second? })
}
export fn fallibleCondition(first: Option<boolean>, second: Option<boolean>): Option<number> {
    Some(if first? { 1 } else if second? { 2 } else { 3 })
}
const fixed = true
export const narrowed = if fixed { 1 } else if fixed { 2 } else { 3 }
export fn guardedUnit(flag: boolean, guard: (number) -> boolean, effect: (number) -> ()): () {
    match flag {
        true when guard(1) -> {},
        true when guard(2) -> { const ignored = effect(2) },
        _ -> effect(3),
    }
}
export fn nestedGuardedUnit(flag: boolean, guard: (number) -> boolean, effect: (number) -> ()): () {
    match flag {
        true when guard(0) -> {
            match flag {
                true when guard(1) -> {},
                _ -> effect(2),
            }
        },
        _ -> effect(3),
    }
}
"#;
    let program = Parser::new(source).parse_program().expect("source parses");
    let (diagnostics, expr_types, invalid, shadowed) = Checker::new().check_full(&program);
    assert!(
        diagnostics.iter().all(|d| d.severity != Severity::Error),
        "{diagnostics:?}"
    );
    let typed = checker::lower_to_typed(
        program,
        &expr_types,
        &invalid,
        &shadowed,
        &Default::default(),
    );
    let emitted = Codegen::new().preview_lowering(&typed);
    assert!(emitted.diagnostics.is_empty(), "{:?}", emitted.diagnostics);
    let driver = r#"
if (dispatch(false) !== 40 || dispatch(true) !== 21) throw Error("captured handler");
if (update(41) !== 42 || update(undefined) != null) throw Error("assignment propagation");
const gathered = gather({ok: true, value: 3}, {ok: true, value: 4});
const failed = gather({ok: false, error: 'a'}, {ok: false, error: 'b'});
if (!gathered.ok || gathered.value !== 7 || failed.ok || failed.error.join() !== 'a,b') throw Error('collect assignment');
const results = [];
for (const [fn, flag, selected, expected] of [
  [guardedUnit, true, 1, ["guard:1"]],
  [guardedUnit, true, 2, ["guard:1", "guard:2", "effect:2"]],
  [guardedUnit, true, 9, ["guard:1", "guard:2", "effect:3"]],
  [guardedUnit, false, 1, ["effect:3"]],
  [nestedGuardedUnit, true, 1, ["guard:0", "guard:1"]],
  [nestedGuardedUnit, true, 9, ["guard:0", "guard:1", "effect:2"]],
]) {
  const calls = [];
  const value = fn(flag,
    n => { calls.push(`guard:${n}`); return n === 0 || n === selected; },
    n => { calls.push(`effect:${n}`); });
  if (value !== undefined || JSON.stringify(calls) !== JSON.stringify(expected)) {
    throw Error(`guarded unit fallthrough: ${JSON.stringify(calls)}`);
  }
}
if (inverted(true) !== 2 || inverted(false) !== 1) throw Error("match condition precedence");
if (priority(true, true) !== -1 || priority(false, true) !== 1 ||
    priority(false, false) !== 0 || priority(false, undefined) !== 0 ||
    priority(false, null) !== 0) throw Error("pipe condition precedence");
for (const selected of [1, 2, 0]) {
  for (const chooseFn of [choose, equivalent]) {
    const calls = [];
    const value = chooseFn(n => { calls.push(`test:${n}`); return n === selected; },
      n => { calls.push(`branch:${n}`); return n; });
    results.push([value, calls]);
  }
}
results.push(scoped(true), scoped(false));
for (const [first, selected] of [[true, true], [false, true], [false, false]]) {
  const calls = [];
  const value = await chooseAsync(first,
    async n => { calls.push(`test:${n}`); return selected; },
    async n => { calls.push(`branch:${n}`); return n; });
  results.push([value, calls]);
}
results.push(fallible(7, undefined, true) ?? null,
  fallible(undefined, 9, false) ?? null,
  fallible(undefined, 9, true) ?? null,
  fallibleCondition(true, undefined) ?? null,
  fallibleCondition(false, true) ?? null,
  fallibleCondition(false, false) ?? null,
  fallibleCondition(false, undefined) ?? null,
  narrowed);
console.log(JSON.stringify(results));
"#;
    let dir = tempfile::tempdir().expect("temporary directory");
    let ts = dir.path().join("conditional.ts");
    std::fs::write(&ts, format!("{}\n{driver}", emitted.code)).expect("write TypeScript");
    let strict = dir.path().join("strict.ts");
    std::fs::write(&strict, &emitted.code).expect("write strict TypeScript");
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
        .arg(&strict)
        .output()
        .expect("TypeScript is required");
    assert!(
        checked.status.success(),
        "{}{}\n{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr),
        emitted.code
    );
    let js = dir.path().join("conditional.mjs");
    let transform = Command::new("bun")
        .args(["-e", "const [input, output] = Bun.argv.slice(1); await Bun.write(output, new Bun.Transpiler({loader: 'ts'}).transformSync(await Bun.file(input).text()));"])
        .arg(&ts).arg(&js).output().expect("Bun is required");
    assert!(
        transform.status.success(),
        "{}",
        String::from_utf8_lossy(&transform.stderr)
    );
    let expected = "[[10,[\"test:1\",\"branch:10\"]],[10,[\"test:1\",\"branch:10\"]],[20,[\"test:1\",\"test:2\",\"branch:20\"]],[20,[\"test:1\",\"test:2\",\"branch:20\"]],[30,[\"test:1\",\"test:2\",\"branch:30\"]],[30,[\"test:1\",\"test:2\",\"branch:30\"]],8,12,[10,[]],[20,[\"test:2\",\"branch:20\"]],[30,[\"test:2\"]],7,9,null,1,2,3,null,1]";
    for path in [&ts, &js] {
        let result = Command::new("bun")
            .arg(path)
            .output()
            .expect("Bun is required");
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(
            String::from_utf8(result.stdout)
                .expect("UTF-8 output")
                .trim(),
            expected
        );
    }
}
