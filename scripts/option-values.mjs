// Compare equivalent generic definitions, including the cost at multiple call sites.
import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { buildSync } from 'esbuild';

const compiler = resolve(process.argv[2]);
const root = mkdtempSync(join(tmpdir(), 'tangi-values-'));
const write = (name, body) => writeFileSync(join(root, name), body);
const variants = {
  template: 'Option.values(xs)',
  composition: 'Array.filterMap(xs, (x: Option<number | null>) => x)',
};
const native = 'export function values<T>(xs: (T | undefined)[]): T[] { const out: T[] = []; for (const x of xs) if (x !== undefined) out.push(x); return out }';
const names = Array.from({length: 8}, (_, i) => 'call' + i);
try {
  write('package.json', '{"type":"module"}');
  write('generic.tg', 'export fn values<T>(xs: Array<Option<T>>): Array<T> { Array.filterMap(xs, (x: Option<T>) => x) }');
  const generic = spawnSync(compiler, ['check', 'generic.tg'], {cwd: root, encoding: 'utf8'});
  assert.equal(generic.status, 1);
  assert.match(generic.stderr, /cannot distinguish a present value from absence/);
  for (const [kind, expression] of Object.entries(variants)) {
    write(kind + '.tg', names.map(name => 'export fn ' + name + '(xs: Array<Option<number | null>>): Array<number | null> { ' + expression + ' }').join('\n') + '\nexport fn once(get: () -> Array<Option<number | null>>): Array<number | null> { ' + expression.replace('xs', 'get()') + ' }');
    execFileSync(compiler, ['build', kind + '.tg', '--emit', 'js', '--out-dir', kind], { cwd: root });
  }
  write('native.ts', native + '\n' + names.map(name => 'export function ' + name + '<T>(xs:(T|undefined)[]): T[] { return values(xs) }').join('\n'));
  const results = [];
  for (const kind of [...Object.keys(variants), 'native']) {
    const module = kind === 'native' ? './native.js' : './' + kind + '/' + kind + '.js';
    write('check.ts', 'import { call0 } from "' + module + '"; const a: (null|number)[] = call0([null, 0, undefined]); // @ts-expect-error a numeric element is not a string\nconst bad: string[] = call0([1]);');
    execFileSync(process.execPath, [resolve('node_modules/typescript/bin/tsc'), '--strict', '--module', 'nodenext', '--noEmit', 'check.ts'], { cwd: root, stdio: 'inherit' });
    const bytes = {};
    for (const count of [0, 1, names.length]) {
      const contents = count ? 'export { ' + names.slice(0, count).join(',') + ' } from "' + module + '";' : 'import "' + module + '";';
      const { outputFiles: [bundle] } = buildSync({ stdin: { contents, resolveDir: root }, format: 'esm', bundle: true, minify: true, write: false });
      bytes[count] = bundle.contents.length;
      if (!count) assert.equal(bytes[count], 0);
      if (count === 1) write(kind + '.mjs', bundle.contents);
    }
    const { call0 } = await import(pathToFileURL(join(root, kind + '.mjs')));
    let reads = 0;
    const input = [undefined, null, 0, , 5];
    Object.defineProperty(input, 0, { get() { reads++; return undefined; } });
    assert.deepEqual(call0(input), [null, 0, 5]);
    assert.equal(reads, 1);
    const trace = [];
    const custom = [1, undefined, 2];
    custom[Symbol.iterator] = function* () { trace.push('iterate'); yield 3; };
    const iterated = call0(custom);
    assert.deepEqual(iterated, [3]);
    assert.deepEqual(trace, ['iterate']);
    if (kind !== 'native') {
      const { once } = await import(pathToFileURL(join(root, module)));
      let calls = 0;
      assert.deepEqual(once(() => { calls++; return custom; }), [3]);
      assert.equal(calls, 1);
      assert.deepEqual(trace, ['iterate', 'iterate']);
    }
    const xs = Array.from({length: 256}, (_, n) => n % 3 ? n : undefined);
    const samples = [];
    for (let round = 0; round < 9; round++) {
      const start = performance.now();
      let total = 0;
      for (let i = 0; i < 4096; i++) total += call0(xs).length;
      const elapsed = performance.now() - start;
      assert.equal(total, 4096 * 170);
      if (round) samples.push(elapsed);
    }
    results.push({kind, bytes, trace, iterated, median_ms: samples.toSorted((a,b) => a-b)[3], samples});
  }
  console.log(JSON.stringify(results, null, 2));
} finally { rmSync(root, {recursive: true, force: true}); }
