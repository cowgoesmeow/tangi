#!/usr/bin/env node
// TANGI=/path/to/tangi TANGI_PLAYWRIGHT_PROJECT=/local/project node scripts/verify-output-runtimes.mjs
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { createServer } from 'node:http';
import { createRequire } from 'node:module';
import { mkdtempSync, writeFileSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve, sep } from 'node:path';
import { fileURLToPath } from 'node:url';
import { fixtures } from './output-corpus.mjs';

const repo = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const binary = resolve(process.env.TANGI || join(repo, 'target/ci/tangi'));
assert(process.env.TANGI_PLAYWRIGHT_PROJECT, 'Set TANGI_PLAYWRIGHT_PROJECT to a local project containing @playwright/test');
const require = createRequire(join(resolve(process.env.TANGI_PLAYWRIGHT_PROJECT), 'package.json'));
const { chromium } = require('@playwright/test');
const root = mkdtempSync(join(tmpdir(), 'tangi-output-runtimes-'));
let server;
let browser;
try {
  writeFileSync(join(root, 'package.json'), '{"type":"module"}');
  for (const fixture of fixtures) writeFileSync(join(root, `${fixture.name}.tg`), fixture.source);
  writeFileSync(join(root, 'boundary.tg'), `export fn nullable(value: Option<number | null>): string {
    match value { None -> "missing", Some(present) -> if present == null { "null" } else { "value" } }
}
export fn step(source: () -> Result<number, string>): Result<number, string> {
    const value = source()?
    Ok(value + 1)
}
export async fn later(source: () -> Promise<Result<number, string>>): Result<number, string> {
    const value = (source() |> await)?
    Ok(value + 2)
}
`);
  writeFileSync(join(root, 'consumer.tg'), `import { nullable, step, later } from "./boundary"
export fn classify(value: Option<number | null>): string { nullable(value) }
export fn run(source: () -> Result<number, string>): Result<number, string> { step(source) }
export async fn runLater(source: () -> Promise<Result<number, string>>): Result<number, string> { later(source) |> await }
`);
  for (const name of [...fixtures.map(f => f.name), 'boundary', 'consumer']) {
    execFileSync(binary, ['build', `${name}.tg`, '--emit', 'js', '--out-dir', 'lib'], { cwd: root, stdio: 'pipe' });
  }
  // The same assertions and original generated modules run unchanged in all three engines.
  const harness = `
const fail = message => { throw new Error(message); };
const same = (a, b) => {
  if (Object.is(a, b)) return true;
  if (!a || !b || typeof a !== 'object' || typeof b !== 'object') return false;
  if (Array.isArray(a) !== Array.isArray(b)) return false;
  const keys = Object.keys(a);
  return keys.length === Object.keys(b).length && keys.every(k => Object.hasOwn(b, k) && same(a[k], b[k]));
};
const assert = {
  equal(a, b) { if (!Object.is(a, b)) fail('equal: ' + String(a) + ' !== ' + String(b)); },
  strictEqual(a, b) { this.equal(a, b); },
  deepEqual(a, b) { if (!same(a, b)) fail('deepEqual: ' + JSON.stringify(a) + ' !== ' + JSON.stringify(b)); },
  throws(fn, predicate) { try { fn(); } catch (e) { if (predicate(e)) return; throw e; } fail('expected throw'); },
  async rejects(promise, predicate) { try { await promise; } catch (e) { if (predicate(e)) return; throw e; } fail('expected rejection'); }
};
export async function verify() {
  let count = 0;
  ${fixtures.map(f => `{
    const api = await import('./lib/${f.name}.js');
    const oracle = await import('./${f.name}-oracle.mjs');
    await ({${f.check.toString()}}).check(api, oracle);
    count++;
  }`).join('\n')}
  const api = await import('./lib/consumer.js');
  for (const [value, expected] of [[undefined, 'missing'], [null, 'null'], [0, 'value'], [7, 'value']]) assert.equal(api.classify(value), expected);
  for (const [name, async] of [['run', false], ['runLater', true]]) {
    for (const result of [{ok:true,value:3}, {ok:false,error:'stop'}]) {
      const trace = [];
      const pending = api[name](() => { trace.push('source'); return async ? Promise.resolve(result) : result; });
      trace.push('caller');
      const actual = async ? await pending : pending;
      assert.deepEqual(actual, result.ok ? {ok:true,value:async ? 5 : 4} : result);
      if (!result.ok) assert.strictEqual(actual, result);
      assert.deepEqual(trace, ['source', 'caller']);
    }
    const error = new Error('effect');
    if (async) {
      await assert.rejects(api[name](() => { throw error; }), e => e === error);
      await assert.rejects(api[name](() => Promise.reject(error)), e => e === error);
    } else assert.throws(() => api[name](() => { throw error; }), e => e === error);
  }
  // Negative controls prove mismatched results and missing effects fail this harness.
  let rejected = 0;
  try { assert.equal('wrong', 'expected'); } catch { rejected++; }
  try { assert.deepEqual({value:null}, {value:undefined}); } catch { rejected++; }
  try { assert.throws(() => {}, () => true); } catch { rejected++; }
  try { await assert.rejects(Promise.resolve(), () => true); } catch { rejected++; }
  assert.equal(rejected, 4);
  return {fixtures: count, crossModule: true, negativeControls: rejected};
}
`;
  for (const f of fixtures) writeFileSync(join(root, `${f.name}-oracle.mjs`), f.oracle);
  writeFileSync(join(root, 'harness.mjs'), harness);
  writeFileSync(join(root, 'runner.mjs'), `import { verify } from './harness.mjs'; console.log(JSON.stringify(await verify()));\n`);
  writeFileSync(join(root, 'index.html'), '<!doctype html><meta charset="utf-8"><title>Tangi runtime verification</title>');
  const expected = { fixtures: fixtures.length, crossModule: true, negativeControls: 4 };
  for (const runtime of [process.execPath, process.env.BUN || 'bun']) {
    const output = execFileSync(runtime, [join(root, 'runner.mjs')], { cwd: root, encoding: 'utf8', timeout: 30000 });
    assert.deepEqual(JSON.parse(output.trim()), expected);
    console.log(`${runtime === process.execPath ? 'Node' : 'Bun'}: passed`);
  }
  server = createServer((request, response) => {
    try {
      const pathname = decodeURIComponent(new URL(request.url, 'http://localhost').pathname);
      const path = resolve(root, '.' + pathname);
      if (!path.startsWith(root + sep)) { response.writeHead(403).end(); return; }
      const content = readFileSync(path);
      response.setHeader('Content-Type', path.endsWith('.html') ? 'text/html' : 'text/javascript');
      response.end(content);
    } catch { response.writeHead(404).end(); }
  });
  await new Promise((resolve, reject) => { server.once('error', reject); server.listen(0, '127.0.0.1', resolve); });
  const origin = `http://127.0.0.1:${server.address().port}`;
  browser = await chromium.launch({ headless: true });
  const page = await browser.newPage();
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  await page.route('**/*', route => new URL(route.request().url()).origin === origin ? route.continue() : route.abort());
  await page.goto(`${origin}/index.html`);
  const result = await page.evaluate(async () => (await import('./harness.mjs')).verify());
  assert.deepEqual(result, expected);
  assert.deepEqual(errors, []);
  console.log('Chromium: passed');
} finally {
  if (browser) await browser.close();
  if (server) await new Promise((resolve, reject) => server.close(error => error ? reject(error) : resolve()));
  rmSync(root, { recursive: true, force: true });
}
