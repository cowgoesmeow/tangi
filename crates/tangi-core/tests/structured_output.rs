#![cfg(feature = "native")]

use std::{fs, process::Command};
use tangi_core::build::PackageCompiler;

#[test]
fn async_branch_values_reach_the_consumer_before_promise_adoption() {
    let code = execute(
        r#"
export async fn inspect(flag: boolean, gate: Promise<number>, before: () -> number, work: (number) -> Promise<number>, accept: (number, Promise<number>) -> boolean): boolean {
    accept(before(), if flag {
        const n = gate |> await
        work(n)
    } else { work(0) })
}
"#,
        r#"
const calls = [];
const result = Promise.resolve(7);
const before = () => { calls.push('before'); return 3 };
const work = n => { calls.push(n); return result };
const accept = (x, promise) => x === 3 && promise === result;
if (!await inspect(true, Promise.resolve(5), before, work, accept)) throw Error('adopted promise');
if (!await inspect(false, Promise.resolve(8), before, work, accept)) throw Error('fallback');
const sentinel = Error('rejection');
try { await inspect(true, Promise.reject(sentinel), before, work, accept); throw Error('missing'); }
catch (err) { if (err !== sentinel) throw err; }
if (calls.join() !== 'before,5,before,0,before') throw Error(calls.join());
"#,
    );
    assert!(!code.contains("async () =>"), "{code}");
}

#[test]
fn records_keep_computed_proto_keys_and_read_fields_in_order() {
    let code = execute(
        r#"
struct Info { first: number, second: number }
export fn record(first: number, source: Info) {
    { first: first, __proto__: source.first, second: source.second }
}
"#,
        r#"
const reads = [];
const obj = record(3, { get first() { reads.push(1); return 7 }, get second() { reads.push(2); return 11 } });
if (Object.getPrototypeOf(obj) !== Object.prototype || !Object.hasOwn(obj, '__proto__') || obj.__proto__ !== 7) throw Error('prototype');
if (Object.keys(obj).join() !== 'first,__proto__,second' || reads.join() !== '1,2' || obj.first !== 3) throw Error('order');
"#,
    );
    assert!(!code.contains("first: first"), "{code}");
}

#[test]
fn discarded_record_access_and_writable_literal_unions_remain_valid_typescript() {
    let code = execute(
        r#"
struct User { name: string }
export fn choose(flag: boolean) {
    let value = if flag { const n = 1
 "a" } else { "b" }
    if flag { User { name: "Alice" }.name } else { "unknown" }
    value = "c"
    value
}
"#,
        "if (choose(true) !== 'c' || choose(false) !== 'c') throw Error('reassignment');",
    );
    assert!(code.contains("let value: string;"), "{code}");
}

#[test]
fn terminal_validation_preserves_error_and_collection_boundaries() {
    let code = execute(
        r#"
export fn read(__v: unknown): Result<number, Error> { parse<number>(__v) }
export fn collectBoth(next: () -> Result<number, string>): Result<number, Array<string>> {
    collect {
        const a = next()?
        const b = next()?
        a + b
    }
}
"#,
        r#"
if (read(3).value !== 3 || !(read('x').error instanceof Error)) throw Error('parse');
let calls = 0;
const failure = collectBoth(() => ({ ok: false, error: String(++calls) }));
if (failure.ok || failure.error.join() !== '1,2') throw Error('collect errors');
if (collectBoth(() => ({ ok: true, value: 3 })).value !== 6) throw Error('collect success');
const sentinel = Error('external');
try { collectBoth(() => { throw sentinel }); throw Error('did not throw'); } catch (e) { if (e !== sentinel) throw e; }
"#,
    );
    assert!(
        !code.contains("(() => { const __v") && !code.contains("return (() => {"),
        "{code}"
    );
}

#[test]
fn repeated_structural_validators_share_code_but_not_visited_sets() {
    let code = execute(
        r#"
struct User { values: Array<number> }
export fn direct(__v: unknown) { parse<User>(__v) }
export fn piped(input: unknown) { input |> parse<User> }
"#,
        r#"
const obj = { values: [1, 2] };
if (direct(obj).value !== obj || piped(obj).value !== obj) throw Error('identity');
obj.values.push('bad');
if (direct(obj).ok || piped(obj).ok) throw Error('reused validation state');
"#,
    );
    assert_eq!(code.matches("new WeakSet").count(), 1, "{code}");
    let plain = execute(
        "export fn id(x: number) { x }",
        "if (id(7) !== 7) throw Error('id');",
    );
    assert!(
        !plain.contains("WeakSet") && !plain.contains("$projection"),
        "{plain}"
    );
}

#[test]
fn large_literal_union_checks_are_shared_without_allocating_cycle_state() {
    let code = execute(
        r#"
type Status = "pending" | "approved" | "rejected" | "under_review" | "withdrawn" | "suspended" | "completed" | "archived" | "deleted" | "reopened" | "submitted" | "processing" | "confirmed" | "failed"
export fn direct(input: unknown) { parse<Status>(input) }
export fn piped(input: unknown) { input |> parse<Status> }
"#,
        r#"
if (!direct('submitted').ok || piped('not-valid').ok) throw Error('status');
"#,
    );
    assert_eq!(code.matches("<T>(__v: unknown)").count(), 1, "{code}");
    assert!(!code.contains("new WeakSet"), "{code}");
}

#[test]
fn collected_arguments_do_not_adopt_selected_promises() {
    execute(
        r#"
export async fn inspect(flag: boolean, gate: Promise<number>, work: (number) -> Promise<number>, accept: (Promise<number>) -> Result<number, string>): Result<number, Array<string>> {
    collect {
        const x = accept(if flag { const n = gate |> await
 work(n) } else { work(0) })?
        x
    }
}
"#,
        r#"
const result = Promise.resolve(7);
for (const flag of [true, false]) {
  const value = await inspect(flag, Promise.resolve(1), () => result, p => p === result ? { ok: true, value: 1 } : { ok: false, error: 'adopted' });
  if (!value.ok || value.value !== 1) throw Error('promise identity');
}
"#,
    );
}

fn execute(source: &str, driver: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let file = root.join("main.tg");
    fs::write(&file, source).unwrap();
    let compiled = PackageCompiler::new(root.to_owned())
        .in_revision()
        .compile_file(&file, source.into());
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
    let program = root.join("main.ts");
    fs::write(&program, format!("{}\n{driver}", compiled.code)).unwrap();
    let run = Command::new("bun").arg(program).output().unwrap();
    assert!(
        run.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&run.stderr),
        compiled.code
    );
    compiled.code
}

#[test]
fn checkout_uses_direct_returns_and_an_inline_shipping_expression() {
    let code = execute(
        r#"
export fn checkout(unitCents: number, quantity: number): string {
    if quantity <= 0 { "Cannot checkout: Quantity must be positive" } else {
        let subtotal = unitCents * quantity
        let shipping = if subtotal >= 2000 { 0 } else { 300 }
        `Total cents: ${subtotal + shipping}`
    }
}
"#,
        r#"
if (checkout(100, 0) !== 'Cannot checkout: Quantity must be positive' ||
    checkout(1999, 1) !== 'Total cents: 2299' || checkout(1000, 2) !== 'Total cents: 2000') throw Error('checkout');
"#,
    );
    assert!(
        code.contains("if (") && code.contains(" ? ") && !code.contains("=>"),
        "{code}"
    );
}

#[test]
fn terminal_throws_do_not_create_a_function_frame() {
    let code = execute(
        "export fn fail(): number { unreachable }",
        r#"
let message;
try { fail() } catch (e) { message = e.message }
if (message !== 'unreachable') throw Error('missing throw');
"#,
    );
    assert!(
        code.contains("throw new Error") && !code.contains("=>"),
        "{code}"
    );
}

#[test]
fn branch_initializers_preserve_evaluation_and_shadowed_writes() {
    let code = execute(
        r#"
export fn choose(flag: boolean, read: () -> number): number {
    const n = if flag { const first = read()
 first + read() } else { 2 }
    let total = 0
    total = if flag { const total = n + 4
 total * 2 } else { n }
    total
}
"#,
        r#"
let count = 0;
if (choose(false, () => ++count) !== 2 || count) throw Error('unselected');
if (choose(true, () => ++count) !== 14 || count !== 2) throw Error('order or scope');
"#,
    );
    assert!(code.contains("let n: number;"), "{code}");
}
