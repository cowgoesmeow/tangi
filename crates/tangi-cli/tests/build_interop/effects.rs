//! Foreign boundary scope, identity and nesting contracts.
use super::{compile, fixture, run_checked, success, typecheck};
use std::process::Command;

#[test]
fn confirmation_awaits_each_step_once_and_stops_before_dependent_work() {
    let dir = fixture(&[(
        "main.tg",
        include_str!("../../../../examples/hono-api/src/confirm.tg"),
    )]);
    compile(dir.path(), "main.tg");
    let stdout = run_checked(
        dir.path(),
        r#"import { confirm } from './main';
async function run() {
    const events: string[] = [];
    const unavailable = new Error('lookup rejected');
    for (const id of [undefined, 0, 7, 9, unavailable]) {
        try {
            const result = await confirm(
                async () => {
                    events.push('lookup');
                    await Promise.resolve();
                    if (id instanceof Error) throw id;
                    return id;
                },
                async n => {
                    events.push(`save:${n}`);
                    if (n === 9) throw new Error('offline');
                    return n === 7 ? undefined : '';
                },
            );
            events.push(result.ok ? `ok:${result.value}` : `err:${result.error}`);
        } catch (error) {
            if (id === unavailable && error !== unavailable) throw error;
            if (!(error instanceof Error)) throw error;
            events.push(`rejected:${error.message}`);
        }
    }
    console.log(events.join(','));
}
run();"#,
    );
    assert_eq!(
        stdout.trim(),
        "lookup,err:missing account,lookup,save:0,ok:,lookup,save:7,err:expired,lookup,save:9,rejected:offline,lookup,rejected:lookup rejected"
    );
}

#[test]
fn suspended_collection_distinguishes_domain_errors_from_rejections() {
    let dir = fixture(&[(
        "main.tg",
        r#"export async fn validate(
    check: (number) -> Promise<Result<number, string>>,
    save: (number) -> number,
): Result<number, Array<string>> {
    collect {
        const a = (check(1) |> Promise.await)?
        const b = (check(2) |> Promise.await)?
        save(a + b)
    }
}
"#,
    )]);
    compile(dir.path(), "main.tg");
    let stdout = run_checked(
        dir.path(),
        r#"import { validate } from './main';
async function run() {
    const outage = new Error('transport');
    for (const mode of ['success', 'first', 'both', 'reject']) {
        const trace: string[] = [];
        try {
            const result = await validate(async n => {
                trace.push(`start:${n}`);
                await Promise.resolve();
                trace.push(`finish:${n}`);
                if (mode === 'reject') throw outage;
                if (mode === 'both' || (mode === 'first' && n === 1))
                    return { ok: false, error: `bad:${n}` };
                return { ok: true, value: n };
            }, total => { trace.push(`save:${total}`); return total; });
            const answer: number | string[] = result.ok ? result.value : result.error;
            trace.push(`${result.ok ? 'ok' : 'err'}:${JSON.stringify(answer)}`);
        } catch (error) {
            if (error !== outage) throw error;
            trace.push('rejected');
        }
        console.log(trace.join(' '));
    }
}
run();"#,
    );
    assert_eq!(
        stdout.lines().collect::<Vec<_>>(),
        [
            "start:1 finish:1 start:2 finish:2 save:3 ok:3",
            r#"start:1 finish:1 start:2 finish:2 err:["bad:1"]"#,
            r#"start:1 finish:1 start:2 finish:2 err:["bad:1","bad:2"]"#,
            "start:1 finish:1 rejected",
        ]
    );
}

#[test]
fn nullable_async_workflow_stops_at_the_first_failed_effect() {
    let dir = fixture(&[(
        "main.tg",
        r#"struct Job { id: number, ready: boolean | null }
export async fn processJob(
    lookup: () -> Promise<Option<Job>>,
    save: (number) -> Promise<Option<string>>,
    publish: (string) -> Promise<()>,
    release: (number) -> Promise<()>,
): Option<string> {
    match lookup() |> await {
        Some(job) when job.ready |> Option.fromNullable |> Option.unwrapOr(false) -> {
            match save(job.id) |> await {
                Some(key) -> {
                    publish(key) |> await
                    release(job.id) |> await
                    None
                },
                None -> Some("conflict"),
            }
        },
        _ -> Some("unavailable"),
    }
}
"#,
    )]);
    compile(dir.path(), "main.tg");
    let stdout = run_checked(
        dir.path(),
        r#"import { processJob } from './main';
async function run() {
    const events: string[] = [];
    const failure = new Error('offline');
    for (const ready of [null, false, true]) {
        for (const key of [undefined, 'lost', 'ok']) {
            try {
                const error = await processJob(
                    async () => ({ id: 8, ready }),
                    async id => { events.push('save:' + id); return key; },
                    async value => {
                        await Promise.resolve();
                        events.push(value);
                        if (value === 'lost') throw failure;
                    },
                    async id => { events.push('release:' + id); },
                );
                events.push(error ?? 'done');
            } catch (error) {
                if (error !== failure) throw error;
                events.push('rejected');
            }
        }
    }
    console.log(events.join(','));
}
run();"#,
    );
    assert_eq!(
        stdout.trim(),
        "unavailable,unavailable,unavailable,unavailable,unavailable,unavailable,save:8,conflict,save:8,lost,rejected,save:8,ok,release:8,done"
    );
}

fn project() -> tempfile::TempDir {
    fixture(&[
        (
            "node_modules/risky/package.json",
            r#"{"name":"risky","version":"1.0.0","main":"index.js","types":"index.d.ts"}"#,
        ),
        (
            "node_modules/risky/index.d.ts",
            "export function sync(a: number, b: number): number;\nexport function later(a: number, b: number): Promise<number>;\nexport function nested(): {ok: true, value: number} | {ok: false, error: string};\n",
        ),
        (
            "node_modules/risky/index.js",
            r#"
exports.error = new Error('foreign');
exports.cause = {reason: 'foreign'};
exports.events = [];
exports.sync = (a, b) => {
  exports.events.push('call');
  if (a === 1) throw exports.error;
  if (a === 2) throw exports.cause;
  return a + b;
};
exports.later = (a, b) => {
  if (a === 3) { exports.events.push('call'); return Promise.reject(exports.error); }
  if (a === 4) { exports.events.push('call'); return Promise.reject(exports.cause); }
  return Promise.resolve(exports.sync(a, b));
};
exports.nested = () => ({ok: false, error: 'inner'});
"#,
        ),
        (
            "arguments.ts",
            r#"
declare function require(name: string): any;
const { events } = require('risky');
export const argumentError = new Error('argument');
export function argument(mode: number, position: number): number {
  events.push(String(position));
  if (mode === 9 && position === 1) throw argumentError;
  return position === 1 ? mode : 10;
}
"#,
        ),
        (
            "main.tg",
            r#"import { sync, later, nested } from "risky"
import { argument } from "./arguments"
export fn call(mode: number): Result<number, Error> {
    const first = argument(mode, 1)
    const second = argument(mode, 2)
    Result.try(() => sync(first, second), mapErr: Error.fromUnknown)
}
export async fn delay(mode: number): Result<number, Error> {
    const first = argument(mode, 1)
    const second = argument(mode, 2)
    Result.try(() => later(first, second), mapErr: Error.fromUnknown).await
}
export fn payload(): Result<Result<number, string>, Error> { Result.try(() => nested(), mapErr: Error.fromUnknown) }
export async fn piped(mode: number): Result<number, Error> {
    const first = argument(mode, 1)
    const second = argument(mode, 2)
    Result.try(() => first |> later(second), mapErr: Error.fromUnknown).await
}
export async fn captured(mode: number): Result<number, Error> {
    const invoke = later(argument(mode, 1), _)
    const second = argument(mode, 2)
    Result.try(() => invoke(second), mapErr: Error.fromUnknown).await
}
"#,
        ),
        (
            "trusted.tg",
            r#"import { sync, later } from "risky"
import { argument } from "./arguments"
export fn call(mode: number): number { sync(argument(mode, 1), argument(mode, 2)) }
export async fn delay(mode: number): number { later(argument(mode, 1), argument(mode, 2)) |> await }
"#,
        ),
    ])
}

#[test]
fn trusted_effects_propagate_and_arguments_are_once_left_to_right() {
    let dir = project();
    compile(dir.path(), "trusted.tg");
    let actual = run_checked(
        dir.path(),
        r#"
import { call, delay } from './trusted';
import { argumentError } from './arguments';
declare function require(name: string): any;
const r = require('risky');
function check(value: boolean) { if (!value) throw new Error('contract'); }
async function main() {
  for (const invoke of [call, delay]) {
    r.events.length = 0;
    check(await invoke(0) === 10);
    check(r.events.join() === '1,2,call');
    for (const mode of [1, 2, 9]) {
      r.events.length = 0;
      let caught: unknown;
      try { await invoke(mode); } catch (e) { caught = e; }
      check(caught === (mode === 9 ? argumentError : mode === 1 ? r.error : r.cause));
      check(r.events.join() === (mode === 9 ? '1' : '1,2,call'));
    }
  }
  for (const mode of [3, 4]) {
    let caught: unknown;
    try { await delay(mode); } catch (e) { caught = e; }
    check(caught === (mode === 3 ? r.error : r.cause));
  }
  console.log('trusted propagation');
}
main().catch(e => { throw e; });
"#,
    );
    assert_eq!(actual.trim(), "trusted propagation");
}

#[test]
fn explicit_result_try_scope_identity_cause_and_promise_result_contract() {
    let dir = project();
    let root = dir.path();
    compile(root, "main.tg");
    let output = typecheck(root, "main.ts");
    assert!(output.status.success(), "{output:?}");
    let actual = success(Command::new("node").current_dir(root).args(["-e", r#"
const f = require('./dist/main');
const r = require('risky');
const {argumentError} = require('./dist/arguments');
const assert = require('node:assert/strict');
function describe(v) {
  if (v && v.ok === true) return ['ok', describe(v.value)];
  if (v && v.ok === false) return ['err', v.error === r.error ? 'identity' :
    v.error instanceof Error && v.error.cause === r.cause ? 'cause' : v.error];
  return v;
}
(async () => {
  const values = [];
  for (const [invoke, modes] of [[f.call, [0,1,2,9]], [f.delay, [0,1,2,3,4,9]]]) {
    for (const mode of modes) {
      r.events.length = 0;
      try {
        const pending = invoke(mode);
        if (invoke === f.delay) assert.equal(typeof pending.then, 'function');
        values.push(describe(await pending));
      } catch (e) {
        values.push(['escape', e === argumentError ? 'argument' : e === r.error ? 'identity' : e === r.cause ? 'raw-cause' : 'unexpected']);
      }
      // Even a conversion must not enclose or duplicate argument evaluation.
      assert.deepEqual(r.events, mode === 9 ? ['1'] : ['1','2','call']);
    }
  }
  values.push(describe(f.payload()));
  console.log(JSON.stringify(values));
})().catch(e => { console.error(e); process.exitCode = 1; });
"#]).output().expect("execute effect contracts"));
    assert_eq!(
        actual.trim(),
        r#"[["ok",10],["err","identity"],["err","cause"],["escape","argument"],["ok",10],["err","identity"],["err","cause"],["err","identity"],["err","cause"],["escape","argument"],["ok",["err","inner"]]]"#,
    );
}

#[test]
fn piped_and_partially_applied_rejections_keep_the_boundary_at_invocation() {
    let dir = project();
    compile(dir.path(), "main.tg");
    let actual = run_checked(
        dir.path(),
        r#"
import { piped, captured } from './main';
declare function require(name: string): any;
const {events, error} = require('risky');
(async () => {
    for (const invoke of [piped, captured]) {
        const result = await invoke(3);
        console.log(!result.ok && result.error === error, events.splice(0).join(','));
    }
})();
"#,
    );
    assert_eq!(actual.trim(), "true 1,2,call\ntrue 1,2,call");
}

#[test]
fn explicitly_caught_generic_rest_calls_preserve_types_and_source_names() {
    let dir = fixture(&[
        (
            "node_modules/generic/package.json",
            r#"{"name":"generic","version":"1.0.0","main":"index.js","types":"index.d.ts"}"#,
        ),
        (
            "node_modules/generic/index.d.ts",
            "export function first<T>(this: void, value: T, ...rest: T[]): T;\nexport interface Schema { prefix: string; box<T>(this: Schema, value: T): { item: T }; choose(this: Schema, value: string): string; choose(this: Schema, value: number): number }\nexport function make(): Schema;\n",
        ),
        (
            "node_modules/generic/index.js",
            "exports.first = (value, ...rest) => { if (rest.length !== 3) throw new Error('rest'); return value; };\nexports.make = () => ({ prefix: 'bound', box(value) { if (this.prefix !== 'bound') throw new Error('receiver'); return {item: value}; }, choose(value) { if (this.prefix !== 'bound') throw new Error('receiver'); return typeof value === 'string' ? value.toUpperCase() : value + 1; } });\n",
        ),
        (
            "main.tg",
            r#"import { first, make } from "generic"
export fn call(select: string, args: string, error: string, receiver: string): Result<string, Error> {
    Result.try(() => first<string>(select, args, error, receiver), mapErr: Error.fromUnknown)
}
export fn inferred(select: number, args: number, error: number, receiver: number): Result<number, Error> {
    Result.try(() => first(select, args, error, receiver), mapErr: Error.fromUnknown)
}
export fn boxed(value: string): Result<string, Error> {
    const api = make()
    const result = Result.try(() => api.box(first(value, value, value, value)), mapErr: Error.fromUnknown)?
    Ok(result.item)
}
export fn chosen(value: string): Result<string, Error> {
    const api = make()
    Result.try(() => api.choose(value), mapErr: Error.fromUnknown)
}
export fn chosenNumber(Reflect: number): Result<number, Error> {
    const api = make()
    Result.try(() => api.choose(Reflect), mapErr: Error.fromUnknown)
}
"#,
        ),
    ]);
    compile(dir.path(), "main.tg");
    let actual = run_checked(
        dir.path(),
        r#"
import { call, inferred, boxed, chosen, chosenNumber } from './main';
const result = call('first', 'second', 'third', 'fourth');
if (!result.ok) throw result.error;
const value: string = result.value;
if (value !== 'first') throw new Error('generic result or source-name capture');
const numeric = inferred(1, 2, 3, 4);
if (!numeric.ok) throw numeric.error;
const numberValue: number = numeric.value;
if (numberValue !== 1) throw new Error('inferred generic result');
const objectValue = boxed('preserved');
if (!objectValue.ok) throw objectValue.error;
const item: string = objectValue.value;
if (item !== 'preserved') throw new Error('bound generic factory result');
const textChoice = chosen('text');
if (!textChoice.ok) throw textChoice.error;
const text: string = textChoice.value;
if (text !== 'TEXT') throw new Error('string overload');
const numberChoice = chosenNumber(41);
if (!numberChoice.ok) throw numberChoice.error;
const numericChoice: number = numberChoice.value;
if (numericChoice !== 42) throw new Error('number overload');
console.log(value);
"#,
    );
    assert_eq!(actual.trim(), "first");
}

#[test]
fn guarded_literals_keep_mutable_nested_arrays_and_exact_overloads() {
    let dir = fixture(&[
        (
            "node_modules/arrays/package.json",
            r#"{"name":"arrays","version":"1.0.0","main":"index.js","types":"index.d.ts"}"#,
        ),
        (
            "node_modules/arrays/index.d.ts",
            r#"export function sum(values: number[]): number;
export function nested(input: { rows: number[][] }): number;
export function pair(values: ["left", "right"]): string;
export function readonlyValues(): readonly number[];
export function mutability(values: number[]): "mutable";
export function mutability(values: readonly number[]): "readonly";
export function literal<const T extends readonly string[]>(values: T): T[0];
"#,
        ),
        (
            "node_modules/arrays/index.js",
            r#"exports.sum = values => { values.push(3); return values.reduce((a,b) => a+b, 0); };
exports.nested = input => { input.rows[0].push(3); input.rows.push([4]); return input.rows.flat().reduce((a,b) => a+b, 0); };
exports.pair = values => values.join(':');
exports.readonlyValues = () => Object.freeze([1,2]);
exports.mutability = values => Object.isFrozen(values) ? 'readonly' : 'mutable';
exports.literal = values => values[0];
"#,
        ),
        (
            "main.tg",
            r#"import { sum, nested, pair, readonlyValues, mutability, literal } from "arrays"
export fn total(): Result<number, Error> { Result.try(() => sum([1, 2]), mapErr: Error.fromUnknown) }
export fn nestedTotal(): Result<number, Error> { Result.try(() => nested({ rows: [[1, 2]] }), mapErr: Error.fromUnknown) }
export fn exactPair(): Result<string, Error> { Result.try(() => pair(["left", "right"]), mapErr: Error.fromUnknown) }
export fn mutableChoice(): Result<"mutable", Error> { Result.try(() => mutability([1, 2]), mapErr: Error.fromUnknown) }
export fn readonlyChoice(): Result<"readonly", Error> {
    const values = readonlyValues()
    Result.try(() => mutability(values), mapErr: Error.fromUnknown)
}
export fn firstLiteral(): Result<"left", Error> { Result.try(() => literal(["left", "right"]), mapErr: Error.fromUnknown) }
"#,
        ),
    ]);
    compile(dir.path(), "main.tg");
    let actual = run_checked(
        dir.path(),
        r#"
import { total, nestedTotal, exactPair, mutableChoice, readonlyChoice, firstLiteral } from './main';
const results = [total(), nestedTotal(), exactPair(), mutableChoice(), readonlyChoice(), firstLiteral()];
for (const result of results) if (!result.ok) throw result.error;
console.log(results.map(result => result.ok && result.value).join(','));
"#,
    );
    assert_eq!(actual.trim(), "6,10,left:right,mutable,readonly,left");
}

#[test]
fn trusted_explicit_this_methods_remain_bound_when_partially_applied() {
    let dir = fixture(&[
        (
            "node_modules/receiver/package.json",
            r#"{"name":"receiver","version":"1.0.0","main":"index.js","types":"index.d.ts"}"#,
        ),
        (
            "node_modules/receiver/index.d.ts",
            "export interface Api { prefix: string; choose(this: Api, value: string): string }\nexport const api: Api;\nexport const error: Error;\n",
        ),
        (
            "node_modules/receiver/index.js",
            "exports.error = new Error('trusted');\nexports.api = { prefix: 'bound:', choose(value) { if (value === 'throw') throw exports.error; return this.prefix + value; } };\n",
        ),
        (
            "main.tg",
            r#"import { api } from "receiver"
export fn partial(value: string): string {
    const choose = api.choose(_)
    choose(value)
}
export fn handler(): (string) -> string { api.choose(_) }
"#,
        ),
    ]);
    compile(dir.path(), "main.tg");
    let actual = run_checked(
        dir.path(),
        r#"
import { partial, handler } from './main';
import { error } from 'receiver';
const chosen: string = partial('value');
const choose: (value: string) => string = handler();
if (chosen !== 'bound:value' || choose('returned') !== 'bound:returned') throw new Error('trusted receiver');
try { choose('throw'); throw new Error('missing failure'); } catch (cause) {
    if (cause !== error) throw new Error('trusted failure was converted');
}
if (false) {
    // @ts-expect-error a trusted partial preserves its original argument
    choose(42);
}
console.log(chosen);
"#,
    );
    assert_eq!(actual.trim(), "bound:value");
}

#[test]
fn guarded_partial_holes_retain_the_original_foreign_parameter() {
    let dir = fixture(&[
        (
            "node_modules/messages/package.json",
            r#"{"name":"messages","version":"1.0.0","main":"index.js","types":"index.d.ts"}"#,
        ),
        (
            "node_modules/messages/index.d.ts",
            "export function message(error: Error): string;\nexport function labeled(label: string, first: Error, second: Error): string;\n",
        ),
        (
            "node_modules/messages/index.js",
            "exports.message = error => error.message;\nexports.labeled = (label, first, second) => `${label}:${first.message}:${second.message}`;\n",
        ),
        (
            "main.tg",
            r#"import { message, labeled } from "messages"
export fn handler(): (Error) -> Result<string, Error> {
    const invoke = message(_)
    (error) => Result.try(() => invoke(error), mapErr: Error.fromUnknown)
}
export fn labeledHandler(label: string): (Error, Error) -> Result<string, Error> {
    const invoke = labeled(label, _, _)
    (first, second) => Result.try(() => invoke(first, second), mapErr: Error.fromUnknown)
}
"#,
        ),
    ]);
    compile(dir.path(), "main.tg");
    let actual = run_checked(
        dir.path(),
        r#"
import { handler, labeledHandler } from './main';
const invoke = handler();
const result = invoke(new Error('original parameter'));
if (!result.ok) throw result.error;
const text: string = result.value;
if (text !== 'original parameter') throw new Error('partial result');
const withLabel = labeledHandler('captured');
const labeled = withLabel(new Error('first'), new Error('second'));
if (!labeled.ok) throw labeled.error;
if (labeled.value !== 'captured:first:second') throw new Error('multiple hole positions');
if (false) {
    // @ts-expect-error a hole accepts the foreign Error, not its inference callback
    invoke('wrong');
    // @ts-expect-error both unbound foreign parameters remain Error
    withLabel(new Error('valid'), 'wrong');
}
console.log(text);
"#,
    );
    assert_eq!(actual.trim(), "original parameter");
}

#[test]
fn native_calls_still_require_numeric_arguments() {
    let dir = project();
    {
        let source = format!(
            "import {{ sync, later }} from \"risky\"\nexport fn invalid(): number {{ sync(\"wrong\", 2) }}\nexport async fn invalidAsync(): number {{ later(\"wrong\", 2) |> await }}\n"
        );
        std::fs::write(dir.path().join("bad.tg"), &source).expect("invalid source");
        let output = super::build_file(dir.path(), "bad.tg");
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let diagnostics = String::from_utf8_lossy(&output.stderr);
        assert_eq!(diagnostics.matches("TS2345").count(), 2, "{diagnostics}");
        assert!(
            diagnostics.contains(
                "Argument of type 'string' is not assignable to parameter of type 'number'"
            ),
            "{diagnostics}"
        );
        assert!(!dir.path().join("bad.ts").exists());
        assert!(!dir.path().join("bad.d.tg.ts").exists());
    }
}
