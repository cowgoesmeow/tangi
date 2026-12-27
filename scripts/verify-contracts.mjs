// Exercise a published package, including what happens when the next build fails.
import assert from 'node:assert/strict';
import ts from 'typescript';
import { execFileSync, spawnSync } from 'node:child_process';
import { cpSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';

const cli = resolve(process.argv[2]);
const previous = process.argv[3] && resolve(process.argv[3]);
const tsc = resolve('node_modules/typescript/bin/tsc');
const root = mkdtempSync(join(tmpdir(), 'floe-contracts-'));
const cached = mkdtempSync(join(tmpdir(), 'floe-standalone-'));
const write = (file, data) => writeFileSync(join(root, file), data);
const read = file => readFileSync(join(root, file), 'utf8');
const run = (binary, ...args) => execFileSync(binary, args, { cwd: root, stdio: 'inherit' });
// Check every shared declaration both ways, including the precise 0.32
// correction. Never silently omit isNone from the API check.
function sharedBaselines() {
  const original = JSON.parse(read('original.json'));
  const candidate = JSON.parse(read('candidate.json'));
  const before = 'export declare function isNone<T>(value: T): value is Extract<T, null | undefined>;';
  const after = 'export declare function isNone<T>(value: T): value is T & (null | undefined);';
  const oldFile = original.entries['./helpers'];
  const newFile = candidate.entries['./helpers'];
  if (original.files[oldFile].includes(before)) {
    assert.ok(candidate.files[newFile].includes(after), 'unexpected isNone declaration');
    original.files[oldFile] = original.files[oldFile].replace(before, after);
    candidate.files[newFile] = candidate.files[newFile].replace(after, before);
    console.log('Expected API change: isNone narrows unknown to null | undefined instead of never');
  }
  write('upgrade.json', JSON.stringify(original));
  const helpers = snapshot => ts.createSourceFile('helpers.d.ts',
    snapshot.files[snapshot.entries['./helpers']], ts.ScriptTarget.Latest);
  const existing = new Set(helpers(original).statements.map(node => node.name?.text));
  const file = helpers(candidate);
  const additions = new Set(['Variant', 'assertNever', 'toNullable']);
  candidate.files[candidate.entries['./helpers']] = file.statements
    .filter(node => !additions.has(node.name?.text) || existing.has(node.name.text))
    .map(node => node.getFullText(file)).join('');
  write('shared.json', JSON.stringify(candidate));
}
function build(compiler, success) {
  const result = spawnSync(compiler, ['build', '--timings=json'], { cwd: join(root, 'lib'), encoding: 'utf8' });
  assert.equal(result.status, success ? 0 : 1, result.stderr);
  const reports = result.stderr.split(/\r?\n/).filter(line => line.startsWith('{'));
  assert.equal(reports.length, 1, result.stderr);
  const report = JSON.parse(reports[0]);
  assert.equal(report.command, 'build');
  assert.equal(report.success, success);
  for (const ms of [report.total_ms, ...['parse', 'resolve', 'check', 'codegen', 'host', 'emit'].map(key => report.phases_ms[key])]) {
    assert.ok(Number.isFinite(ms) && ms >= 0);
  }
}
try {
function checkStandalone(compiler, legacy) {
  // No tsconfig, environment config or installed TypeScript: keep this graph cacheable.
  const invoke = (...args) => execFileSync(compiler, args, { cwd: cached });
  for (const factor of [2, 2, 3, 2]) {
    writeFileSync(join(cached, 'src/index.fl'), `${legacy ? "export let scale(n: number) -> number =" : "export fn scale(n: number): number"} { n * ${factor} }\n`);
    invoke('build', 'src', '--emit', 'js', '--out-dir', 'out');
    const stamps = readdirSync(join(cached, '.floe/cache')).filter(file => /^standalone-.*\.stamp$/.test(file));
    assert.equal(stamps.length, 1, 'expected a standalone build receipt');
    const actual = execFileSync(process.execPath, ['--input-type=module', '-e',
      'import { scale } from "./out/index.js"; console.log(scale(3))'], { cwd: cached, encoding: 'utf8' });
    assert.equal(Number(actual), 3 * factor, 'stale standalone implementation');
  }
}
  cpSync('tests/compatibility/0.12/src', join(root, 'lib'), { recursive: true });
  mkdirSync(join(cached, 'src'));
  writeFileSync(join(cached, 'package.json'), '{"type":"module"}');
  // Check the emitted behavior from a real JS caller, independently of the
  // frozen upgrade fixture that also has to build on older compilers.
  const readings = join(root, 'readings');
  mkdirSync(readings);
  write('readings/package.json', '{"type":"module"}');
  write('readings/reading.fl', `
export fn reading(xs: Array<number>, index: number): number {
    match xs[index] {
        Some(value) -> value,
        None -> -1,
    }
}
export fn count(pair: (string, number)): number { pair[1] }
`);
  execFileSync(cli, ['build', 'reading.fl', '--emit', 'js', '--out-dir', 'out'], { cwd: readings });
  write('readings/check.mjs', `
    import assert from 'node:assert/strict';
    import { reading, count } from './out/reading.js';
    assert.equal(reading([0], 0), 0);
    assert.equal(reading([], 0), -1);
    assert.equal(reading([12], -1), -1);
    assert.equal(reading([12], 0.5), -1);
    assert.equal(count(['Bay', 3]), 3);
  `);
  for (const runtime of [process.execPath, 'bun']) {
    execFileSync(runtime, ['check.mjs'], { cwd: readings, stdio: 'inherit' });
  }
  cpSync('tests/compatibility/0.13/consumer.mts', join(root, 'legacy.mts'));
  cpSync('tests/compatibility/0.27/consumer.mts', join(root, 'consumer.mts'));
  write('package.json', JSON.stringify({
    name: '@example/readings', type: 'module', floe: { source: 'lib', emit: 'js', outDir: 'output' },
    exports: { '.': { types: './output/index.d.ts', import: './output/index.js' } },
  }));
  write('floe.jsonc', '{"runtime":"browser",}');
  mkdirSync(join(root, 'node_modules'));
  symlinkSync(resolve('node_modules/typescript'), join(root, 'node_modules/typescript'), 'junction');
  run(previous || cli, 'config', 'helpers');
  const manifest = read('package.json');
  const published = () => Object.fromEntries(readdirSync(join(root, 'output'), { recursive: true, withFileTypes: true })
    .filter(entry => entry.isFile())
    .map(entry => [join(entry.parentPath, entry.name), readFileSync(join(entry.parentPath, entry.name))]));
  // Keep the package, output tree and caches in place across compiler changes.
  for (const [step, compiler] of (previous ? [previous, cli, previous] : [cli]).entries()) {
    const version = execFileSync(compiler, ['--version'], { encoding: 'utf8' });
    const [major, minor] = version.slice('floe '.length).split('.').map(Number);
    const legacy = major === 0 && minor < 22;
    const client = major === 0 && minor < 27 ? 'legacy' : 'consumer';
    cpSync('tests/compatibility/0.12/src', join(root, 'lib'), { recursive: true });
    if (!legacy) run(compiler, 'check', 'lib', '--fix');
    const sample = read('lib/sample.fl');
    const entry = read('lib/index.fl');
    build(compiler, true);
    if (step === 0) run(compiler, 'api', 'snapshot', '--output', 'original.json');
    if (step === 1) {
      run(compiler, 'api', 'snapshot', '--output', 'candidate.json');
      sharedBaselines();
      run(compiler, 'api', 'check', 'upgrade.json');
    }
    if (step === 2) {
      run(compiler, 'api', 'check', 'original.json');
      run(compiler, 'api', 'check', 'shared.json');
      run(compiler, 'api', 'snapshot', '--output', 'restored.json');
      assert.deepEqual(JSON.parse(read('restored.json')), JSON.parse(read('original.json')));
    }
    run(process.execPath, tsc, '--strict', '--module', 'nodenext', '--target', 'es2022', '--exactOptionalPropertyTypes', '--noUncheckedIndexedAccess', `${client}.mts`);
    run(process.execPath, `${client}.mjs`);
    checkStandalone(compiler, legacy);
    // The configured package also needs to replace its implementation through public exports.
    write('lib/index.fl', entry.replace('scale(_, 2)', 'scale(_, 3)'));
    build(compiler, true);
    run(process.execPath, '--input-type=module', '-e', `
      import { reading } from '@example/readings';
      import { matchResult } from '@example/readings/helpers';
      const actual = matchResult(reading(3, 0), { Ok: n => n, Err: () => null });
      if (actual !== 9) throw Error('stale package after same-size edit: ' + actual);
    `);
    write('lib/index.fl', entry);
    build(compiler, true);
    run(process.execPath, `${client}.mjs`);
    const files = published();
    write('lib/sample.fl', `export ${legacy ? "let" : "const"} invalid: number = "wrong"\n`);
    build(compiler, false);
    assert.equal(read('package.json'), manifest);
    assert.deepEqual(published(), files, 'failed build modified published output');
    run('bun', `${client}.mjs`);
    write('lib/sample.fl', sample);
    build(compiler, true);
    run(process.execPath, `${client}.mjs`);
    console.log(`PASS ${['install', 'upgrade', 'rollback'][step]}: package API, timings, helper subpath, same-size edits, failure preservation and recovery`);
  }
} finally {
  rmSync(root, { recursive: true, force: true });
  rmSync(cached, { recursive: true, force: true });
}
