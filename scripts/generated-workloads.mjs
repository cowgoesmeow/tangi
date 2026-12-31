// Run via TANGI=/path/to/tangi bun run bench:generated (Node executes the measurements).
// Optional TANGI_BASELINE=/path/to/older/tangi adds the same workloads for that compiler.
// TANGI_BENCH_CALLS=4096 TANGI_BENCH_ROUNDS=5 gives a small repeatable local comparison.
// Raw emitted bytes may include sourcemaps; unbundled_js_bytes strips TS and maps.
// Runtime samples are observations, never pass/fail thresholds.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { readFileSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { Session } from 'node:inspector/promises';
import { buildSync, transformSync } from 'esbuild';

const tangi = `
fn add(a: number, b: number): number { a + b }
export fn matching(source: () -> number): number {
    match source() {
        0 -> 10,
        1 -> 20,
        _ -> 30,
    }
}
export fn nested(n: number): number {
    if n < 0 { if n < -4 { -2 } else { -1 } }
    else { if n > 4 { 2 } else { 1 } }
}
export fn pipes(source: () -> number): number {
    source() |> add(_, 3) |> add(4, _)
}
export fn partials(n: number): number {
    const plus = add(n, _)
    plus(7)
}
export fn collections(xs: Array<number>): Array<number> {
    xs |> Array.filterMap((n: number) => if n % 2 == 0 { Some(n * 3) } else { None })
}
export struct Row { value: number, label: string }
export fn records(row: Row, next: () -> number): Row {
    Row { ...row, value: next() }
}
export async fn propagation(source: () -> Promise<Result<number, string>>): Result<number, string> {
    const n = (source() |> await)?
    Ok(n + 7)
}
export fn strings(path: string): string {
    match path { "/users/{id}/posts/{post}" -> id, "/users/{id}" -> id, _ -> "missing" }
}
export fn unused(): string { "WORKLOAD_TREE_SHAKE_ME" }
`;

// Deliberately ordinary idiomatic TS, not a copy of the compiler output.
const handwritten = `
type Result<T, E> = { ok: true, value: T } | { ok: false, error: E };
export function matching(source: () => number): number {
    const n = source();
    switch (n) { case 0: return 10; case 1: return 20; default: return 30; }
}
export function nested(n: number): number {
    if (n < 0) { return n < -4 ? -2 : -1; }
    return n > 4 ? 2 : 1;
}
function add(a: number, b: number): number { return a + b; }
export function pipes(source: () => number): number { return add(4, add(source(), 3)); }
export function partials(n: number): number { const plus = (b: number) => add(n, b); return plus(7); }
export function collections(xs: number[]): number[] {
    const out: number[] = [];
    for (const n of xs) { if (n % 2 === 0) out.push(n * 3); }
    return out;
}
export function records(row: { value: number, label: string }, next: () => number) {
    return { ...row, value: next() };
}
export async function propagation(source: () => Promise<Result<number, string>>): Promise<Result<number, string>> {
    const result = await source();
    if (!result.ok) return result;
    return { ok: true, value: result.value + 7 };
}
export function strings(path: string): string {
  const pieces = path.split("/");
  if (pieces[0] === "" && pieces[1] === "users" && pieces[2] &&
      (pieces.length === 3 || pieces.length === 5 && pieces[3] === "posts" && pieces[4])) return pieces[2];
  return "missing";
}
export function unused(): string { return "WORKLOAD_TREE_SHAKE_ME"; }
`;
const names = ['matching', 'nested', 'pipes', 'partials', 'collections', 'records', 'propagation', 'strings'];

function bundle(root, filename, label) {
  const source = readFileSync(join(root, filename), 'utf8');
  const { outputFiles } = buildSync({
    stdin: { contents: `export { ${names.join(', ')} } from './${filename}'`, resolveDir: root },
    bundle: true, minify: true, format: 'esm', write: false,
  });
  assert.doesNotMatch(outputFiles[0].text, /WORKLOAD_TREE_SHAKE_ME/);
  const path = join(root, `${label}.mjs`);
  writeFileSync(path, outputFiles[0].contents);
  // Measure each retained export separately as well as the complete workload graph.
  const retained = Object.fromEntries(names.map(name => {
    const { outputFiles: [output] } = buildSync({
      stdin: { contents: `export { ${name} } from './${filename}'`, resolveDir: root },
      bundle: true, minify: true, format: 'esm', write: false,
    });
    assert.doesNotMatch(output.text, /WORKLOAD_TREE_SHAKE_ME/);
    return [name, output.contents.length];
  }));
  return { path, source_bytes: Buffer.byteLength(source),
    unbundled_js_bytes: Buffer.byteLength(transformSync(source, { loader: filename.endsWith('.ts') ? 'ts' : 'js' }).code),
    bundle_bytes: outputFiles[0].contents.length, retained_export_bytes: retained, tree_shaken: true };
}

async function parity(api) {
  for (const [path, expected] of [['/users/alice', 'alice'], ['/users/bob/posts/42', 'bob'], ['/unknown', 'missing']]) {
    assert.equal(api.strings(path), expected);
  }
  for (const n of [-10, -4, -1, 0, 1, 4, 9]) {
    const log = [];
    const source = () => { log.push(n); return n; };
    assert.equal(api.matching(source), n === 0 ? 10 : n === 1 ? 20 : 30);
    assert.deepEqual(log, [n]);
    log.length = 0;
    assert.equal(api.pipes(source), n + 7);
    assert.deepEqual(log, [n]);
    assert.equal(api.partials(n), n + 7);
    assert.equal(api.nested(n), n < 0 ? n < -4 ? -2 : -1 : n > 4 ? 2 : 1);
  }
  for (const xs of [[], [0], [-4, -3, 0, 1, 2], Array.from({ length: 64 }, (_, i) => i)]) {
    const before = [...xs];
    assert.deepEqual(api.collections(xs), xs.filter(n => n % 2 === 0).map(n => n * 3));
    assert.deepEqual(xs, before);
  }
  const row = { value: 1, label: 'kept' };
  let calls = 0;
  const updated = api.records(row, () => { calls++; return 2; });
  assert.deepEqual(updated, { value: 2, label: 'kept' });
  assert.notEqual(updated, row);
  assert.deepEqual(row, { value: 1, label: 'kept' });
  assert.equal(calls, 1);
  const reads = [];
  const observable = {
    get value() { reads.push('value'); return 1; },
    get label() { reads.push('label'); return 'kept'; },
  };
  assert.deepEqual(api.records(observable, () => { reads.push('next'); return 2; }),
    { value: 2, label: 'kept' });
  assert.deepEqual(reads, ['value', 'label', 'next']);
  const error = new Error('preserve identity');
  for (const name of ['matching', 'pipes']) {
    assert.throws(() => api[name](() => { throw error; }), thrown => thrown === error);
  }
  assert.throws(() => api.records(row, () => { throw error; }), thrown => thrown === error);
  const trace = [];
  const pending = api.propagation(() => { trace.push('source'); return Promise.resolve({ ok: true, value: 3 }); });
  trace.push('caller');
  assert.deepEqual(await pending, { ok: true, value: 10 });
  assert.deepEqual(trace, ['source', 'caller']);
  const failure = { ok: false, error: 'stop' };
  assert.strictEqual(await api.propagation(() => Promise.resolve(failure)), failure);
  await assert.rejects(api.propagation(() => Promise.reject(error)), thrown => thrown === error);
  await assert.rejects(api.propagation(() => { throw error; }), thrown => thrown === error);
}

function positiveInteger(name, fallback) {
  const value = Number(process.env[name] ?? fallback);
  assert(Number.isSafeInteger(value) && value > 0, `${name} must be a positive integer`);
  return value;
}

export async function workloads(binary, root) {
  const version = execFileSync(resolve(binary), ['--version'], { encoding: 'utf8' }).trim();
  // Row is nominal in both releases; 0.35 typealias would change the workload.
  const minor = Number(version.match(/\b0\.(\d+)\./)?.[1]);
  const records = minor < 50
    ? tangi.replace('...row, value: next()', 'value: next(), ..row') : tangi;
  const fixture = minor < 36
    ? records.replace('export struct Row {', 'export type Row = {') : records;
  const inputFile = version.startsWith('floe ') ? 'workloads.fl' : 'workloads.tg';
  writeFileSync(join(root, inputFile), fixture);
  execFileSync(resolve(binary), ['build', inputFile, '--emit', 'js', '--out-dir', 'workload-lib'],
    { cwd: root, encoding: 'utf8' });
  writeFileSync(join(root, 'handwritten.ts'), handwritten);
  const variants = [];
  const builds = [['compiled', 'workload-lib/workloads.js'], ['handwritten', 'handwritten.ts']];
  if (minor >= 50) {
    execFileSync(resolve(binary), ['build', inputFile, '--no-optimize', '--emit', 'js', '--out-dir', 'plain-lib'],
      { cwd: root, encoding: 'utf8' });
    builds.push(['unoptimized', 'plain-lib/workloads.js']);
  }
  for (const [label, filename] of builds) {
    const size = bundle(root, filename, label);
    const api = await import(pathToFileURL(size.path));
    await parity(api);
    const { path: _, ...metrics } = size;
    variants.push({ label, api, ...metrics, cases: [] });
  }
  const calls = positiveInteger('TANGI_BENCH_CALLS', 8192);
  const rounds = positiveInteger('TANGI_BENCH_ROUNDS', 7);
  const xs = Array.from({ length: 64 }, (_, i) => i);
  const row = { value: 1, label: 'kept' };
  let current = 0;
  const source = () => current;
  const matchSource = () => current % 3;
  const resultSource = () => Promise.resolve(current % 2 === 0
    ? { ok: true, value: current } : { ok: false, error: 'stop' });
  const invoke = (api, name, i) => {
    current = i;
    switch (name) {
      case 'matching': return api.matching(matchSource);
      case 'nested': return api.nested(i % 20 - 10);
      case 'pipes': return api.pipes(source);
      case 'partials': return api.partials(i);
      case 'collections': return api.collections(xs).length;
      case 'records': return api.records(row, source).value;
      case 'strings': return api.strings(i % 2 ? '/users/alice/posts/42' : '/missing').length;
      case 'propagation': return api.propagation(resultSource);
      default: throw new Error(name);
    }
  };
  for (const name of names) {
    const batch = name === 'propagation' ? async api => {
      let sum = 0;
      for (let i = 0; i < calls; i++) {
        const result = await invoke(api, name, i);
        sum += result.ok ? result.value : -1;
      }
      return sum;
    } : api => {
      let sum = 0;
      for (let i = 0; i < calls; i++) sum += invoke(api, name, i);
      return sum;
    };
    const checksum = await batch(variants[1].api);
    for (const variant of variants) {
      assert.equal(await batch(variant.api), checksum);
      variant.cases.push({ name, calls, checksum, ms: [] });
    }
    for (let round = 0; round < rounds; round++) {
      const order = round % 2 === 0 ? variants : [...variants].reverse();
      for (const variant of order) {
        const start = performance.now();
        const sum = await batch(variant.api);
        variant.cases.at(-1).ms.push(performance.now() - start);
        assert.equal(sum, checksum);
      }
    }
    for (const variant of variants) {
      const sample = variant.cases.at(-1);
      const sorted = [...sample.ms].sort((a, b) => a - b);
      const mid = Math.floor(sorted.length / 2);
      sample.median_ms = sorted.length % 2 ? sorted[mid] : (sorted[mid - 1] + sorted[mid]) / 2;
      const session = new Session();
      session.connect();
      try {
        await session.post('HeapProfiler.startSampling', { samplingInterval: 1024,
          includeObjectsCollectedByMinorGC: true, includeObjectsCollectedByMajorGC: true });
        assert.equal(await batch(variant.api), checksum);
        const { profile } = await session.post('HeapProfiler.stopSampling');
        sample.sampled_bytes_per_call = profile.samples.reduce((sum, item) => sum + item.size, 0) / calls;
      } finally { session.disconnect(); }
    }
  }
  return { compiler: version,
    calls, rounds, allocation_note: 'V8 statistical samples include shared harness overhead; zero samples are valid, not exact allocation counts.',
    variants: variants.map(({ api, ...result }) => result) };
}
