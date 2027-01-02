use std::process::Command;
use tangi_core::{
    checker::{self, Checker},
    codegen::Codegen,
    diagnostic::Severity,
    parser::Parser,
};

fn emit(source: &str) -> String {
    let program = Parser::new(source).parse_program().expect("parse");
    let (diagnostics, types, invalid, shadowed) = Checker::new().check_full(&program);
    assert!(
        diagnostics.iter().all(|d| d.severity != Severity::Error),
        "{diagnostics:?}"
    );
    let typed = checker::lower_to_typed(program, &types, &invalid, &shadowed, &Default::default());
    let output = Codegen::new().preview_lowering(&typed);
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    output.code
}

fn strict_run(source: &str, driver: &str) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("ownership.ts");
    std::fs::write(&file, format!("{}\nfunction assert(value: boolean): void {{ if (!value) throw Error('assertion failed'); }}\nconst hostProcess = (globalThis as unknown as {{ process: {{ exitCode: number; on(event: string, handler: (error: unknown) => void): void; once(event: string, handler: (error: unknown) => void): void }} }}).process;\n{driver}", emit(source))).unwrap();
    let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules/typescript/bin/tsc");
    let checked = Command::new("bun")
        .arg(tsc)
        .args([
            "--strict",
            "--declaration",
            "--skipLibCheck",
            "--target",
            "ES2023",
            "--module",
            "commonjs",
            "--outDir",
        ])
        .arg(dir.path().join("js"))
        .arg(&file)
        .output()
        .expect("TypeScript required");
    assert!(
        checked.status.success(),
        "{}{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
    let executed = Command::new("node")
        .arg(dir.path().join("js/ownership.js"))
        .output()
        .expect("Node required");
    assert!(
        executed.status.success(),
        "{}",
        String::from_utf8_lossy(&executed.stderr)
    );
}

#[test]
fn r1_native_promise_methods_keep_rejection_cleanup_and_direct_return_order() {
    strict_run(
        r#"
export fn rejection(value: Promise<number>): Promise<number> { value.catch((_error) => 0) }
export fn mapped(value: Promise<number>): Promise<string> { value.then((_number) => "42") }
export fn cleanup(value: Promise<number>, action: () -> ()): Promise<number> { value.finally(action) }
export fn direct(make: () -> Promise<number>): Promise<number> { make() }
"#,
        r#"
(async () => {
    const events: string[] = [];
    const original = Promise.resolve(7);
    assert(direct(() => original) === original);
    const failure = Error('synchronous');
    let escaped: unknown;
    try { direct(() => { throw failure; }); } catch (error) { escaped = error; }
    assert(escaped === failure);
    assert(await rejection(Promise.reject(Error('rejected'))) === 0);
    assert(await mapped(Promise.resolve(42)) === '42');
    assert(await cleanup(original, () => { events.push('cleanup'); }) === 7);
    const marker = Error('cleanup');
    let caught: unknown;
    try { await cleanup(original, () => { throw marker; }); } catch (error) { caught = error; }
    assert(caught === marker && events.join(',') === 'cleanup');
})().catch(error => { console.error(error); hostProcess.exitCode = 1; });
"#,
    );
}

#[test]
fn named_promise_join_starts_in_order_and_preserves_names() {
    strict_run(
        r#"
export fn join(user: () -> Promise<string>, roles: () -> Promise<Array<string>>): Promise<{ user: string, roles: Array<string> }> {
    Promise.props({ user: user(), roles: roles() })
}
export fn values(): Promise<{ count: number, label: string }> { Promise.props({ count: 3, label: "ready" }) }
"#,
        r#"
(async () => {
    const events: string[] = [];
    let userDone!: (value: string) => void;
    const pending = new Promise<string>(resolve => { userDone = resolve; });
    const joined = join(() => { events.push('user'); return pending; }, () => { events.push('roles'); return Promise.resolve(['admin']); });
    assert(events.join(',') === 'user,roles');
    userDone('Ada');
    const result = await joined;
    assert(result.user === 'Ada' && result.roles[0] === 'admin');
    assert(Object.keys(result).join(',') === 'user,roles');
    assert(JSON.stringify(await values()) === '{"count":3,"label":"ready"}');
    // @ts-expect-error names and heterogeneous payloads must not be widened
    const wrong: { user: number; roles: string[] } = result;
})().catch(error => { console.error(error); hostProcess.exitCode = 1; });
"#,
    );
}

#[test]
fn explicit_ownership_observes_rejection_and_reports_handler_failure_to_host() {
    strict_run(
        r#"
export fn ignore(value: Promise<number>): () { Promise.ignore(value) }
export fn detach(value: Promise<number>, handler: (unknown) -> ()): () { Promise.detach(value, handler) }
"#,
        r#"
(async () => {
    const unhandled: unknown[] = [];
    const host: unknown[] = [];
    hostProcess.on('unhandledRejection', error => { unhandled.push(error); });
    hostProcess.once('uncaughtException', error => { host.push(error); });
    const rejected = Error('rejected'), failed = Error('handler');
    let observed: unknown;
    assert(ignore(Promise.reject(rejected)) === undefined);
    assert(detach(Promise.reject(rejected), error => { observed = error; throw failed; }) === undefined);
    await new Promise(resolve => setTimeout(resolve, 0));
    assert(observed === rejected && host[0] === failed && unhandled.length === 0);
})().catch(error => { console.error(error); hostProcess.exitCode = 1; });
  "#,
    );
}

#[test]
fn optional_invocations_keep_receiver_and_skip_absent_arguments() {
    strict_run(
        r#"
type Receiver = { value: number, run: (number) -> number }
type MaybeMethod = { run: Option<(number) -> number> }
export fn invoke(operation: Option<(number) -> number>, effect: () -> number): Option<number> { operation?.(effect()) }
export fn receiver(object: Option<Receiver>, effect: () -> number): Option<number> { object?.run(effect()) }
export fn method(object: MaybeMethod, effect: () -> number): Option<number> { object.run?.(effect()) }
export fn extracted(object: Receiver): (number) -> number { object.run }
export fn index(values: Option<Array<number>>, effect: () -> number): Option<number> { values?.[effect()] }
"#,
        r#"
let effects = 0;
const effect = () => { effects++; return 2; };
assert(invoke(undefined, effect) === undefined);
assert(receiver(undefined, effect) === undefined);
assert(method({run: undefined}, effect) === undefined);
assert(index(undefined, effect) === undefined && effects === 0);
let reads = 0;
const object = { value: 5, get run() { reads++; return function(this: {value: number} | undefined, number: number) { return (this?.value ?? -100) + number; }; } };
assert(receiver(object, effect) === 7 && reads === 1 && effects === 1);
assert(method({run: number => number * 3}, effect) === 6);
assert(invoke(number => number + 1, effect) === 3);
assert(index([4, 5, 6], effect) === 6);
const unbound = extracted(object);
assert(unbound(2) === -98);
// @ts-expect-error absence remains visible in the declaration
const wrong: number = invoke(undefined, effect);
"#,
    );
}

#[test]
fn ownership_and_optional_contract_diagnostics() {
    let source = r#"
fn accepts(callback: () -> ()): () { callback() }
async fn work(): number { 1 }
export fn floating(): () {
    work()
    ()
}
export fn callback(): () { accepts(work) }
"#;
    let program = Parser::new(source).parse_program().unwrap();
    let diagnostics = Checker::new().check(&program);
    assert!(
        diagnostics
            .iter()
            .any(|d| d.code.as_deref() == Some("W009")),
        "{diagnostics:?}"
    );
    assert!(
        diagnostics
            .iter()
            .any(|d| d.code.as_deref() == Some("W014")),
        "{diagnostics:?}"
    );
    assert!(
        !diagnostics.iter().any(|d| d.severity == Severity::Error),
        "{diagnostics:?}"
    );
    for source in [
        "export fn wrong(value: Promise<number>) { value.payload }",
        "type Present = { present: number }\nexport fn wrong(value: Option<Present>) { value?.missing }",
        "type Callable = { run: () -> number }\nexport fn wrong(value: Option<Callable>) { (value?.run)() }",
        "export fn wrong() { Promise.detach(Promise.resolve(1)) }",
        "export fn wrong() { Promise.props(1) }",
    ] {
        let program = Parser::new(source).parse_program().unwrap();
        let diagnostics = Checker::new().check(&program);
        assert!(
            diagnostics.iter().any(|d| d.severity == Severity::Error),
            "{source}: {diagnostics:?}"
        );
    }
}

#[test]
fn native_callable_operations_keep_this_and_bound_prefix() {
    strict_run(
        r#"
export fn call(operation: (number) -> number, receiver: unknown, number: number): number { operation.call(receiver, number) }
export fn apply(operation: (number) -> number, receiver: unknown, number: number): number { operation.apply(receiver, (number,)) }
export fn bind(operation: (number, number) -> number, receiver: unknown, first: number): (number) -> number { operation.bind(receiver, first) }
"#,
        r#"
function one(this: {value: number}, number: number) { return this.value + number; }
function two(this: {value: number}, first: number, second: number) { return this.value + first * 10 + second; }
assert(call(one, {value: 5}, 2) === 7);
assert(apply(one, {value: 5}, 2) === 7);
const bound = bind(two, {value: 5}, 2);
assert(bound(3) === 28);
// @ts-expect-error a bound prefix removes that parameter from the result
bound(2, 3);
"#,
    );
}

#[test]
fn native_promise_handlers_allow_omission_and_adopt_callback_promises() {
    strict_run(
        r#"
export fn omitted(value: Promise<number>): Promise<number> { value.then().catch().finally() }
export fn rejected(value: Promise<number>): Promise<number> { value.then(None, (_error) => 4) }
export fn adopted(value: Promise<number>): Promise<string> { value.then((_number) => Promise.resolve("ready")) }
"#,
        r#"
(async () => {
    assert(await omitted(Promise.resolve(2)) === 2);
    assert(await rejected(Promise.reject(Error('failure'))) === 4);
    assert(await adopted(Promise.resolve(2)) === 'ready');
})().catch(error => { console.error(error); hostProcess.exitCode = 1; });
"#,
    );
}

#[test]
fn optional_syntax_survives_formatter_round_trip() {
    for source in [
        "export fn invoke(op: Option<(number) -> number>) { op?.(2) }",
        "type Entry = { field: number }\nexport fn member(value: Option<Entry>) { value?.field }",
        "export fn index(values: Option<Array<number>>) { values?.[0] }",
        "type Methods = { run: Option<() -> number> }\nexport fn method(value: Methods) { value.run?.() }",
        "type Child = { field: number }\ntype Parent = { child: Child }\nexport fn chain(value: Option<Parent>) { value?.child.field }",
    ] {
        let formatted =
            tangi_core::formatter::format_with_error(source).expect("safe optional formatting");
        assert_eq!(
            tangi_core::formatter::format_with_error(&formatted).unwrap(),
            formatted
        );
        emit(&formatted);
    }
}

#[test]
fn optional_generic_and_named_calls_keep_contracts_and_source_argument_order() {
    strict_run(
        r#"
fn combine(first: number, second: number): number { first * 10 + second }
fn identity<T>(value: T): T { value }
export fn named(effect: (number) -> number): Option<number> { combine?.(second: effect(2), first: effect(1)) }
export fn generic(): Option<number> { identity?.<number>(3) }
"#,
        r#"
const events: number[] = [];
assert(named(value => { events.push(value); return value; }) === 12);
assert(events.join(',') === '2,1');
assert(generic() === 3);
"#,
    );
}

#[test]
fn optional_partials_capture_once_preserve_this_and_skip_absent_arguments() {
    strict_run(
        r#"
type Receiver = { value: number, run: (number, number) -> number }
type MaybeMethod = { value: number, run: Option<(number, number) -> number> }
export fn partial(operation: Option<(number, number) -> number>, effect: () -> number): Option<(number) -> number> { operation?.(_, effect()) }
export fn receiverPartial(load: () -> Option<Receiver>, effect: () -> number): Option<(number) -> number> { load()?.run(_, effect()) }
export fn methodPartial(object: MaybeMethod, effect: () -> number): Option<(number) -> number> { object.run?.(_, effect()) }
fn identity<T>(value: T): T { value }
export fn genericPartial(): Option<(number) -> number> { identity?.<number>(_) }
fn combine(first: number, second: number): number { first * 10 + second }
export fn namedPartial(effect: () -> number): Option<(number) -> number> { combine?.(second: effect(), first: _) }
"#,
        r#"
let effects = 0;
const effect = () => { effects++; return 2; };
assert(partial(undefined, effect) === undefined);
assert(receiverPartial(() => undefined, effect) === undefined);
assert(methodPartial({value: 1, run: undefined}, effect) === undefined);
assert(effects === 0);
const plain = partial((left, right) => left + right, effect);
assert(plain?.(3) === 5 && plain?.(4) === 6 && effects === 1);
let loads = 0, reads = 0;
const object = {value: 10, get run() {
    reads++;
    return function(this: {value: number}, left: number, right: number) {
        return this.value + left + right;
    };
}};
const saved = receiverPartial(() => { loads++; return object; }, effect);
object.value = 20;
assert(saved?.(3) === 25 && saved?.(4) === 26);
assert(loads === 1 && reads === 1 && effects === 2);
const method = methodPartial(object, effect);
assert(method?.(1) === 23 && reads === 2 && effects === 3);
let threw = false;
try { receiverPartial(() => ({value: 0, run: undefined} as unknown as typeof object), effect); }
catch { threw = true; }
assert(threw && effects === 3);
const generic: ((value: number) => number) | undefined = genericPartial();
assert(generic?.(7) === 7);
const named = namedPartial(effect);
assert(named?.(3) === 32 && named?.(4) === 42 && effects === 4);
// @ts-expect-error a partial optional call can itself be absent
const required: (value: number) => number = partial(undefined, effect);
"#,
    );
}

#[test]
fn optional_partial_awaited_capture_stays_in_the_owning_frame() {
    strict_run(
        r#"
export async fn partial(operation: Option<(number, number) -> number>, effect: () -> Promise<number>): Option<(number) -> number> {
    operation?.(_, (effect() |> await))
}
"#,
        r#"
(async () => {
    let effects = 0;
    const effect = async () => { effects++; return 2; };
    assert(await partial(undefined, effect) === undefined && effects === 0);
    const saved = await partial((left, right) => left + right, effect);
    assert(saved?.(3) === 5 && saved?.(4) === 6 && effects === 1);
})().catch(error => { console.error(error); hostProcess.exitCode = 1; });
"#,
    );
}

#[test]
fn optional_void_calls_are_unit_and_work_in_catch_branches() {
    strict_run(
        r#"
export fn send(handler: Option<(unknown) -> ()>, error: unknown): () { handler?.(error) }
export fn recover(action: () -> (), handler: Option<(unknown) -> ()>): () {
    try { action() } catch (error) { handler?.(error) }
}
"#,
        r#"
let calls = 0;
const failure = Error('failure');
assert(send(undefined, failure) === undefined);
assert(send(error => { assert(error === failure); calls++; }, failure) === undefined);
assert(recover(() => { throw failure; }, undefined) === undefined);
assert(recover(() => { throw failure; }, error => { assert(error === failure); calls++; }) === undefined);
assert(calls === 2);
"#,
    );
}

#[test]
fn always_throwing_rejection_handlers_preserve_the_promised_payload() {
    strict_run(
        r#"
export fn rethrow<T>(value: Promise<T>): Promise<T> {
    value.catch((error) => { throw error })
}
export fn branched(value: Promise<number>, first: boolean): Promise<number> {
    value.catch((error) => { if first { throw error } else { throw error } })
}
"#,
        r#"
(async () => {
    const payload = { count: 2 };
    const typed: Promise<{count: number}> = rethrow(Promise.resolve(payload));
    assert(await typed === payload);
    const failure = Error('original');
    for (const result of [rethrow(Promise.reject(failure)), branched(Promise.reject(failure), true), branched(Promise.reject(failure), false)]) {
        let caught: unknown;
        try { await result; } catch (error) { caught = error; }
        assert(caught === failure);
    }
})().catch(error => { console.error(error); hostProcess.exitCode = 1; });
"#,
    );
}
