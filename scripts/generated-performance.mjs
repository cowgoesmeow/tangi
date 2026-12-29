// Run with Node for V8 allocation sampling, separately from the wall-clock trials.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { Session } from 'node:inspector/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { buildSync } from 'esbuild';
import { workloads } from './generated-workloads.mjs';

const source = `export fn run(xs: Array<number>): Array<number> {
    Array.filterMap(xs, (n: number) => if n % 2 == 0 { Some(n * 3) } else { None })
}
type Mapper = (number) -> Option<number>
export fn fromSource(left: () -> Array<number>, right: () -> Mapper) {
    Array.filterMap(left(), right())
}
export fn unused(): string { "TREE_SHAKE_ME" }
`;

const previousSource = `export let run(xs: Array<number>) -> Array<number> = {
    Array.filterMap(xs, (n: number) -> if n % 2 == 0 { Some(n * 3) } else { None })
}
typealias Mapper = (number) -> Option<number>
export let fromSource(left: () -> Array<number>, right: () -> Mapper) = {
    Array.filterMap(left(), right())
}
export let unused() -> string = { "TREE_SHAKE_ME" }
`;

async function compile(binary, root) {
  const exec = (...args) => execFileSync(resolve(binary), args, { cwd: root, encoding: 'utf8' });
  const version = exec('--version').trim();
  const compatibleSource = Number(version.match(/\b0\.(\d+)\./)?.[1]) < 36
    ? source.replace('type Mapper =', 'typealias Mapper =') : source;
  const inputFile = version.startsWith('floe ') ? 'batch.fl' : 'batch.tg';
  writeFileSync(join(root, inputFile), /^floe 0\.21\./.test(version) ? previousSource : compatibleSource);
  exec('build', inputFile, '--emit', 'js', '--out-dir', 'lib');
  const js = readFileSync(join(root, 'lib/batch.js'), 'utf8');
  assert.match(js, /TREE_SHAKE_ME/);
  const { outputFiles: [map, bundle] } = buildSync({
    stdin: { contents: 'export { run, fromSource } from "./lib/batch.js"', resolveDir: root },
    bundle: true, minify: true, format: 'esm', sourcemap: 'external',
    outfile: join(root, 'out.mjs'), write: false,
  });
  assert.doesNotMatch(bundle.text, /TREE_SHAKE_ME/);
  const { mappings, sources } = JSON.parse(map.text);
  assert(mappings && sources.some(path => path.endsWith(inputFile)));
  writeFileSync(join(root, 'out.mjs'), bundle.contents);
  const { run, fromSource } = await import(pathToFileURL(join(root, 'out.mjs')));
  return { run, fromSource, version, js_bytes: Buffer.byteLength(js),
    bundle_bytes: bundle.contents.length, cases: [] };
}

function batch(run, input, calls) {
  let sum = 0;
  for (let i = 0; i < calls; i++) {
    const result = run(input);
    sum += result[i % result.length];
  }
  return sum;
}

async function allocations(run, input, calls) {
  const session = new Session();
  session.connect();
  try {
    await session.post('HeapProfiler.startSampling', { samplingInterval: 1024,
      includeObjectsCollectedByMinorGC: true, includeObjectsCollectedByMajorGC: true });
    batch(run, input, calls);
    const { profile } = await session.post('HeapProfiler.stopSampling');
    const bytes = profile.samples.reduce((sum, sample) => sum + sample.size, 0);
    assert(bytes > 0);
    return bytes / calls;
  } finally { session.disconnect(); }
}

const roots = [];
try {
  const builds = [];
  for (const binary of [process.env.TANGI_BASELINE, process.env.TANGI ?? 'target/ci/tangi'].filter(Boolean)) {
    const root = mkdtempSync(join(tmpdir(), 'tangi-generated-'));
    roots.push(root);
    writeFileSync(join(root, 'package.json'), '{"type":"module"}');
    builds.push(await compile(binary, root));
  }
  for (const [mode, length] of [['inline', 8], ['inline', 1024], ['factories', 8], ['factories', 1024]]) {
    const input = Array.from({ length }, (_, i) => i);
    const expected = input.filter(n => n % 2 === 0).map(n => n * 3);
    const left = () => input;
    const transform = n => n % 2 === 0 ? n * 3 : undefined;
    const right = () => transform;
    const trials = builds.map(({ run, fromSource, cases }) => ({
      run: mode === 'inline' ? run : () => fromSource(left, right), cases,
    }));
    const calls = 2 ** 20 / length;
    const checksum = batch(() => expected, input, calls);
    for (const { run, cases } of trials) {
      assert.deepEqual(run(input), expected);
      assert.equal(batch(run, input, calls), checksum);
      cases.push({ mode, length, calls, ms: [] });
    }
    for (let round = 0; round < 12; round++) {
      for (const { run, cases } of trials) {
        const start = performance.now();
        const sum = batch(run, input, calls);
        cases.at(-1).ms.push(performance.now() - start);
        assert.equal(sum, checksum);
      }
      trials.reverse();
    }
    for (const { run, cases } of trials) {
      const sample = cases.at(-1);
      const sorted = sample.ms.toSorted((a, b) => a - b);
      sample.median_ms = (sorted[5] + sorted[6]) / 2;
      sample.sampled_bytes_per_call = await allocations(run, input, calls);
    }
  }
  const workloadRoot = mkdtempSync(join(tmpdir(), 'tangi-workloads-'));
  roots.push(workloadRoot);
  writeFileSync(join(workloadRoot, 'package.json'), '{"type":"module"}');
  const workloadResults = await workloads(process.env.TANGI ?? 'target/ci/tangi', workloadRoot);
  let workloadBaseline;
  if (process.env.TANGI_BASELINE) {
    const version = execFileSync(resolve(process.env.TANGI_BASELINE), ['--version'], { encoding: 'utf8' });
    // Keep the historical 0.21 filterMap comparison usable; its syntax predates
    // these fixtures. Modern baselines compare the complete workload set.
    if (!/^floe 0\.21\./.test(version)) {
      const root = mkdtempSync(join(tmpdir(), 'tangi-workloads-baseline-'));
      roots.push(root);
      writeFileSync(join(root, 'package.json'), '{"type":"module"}');
      workloadBaseline = await workloads(process.env.TANGI_BASELINE, root);
    }
  }
  console.log(JSON.stringify({ node: process.version, builds, workloads: workloadResults,
    ...(workloadBaseline ? { workload_baseline: workloadBaseline } : {}) }, null, 2));
} finally {
  for (const root of roots) rmSync(root, { recursive: true, force: true });
}
