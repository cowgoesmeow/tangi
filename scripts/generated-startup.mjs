// Run separately from the warmed throughput and allocation gates.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { buildSync } from 'esbuild';

const root = mkdtempSync(join(tmpdir(), 'tangi-startup-'));
try {
  const write = (file, body) => writeFileSync(join(root, file), body);
  write('package.json', '{"type":"module"}');
  write('host.js', 'export function run(source, make) { const xs = source(), f = make(), out = []; for (const x of xs) { const y = f(x); if (y !== undefined) out.push(y); } return out; }');
  write('batch.tg', 'type Mapper = (number) -> Option<number>\nexport fn run(source: () -> Array<number>, make: () -> Mapper) { Array.filterMap(source(), make()) }\n');
  write('measure.mjs', `const events = [];
const source = () => { events.push('source'); return [1, 2, 3]; };
const make = () => { events.push('make'); return n => { events.push(n); return n % 2 ? n * 2 : undefined; }; };
const start = performance.now();
const { run } = await import(process.argv[2]);
const loaded = performance.now();
const result = run(source, make);
const end = performance.now();
console.log(JSON.stringify({ importMs: loaded - start, firstCallMs: end - loaded, events, result }));`);
  const bins = process.argv.slice(2);
  assert(bins.length, 'Pass at least one compiler');
  const variants = ['host', ...bins.map(bin => execFileSync(resolve(bin), ['--version'], {encoding: 'utf8'}).trim())];
  const results = variants.map((name, i) => {
    if (i) execFileSync(resolve(bins[i - 1]), ['build', 'batch.tg', '--emit', 'js', '--out-dir', 'out'], {cwd: root});
    const [bundle] = buildSync({ absWorkingDir: root, entryPoints: [i ? 'out/batch.js' : 'host.js'], bundle: true, minify: true, format: 'esm', write: false }).outputFiles;
    write(i + '.mjs', bundle.contents);
    return { name, bytes: bundle.contents.length, samples: [] };
  });
  for (let r = 0; r < 12; r++) {
    for (let j = 0; j < results.length; j++) {
      const i = (j + r) % results.length;
      const start = performance.now();
      const raw = execFileSync(process.execPath, ['measure.mjs', './' + i + '.mjs'], {cwd: root, encoding: 'utf8'});
      const processMs = performance.now() - start;
      const {events, result, ...timing} = JSON.parse(raw);
      assert.deepEqual(events, ['source', 'make', 1, 2, 3]);
      assert.deepEqual(result, [2, 6]);
      results[i].samples.push({...timing, processMs});
    }
  }
  console.log(JSON.stringify(results));
} finally { rmSync(root, {recursive: true, force: true}); }
