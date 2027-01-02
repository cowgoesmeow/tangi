//! Consumer-visible stdlib contracts, checked as strict TypeScript before execution.
use std::process::Command;
use tangi_core::checker::{self, Checker};
use tangi_core::codegen::Codegen;
use tangi_core::diagnostic::Severity;
use tangi_core::parser::Parser;

fn emit(source: &str) -> String {
    let program = Parser::new(source).parse_program().expect("source parses");
    let (diagnostics, types, invalid, shadowed) = Checker::new().check_full(&program);
    assert!(
        diagnostics.iter().all(|d| d.severity != Severity::Error),
        "{diagnostics:?}"
    );
    let typed = checker::lower_to_typed(program, &types, &invalid, &shadowed, &Default::default());
    let emitted = Codegen::new().preview_lowering(&typed);
    assert!(emitted.diagnostics.is_empty(), "{:?}", emitted.diagnostics);
    emitted.code
}

#[test]
fn primitive_parsers_are_strict_trimmed_typed_and_total() {
    strict_run(
        r#"export fn decimal(text: string): Result<number, ParseError> { Number.parse(text) }
export fn integer(text: string): Result<number, ParseError> { text |> Number.parseInteger }
export fn large(text: string): Result<bigint, ParseError> { BigInt.parse(text) }
export fn flag(text: string): Result<boolean, ParseError> { Boolean.parse(text) }
export fn message(error: ParseError): string { error.message }
export fn at(xs: Array<number>, index: number): Option<number> { Array.at(xs, index) }"#,
        r#"
for (const [text, expected] of [[' +1.25e2 ', 125], ['-.5', -.5], ['1.', 1], ['-0', -0]] as const) {
  const parsed = decimal(text); assert(parsed.ok && Object.is(parsed.value, expected));
}
for (const text of ['', ' ', '0x10', '0b10', 'Infinity', '-Infinity', 'NaN', '1e999', '12px', '1_000', '1e', '.']) {
  const parsed = decimal(text); assert(!parsed.ok && message(parsed.error).includes(text));
}
for (const text of ['1.0', '1e2', '0x10', '12px', '', '9007199254740992', '-9007199254740992']) assert(!integer(text).ok);
for (const text of [' +42 ', '-9007199254740991', '9007199254740991', '-0']) {
  const parsed = integer(text); assert(parsed.ok && Object.is(parsed.value, Number(text)));
}
const big = large(' +9007199254740993123456789 ');
assert(big.ok && big.value === 9007199254740993123456789n);
for (const text of ['', '0x10', '1n', '1.0', '1e2', '+ 1']) assert(!large(text).ok);
for (const text of [' true ', 'TRUE', 'TrUe']) { const parsed = flag(text); assert(parsed.ok && parsed.value === true); }
for (const text of [' false ', 'FALSE', 'FaLsE']) { const parsed = flag(text); assert(parsed.ok && parsed.value === false); }
for (const text of ['', '1', '0', 'yes', 'truthy', 'nottrue', 'true false']) assert(!flag(text).ok);
equal(at([1, 2, 3], -1), 3); equal(at([1, 2, 3], -3), 1);
equal(at([1, 2, 3], -4), undefined); equal(at([], -1), undefined);
equal(at([1, 2, 3], -1.9), 3); equal(at([1, 2, 3], 1.9), 2);
equal(at([1], NaN), 1); equal(at([1], Infinity), undefined);
"#,
    );
}

#[test]
fn capture_and_throw_preserve_values_and_mapper_failures() {
    strict_run(
        r#"export fn capture(run: () -> number): Result<number, unknown> { Result.try(run) }
export fn mapped(run: () -> number, map: (unknown) -> string): Result<number, string> { run |> Result.try(mapErr: map) }
export fn normalized(run: () -> number): Result<number, Error> { Result.try(run, mapErr: Error.fromUnknown) }
export fn asynchronous(run: () -> Promise<number>): Promise<Result<number, unknown>> { Result.try(run) }
export fn mixed(run: () -> number | Promise<number>): Promise<Result<number, unknown>> { run |> Result.try }
export fn nested(run: () -> Result<number, string>): Result<Result<number, string>, unknown> { Result.try(run) }
export fn unwrap(value: Result<number, Error>): number { value.orThrow() }
export fn unwrapMapped(value: Result<number, string>): number { value |> Result.orThrow(Error.fromUnknown) }
export fn option(value: Option<number>, fail: () -> string): number { value.orThrow(fail) }
export fn normalize(value: unknown): Error { Error.fromUnknown(value) }
export fn captureMethod(run: () -> number): Result<number, unknown> { run.try() }"#,
        r#"
equal(capture(() => 4), {ok:true,value:4});
equal(captureMethod(() => 5), {ok:true,value:5});
const original = new Error('original');
const captured = capture(() => { throw original });
assert(!captured.ok && captured.error === original);
const scalar = capture(() => { throw 'scalar' });
assert(!scalar.ok && scalar.error === 'scalar');
for (const value of [null, undefined, {}, 7]) {
  const result = capture(() => { throw value });
  assert(!result.ok && result.error === value);
}
const normalizedScalar = normalized(() => { throw 'scalar' });
assert(!normalizedScalar.ok && normalizedScalar.error instanceof Error && normalizedScalar.error.message === 'scalar');
let calls = 0;
equal(mapped(() => { throw 7 }, value => { calls++; return String(value) }), {ok:false,error:'7'});
equal(calls, 1);
const marker = {};
try { mapped(() => { throw 7 }, () => { calls++; throw marker }); assert(false) } catch (e) { assert(e === marker) }
equal(calls, 2);
const syncFailure = asynchronous(() => { throw original });
assert(syncFailure instanceof Promise);
void syncFailure.then(result => { assert(!result.ok && result.error === original) });
void asynchronous(() => Promise.reject(original)).then(result => { assert(!result.ok && result.error === original) });
for (const value of [null, undefined, 'async']) {
  void asynchronous(() => Promise.reject(value)).then(result => { assert(!result.ok && result.error === value) });
}
assert(mixed(() => 8) instanceof Promise);
void mixed(() => 8).then(result => equal(result, {ok:true,value:8}));
equal(nested(() => ({ok:false,error:'nested'})), {ok:true,value:{ok:false,error:'nested'}});
equal(unwrap({ok:true,value:3}), 3);
try { unwrap({ok:false,error:original}); assert(false) } catch (e) { assert(e === original) }
try { unwrapMapped({ok:false,error:'raw'}); assert(false) } catch (e) { assert(e instanceof Error && e.message === 'raw') }
equal(option(0, () => { throw marker }), 0);
try { option(undefined, () => 'missing'); assert(false) } catch (e) { equal(e, 'missing') }
assert(normalize(original) === original);
equal(normalize(Object.create(null)).message, 'unprintable thrown value');
"#,
    );
}

#[test]
fn result_or_throw_requires_mapping_non_error_payloads() {
    for source in [
        "fn unwrap(value: Result<number, string>) { Result.orThrow(value) }",
        "fn unwrap(value: Result<number, unknown>) { value.orThrow() }",
        "fn unwrap(value: Result<number, string>) { value |> Result.orThrow }",
    ] {
        let program = Parser::new(source).parse_program().expect("source parses");
        let (diagnostics, ..) = Checker::new().check_full(&program);
        assert!(
            diagnostics
                .iter()
                .any(|diagnostic| diagnostic.severity == Severity::Error
                    && diagnostic.message.contains("requires an Error payload")),
            "{source}: {diagnostics:?}"
        );
    }
}

#[test]
fn capture_rejects_an_asynchronous_error_mapper() {
    let program = Parser::new(
        "fn capture(run: () -> number, map: (unknown) -> Promise<string>) { Result.try(run, map) }",
    )
    .parse_program()
    .expect("source parses");
    let (diagnostics, ..) = Checker::new().check_full(&program);
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.severity == Severity::Error
                && diagnostic.message.contains("synchronous error mapper")),
        "{diagnostics:?}"
    );
}

#[test]
fn contracts_and_properties_replay_and_preserve_the_failure() {
    strict_run(
        r#"export fn withdraw(stock: number, quantity: number): number {
    Contract.requires(quantity > 0, "positive order")
    const left = stock - quantity
    Contract.invariant(left >= 0, "stock cannot be negative")
    Contract.ensures(left + quantity == stock, "stock must balance")
    left
}
export fn numbers(seed: number, count: number, check: (number) -> boolean) { Property.integers(seed, count, check) }
export fn lists(seed: number, check: (Array<number>) -> boolean) { seed |> Property.arrays(50, check) }
export fn post(ok: boolean) { ok |> Contract.ensures("balanced") }
struct Checks { requires: (number) -> number }
export fn shadow(Contract: Checks): number { Contract.requires(2) + (3 |> Contract.requires) }
export fn globals(globalThis: number, Error: number, Math: number, Number: number) {
    Property.integers(17, 3, (n) => n == 0)
    Contract.requires(false, "contract")
}
export fn labelled(Error: number) { Contract.invariant(false, "shadowed") }
"#,
        r#"
function failed(run: () => void): string {
  try { run() } catch (e) { return String(e) }
  throw Error('did not reject');
}
equal(withdraw(5, 2), 3);
assert(failed(() => withdraw(3, 0)).includes('Contract.requires: positive order'));
assert(failed(() => withdraw(3, 4)).includes('Contract.invariant: stock cannot be negative'));
assert(failed(() => post(false)).includes('Contract.ensures: balanced'));
const seen: number[] = [];
numbers(0, 100, n => { seen.push(n); return true });
equal(seen.length, 100);
equal(seen.slice(1, 6), [-1, 0, 1, -32768, 32767]);
assert(seen.some(n => n > 0) && seen.some(n => n < 0));
for (const [seed, count] of [[-1, 1], [1.5, 1], [4294967296, 1], [0, 0], [1, 1.5], [2, 10001]]) {
  assert(failed(() => numbers(seed, count, () => true)).includes('RangeError'));
}
const witness = () => failed(() => numbers(17, 200, n => Math.abs(n) < 10));
equal(witness(), witness());
assert(/seed=17 case=1 original=-?\d+ reduced=-?10: predicate returned false/.test(witness()));
const problem = failed(() => lists(17, xs => { const length = xs.length; xs.length = 0; return length < 2; }));
assert(problem.includes('reduced=[0,0]'));
const thrown = failed(() => numbers(9, 3, n => { post(n === 0); return true }));
equal(shadow({requires: n => n * 2}), 10);
assert(failed(() => globals(0, 0, 0, 0)).includes('reduced=-1:'));
assert(failed(() => labelled(0)).includes('Contract.invariant: shadowed'));
assert(failed(() => numbers(1, 3, () => { throw Object.create(null) })).includes('reduced=0: unprintable thrown value'));
assert(thrown.includes('Contract.ensures: balanced') && /reduced=-?1:/.test(thrown));
"#,
    );
}

#[test]
fn module_bindings_cannot_replace_the_property_generator() {
    strict_run(
        r#"const globalThis = 1
const Math = 2
const Number = 3
const Array = 4
export fn run() { Property.integers(17, 7, (n) => n == 0) }"#,
        r#"let failure = "";
try { run() } catch (e) { failure = String(e) }
assert(failure.includes('seed=17 case=1') && failure.includes('reduced=-1:'));"#,
    );
}

#[test]
fn declared_owner_methods_win_and_unbound_model_functions_are_callable() {
    strict_run(
        r#"struct Model { value: number }
impl Model {
    fn replay(n: number): number { n + 1 }
    fn explore(n: number): number { n * 2 }
}
export fn direct(): number { Model.replay(42) }
export fn piped(): number { 42 |> Model.explore }
export fn mapped(): Array<number> { Array.map([1, 2], Model.replay) }"#,
        "equal(direct(), 43); equal(piped(), 84); equal(mapped(), [2,3]);",
    );
    strict_run(
        r#"export fn throughAlias(): number {
    const visit = Model.explore
    visit(2, 1, 0, (s, a) => 1 - s, (s) => true)
}"#,
        "equal(throughAlias(), 2);",
    );
}

#[test]
fn finite_model_reports_shortest_replayable_traces() {
    strict_run(
        r#"export fn search(n: number, k: number, start: number, step: (number, number) -> number, valid: (number) -> boolean): number {
    Model.explore(n, k, start, step, valid)
}
export fn replay(path: Array<number>): number {
    Model.replay(5, 2, 0, (s, a) => s + a + 1, (s) => s != 4, path)
}"#,
        r#"const add = (s: number, a: number) => s + a + 1;
const ok = () => true;
function rejected(run: () => number, reason: string) {
  try { run() } catch (e) { if (!String(e).includes(reason)) throw e; return; }
  throw Error('accepted: ' + reason);
}
const witness = 'initial=0 actions=[1,1] state=4: invariant failed';
rejected(() => search(5, 2, 0, add, s => s !== 4), witness);
rejected(() => replay([1,1,0]), witness);
equal(replay([]), 0);
equal(replay([0,1]), 3);
rejected(() => replay([0,2]), 'invalid replay action at index 1');
rejected(() => search(2, 1, 0, add, () => false), 'actions=[] state=0');
rejected(() => search(4, 2, 0, add, s => s !== 3), 'actions=[0,1] state=3');
rejected(() => search(2, 1, 0, add, ok), 'actions=[0,0] state=1: transition returned an invalid state');
rejected(() => search(2, 1, 0, () => { throw Error('fault') }, ok), 'actions=[0] state=0: threw: Error: fault');
rejected(() => search(2, 1, 0, add, s => { if (s) throw Error('fault'); return true }), 'actions=[0] state=1: threw: Error: fault');
for (const [n,k,s] of [[0,1,0],[1,0,0],[4097,1,0],[1,65,0],[1,1,1],[1,1,-1],[2,1,0.5]])
  rejected(() => search(n,k,s,add,ok), 'expected 1..4096');
let calls = 0;
equal(search(4096, 64, 4095, (s,a) => { calls++; return (s+a)%4096 }, ok), 4096);
equal(calls, 4096*64);
equal(search(8, 2, 5, s => s, ok), 1);"#,
    );
}

#[test]
fn intrinsic_operands_keep_precedence_and_fallback_reads_keep_source_order() {
    strict_run(
        r#"struct Edge { source: () -> Option<number>, missing: () -> number }
export fn nonempty(ids: Array<number>): boolean { !Array.isEmpty(ids) }
export fn choose(edge: Edge): number { edge.source() |> Option.unwrapOrElse(edge.missing) }
export fn eager(edge: Edge): number { Option.unwrapOr(edge.source(), edge.missing()) }
export fn named(r#class: string): string { const r#return = r#class
    r#return }"#,
        r#"
assert(!nonempty([]) && nonempty([1]));
equal(named("escaped"), "escaped");
let log: string[] = [];
let current: number | undefined = 0;
const edge = {
  source() { log.push("source"); return current; },
  get missing() { log.push("read"); return function(this: unknown) {
    log.push(this === edge ? "method" : "callback"); return 19;
  }; }
};
equal(choose(edge), 0);
equal(log, ["source", "read"]);
log = [];
equal(eager(edge), 0);
equal(log, ["source", "read", "method"]);
log = [];
current = undefined;
equal(choose(edge), 19);
equal(log, ["source", "read", "callback"]);
"#,
    );
}

fn strict_run(source: &str, driver: &str) {
    strict_run_many(&[source], driver);
}

fn strict_run_many(sources: &[&str], driver: &str) {
    run_many_with_options(sources, driver, &["--strict"]);
}

fn run_many_with_options(sources: &[&str], driver: &str, compiler_options: &[&str]) {
    let dir = tempfile::tempdir().expect("temporary directory");
    let assertions = r#"
function equal(actual: unknown, expected: unknown): void {
    if (JSON.stringify(actual) !== JSON.stringify(expected)) {
        throw Error(`expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}`);
    }
}
function assert(value: boolean): void { if (!value) throw Error("assertion failed"); }
"#;
    let files: Vec<_> = sources
        .iter()
        .enumerate()
        .map(|(index, source)| {
            let file = dir.path().join(if index == 0 {
                "audit.ts".to_string()
            } else {
                format!("audit{index}.ts")
            });
            let code = emit(source);
            let code = if index == 0 {
                format!("{code}\n{assertions}\n{driver}")
            } else {
                code
            };
            std::fs::write(&file, code).unwrap();
            file
        })
        .collect();
    let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules/typescript/bin/tsc");
    let checked = Command::new("bun")
        .arg(tsc)
        .args(compiler_options)
        .args([
            "--declaration",
            "--skipLibCheck",
            "--target",
            "ES2023",
            "--lib",
            "ESNext,DOM,DOM.Iterable",
            "--module",
            "commonjs",
            "--outDir",
        ])
        .arg(dir.path().join("js"))
        .args(&files)
        .output()
        .expect("TypeScript is required");
    assert!(
        checked.status.success(),
        "{}{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
    let output = Command::new("node")
        .arg(dir.path().join("js/audit.js"))
        .output()
        .expect("Node is required");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn shorthand_callbacks_preserve_rhs_and_arithmetic() {
    strict_run(
        r#"
struct User { id: number, active: boolean }
export fn skippedAnd(rhs: () -> boolean): Array<boolean> {
    [User { id: 1, active: false }] |> Array.map(.active && rhs())
}
export fn skippedOr(rhs: () -> boolean): Array<boolean> {
    [User { id: 1, active: true }] |> Array.map(.active || rhs())
}
export fn evaluatedAnd(rhs: () -> boolean): Array<boolean> {
    [User { id: 1, active: true }] |> Array.map(.active && rhs())
}
export fn evaluatedOr(rhs: () -> boolean): Array<boolean> {
    [User { id: 1, active: false }] |> Array.map(.active || rhs())
}
export fn arithmetic(): Array<number> {
    [User { id: 3, active: true }] |> Array.map(.id + 2)
}
export fn captures(_x: User): Array<boolean> {
    [User { id: 1, active: false }] |> Array.map(.active || (_x.id == 1))
}
export fn capturesEquality(_x: User): Array<boolean> {
    [User { id: 1, active: false }] |> Array.map(.id == _x.id)
}
fn _nested(_f: () -> Promise<boolean>): boolean { true }
export fn nestedAwait(pending: Promise<boolean>): Array<boolean> {
    [User { id: 1, active: true }]
        |> Array.map(.active && _nested(() => Promise.resolve(pending |> await)))
}
"#,
        r#"
const rhs = () => { throw Error("RHS evaluated"); };
equal(skippedAnd(rhs), [false]);
equal(skippedOr(rhs), [true]);
equal(arithmetic(), [5]);
equal(captures({ id: 2, active: true }), [false]);
equal(capturesEquality({ id: 2, active: true }), [false]);
equal(nestedAwait(Promise.resolve(true)), [true]);
for (const evaluate of [evaluatedAnd, evaluatedOr]) {
    let caught = false;
    try { evaluate(rhs); } catch { caught = true; }
    assert(caught);
}
"#,
    );
}

#[test]
fn bracket_index_preserves_safe_payloads_absence_and_tuple_options() {
    strict_run(
        r#"
type Count = number
export fn get(xs: Array<Count>, index: number): Option<number> { xs[index] }
export fn tuple(xs: (Option<number>, number)): Option<number> { xs[0] }
"#,
        r#"
equal(get([0, 7], 0), 0);
equal(get([0, 7], 1), 7);
assert(get([], 0) === undefined);
assert(get([7], -1) === undefined);
assert(get([7], 5) === undefined);
equal(tuple([0, 1]), 0);
assert(tuple([undefined, 1]) === undefined);
"#,
    );
}

#[test]
fn cart_reducers_infer_accumulators_from_the_seed_in_every_call_form() {
    strict_run(
        r#"
struct CartItem { price: number, quantity: number }
struct Totals { subtotal: number, count: number }
export fn piped(items: Array<CartItem>) {
    items |> Array.reduce((acc, item) => Totals {
        subtotal: acc.subtotal + item.price * item.quantity,
        count: acc.count + item.quantity,
    }, Totals { subtotal: 0, count: 0 })
}
export fn bare(items: Array<CartItem>) {
    items |> reduce((acc, item) => Totals {
        subtotal: acc.subtotal + item.price * item.quantity,
        count: acc.count + item.quantity,
    }, Totals { subtotal: 0, count: 0 })
}
export fn direct(items: Array<CartItem>) {
    Array.reduce(items, (acc, item) => Totals {
        subtotal: acc.subtotal + item.price * item.quantity,
        count: acc.count + item.quantity,
    }, Totals { subtotal: 0, count: 0 })
}
export fn hole(items: Array<CartItem>) {
    items |> Array.reduce(_, (acc, item) => Totals {
        subtotal: acc.subtotal + item.price * item.quantity,
        count: acc.count + item.quantity,
    }, Totals { subtotal: 0, count: 0 })
}
export fn tupled(items: Array<CartItem>) {
    items |> Array.reduce((acc, item) => (
        acc[0] + item.price * item.quantity,
        acc[1] + item.quantity,
    ), (0, 0))
}
export fn tupleBare(items: Array<CartItem>) {
    items |> reduce((acc, item) => (
        acc[0] + item.price * item.quantity,
        acc[1] + item.quantity,
    ), (0, 0))
}
export fn tupleDirect(items: Array<CartItem>) {
    Array.reduce(items, (acc, item) => (
        acc[0] + item.price * item.quantity,
        acc[1] + item.quantity,
    ), (0, 0))
}
export fn tupleHole(items: Array<CartItem>) {
    items |> Array.reduce(_, (acc, item) => (
        acc[0] + item.price * item.quantity,
        acc[1] + item.quantity,
    ), (0, 0))
}
export fn annotated(items: Array<CartItem>) {
    items |> Array.reduce((acc: (number, number), item: CartItem) => (
        acc[0] + item.price * item.quantity,
        acc[1] + item.quantity,
    ), (0, 0))
}
export fn pairs(items: Array<CartItem>) {
    items |> Array.map((item) => (item.price, item.quantity))
}
export fn directPairs(items: Array<CartItem>) {
    Array.map(items, (item) => (item.price, item.quantity))
}
"#,
        r#"
for (const totals of [piped, bare, direct, hole]) {
    const result: { subtotal: number; count: number } = totals([
        { price: 12, quantity: 2 }, { price: 3, quantity: 4 }
    ]);
    equal(result, { subtotal: 36, count: 6 });
    equal(totals([]), { subtotal: 0, count: 0 });
}
for (const totals of [tupled, tupleBare, tupleDirect, tupleHole, annotated]) {
    const tuple: [number, number] = totals([{ price: 12, quantity: 2 }]);
    equal(tuple, [24, 2]);
    equal(totals([]), [0, 0]);
}
for (const map of [pairs, directPairs]) {
    const result: [number, number][] = map([{ price: 12, quantity: 2 }]);
    equal(result, [[12, 2]]);
}
"#,
    );
}

#[test]
fn stdlib_tuple_output_context_does_not_narrow_callback_inputs() {
    strict_run(
        r#"
const pairs = [(1, 2)]
export const swapped = pairs |> Array.map((p) => (p[1], p[0]))
export const direct = Array.map(pairs, (p) => (p[1], p[0]))
export const projected = pairs |> Array.map((p) => (p[0], p[1]))
export const copied = pairs |> Array.map((p) => p)
export const directCopied = Array.map(pairs, (p) => p)
export fn shortened(xs: Array<number>) { xs |> Array.from((n) => n > 0) }
"#,
        r#"
const piped: [number, number][] = swapped;
const qualified: [number, number][] = direct;
equal(piped, [[2, 1]]);
equal(qualified, [[2, 1]]);
equal(projected, [[1, 2]]);
const identity: [number, number][] = copied;
const directIdentity: [number, number][] = directCopied;
equal(identity, [[1, 2]]);
equal(directIdentity, [[1, 2]]);
assert(copied[0] === pairs[0]);
assert(directCopied[0] === pairs[0]);
const flags: boolean[] = shortened([-1, 2]);
equal(flags, [false, true]);
"#,
    );
}

#[test]
fn stdlib_tuple_identity_preserves_unannotated_tuple_bindings() {
    strict_run(
        r#"
const pair = (1, 2)
const alias = pair
const pairs = [pair, alias]
export const copied = pairs |> Array.map((p) => p)
export const direct = Array.map(pairs, (p) => p)
export const swapped = pairs |> Array.map((p) => (p[1], p[0]))
export fn local() {
    const pair = (3, 4)
    const pairs = [pair]
    pairs |> Array.map((p) => p)
}
export fn replace(xs: Array<number>) {
    let pairs = [(1, 2)]
    pairs = Array.map(xs, (n) => (n, n))
    pairs
}
export fn replaceNested(xs: Array<number>) {
    let groups = [[(1, 2)]]
    groups = [Array.map(xs, (n) => (n, n))]
    groups
}
"#,
        r#"
const identity: [number, number][] = copied;
const directIdentity: [number, number][] = direct;
const swap: [number, number][] = swapped;
const localIdentity: [number, number][] = local();
equal(identity, [[1, 2], [1, 2]]);
equal(directIdentity, [[1, 2], [1, 2]]);
equal(swap, [[2, 1], [2, 1]]);
equal(localIdentity, [[3, 4]]);
equal(replace([3, 5]), [[3, 3], [5, 5]]);
equal(replaceNested([3, 5]), [[[3, 3], [5, 5]]]);
assert(copied[0] === pair);
assert(copied[1] === pair);
assert(direct[0] === pair);
"#,
    );
}

#[test]
fn stdlib_filter_map_calls_are_isolated_between_script_files() {
    strict_run_many(
        &[
            "const first = Array.filterMap([1, 2], (n) => Some(n * 2))",
            "const second = Array.filterMap([3, 4], (n) => Some(n * 3))",
        ],
        "equal(first, [2, 4]);",
    );
}

#[test]
fn stdlib_filter_map_preserves_composed_nullable_types_and_null_checking_modes() {
    let source = r#"
type Mapper = (number) -> Option<number | null>
type Exclude = number
export const shadowedUtility: Exclude = 7
export const emptyLiteral = Array.filterMap([], (n) => Some(1))
export fn emptyLiteralReturn(): Array<number> { Array.filterMap([], (n) => Some(1)) }
export fn emptyLiteralPipe(): Array<number> { [] |> Array.filterMap((n) => Some(1)) }
export fn buckets(xs: Array<number>): Array<Array<number>> {
    Array.filterMap(xs, (n) => Some([]))
}
export fn selectedBuckets(xs: Array<number>): Array<Array<number>> {
    xs |> Array.filterMap((n) => if n > 0 { Some([]) } else { None })
}
struct Box<T> { value: T }
export fn boxed<T>(xs: Array<T>) {
    Array.filterMap(xs, (x) => Some(Box { value: x }))
}
export fn composed(xs: Array<number>, mapper: Mapper) {
    Array.filterMap(Array.filterMap(xs, mapper), (n) => Some(n))
}
export fn local(xs: Array<number>, mapper: Mapper) {
    const mapped = xs |> Array.filterMap(mapper)
    mapped |> Array.filterMap((n) => Some(n))
}
export fn typed(xs: Array<number>, mapper: Mapper) {
    Array.filterMap(xs, (n: number) => mapper(n))
}
export fn double(xs: Array<number>): Array<number> {
    Array.filterMap(xs, (n: number) => Some(n * 2))
}
export fn empty(xs: Array<number>): Array<number> {
    Array.filterMap(xs, (n: number) => if n > 0 { Some(n * 2) } else { None })
}
export async fn awaited(source: () -> Promise<Array<number>>): Array<number> {
    Array.filterMap(source() |> await, (n: number) => Some(n * 2))
}
"#;
    let driver = r#"
for (const filter of [composed, local, typed]) {
    const result: (number | null)[] = filter([1, 2, 3], n => n === 1 ? null : n === 2 ? undefined : n);
    equal(result, [null, 3]);
    const declared: ReturnType<typeof filter> = [null, 3];
    equal(declared, [null, 3]);
}
equal(double([1, 2, 3]), [2, 4, 6]);
equal(double([]), []);
equal(empty([-1, 0, 2]), [4]);
equal(empty([]), []);
equal(shadowedUtility, 7);
equal(emptyLiteral, []);
equal(emptyLiteralReturn(), []);
equal(emptyLiteralPipe(), []);
const nested: number[][] = buckets([1, 2]);
equal(nested, [[], []]);
assert(nested[0] !== nested[1]);
equal(buckets([]), []);
equal(selectedBuckets([-1, 0, 1, 2]), [[], []]);
equal(selectedBuckets([]), []);
equal(boxed([undefined, null, 0, false, ""]),
    [{ value: undefined }, { value: null }, { value: 0 }, { value: false }, { value: "" }]);
equal(boxed([]), []);
const records = [{ value: 1 }, { value: 2 }];
const kept = boxed(records);
assert(kept[0].value === records[0] && kept[1].value === records[1]);
const events: string[] = [];
const waiting = awaited(async () => { events.push("source"); return [1, 2]; });
events.push("after-call");
waiting.then(result => {
    equal(result, [2, 4]);
    equal(events, ["source", "after-call"]);
});
"#;
    for options in [
        &["--strict"][..],
        &["--strictNullChecks", "--noImplicitAny", "false"][..],
    ] {
        run_many_with_options(&[source], driver, options);
    }
}

#[test]
fn stdlib_options_preserve_null_and_only_omit_undefined() {
    strict_run(
        r#"
type Payload = number | null
const defaultPayload: Payload = 9
export fn mapped(x: Option<Payload>) { Option.map(x, (v) => v) }
export fn flatMapped(x: Option<Payload>) { Option.flatMap(x, (v) => Some(v)) }
export fn fallback(x: Option<Payload>) { Option.unwrapOr(x, 9) }
export fn lazyFallback(x: Option<Payload>, f: () -> Payload) { Option.unwrapOrElse(x, f) }
export fn some(x: Option<Payload>) { Option.isSome(x) }
export fn none(x: Option<Payload>) { Option.isNone(x) }
export fn result(x: Option<Payload>) { Option.toResult(x, "missing") }
export fn lazyResult(x: Option<Payload>, f: () -> string) { Option.toResultElse(x, f) }
export fn filtered(x: Option<Payload>) { Option.filter(x, (v) => true) }
export fn rejected(x: Option<Payload>) { Option.filter(x, (v) => false) }
export fn alternative(x: Option<Payload>) { Option.or(x, Some(9)) }
export fn lazyAlternative(x: Option<Payload>, f: () -> Option<Payload>) { Option.orElse(x, f) }
export fn mapOr(x: Option<Payload>) { Option.mapOr(x, defaultPayload, (v) => v) }
export fn guard(x: Option<Payload>) { Option.guard(x, defaultPayload, (v) => v) }
export fn zipped(x: Option<Payload>, y: Option<Payload>) { Option.zip(x, y) }
export fn inspected(x: Option<Payload>, f: (Payload) -> ()) { Option.inspect(x, f) }
export fn error(x: Option<Payload>) { Option.toErr(x) }
export fn all(xs: Array<Option<Payload>>) { Option.all(xs) }
export fn firstPresent(xs: Array<Option<Payload>>) { Option.any(xs) }
export fn values(xs: Array<Option<Payload>>) { Option.values(xs) }
export fn find(xs: Array<Option<Payload>>) { Array.findMap(xs, (v) => v) }
export fn collect(xs: Array<Option<Payload>>) { Array.filterMap(xs, (v) => v) }
export fn head(xs: Array<Payload>) { Array.head(xs) }
export fn at(xs: Array<Payload>, i: number) { Array.at(xs, i) }
export fn fromNullable(x: number | null): Option<number> { Option.fromNullable(x) }
export fn toNullable(x: Option<number>): number | null { Option.toNullable(x) }
export fn lookupMap(xs: Map<string, Payload>, key: string) { Map.get(xs, key) }
export fn lookupRecord(xs: Record<string, Payload>, key: string) { Record.get(xs, key) }
export fn numericKeys(xs: Record<number, Payload>): Array<string> { Record.keys(xs) }
export fn numericEntries(xs: Record<number, Payload>): Array<(string, Payload)> { Record.entries(xs) }
export const constructed = Some(null)
"#,
        r#"
assert(constructed === null);
for (const f of [mapped, flatMapped, filtered]) {
    assert(f(null) === null);
    assert(f(undefined) === undefined);
    assert(f(0) === 0);
}
for (const f of [fallback, alternative, mapOr, guard]) {
    assert(f(null) === null);
    assert(f(undefined) === 9);
}
assert(some(null) && !none(null) && !some(undefined) && none(undefined));
assert(rejected(null) === undefined);
equal(result(null), { ok: true, value: null });
equal(result(undefined), { ok: false, error: "missing" });
equal(error(null), { ok: false, error: null });
equal(error(undefined), { ok: true });
let calls = 0;
const fallbackFn = () => { calls++; return 9; };
assert(lazyFallback(null, fallbackFn) === null && calls === 0);
assert(lazyFallback(undefined, fallbackFn) === 9 && calls === 1);
assert(lazyAlternative(null, fallbackFn) === null && calls === 1);
assert(lazyAlternative(undefined, fallbackFn) === 9 && calls === 2);
equal(lazyResult(null, () => { throw Error("unexpected fallback"); }), { ok: true, value: null });
equal(lazyResult(undefined, () => "missing"), { ok: false, error: "missing" });
let inspectedValue: unknown = 1;
assert(inspected(null, v => { inspectedValue = v; }) === null && inspectedValue === null);
inspected(undefined, () => { throw Error("unexpected inspect"); });
equal(zipped(null, 0), [null, 0]);
assert(zipped(null, undefined) === undefined);
equal(all([null, 0]), [null, 0]);
assert(all([null, undefined]) === undefined);
equal(all([]), []);
assert(firstPresent([undefined, null, 0]) === null);
assert(firstPresent([]) === undefined);
equal(values([undefined, null, 0]), [null, 0]);
assert(find([undefined, null, 0]) === null);
assert(find([]) === undefined);
equal(collect([undefined, null, 0]), [null, 0]);
assert(head([null]) === null && at([null], 0) === null);
assert(head([]) === undefined && at([], 0) === undefined);
assert(lookupMap(new Map([["present", null]]), "present") === null);
assert(lookupMap(new Map([["present", null]]), "missing") === undefined);
assert(lookupRecord({ present: null }, "present") === null);
assert(lookupRecord({ present: null }, "missing") === undefined);
assert(lookupRecord({}, "toString") === undefined);
equal(numericKeys({ 5: null }), ["5"]);
equal(numericEntries({ 5: null }), [["5", null]]);
assert(fromNullable(null) === undefined && fromNullable(0) === 0);
const nullable: number | null = toNullable(undefined);
assert(nullable === null && toNullable(0) === 0);
"#,
    );
}

#[test]
fn stdlib_audit_arrays_have_total_chunks_and_sound_zip_and_from() {
    strict_run(
        r#"
export fn chunks(xs: Array<number>, n: number): Array<Array<number>> { xs |> Array.chunk(n) }
export fn zip(xs: Array<number>, ys: Array<string>): Array<(number, string)> { xs |> Array.zip(ys) }
export fn zipDirect(xs: Array<number>, ys: Array<string>) { Array.zip(xs, ys) }
export fn indexed(xs: Array<number>): Array<number> { xs |> Array.from((n, i) => n + i) }
export fn build(left: () -> Array<number>, right: () -> Array<string>) { left() |> Array.zip(right()) }
export const literalChunks = [1, 2, 3] |> Array.chunk(2)
export const emptyChunks = [] |> Array.chunk(2)
export const literalZip = [1, 2] |> Array.zip(["a"])
export const emptyZip = [] |> Array.zip([])
"#,
        r#"
const xs = [1, 2, 3, 4, 5];
equal(chunks(xs, 2), [[1, 2], [3, 4], [5]]);
for (const n of [0, -1, 1.5, NaN, Infinity, -Infinity]) equal(chunks(xs, n), []);
equal(chunks([], 2), []);
equal(chunks(xs, 10), [xs]);
equal(xs, [1, 2, 3, 4, 5]);
for (const f of [zip, zipDirect]) {
    equal(f([1, 2], ["a"]), [[1, "a"]]);
    equal(f([1], ["a", "b"]), [[1, "a"]]);
    equal(f([], ["a"]), []);
    equal(f([1], []), []);
}
equal(indexed([10, 10, 10]), [10, 11, 12]);
const iterableToArray = <T>(xs: Iterable<T>): T[] => Array.from(xs);
function* numbers(): Generator<number> { yield 10; yield 10; }
equal(indexed(iterableToArray(numbers())), [10, 11]);
equal(literalChunks, [[1, 2], [3]]);
equal(emptyChunks, []);
equal(literalZip, [[1, "a"]]);
equal(emptyZip, []);
const calls: string[] = [];
equal(build(() => { calls.push("left"); return [1, 2]; }, () => { calls.push("right"); return ["a"]; }), [[1, "a"]]);
equal(calls, ["left", "right"]);
"#,
    );
}

#[test]
fn stdlib_array_count_visits_present_items_once() {
    strict_run(
        r#"
export fn direct(xs: Array<number>, test: (number) -> boolean) { Array.count(xs, test) }
export fn piped(xs: Array<number>, test: (number) -> boolean) { xs |> Array.count(test) }
type Predicate = (number) -> boolean
export fn ordered(xs: () -> Array<number>, test: () -> Predicate) { xs() |> Array.count(test()) }
export const countBoth = Array.count(_, _)
export const countAll = Array.count(_, () => true)
export const positiveOnly = Array.count(_, (n: number) => n > 0)
export fn countMatching(test: (number) -> boolean) { Array.count(_, test) }
export fn forResults(xs: Array<Result<number, string>>) { Array.count(xs, _) }
export fn forPairs(xs: Array<(number, string)>) { Array.count(xs, _) }
export const countWith = Array.count([1, 2, 3], _)
export const positive = [-1, 0, 3] |> Array.count((value) => value > 0)
"#,
        r#"
const oddCount: number = countWith(n => n % 2 !== 0);
equal(oddCount, 2);
equal(countAll([0, 1, 2]), 3);
equal(positiveOnly([-1, 0, 1]), 1);
equal(countBoth([1, 0], n => n > 0), 1);
equal(countBoth(["", "yes"], s => s.length > 0), 1);
equal(countMatching(n => n > 1)([0, 1, 2]), 1);
equal(forResults([{ok: true, value: 1}, {ok: false, error: "bad"}])(item => item.ok), 1);
equal(forPairs([[2, "ok"], [0, "skip"]])(pair => pair[0] > 0 && pair[1] === "ok"), 1);
const result: number = positive;
equal(result, 1);
for (const count of [direct, piped]) {
    const xs = [0, 1, 2, 3];
    const visited: number[] = [];
    delete xs[1];
    equal(count(xs, n => { visited.push(n); xs.push(4); return n % 2 === 0; }), 2);
    equal(visited, [0, 2, 3]);
    equal(count([], () => { throw Error('visited empty input'); }), 0);
}
const order: string[] = [];
equal(ordered(() => { order.push('array'); return [0, 1]; },
    () => { order.push('factory'); return n => { order.push(String(n)); return false; }; }), 0);
equal(order, ['array', 'factory', '0', '1']);
"#,
    );
}

#[test]
fn stdlib_array_find_map_infers_and_short_circuits_in_expression_order() {
    strict_run(
        r#"
type Mapper = (number) -> Option<string>
export fn direct(xs: Array<number>, f: (number) -> Option<string | null>) { Array.findMap(xs, f) }
export fn piped(xs: Array<number>, f: (number) -> Option<string | null>) { xs |> Array.findMap(f) }
export const inferredDirect = Array.findMap([1, 2], (n) => if n > 1 { Some("found") } else { None })
export const inferredPipe = [1, 2] |> Array.findMap((n) => if n > 1 { Some("found") } else { None })
export const zero = [1, 2] |> Array.findMap((n) => Some(n - 1))
export const falsity = Array.findMap([1, 2], (n) => Some(n > 2))
export fn ordered(left: () -> Array<number>, right: () -> Mapper) {
    Array.findMap(left(), right())
}
export fn orderedPipe(left: () -> Array<number>, right: () -> Mapper) {
    left() |> Array.findMap(right())
}
export fn capture(_a: Array<number>, _f: string) { Array.findMap(_a, (n) => Some(_f)) }
"#,
        r#"
const inferred: (string | undefined)[] = [inferredDirect, inferredPipe];
equal(inferred, ["found", "found"]);
assert(zero === 0 && falsity === false);
equal(capture([1], "outer"), "outer");
for (const find of [direct, piped]) {
    const visited: number[] = [];
    assert(find([1, 2, 3], n => { visited.push(n); return n === 2 ? "" : undefined; }) === "");
    equal(visited, [1, 2]);
    assert(find([1, 2], () => null) === null);
    assert(find([1, 2], () => undefined) === undefined);
    assert(find([], () => { throw Error("empty array called mapper"); }) === undefined);
}
for (const find of [ordered, orderedPipe]) {
    const calls: string[] = [];
    const value: string | undefined = find(
        () => { calls.push("items"); return [1, 2, 3]; },
        () => { calls.push("mapper"); return n => { calls.push(`visit:${n}`); return n === 2 ? "ok" : undefined; }; }
    );
    equal(value, "ok");
    equal(calls, ["items", "mapper", "visit:1", "visit:2"]);
    const emptyCalls: string[] = [];
    assert(find(
        () => { emptyCalls.push("items"); return []; },
        () => { emptyCalls.push("mapper"); return () => { throw Error("empty visit"); }; }
    ) === undefined);
    equal(emptyCalls, ["items", "mapper"]);
}
"#,
    );
}

#[test]
fn stdlib_filter_map_preserves_iterator_and_callback_effects() {
    strict_run(
        r#"
type Mapper = (number) -> Option<number | null>
export fn direct(xs: Array<number>, mapper: Mapper) { Array.filterMap(xs, mapper) }
export fn piped(xs: Array<number>, mapper: Mapper) { xs |> Array.filterMap(mapper) }
export fn inline(xs: Array<number>, mapper: Mapper) { Array.filterMap(xs, (n) => mapper(n)) }
export fn mappedLoop(xs: Array<number>, mapper: (number) -> number): Array<number> {
    Array.filterMap(xs, (n) => Some(mapper(n)))
}
export fn typedLoop(xs: Array<number>, mapper: (number) -> number): Array<number> {
    xs |> Array.filterMap((n: number) => Some(mapper(n)))
}
export fn loopSource(source: () -> Array<number>, mapper: (number) -> number): Array<number> {
    Array.filterMap(source(), (n) => Some(mapper(n)))
}
export fn ordered(left: () -> Array<number>, right: () -> Mapper) { Array.filterMap(left(), right()) }
export fn orderedPipe(left: () -> Array<number>, right: () -> Mapper) { left() |> Array.filterMap(right()) }
export const falsity = Array.filterMap([1, 2], (n) => if n == 1 { Some(false) } else { None })
export const emptyString = [1] |> Array.filterMap((n) => Some(""))
export fn captured(_a: Array<number>, _f: number) { Array.filterMap(_a, (n) => Some(n + _f)) }
export fn partial(right: () -> Mapper) { Array.filterMap(_, right()) }
export fn stages(xs: Array<number>, mapper: (number) -> number, visit: (number) -> number) {
    xs |> Array.filterMap((n) => Some(mapper(n))) |> Array.map(visit)
}
export fn indexed(xs: Array<number>) { xs |> Array.from((n, i) => n + i) }
"#,
        r#"
equal(captured([1, 2], 10), [11, 12]);
equal(falsity, [false]);
equal(emptyString, [""]);
// Preserve the callback's actual nullable payload in inferred declarations.
const actualReturn: ReturnType<typeof direct> = [null, 1];
const expectedReturn: (number | null)[] = actualReturn;
equal(expectedReturn, [null, 1]);
let factories = 0;
const selected = partial(() => { factories++; return n => n; });
assert(factories === 1);
equal(selected([1, 2]), [1, 2]);
equal(selected([3]), [3]);
assert(factories === 1);
const sourceEvents: string[] = [];
equal(loopSource(
    () => { sourceEvents.push("source"); return [1, 2]; },
    n => { sourceEvents.push(`visit:${n}`); return n * 2; }
), [2, 4]);
equal(sourceEvents, ["source", "visit:1", "visit:2"]);
sourceEvents.length = 0;
equal(loopSource(
    () => { sourceEvents.push("source"); return []; },
    () => { throw Error("empty loop callback"); }
), []);
equal(sourceEvents, ["source"]);
const sourceFailure = Error("loop source");
try {
    loopSource(() => { throw sourceFailure; }, () => { throw Error("early mapper"); });
    throw Error("did not throw");
} catch (error) { assert(error === sourceFailure); }
const stageEvents: string[] = [];
equal(stages([1, 2, 3], n => {
    stageEvents.push(`filter:${n}`);
    return n * 2;
}, n => { stageEvents.push(`map:${n}`); return n + 1; }), [3, 5, 7]);
equal(stageEvents, ["filter:1", "filter:2", "filter:3", "map:2", "map:4", "map:6"]);
const stageFailure = Error("first stage");
stageEvents.length = 0;
try {
    stages([1, 2, 3], n => {
        stageEvents.push(`filter:${n}`);
        if (n === 2) throw stageFailure;
        return n;
    }, n => { stageEvents.push(`map:${n}`); return n; });
    throw Error("did not throw");
} catch (error) { assert(error === stageFailure); }
equal(stageEvents, ["filter:1", "filter:2"]);
equal(indexed([10, 10, 10]), [10, 11, 12]);
const large = Array.from({length: 16384}, (_, i) => i);
equal(direct(large, n => n % 2 === 0 ? n * 3 : undefined),
    large.filter(n => n % 2 === 0).map(n => n * 3));
for (const filter of [direct, piped, inline]) {
    equal(filter(large, n => n % 2 === 0 ? n * 3 : undefined),
        large.filter(n => n % 2 === 0).map(n => n * 3));
    equal(filter([0, 1, 2], n => n === 1 ? undefined : n), [0, 2]);
    // The existing operation removes undefined, not null.
    const nullable = filter([1], () => null);
    assert(nullable.length === 1 && nullable[0] === null);
}
for (const filter of [direct, piped, inline, mappedLoop, typedLoop]) {
    equal(filter(large, n => n * 2), large.map(n => n * 2));
    equal(filter([], () => { throw Error("empty callback"); }), []);
    const sparse = [1, , 3] as number[];
    const visited: unknown[] = [];
    equal(filter(sparse, n => { visited.push(n); return n; }), [1, 3]);
    equal(visited, [1, undefined, 3]);
    const growing = [1, 2];
    equal(filter(growing, n => { if (n === 1) growing.push(3); return n; }), [1, 2, 3]);
    const custom = [1, 2];
    custom[Symbol.iterator] = function* (): Generator<number, undefined, unknown> { yield 7; yield 8; return undefined; };
    equal(filter(custom, n => n), [7, 8]);
    const sentinel = Error("mapper failure");
    let closed = false;
    custom[Symbol.iterator] = function* (): Generator<number, undefined, unknown> { try { yield 7; yield 8; return undefined; } finally { closed = true; } };
    try { filter(custom, () => { throw sentinel; }); throw Error("did not throw"); }
    catch (error) { assert(error === sentinel); }
    assert(closed);
    equal(filter([9], n => { equal(filter([1], x => x), [1]); return n; }), [9]);
}
for (const filter of [ordered, orderedPipe]) {
    const events: string[] = [];
    equal(filter(
        () => { events.push("array"); return [1, 2]; },
        () => { events.push("mapper"); return n => { events.push(`visit:${n}`); return n; }; }
    ), [1, 2]);
    equal(events, ["array", "mapper", "visit:1", "visit:2"]);
    events.length = 0;
    equal(filter(
        () => { events.push("array"); return []; },
        () => { events.push("mapper"); return () => { throw Error("empty callback"); }; }
    ), []);
    equal(events, ["array", "mapper"]);
    const sentinel = Error("array failure");
    try {
        filter(() => { throw sentinel; }, () => { throw Error("evaluated mapper too early"); });
        throw Error("did not throw");
    } catch (error) { assert(error === sentinel); }
}
"#,
    );
}

#[test]
fn stdlib_audit_maps_and_sets_keep_identity_and_insertion_order() {
    strict_run(
        r#"
export fn removeKey(xs: Map<number, string>, key: number) { xs |> Map.without(key) }
export fn removeItem(xs: Set<number>, item: number) { xs |> Set.without(item) }
export fn values(xs: Map<string, number>): Map<string, string> { xs |> Map.mapValues((v, k) => `${k}:${v}`) }
export fn selected(xs: Map<string, number>) { xs |> Map.filter((v, k) => v > 1 && k != "skip") }
export fn mapped(xs: Set<number>): Set<string> { xs |> Set.map((v) => if v > 1 { "many" } else { "one" }) }
export fn filtered(xs: Set<number>) { xs |> Set.filter((v) => v > 1) }
export fn direct(xs: Map<string, number>) { Map.mapValues(xs, (v, k) => `${k}:${v}`) }
export fn bare(xs: Set<number>) { xs |> map((v) => v + 1) |> filter((v) => v > 2) }
export fn removeGeneric<K, V>(xs: Map<K, V>, key: K): Map<K, V> { xs |> Map.without(key) }
export fn removeGenericItem<T>(xs: Set<T>, item: T): Set<T> { xs |> Set.without(item) }
type Scores = Map<string, number>
export fn aliasValues(xs: Scores) { xs |> Map.mapValues((v, k) => `${k}:${v}`) }
"#,
        r#"
const originalMap = new Map([[NaN, "nan"], [0, "zero"], [1, "one"]]);
const removedMap = removeKey(originalMap, NaN);
assert(!removedMap.has(NaN) && originalMap.has(NaN));
equal([...removedMap], [[0, "zero"], [1, "one"]]);
assert(!removeKey(originalMap, -0).has(0));
const originalSet = new Set([NaN, 0, 1]);
const removedSet = removeItem(originalSet, NaN);
assert(!removedSet.has(NaN) && originalSet.has(NaN));
equal([...removedSet], [0, 1]);
assert(!removeItem(originalSet, -0).has(0));
const m = new Map([["first", 2], ["second", 1], ["skip", 3]]);
equal([...values(m)], [["first", "first:2"], ["second", "second:1"], ["skip", "skip:3"]]);
equal([...direct(m)], [...values(m)]);
equal([...selected(m)], [["first", 2]]);
equal([...m], [["first", 2], ["second", 1], ["skip", 3]]);
const s = new Set([1, 2, 3]);
equal([...mapped(s)], ["one", "many"]);
equal([...filtered(s)], [2, 3]);
equal([...bare(s)], [3, 4]);
equal([...s], [1, 2, 3]);
equal([...values(new Map())], []);
equal([...mapped(new Set())], []);
equal([...aliasValues(m)], [...values(m)]);
const key = {id: 1};
const otherKey = {id: 1};
const objectMap = new Map([[key, "same"], [otherKey, "distinct"]]);
equal([...removeGeneric(objectMap, key).values()], ["distinct"]);
equal([...objectMap.values()], ["same", "distinct"]);
const objectSet = new Set([key, otherKey]);
assert(removeGenericItem(objectSet, key).has(otherKey));
assert(!removeGenericItem(objectSet, key).has(key) && objectSet.has(key));
"#,
    );
}

#[test]
fn stdlib_audit_strings_and_lazy_unwrap_preserve_existing_contracts() {
    strict_run(
        r#"
export fn replace(s: string) { s |> String.replace("a", "x") }
export fn replaceAll(s: string) { s |> String.replaceAll("a", "x") }
export fn empty(s: string) { s |> String.isEmpty }
export fn replacement(s: string, search: string, value: string) { String.replaceAll(s, search, value) }
export fn requireNumber(value: Option<number>, missing: () -> string): Result<number, string> { value |> Option.toResultElse(missing) }
export fn requireDirect(value: Option<number>, missing: () -> string) { Option.toResultElse(value, missing) }
export fn optional(value: Option<number>, fallback: () -> number): number { value |> Option.unwrapOrElse(fallback) }
export fn result(value: Result<number, string>, fallback: (string) -> number): number { value |> Result.unwrapOrElse(fallback) }
export fn directOptional(value: Option<number>, fallback: () -> number) { Option.unwrapOrElse(value, fallback) }
export fn directResult(value: Result<number, string>, fallback: (string) -> number) { Result.unwrapOrElse(value, fallback) }
export fn bare(value: Option<number>) { value |> unwrapOrElse(() => 9) }
export fn characters(s: string): Array<string> { s |> String.toArray }
export fn indexedCharacters(s: string): Array<string> { s |> String.toArray |> Array.from((ch, index) => `${index}:${ch}`) }
"#,
        r#"
for (const required of [requireNumber, requireDirect]) {
    let calls = 0;
    const missing = () => { calls++; return "missing"; };
    equal(required(0, missing), {ok: true, value: 0});
    equal(calls, 0);
    equal(required(undefined, missing), {ok: false, error: "missing"});
    equal(calls, 1);
}
equal(replace("aba"), "xba");
equal(replaceAll("aba"), "xbx");
equal(replacement("aba", "", "-"), "-a-b-a-");
equal(replacement("aa", "a", "$&!"), "a!a!");
equal(replacement("aa", "z", "x"), "aa");
assert(empty("") && !empty(" ") && !empty("😀"));
for (const f of [optional, directOptional]) {
    let calls = 0;
    const fallback = () => { calls++; return 7; };
    equal(f(0, fallback), 0);
    equal(calls, 0);
    equal(f(undefined, fallback), 7);
    equal(calls, 1);
}
for (const f of [result, directResult]) {
    const calls: string[] = [];
    const fallback = (error: string) => { calls.push(error); return error.length; };
    equal(f({ok: true, value: 0}, fallback), 0);
    equal(calls, []);
    equal(f({ok: false, error: "bad"}, fallback), 3);
    equal(calls, ["bad"]);
}
equal(bare(undefined), 9);
equal(bare(0), 0);
equal(characters("a😀é"), ["a", "😀", "é"]);
equal(characters(""), []);
equal(indexedCharacters("a😀é"), ["0:a", "1:😀", "2:é"]);
"#,
    );
}

#[test]
fn stdlib_audit_rejects_invalid_input_and_callback_types() {
    for source in [
        "const bad = Array.from(42, (n, i) => n + i)",
        "const bad = Array.from([1, 2], (n: string, i: number) => n)",
        "fn bad(xs: Map<number>) { xs }",
        "fn bad(xs: Set<number, string>) { xs }",
        "const bad = Map.fromArray([(\"a\", 1)]) |> Map.mapValues((v: string, k: number) => k)",
        "const bad = Set.fromArray([1]) |> Set.filter((n) => n + 1)",
        "fn bad(value: Option<number>) { value |> Option.toResultElse(1) }",
        "fn bad(value: Option<number>) { value |> Option.unwrapOrElse(() => \"wrong\") }",
        "fn bad(value: Result<number, string>) { value |> Result.unwrapOrElse((e: number) => e) }",
    ] {
        let program = Parser::new(source).parse_program().expect("source parses");
        let diagnostics = Checker::new().check_full(&program).0;
        assert!(
            diagnostics.iter().any(|d| d.severity == Severity::Error),
            "{source}"
        );
    }
}

#[test]
fn stdlib_audit_expressions_preserve_precedence_and_concrete_result_branches() {
    strict_run(
        r#"
export fn optionPlus(value: Option<number>): number { Option.unwrapOrElse(value, () => 4) + 1 }
export fn optionProduct(value: Option<number>): number { 2 * (value |> Option.unwrapOrElse(() => 4)) }
export fn resultPlus(value: Result<number, string>): number { Result.unwrapOrElse(value, (error) => String.length(error)) + 1 }
export fn replaceSum(a: string, b: string): string { String.replaceAll(a + b, "a", "x") }
export fn nonempty(value: string): boolean { !String.isEmpty(value) }
export fn concreteErr(fallback: (string) -> number): number { Result.unwrapOrElse(Err("bad"), fallback) + 1 }
export fn concreteOk(fallback: (string) -> number): number { Result.unwrapOrElse(Ok(3), fallback) + 1 }
export const literalErr = Result.unwrapOrElse(Err("bad"), (error: string) => String.length(error))
export const literalOk = Result.unwrapOrElse(Ok(3), (error: string) => String.length(error))
"#,
        r#"
equal(optionPlus(3), 4);
equal(optionPlus(undefined), 5);
equal(optionProduct(3), 6);
equal(optionProduct(undefined), 8);
equal(resultPlus({ok: true, value: 3}), 4);
equal(resultPlus({ok: false, error: "bad"}), 4);
equal(replaceSum("aba", "a"), "xbxx");
assert(!nonempty("") && nonempty("text"));
const calls: string[] = [];
const fallback = (error: string) => { calls.push(error); return error.length; };
equal(concreteErr(fallback), 4);
equal(calls, ["bad"]);
equal(concreteOk(fallback), 4);
equal(calls, ["bad"]);
equal(literalErr, 3);
equal(literalOk, 3);
"#,
    );
}

#[test]
fn stdlib_audit_collection_templates_do_not_capture_source_names() {
    strict_run(
        r#"
export fn zipNames(_a: Array<number>, _b: Array<string>) { Array.zip(_a, _b) }
export fn chunkNames(_a: Array<number>, _n: number) { Array.chunk(_a, _n) }
export fn removeMapName(_m: Map<string, number>, key: string) { Map.without(_m, key) }
export fn removeSetName(_s: Set<number>, value: number) { Set.without(_s, value) }
export fn mappedCapture(xs: Map<string, number>, _k: string, _v: number) {
    xs |> Map.mapValues((value, key) => `${_k}:${_v}:${key}:${value}`)
}
export fn filteredCapture(xs: Map<string, number>, _k: string, _v: number) {
    xs |> Map.filter((value, key) => value > _v && key != _k)
}
"#,
        r#"
equal(zipNames([1, 2], ["a"]), [[1, "a"]]);
equal(chunkNames([1, 2, 3], 2), [[1, 2], [3]]);
const m = new Map([["a", 1], ["b", 3], ["c", 4]]);
equal([...removeMapName(m, "a")], [["b", 3], ["c", 4]]);
equal([...removeSetName(new Set([1, 2, 3]), 2)], [1, 3]);
equal([...mappedCapture(m, "outer", 9)], [
    ["a", "outer:9:a:1"], ["b", "outer:9:b:3"], ["c", "outer:9:c:4"]
]);
equal([...filteredCapture(m, "b", 2)], [["c", 4]]);
"#,
    );
}

#[test]
fn stdlib_audit_bare_collection_annotations_emit_explicit_unknown_arguments() {
    strict_run(
        r#"
export fn mapIdentity(xs: Map): Map { xs }
export fn setIdentity(xs: Set): Set { xs }
type BareMap = Map
type BareSet = Set
export fn mapAlias(xs: BareMap): BareMap { xs }
export fn setAlias(xs: BareSet): BareSet { xs }
type Containers = { map: Map, set: Set }
export fn containerSizes(xs: Containers): (number, number) {
    (xs.map |> Map.size, xs.set |> Set.size)
}
"#,
        r#"
const m = new Map([["a", 1]]);
const s = new Set([1, 2]);
assert(mapIdentity(m) === m && mapAlias(m) === m);
assert(setIdentity(s) === s && setAlias(s) === s);
equal(containerSizes({map: m, set: s}), [1, 2]);
"#,
    );
}

#[test]
fn stdlib_audit_map_callbacks_can_ignore_key_in_direct_and_piped_calls() {
    strict_run(
        r#"
export fn mapDirect(xs: Map<string, number>): Map<string, string> {
    Map.mapValues(xs, (value: number) => `${value}`)
}
export fn mapPipe(xs: Map<string, number>): Map<string, string> {
    xs |> Map.mapValues((value) => `${value}`)
}
export fn filterDirect(xs: Map<string, number>): Map<string, number> {
    Map.filter(xs, (value) => value > 0)
}
export fn filterPipe(xs: Map<string, number>): Map<string, number> {
    xs |> Map.filter((value: number) => value > 0)
}
export fn mapNamed(xs: Map<string, number>, callback: (number) -> string) {
    xs |> Map.mapValues(callback)
}
export fn filterNamed(xs: Map<string, number>, callback: (number) -> boolean) {
    Map.filter(xs, callback)
}
export fn mapConstant(xs: Map<string, number>) { Map.mapValues(xs, () => "constant") }
export fn filterConstant(xs: Map<string, number>) { xs |> Map.filter(() => true) }
"#,
        r#"
const xs = new Map([["negative", -1], ["zero", 0], ["positive", 2]]);
for (const map of [mapDirect, mapPipe]) {
    equal([...map(xs)], [["negative", "-1"], ["zero", "0"], ["positive", "2"]]);
    equal([...map(new Map())], []);
}
for (const filter of [filterDirect, filterPipe]) {
    equal([...filter(xs)], [["positive", 2]]);
    equal([...filter(new Map())], []);
}
const mappedValues: number[] = [];
equal([...mapNamed(xs, value => { mappedValues.push(value); return `${value}`; })], [...mapPipe(xs)]);
equal(mappedValues, [-1, 0, 2]);
const filteredValues: number[] = [];
equal([...filterNamed(xs, value => { filteredValues.push(value); return value > 0; })], [["positive", 2]]);
equal(filteredValues, [-1, 0, 2]);
equal([...mapConstant(xs)], [["negative", "constant"], ["zero", "constant"], ["positive", "constant"]]);
equal([...filterConstant(xs)], [...xs]);
equal([...xs], [["negative", -1], ["zero", 0], ["positive", 2]]);
"#,
    );
}

#[test]
fn stdlib_audit_set_and_array_callbacks_can_omit_unused_parameters() {
    strict_run(
        r#"
export fn setMapDirect(xs: Set<number>) { Set.map(xs, () => "same") }
export fn setMapPipe(xs: Set<number>) { xs |> Set.map(() => "same") }
export fn setFilterDirect(xs: Set<number>) { Set.filter(xs, () => true) }
export fn setFilterPipe(xs: Set<number>) { xs |> Set.filter(() => true) }
export fn fromDirect(xs: Array<number>) { Array.from(xs, (value: number) => value * 2) }
export fn fromPipe(xs: Array<number>) { xs |> Array.from((value) => value * 2) }
export fn fromConstantDirect(xs: Array<number>) { Array.from(xs, () => 9) }
export fn fromConstantPipe(xs: Array<number>) { xs |> Array.from(() => 9) }
"#,
        r#"
for (const map of [setMapDirect, setMapPipe]) {
    equal([...map(new Set([1, 2, 3]))], ["same"]);
    equal([...map(new Set())], []);
}
for (const filter of [setFilterDirect, setFilterPipe]) {
    equal([...filter(new Set([1, 2, 3]))], [1, 2, 3]);
    equal([...filter(new Set())], []);
}
for (const from of [fromDirect, fromPipe]) {
    equal(from([1, 2, 3]), [2, 4, 6]);
    equal(from([]), []);
}
for (const from of [fromConstantDirect, fromConstantPipe]) {
    equal(from([1, 2, 3]), [9, 9, 9]);
    equal(from([]), []);
}
"#,
    );
}

#[test]
fn stdlib_audit_map_callbacks_visit_an_entry_snapshot() {
    strict_run(
        r#"
export fn mapDirect(xs: Map<string, number>, callback: (number, string) -> number) {
    Map.mapValues(xs, callback)
}
export fn mapPipe(xs: Map<string, number>, callback: (number, string) -> number) {
    xs |> Map.mapValues(callback)
}
export fn filterDirect(xs: Map<string, number>, callback: (number, string) -> boolean) {
    Map.filter(xs, callback)
}
export fn filterPipe(xs: Map<string, number>, callback: (number, string) -> boolean) {
    xs |> Map.filter(callback)
}
"#,
        r#"
for (const map of [mapDirect, mapPipe]) {
    const xs = new Map([["a", 1], ["b", 2], ["c", 3]]);
    const visited: [string, number][] = [];
    const result = map(xs, (value, key) => {
        visited.push([key, value]);
        if (visited.length === 1) {
            xs.set("inserted", 99);
            xs.delete("b");
            xs.set("c", 30);
        }
        return value * 10;
    });
    equal(visited, [["a", 1], ["b", 2], ["c", 3]]);
    equal([...result], [["a", 10], ["b", 20], ["c", 30]]);
    equal([...xs], [["a", 1], ["c", 30], ["inserted", 99]]);
}
for (const filter of [filterDirect, filterPipe]) {
    const xs = new Map([["a", 1], ["b", 2], ["c", 3]]);
    const visited: [string, number][] = [];
    const result = filter(xs, (value, key) => {
        visited.push([key, value]);
        if (visited.length === 1) {
            xs.set("inserted", 99);
            xs.delete("b");
            xs.set("c", 30);
        }
        return value > 1;
    });
    equal(visited, [["a", 1], ["b", 2], ["c", 3]]);
    equal([...result], [["b", 2], ["c", 3]]);
    equal([...xs], [["a", 1], ["c", 30], ["inserted", 99]]);
}
"#,
    );
}

#[test]
fn error_adapters_preserve_domain_failures_and_async_order() {
    strict_run(
        r#"
export enum AppError { Invalid(string), Storage(Error), }
export fn validate(name: string, age: number): Result<string, Array<AppError>> {
    collect {
        const validName = match name {
            "" -> Err("name is required"),
            _ -> Ok(name),
        } |> Result.mapErr(Invalid)?
        const validAge = match age {
            n when n < 18 -> Err("must be an adult"),
            _ -> Ok(age),
        } |> Result.mapErr(Invalid)?
        `${validName}:${validAge}`
    }
}
export fn save(input: Result<string, string>, store: (string) -> Result<number, Error>): Result<number, AppError> {
    const name = input |> Result.mapErr(Invalid)?
    const id = store(name) |> Result.mapErr(Storage)?
    Ok(id)
}
export async fn saveAsync(input: Result<string, string>, store: (string) -> Promise<Result<number, Error>>): Result<number, AppError> {
    const name = input |> Result.mapErr(Invalid)?
    const id = (store(name) |> await) |> Result.mapErr(Storage)?
    Ok(id)
}
export fn requireFlag(value: Option<boolean>, missing: () -> string): Result<boolean, string> {
    value |> Option.toResultElse(missing)
}
export fn requireText(value: Option<string>, missing: () -> string): Result<string, string> {
    value |> Option.toResultElse(missing)
}
export fn transform(value: Result<number, Error>, adapt: (Error) -> Error): Result<number, Error> {
    value |> Result.mapErr(adapt)
}
"#,
        r#"
async function exercise(): Promise<void> {
    type ForeignResult<T> = {ok: true; value: T} | {ok: false; error: Error};
    const normalize = (cause: unknown): Error =>
        cause instanceof Error ? cause : new Error("foreign operation failed", {cause});
    const adapt = <T>(operation: () => T): ForeignResult<T> => {
        try { return {ok: true, value: operation()}; }
        catch (cause) { return {ok: false, error: normalize(cause)}; }
    };
    const adaptAsync = async <T>(operation: () => Promise<T>): Promise<ForeignResult<T>> => {
        try { return {ok: true, value: await operation()}; }
        catch (cause) { return {ok: false, error: normalize(cause)}; }
    };
    equal(validate("", 12), {ok: false, error: [
        {__tag: "Invalid", value: "name is required"},
        {__tag: "Invalid", value: "must be an adult"}
    ]});
    equal(validate("Ada", 18), {ok: true, value: "Ada:18"});
    const root = new Error("database offline", {cause: {code: "ECONNREFUSED"}});
    let calls = 0;
    const store = (_name: string): {ok: false; error: Error} => {
        calls++;
        return {ok: false, error: root};
    };
    const invalid = {ok: false as const, error: "invalid input"};
    equal(save(invalid, store), {ok: false, error: {__tag: "Invalid", value: "invalid input"}});
    equal(await saveAsync(invalid, async name => store(name)),
        {ok: false, error: {__tag: "Invalid", value: "invalid input"}});
    equal(calls, 0);
    for (const result of [
        save(inputForAdapter(), () => adapt<number>(() => { throw root; })),
        await saveAsync(inputForAdapter(), () => adaptAsync<number>(async () => { throw root; }))
    ]) {
        assert(!result.ok && result.error.__tag === "Storage" && result.error.value === root);
    }
    const primitive = {code: "foreign"};
    const normalized = await adaptAsync<number>(async () => { throw primitive; });
    assert(!normalized.ok && normalized.error.cause === primitive);
    equal(adapt(() => 0), {ok: true, value: 0});
    equal(await adaptAsync(async () => 0), {ok: true, value: 0});
    function inputForAdapter(): {ok: true; value: string} { return {ok: true, value: "Ada"}; }
    const input = {ok: true as const, value: "Ada"};
    for (const result of [save(input, store), await saveAsync(input, async name => store(name))]) {
        assert(!result.ok && result.error.__tag === "Storage" && result.error.value === root);
        if (!result.ok && result.error.__tag === "Storage") {
            assert(result.error.value.cause === root.cause);
        }
    }
    equal(calls, 2);
    const events: string[] = [];
    equal(await saveAsync(input, async name => {
        events.push(name);
        await Promise.resolve();
        events.push("saved");
        return {ok: true, value: 0};
    }), {ok: true, value: 0});
    equal(events, ["Ada", "saved"]);
    for (const run of [
        () => save(input, () => { throw root; }),
        () => saveAsync(input, () => { throw root; }),
        () => saveAsync(input, async () => { throw root; }),
        () => transform({ok: false, error: root}, () => { throw root; })
    ]) {
        let caught: unknown;
        try { await run(); } catch (error) { caught = error; }
        assert(caught === root);
    }
    let mapped = 0;
    const ok = {ok: true as const, value: 0};
    assert(transform(ok, error => { mapped++; return error; }) === ok);
    equal(mapped, 0);
    const mappedError = transform({ok: false, error: root}, error => { mapped++; return error; });
    assert(!mappedError.ok && mappedError.error === root);
    equal(mapped, 1);
    let missing = 0;
    const absent = () => { missing++; return "missing"; };
    equal(requireFlag(false, absent), {ok: true, value: false});
    equal(requireText("", absent), {ok: true, value: ""});
    equal(missing, 0);
    // Only undefined represents absence; nullable payloads require an explicit union.
    equal(requireFlag(undefined, absent), {ok: false, error: "missing"});
    equal(requireText(undefined, absent), {ok: false, error: "missing"});
    equal(missing, 2);
}
exercise().catch(error => { console.error(error); throw error; });
"#,
    );
}

#[test]
fn published_error_adapter_recipe_typechecks_as_a_typescript_consumer() {
    let docs = include_str!("../../../docs/site/src/content/docs/docs/reference/stdlib/result.md");
    let recipe = docs
        .split("## Adapt errors once, at the boundary")
        .nth(1)
        .unwrap();
    let block = |marker: &str| {
        recipe
            .split(marker)
            .nth(1)
            .unwrap()
            .split("```")
            .next()
            .unwrap()
    };
    let tangi = block("```tangi\n");
    let typescript: Vec<_> = recipe
        .split("```typescript\n")
        .skip(1)
        .map(|part| part.split("```").next().unwrap())
        .collect();
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("save-name.ts"), emit(tangi)).unwrap();
    let consumer = format!(
        "{}\ndeclare const database: {{ insert(name: string): number; insertAsync(name: string): Promise<number> }};\n{}",
        typescript[0], typescript[1]
    );
    std::fs::write(dir.path().join("consumer.ts"), consumer).unwrap();
    let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules/typescript/bin/tsc");
    let checked = Command::new("bun")
        .arg(tsc)
        .args([
            "--strict",
            "--noEmit",
            "--target",
            "ES2023",
            "--module",
            "esnext",
            "--moduleResolution",
            "bundler",
        ])
        .arg(dir.path().join("consumer.ts"))
        .output()
        .expect("TypeScript is required");
    assert!(
        checked.status.success(),
        "{}{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
}

#[test]
fn fallible_collection_ergonomics_preserve_types_order_and_effects() {
    strict_run(
        r#"
type Mapper = (number) -> Result<boolean, string>
export fn collect(xs: Array<Result<boolean, string>>) { Result.collect(xs) }
export fn collectPipe(xs: Array<Result<boolean, string>>) { xs |> Result.collect }
export fn collectSource(source: () -> Array<Result<boolean, string>>) { Result.collect(source()) }
export fn partition(xs: Array<number>, mapper: Mapper) { Array.partitionMap(xs, mapper) }
export fn partitionPipe(xs: Array<number>, mapper: Mapper) { xs |> Array.partitionMap(mapper) }
export fn ordered(source: () -> Array<number>, factory: () -> Mapper) { Array.partitionMap(source(), factory()) }
export fn orderedPipe(source: () -> Array<number>, factory: () -> Mapper) { source() |> Array.partitionMap(factory()) }
export fn partial(mapper: Mapper) { Array.partitionMap(_, mapper) }
export fn captured(_array: Array<number>, _mapper: string) { Array.partitionMap(_array, (n) => if n > 0 { Ok(_mapper) } else { Err(n) }) }
export const inferred = [0, 1, 2] |> Array.partitionMap((n) => if n > 0 { Ok(n) } else { Err("") })
export const inferredCollect = [0, 1] |> Array.map((n) => if n > 0 { Ok(n) } else { Err(false) }) |> Result.collect
export fn genericCollect<T, E>(xs: Array<Result<T, E>>): Result<Array<T>, Array<E>> { Result.collect(xs) }
export fn genericPartition<T, U, E>(xs: Array<T>, mapper: (T) -> Result<U, E>): (Array<U>, Array<E>) { Array.partitionMap(xs, mapper) }
export fn emptyCollect(): Result<Array<number>, Array<string>> { Result.collect([]) }
export fn emptyPartition(): (Array<number>, Array<string>) { Array.partitionMap([], (n: number) => if n > 0 { Ok(n) } else { Err("") }) }
"#,
        r#"
type R<T, E> = {ok: true; value: T} | {ok: false; error: E};
const typedPartition: [number[], string[]] = inferred;
const typedCollect: R<number[], boolean[]> = inferredCollect;
equal(typedPartition, [[1, 2], [""]]);
equal(typedCollect, {ok: false, error: [false]});
equal(emptyCollect(), {ok: true, value: []});
equal(emptyPartition(), [[], []]);
equal(genericCollect([{ok: true, value: 0}]), {ok: true, value: [0]});
equal(genericPartition(["", "x"], s => s ? {ok: false, error: false} : {ok: true, value: ""}), [[""], [false]]);
equal(captured([0, 1, 2], ""), [["", ""], [0]]);
for (const gather of [collect, collectPipe]) {
    const empty: R<boolean[], string[]> = gather([]);
    equal(empty, {ok: true, value: []});
    equal(gather([{ok: true, value: false}, {ok: true, value: true}]), {ok: true, value: [false, true]});
    equal(gather([{ok: false, error: ""}, {ok: true, value: false}, {ok: false, error: "last"}]),
        {ok: false, error: ["", "last"]});
}
let sources = 0;
equal(collectSource(() => { sources++; return [{ok: true, value: false}]; }), {ok: true, value: [false]});
assert(sources === 1);
for (const split of [partition, partitionPipe]) {
    const visits: number[] = [];
    const mapper = (n: number): R<boolean, string> => {
        visits.push(n); return n % 2 ? {ok: false, error: String(n)} : {ok: true, value: false};
    };
        const result: [boolean[], string[]] = split([0, 1, 2, 3], mapper);
        equal(result, [[false, false], ["1", "3"]]);
        equal(visits, [0, 1, 2, 3]);
        equal(split([], () => { throw Error("empty mapper"); }), [[], []]);
        const failure = new Error("mapper failure");
        let thrown: unknown;
        try { split([1], () => { throw failure; }); } catch (error) { thrown = error; }
        assert(thrown === failure);
}
equal(partial(n => n ? {ok: false, error: ""} : {ok: true, value: false})([0, 1]), [[false], [""]]);
for (const split of [ordered, orderedPipe]) {
    const calls: string[] = [];
    equal(split(
        () => { calls.push("source"); return [0, 1, 2]; },
        () => { calls.push("factory"); return n => { calls.push(String(n)); return n === 1 ? {ok: false, error: ""} : {ok: true, value: false}; }; }
    ), [[false, false], [""]]);
    equal(calls, ["source", "factory", "0", "1", "2"]);
}
const original = {message: "same error"};
const collected = collect([{ok: false, error: original as unknown as string}]);
assert(!collected.ok && (collected.error[0] as unknown) === original);
"#,
    );
}

#[test]
fn fallible_collection_ergonomics_reject_incompatible_payloads() {
    for source in [
        "const bad = Result.collect([1, 2])",
        "const bad = Array.partitionMap([1, 2], (n) => n + 1)",
        "const bad: Result<Array<string>, Array<string>> = Result.collect([Ok(1)])",
        "const bad: (Array<string>, Array<string>) = Array.partitionMap([1], (n) => Ok(n))",
        "const bad = Array.partitionMap([1], (n: string) => Ok(n))",
    ] {
        let program = Parser::new(source).parse_program().expect("source parses");
        let (diagnostics, _, _, _) = Checker::new().check_full(&program);
        assert!(
            diagnostics.iter().any(|d| d.severity == Severity::Error),
            "accepted incompatible collection pipeline: {source}"
        );
    }
}

#[test]
fn strict_equality_preserves_identity_and_operand_evaluation() {
    strict_run(
        r#"
export fn identical(a: Array<number>, b: Array<number>): boolean { a == b }
export fn different(a: Array<number>, b: Array<number>): boolean { a != b }
export fn evaluated(left: () -> Array<number>, right: () -> Array<number>): boolean { left() == right() }
export fn structural(a: Array<number>, b: Array<number>): boolean { Array.eq(a, b) }
"#,
        r#"
const a = [1], b = [1];
assert(identical(a, a) && !identical(a, b));
assert(!different(a, a) && different(a, b));
assert(structural(a, b));
const order: number[] = [];
assert(evaluated(() => { order.push(1); return a; }, () => { order.push(2); return a; }));
equal(order, [1, 2]);
"#,
    );
}

#[test]
fn collection_equality_checks_contents_and_array_length() {
    strict_run(
        r#"
export fn sameMap(a: Map<string, Array<number>>, b: Map<string, Array<number>>): boolean { Map.eq(a, b) }
export fn sameSet(a: Set<number>, b: Set<number>): boolean { Set.eq(a, b) }
export fn sameArray(a: Array<number>, b: Array<number>): boolean { Array.eq(a, b) }
"#,
        r#"
const a = new Map([["a", [1]], ["b", [2]]]);
assert(sameMap(a, new Map([["b", [2]], ["a", [1]]])));
assert(!sameMap(a, new Map([["a", [1]], ["b", [3]]])));
assert(!sameMap(a, new Map([["a", [1]], ["c", [2]]])));
assert(!sameSet(new Set([1]), new Set([2])));
assert(sameSet(new Set([1, 2]), new Set([2, 1])));
assert(!sameArray([], new Array<number>(1)));
"#,
    );
}

#[test]
fn array_position_agrees_with_structural_membership() {
    strict_run(
        r#"
export fn index(xs: Array<Array<number>>, needle: Array<number>): Option<number> { xs |> Array.indexOf(needle) }
export fn member(xs: Array<Array<number>>, needle: Array<number>): boolean { Array.contains(xs, needle) }
export fn absent(xs: Array<Option<number | null>>): Option<number> { Array.indexOf(xs, None) }
"#,
        r#"
const xs = [[1], [2], [1]];
assert(member(xs, [1]) && index(xs, [1]) === 0);
assert(!member(xs, [3]) && index(xs, [3]) === undefined);
const holes = new Array<number | null | undefined>(2);
holes[1] = null;
assert(absent(holes) === undefined);
holes[1] = undefined;
assert(absent(holes) === 1);
const changing: number[][] = [];
Object.defineProperty(changing, 0, { configurable: true, get() { delete changing[0]; return [7]; } });
assert(index(changing, [7]) === 0);
"#,
    );
}

#[test]
fn collect_visits_only_present_results() {
    strict_run(
        r#"
export fn gatherPrices(xs: Array<Result<number, string>>): Result<Array<number>, Array<string>> { Result.collect(xs) }
"#,
        r#"
type Price = { ok: true; value: number } | { ok: false; error: string };
const prices = new Array<Price>(6);
equal(gatherPrices(prices), {ok: true, value: []});
prices[3] = {ok: true, value: 0};
equal(gatherPrices(prices), {ok: true, value: [0]});
prices[1] = {ok: false, error: 'invalid'};
prices[5] = {ok: false, error: ''};
equal(gatherPrices(prices), {ok: false, error: ['invalid', '']});
"#,
    );
}

#[test]
fn primitive_comparisons_keep_strict_semantics_in_collection_callbacks() {
    strict_run(
        r#"
export fn filtered(xs: Array<number>): Array<number> {
    Array.filterMap(xs, (n: number) => if n % 2 == 0 { Some(n * 3) } else { None })
}
export fn same(x: number, y: number): boolean { x == y }
export fn different(x: string, y: string): boolean { x != y }
export fn distinct(): boolean { (true != false) == ("a" != "b") }
"#,
        r#"
equal(filtered([0, 1, 2, 3]), [0, 6]);
equal(same(NaN, NaN), false);
equal(same(-0, 0), true);
equal(different("a", "a"), false);
equal(distinct(), true);
"#,
    );
}

#[test]
fn string_patterns_match_once_per_attempt_even_on_guard_fallthrough() {
    strict_run(
        r#"
export fn route(url: string): string {
    match url {
        "/{section}/{id}" when section == "users" -> id,
        "/{section}/{id}" -> section,
        _ -> "missing",
    }
}
export fn plain(url: string): string {
    match url {
        "/{section}/{id}" -> section + id,
        _ -> "missing",
    }
}
"#,
        r#"
const original = String.prototype.match;
let attempts = 0;
String.prototype.match = function(this: string, pattern: RegExp | string) {
    attempts++;
    return original.call(this, pattern as RegExp);
} as typeof original;
equal(route("/users/1"), "1");
equal(attempts, 1);
equal(route("/teams/2"), "teams");
equal(attempts, 3);
equal(plain("/teams/3"), "teams3");
equal(attempts, 4);
equal(plain("missing"), "missing");
equal(attempts, 5);
String.prototype.match = original;
"#,
    );
}

#[test]
fn fallible_collection_ergonomics_partial_and_sparse_traversal() {
    strict_run(
        r#"
export const gather = Result.collect(_)
export const split = Array.partitionMap([1, 2], _)
export const both = Array.partitionMap(_, _)
export fn partition(xs: Array<number>, mapper: (number) -> Result<string, boolean>) { Array.partitionMap(xs, mapper) }
export fn piped(xs: Array<number>, mapper: (number) -> Result<string, boolean>) { xs |> Array.partitionMap(mapper) }
export fn select(source: () -> Array<number>) { Array.partitionMap(source(), _) }
export const gatheredTangi: Result<Array<number>, Array<string>> = gather([Ok(0), Err("")])
export const splitTangi: (Array<string>, Array<boolean>) = split((n) => if n > 1 { Ok("") } else { Err(false) })
export const bothTangi: (Array<number>, Array<string>) = both([1, 2], (n) => if n > 1 { Ok(n) } else { Err("") })
"#,
        r#"
type R<T, E> = {ok: true; value: T} | {ok: false; error: E};
equal(gatheredTangi, {ok: false, error: [""]});
equal(splitTangi, [[""], [false]]);
equal(bothTangi, [[2], [""]]);
const gathered: R<number[], string[]> = gather([{ok: true, value: 0}, {ok: false, error: ""}]);
equal(gathered, {ok: false, error: [""]});
const gatheredAgain: R<boolean[], number[]> = gather([{ok: true, value: false}]);
equal(gatheredAgain, {ok: true, value: [false]});
const values: [string[], boolean[]] = split(n => n === 1 ? {ok: true, value: ""} : {ok: false, error: false});
equal(values, [[""], [false]]);
const others: [number[], string[]] = split(n => ({ok: true, value: n}));
equal(others, [[1, 2], []]);
const strings: [number[], boolean[]] = both(["", "a"], s => s ? {ok: true, value: s.length} : {ok: false, error: false});
equal(strings, [[1], [false]]);
let captures = 0;
const selected = select(() => { captures++; return [1, 2]; });
equal(selected(n => ({ok: true, value: n})), [[1, 2], []]);
equal(selected(n => ({ok: false, error: n})), [[], [1, 2]]);
assert(captures === 1);
for (const run of [partition, piped, (xs: number[], mapper: (n: number) => R<string, boolean>) => both(xs, mapper)]) {
    const xs = [1, 2, 3];
    delete xs[1];
    const visits: number[] = [];
    equal(run(xs, n => { visits.push(n); xs.push(9); return {ok: true, value: n.toFixed()}; }), [["1", "3"], []]);
    equal(visits, [1, 3]);
    const deleted = [1, 2, 3];
    equal(run(deleted, n => { delete deleted[2]; return {ok: true, value: n.toFixed()}; }), [["1", "2"], []]);
}
"#,
    );
}

#[test]
fn absence_boundaries_preserve_falsy_payloads_and_callback_counts() {
    for (ty, value) in [("number", "0"), ("boolean", "false"), ("string", "\"\"")] {
        let source = r#"
type Payload = PAYLOAD | null
export fn present(value: Option<Payload>): boolean { Option.isSome(value) }
export fn missing(value: Option<Payload>): boolean { Option.isNone(value) }
export fn same(left: Option<Payload>, right: Option<Payload>): boolean { left == right }
export fn mapPresent(xs: Map<string, Option<Payload>>, key: string): boolean { Map.has(xs, key) }
export fn mapLookup(xs: Map<string, Payload>, key: string): Option<Payload> { Map.get(xs, key) }
export fn mapped(value: Option<Payload>, f: (Payload) -> Payload): Option<Payload> { Option.map(value, f) }
export fn filtered(value: Option<Payload>, f: (Payload) -> boolean): Option<Payload> { value |> Option.filter(f) }
export fn fallback(value: Option<Payload>, f: () -> Payload): Payload { Option.unwrapOrElse(value, f) }
export fn required(value: Option<Payload>, f: () -> string): Result<Payload, string> { value |> Option.toResultElse(f) }
export fn values(xs: Array<Option<Payload>>): Array<Payload> { Option.values(xs) }
export fn all(xs: Array<Option<Payload>>): Option<Array<Payload>> { Option.all(xs) }
export fn firstPresent(xs: Array<Option<Payload>>): Option<Payload> { Option.any(xs) }
"#
        .replace("PAYLOAD", ty);
        let driver = r#"
for (const value of [FALSY, null]) {
    assert(present(value) && !missing(value));
    assert(same(value, value) && !same(value, undefined));
    let calls = 0;
    assert(mapped(value, item => { calls++; assert(item === value); return item; }) === value);
    assert(calls === 1);
    assert(filtered(value, item => { calls++; assert(item === value); return true; }) === value);
    assert(calls === 2);
    assert(filtered(value, () => false) === undefined);
    assert(fallback(value, () => { throw Error("present fallback"); }) === value);
    const result = required(value, () => { throw Error("present failure"); });
    assert(result.ok && result.value === value);
}
const map = new Map<string, PAYLOAD | null | undefined>([["value", FALSY], ["null", null], ["undefined", undefined]]);
assert(mapPresent(map, "value") && mapPresent(map, "null") && mapPresent(map, "undefined"));
assert(!mapPresent(map, "missing"));
assert(mapLookup(new Map([["value", FALSY]]), "value") === FALSY);
assert(mapLookup(new Map(), "missing") === undefined);
for (const value of [undefined]) {
    assert(!present(value) && missing(value));
    assert(!same(value, null) && same(value, undefined));
    assert(mapped(value, () => { throw Error("absent map"); }) === undefined);
    assert(filtered(value, () => { throw Error("absent filter"); }) === undefined);
    let calls = 0;
    assert(fallback(value, () => { calls++; return FALSY; }) === FALSY);
    equal(required(value, () => { calls++; return ""; }), {ok: false, error: ""});
    assert(calls === 2);
}
equal(values([undefined, null, FALSY]), [null, FALSY]);
equal(all([FALSY, null]), [FALSY, null]);
assert(all([undefined, FALSY]) === undefined);
equal(all([]), []);
assert(firstPresent([null, undefined, FALSY]) === null);
const holes = new Array<PAYLOAD | null | undefined>(2);
assert(all(holes) === undefined && firstPresent(holes) === undefined);
equal(values(holes), []);
"#
        .replace("PAYLOAD", ty)
        .replace("FALSY", value);
        strict_run(&source, &driver);
    }
}

#[test]
fn lookup_and_membership_distinguish_own_keys_from_absent_values() {
    strict_run(
        r#"
export fn mapGet(xs: Map<string, number>, key: string): Option<number> { Map.get(xs, key) }
export fn mapHas(xs: Map<string, number>, key: string): boolean { Map.has(xs, key) }
export fn member(xs: Array<Option<number | null>>, value: Option<number | null>): boolean { Array.contains(xs, value) }
export fn position(xs: Array<Option<number | null>>, value: Option<number | null>): Option<number> { Array.indexOf(xs, value) }
export fn at(xs: Array<number>, index: number): Option<number> { Array.at(xs, index) }
export fn sameArray(left: Array<Option<number | null>>, right: Array<Option<number | null>>): boolean { Array.eq(left, right) }
export fn sameMap(left: Map<string, Option<number | null>>, right: Map<string, Option<number | null>>): boolean { Map.eq(left, right) }
"#,
        r#"
type Value = number | null | undefined;
const map = new Map<string, number>([["zero", 0]]);
assert(mapHas(map, "zero") && mapGet(map, "zero") === 0);
assert(!mapHas(map, "missing") && mapGet(map, "missing") === undefined);
const holes = new Array<Value>(2);
assert(!member(holes, undefined) && position(holes, null) === undefined);
assert(at(new Array<number>(2), 0) === undefined && at([], 9) === undefined);
// Structural equality counts own entries: holes differ from explicit absence.
assert(sameArray(holes, new Array<Value>(2)));
assert(!sameArray(holes, [undefined, undefined]) && !sameArray([], holes));
assert(!sameArray([null, 0], [undefined, 0]));
assert(!sameArray([null], [0]));
assert(!sameMap(new Map([["absent", null]]), new Map([["absent", undefined]])));
assert(!sameMap(new Map([["absent", undefined]]), new Map()));
holes[1] = undefined;
// Explicit undefined is an element; null remains a distinct present payload.
assert(!member(holes, null) && position(holes, null) === undefined);
assert(member(holes, undefined) && position(holes, undefined) === 1);
holes[0] = 0;
assert(member(holes, 0) && position(holes, 0) === 0);
const inherited = new Array<number>(1);
Object.setPrototypeOf(inherited, Object.assign(Object.create(Array.prototype), {0: 0}));
// Native array HasProperty traversal includes inherited indices, unlike Record.has.
assert(member(inherited, 0) && position(inherited, 0) === 0 && at(inherited, 0) === 0);
"#,
    );
}

#[test]
fn sparse_callback_contracts_explicitly_follow_native_array_traversal() {
    strict_run(
        r#"
export fn mapped(xs: Array<Option<number | null>>, f: (Option<number | null>) -> number): Array<number> { Array.map(xs, f) }
export fn counted(xs: Array<Option<number | null>>, f: (Option<number | null>) -> boolean): number { Array.count(xs, f) }
export fn found(xs: Array<number>, f: (number) -> boolean): Option<number> { Array.find(xs, f) }
export fn foundMap(xs: Array<Option<number | null>>, f: (Option<number | null>) -> Option<number | null>): Option<number | null> { Array.findMap(xs, f) }
"#,
        r#"
const xs = new Array<number | null | undefined>(5);
xs[1] = undefined; xs[2] = null; xs[3] = 0;
Object.setPrototypeOf(xs, Object.assign(Object.create(Array.prototype), {4: 4}));
const visits: (number | null | undefined)[] = [];
const result = mapped(xs, value => { visits.push(value); return value ?? -1; });
assert(result.length === 5 && !Object.hasOwn(result, 0));
assert(Object.hasOwn(result, 1) && Object.hasOwn(result, 4));
assert(visits.length === 4 && visits[0] === undefined && visits[1] === null);
equal(result.slice(1), [-1, -1, 0, 4]);
visits.length = 0;
assert(counted(xs, value => { visits.push(value); return true; }) === 4);
assert(visits.length === 4);
// find and iterator-based findMap visit holes as undefined; map/count skip them.
visits.length = 0;
assert(found(new Array<number>(5), value => { visits.push(value); return false; }) === undefined);
assert(visits.length === 5 && visits.every(value => value === undefined));
visits.length = 0;
assert(foundMap(xs, value => { visits.push(value); return value; }) === null);
assert(visits.length === 3 && visits[0] === undefined && visits[2] === null);
"#,
    );
}

#[test]
fn undefined_capable_lookup_payloads_require_a_distinct_wrapper() {
    // Missing and present-undefined cannot be distinguished by Option<Option<T>>.
    // Membership remains supported, but lookup deliberately rejects this shape.
    for source in [
        "fn lookup(xs: Map<string, Option<number>>) { Map.get(xs, \"key\") }",
        "fn lookup(xs: Array<Option<number>>) { Array.at(xs, 0) }",
        "fn lookup(xs: Array<Option<number>>) { Array.find(xs, () => true) }",
    ] {
        let program = Parser::new(source).parse_program().expect("source parses");
        let diagnostics = Checker::new().check_full(&program).0;
        assert!(
            diagnostics.iter().any(|d| d.severity == Severity::Error
                && d.message
                    .contains("cannot distinguish a present value from absence")),
            "{source}: {diagnostics:?}"
        );
    }
}

#[test]
fn roadmap_registry_contract_fixtures() {
    let root =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/stdlib_contracts");
    let mut fixtures: Vec<_> = std::fs::read_dir(root)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.extension()
                .is_some_and(|ext| ext == "tangi" || ext == "reject")
        })
        .collect();
    fixtures.sort();
    assert!(
        !fixtures.is_empty(),
        "stdlib contract fixture batch must not be empty"
    );
    for path in fixtures {
        eprintln!("checking stdlib contract {}", path.display());
        let source = std::fs::read_to_string(&path).unwrap();
        if path.extension().is_some_and(|ext| ext == "reject") {
            let program = Parser::new(&source)
                .parse_program()
                .expect("diagnostic fixture parses");
            let diagnostics = Checker::new().check_full(&program).0;
            assert!(
                diagnostics.iter().any(|d| d.severity == Severity::Error),
                "{}: expected a type error, got {diagnostics:?}",
                path.display()
            );
        } else {
            let driver = std::fs::read_to_string(path.with_extension("ts")).unwrap();
            strict_run(&source, &driver);
        }
    }
}
