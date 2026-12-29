#!/usr/bin/env node
// Execute emitted ESM, not a model or a snapshot of compiler output.
// Usage: node scripts/output-effects.mjs [--baseline] [--compiler /path/to/tangi]
// Baseline mode pins documented 0.34 contracts, never excuses arbitrary failures.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, writeFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

let compiler = process.env.TANGI_BIN || 'tangi';
let baseline = false;
for (let i = 2; i < process.argv.length; i++) {
  const arg = process.argv[i];
  if (arg === '--baseline') baseline = true;
  else if (arg === '--compiler' && process.argv[i + 1]) compiler = process.argv[++i];
  else throw new Error('Usage: output-effects.mjs [--baseline] [--compiler /path/to/tangi]');
}
if (compiler.includes('/')) compiler = resolve(compiler);
const root = mkdtempSync(join(tmpdir(), 'tangi-output-effects-'));
const source = `
${baseline ? 'type Receiver =' : 'struct Receiver'} { value: number, invoke: (number) -> number }
export fn lifted(mark: (string) -> number): number {
  mark("left") + match mark("subject") { 1 -> mark("arm"), _ -> mark("other") }
}
export fn guarded(mark: (string) -> number): number {
  match mark("subject") {
    n when mark("guard-one") > 1 -> mark("wrong"),
    n when mark("guard-two") > 0 -> mark("arm"),
    _ -> mark("other")
  }
}
export fn call(load: () -> Receiver, mark: (string) -> number): number {
  load().invoke(mark("argument"))
}
export fn callLifted(load: () -> Receiver, mark: (string) -> number): number {
  load().invoke(match mark("subject") { 1 -> mark("arm"), _ -> mark("other") })
}
export fn eager(load: () -> Option<number>, fallback: () -> number): number {
  Option.unwrapOr(load(), fallback())
}
export fn piped(load: () -> Option<number>, fallback: () -> number): number {
  load() |> Option.unwrapOr(fallback())
}
export fn partial(fallback: () -> number): (Option<number>) -> number {
  Option.unwrapOr(_, fallback())
}
export fn getters(load: () -> Option<number>, receiver: Receiver): number {
  Option.unwrapOr(load(), receiver.value)
}
export fn shortAnd(left: () -> boolean, right: () -> boolean): boolean { left() && right() }
export fn shortOr(left: () -> boolean, right: () -> boolean): boolean { left() || right() }
export fn shortLifted(left: () -> boolean, mark: (string) -> number): boolean {
  left() && match mark("subject") { 1 -> true, _ -> false }
}
export async fn asynchronous(load: () -> Promise<number>, mark: (string) -> number): number {
  const value = load() |> await
  mark("after") + match value { 1 -> mark("arm"), _ -> mark("other") }
}
export fn option(value: Option<${baseline ? 'number' : 'number | null'}>, fallback: number): ${baseline ? 'number' : 'number | null'} { Option.unwrapOr(value, fallback) }
`;

try {
  const version = execFileSync(compiler, ['--version'], { encoding: 'utf8', timeout: 10000 }).trim();
  if (baseline) assert.match(version, /\b0\.34\./, '--baseline is only for installed 0.34');
  writeFileSync(join(root, 'effects.tg'), source);
  writeFileSync(join(root, 'package.json'), '{"type":"module"}');
  execFileSync(compiler, ['build', 'effects.tg', '--emit', 'js', '--out-dir', 'out'], {
    cwd: root, encoding: 'utf8', timeout: 30000, stdio: ['ignore', 'pipe', 'pipe'],
  });
  const m = await import(pathToFileURL(join(root, 'out', 'effects.js')).href);
  let failures = 0;
  let legacyContracts = 0;
  async function test(name, run) {
    try { await run(); console.log(`PASS ${name}`); }
    catch (error) {
      failures++; console.error(`FAIL ${name}\n${error.stack}`);
    }
  }
  const traceTest = (name, invoke, expected, result) => test(name, () => {
    const trace = [];
    const actual = invoke(trace);
    assert.deepEqual(trace, expected);
    assert.equal(actual, result);
  });
  await traceTest('lifted operand evaluation order', t => m.lifted(s => { t.push(s); return 1; }), ['left', 'subject', 'arm'], 2);
  await traceTest('guards evaluate sequentially once', t => m.guarded(s => { t.push(s); return 1; }), ['subject', 'guard-one', 'guard-two', 'arm'], 1);
  for (const name of ['call', 'callLifted']) {
    await traceTest(`${name}: receiver, getter, arguments, this`, t => {
      const receiver = { value: 40, get invoke() { t.push('getter'); return function (n) { t.push(this === receiver ? 'receiver' : 'lost-this'); return this.value + n; }; } };
      return m[name](() => { t.push('load'); return receiver; }, s => { t.push(s); return 1; });
    }, name === 'call' ? ['load', 'getter', 'argument', 'receiver'] : ['load', 'getter', 'subject', 'arm', 'receiver'], 41);
  }
  for (const stage of ['load', 'getter', 'subject', 'arm']) await test(`lifted call: ${stage} exception stops later effects`, () => {
    const sentinel = {};
    const trace = [];
    const step = name => { trace.push(name); if (name === stage) throw sentinel; return 1; };
    const receiver = { value: 1, get invoke() { step('getter'); return () => step('invoke'); } };
    assert.throws(() => m.callLifted(() => { step('load'); return receiver; }, step), e => e === sentinel);
    const order = ['load', 'getter', 'subject', 'arm'];
    assert.deepEqual(trace, order.slice(0, order.indexOf(stage) + 1));
  });
  // Eager unwrapOr (including piped and partial application) is intentional,
  // not a regression: ordinary arguments evaluate before the intrinsic chooses.
  for (const name of ['eager', 'piped']) {
    for (const value of [undefined, 0, 3]) {
      await traceTest(`${name}: eager fallback ${String(value)}`, t => m[name](
        () => { t.push('load'); return value; }, () => { t.push('fallback'); return 7; },
      ), ['load', 'fallback'], value === undefined ? 7 : value);
    }
    for (const stage of ['load', 'fallback']) await test(`${name}: ${stage} exception identity`, () => {
      const sentinel = {};
      const trace = [];
      assert.throws(() => m[name](
        () => { trace.push('load'); if (stage === 'load') throw sentinel; return 1; },
        () => { trace.push('fallback'); throw sentinel; },
      ), e => e === sentinel);
      assert.deepEqual(trace, stage === 'load' ? ['load'] : ['load', 'fallback']);
    });
  }
  await traceTest('partial captures eager fallback once', t => {
    const f = m.partial(() => { t.push('capture'); return 7; });
    assert.equal(f(1), 1); return f(undefined);
  }, ['capture'], 7);
  await traceTest('mutation precedes eager getter', t => {
    let value = 1;
    return m.getters(() => { t.push('load'); value = 9; return undefined; }, {
      get value() { t.push('get'); return value; }, invoke: x => x,
    });
  }, ['load', 'get'], 9);
  await traceTest('present value still reads fallback getter', t => m.getters(() => { t.push('load'); return 2; }, {
    get value() { t.push('get'); return 9; }, invoke: x => x,
  }), ['load', 'get'], 2);
  await test('fallback getter exception identity', () => {
    const sentinel = {};
    assert.throws(() => m.getters(() => 1, {
      get value() { throw sentinel; }, invoke: x => x,
    }), e => e === sentinel);
  });
  for (const name of ['shortAnd', 'shortOr']) for (const left of [false, true]) {
    const skip = name === 'shortAnd' ? !left : left;
    await traceTest(`${name}: ${left}`, t => m[name](
      () => { t.push('left'); return left; }, () => { t.push('right'); return !left; },
    ), skip ? ['left'] : ['left', 'right'], skip ? left : !left);
  }
  for (const left of [false, true]) await traceTest(`short circuit lifted block: ${left}`, t => m.shortLifted(
    () => { t.push('left'); return left; }, s => { t.push(s); return 1; },
  ), left ? ['left', 'subject'] : ['left'], left);
  await test('async suspension and continuation trace', async () => {
    const trace = [];
    let release;
    const pending = new Promise(resolve => { release = resolve; });
    const result = m.asynchronous(() => { trace.push('load'); return pending; }, s => { trace.push(s); return 1; });
    assert.deepEqual(trace, ['load']);
    trace.push('release'); release(1);
    assert.equal(await result, 2);
    assert.deepEqual(trace, ['load', 'release', 'after', 'arm']);
  });
  for (const synchronous of [false, true]) await test(`async rejection identity: synchronous=${synchronous}`, async () => {
    const sentinel = {};
    const trace = [];
    await assert.rejects(m.asynchronous(() => {
      trace.push('load'); if (synchronous) throw sentinel; return Promise.reject(sentinel);
    }, s => { trace.push(s); return 1; }), e => e === sentinel);
    assert.deepEqual(trace, ['load']);
  });
  await test('async continuation exception identity', async () => {
    const sentinel = {};
    const trace = [];
    await assert.rejects(m.asynchronous(() => Promise.resolve(1), s => {
      trace.push(s); throw sentinel;
    }), e => e === sentinel);
    assert.deepEqual(trace, ['after']);
  });
  // Null is a valid Some payload under the 0.35 undefined-only model.
  // 0.34 documented nullish Option behavior in reference/configuration.md.
  // This is an intentional contract change, not an existing effects bug.
  await test(baseline ? 'documented 0.34 nullish Option contract' : 'null is not None', () => {
    assert.equal(m.option(null, 7), baseline ? 7 : null);
    if (baseline) legacyContracts++;
  });
  console.log(`${version}: ${failures} failures; ${legacyContracts} documented legacy contracts`);
  if (failures) process.exitCode = 1;
} finally {
  rmSync(root, { recursive: true, force: true });
}
