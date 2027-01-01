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
const root = mkdtempSync(join(tmpdir(), 'tangi-contracts-'));
const cached = mkdtempSync(join(tmpdir(), 'tangi-standalone-'));
const write = (file, data) => writeFileSync(join(root, file), data);
const read = file => readFileSync(join(root, file), 'utf8');
const run = (binary, ...args) => execFileSync(binary, args, { cwd: root, stdio: 'inherit' });
// Normalize only the reviewed Option signatures, in both directions.
// Everything else (including unrelated exports in ./helpers) stays checked.
function sharedBaselines() {
  const original = JSON.parse(read('original.json'));
  const candidate = JSON.parse(read('candidate.json'));
  const oldFile = original.entries['./helpers'];
  const newFile = candidate.entries['./helpers'];
  const changes = [
    [
      'export declare function isSome<T>(value: T): value is NonNullable<T>;',
      'export declare function isSome<T>(value: T): value is T & ({} | null);',
    ],
    [
      'export declare function isNone<T>(value: T): value is Extract<T, null | undefined>;',
      'export declare function isNone<T>(value: T): value is T & (null | undefined);',
      'export declare function isNone<T>(value: T): value is T & undefined;',
    ],
    [
      'export declare function matchOption<T, A, B>(value: T, handlers: {\n    Some: (value: NonNullable<T>) => A;\n    None: () => B;\n}): A | B;',
      'export declare function matchOption<T, A, B>(value: T, handlers: {\n    Some: (value: T & ({} | null)) => A;\n    None: () => B;\n}): A | B;',
    ],
    [
      'export declare function unwrapOr<T, F>(value: T, fallback: F): NonNullable<T> | F;',
      'export declare function unwrapOr<T, F>(value: T, fallback: F): (T & ({} | null)) | F;',
    ],
    [
      'export declare function toNullable<T>(value: T): NonNullable<T> | null;',
      'export declare function toNullable<T>(value: T): (T & ({} | null)) | null;',
    ],
  ];
  for (const signatures of changes) {
    const before = signatures.find(signature => original.files[oldFile].includes(signature));
    const after = signatures.find(signature => candidate.files[newFile].includes(signature));
    if (!before || before === after) continue;
    assert.ok(after, `unexpected replacement for ${before}`);
    assert.ok(signatures.indexOf(after) > signatures.indexOf(before), 'unexpected helper API rollback during upgrade');
    assert.equal(original.files[oldFile].split(before).length, 2, 'duplicate original helper declaration');
    assert.equal(candidate.files[newFile].split(after).length, 2, 'duplicate candidate helper declaration');
    original.files[oldFile] = original.files[oldFile].replace(before, after);
    candidate.files[newFile] = candidate.files[newFile].replace(after, before);
    console.log(`Expected API change: ${before} -> ${after}`);
  }
  const before = 'export declare function label(name: string | null | undefined): string;';
  const after = 'export declare function label(name: string | undefined): string;';
  const originalIndex = original.entries['.'];
  const candidateIndex = candidate.entries['.'];
  if (original.files[originalIndex].includes(before) && !candidate.files[candidateIndex].includes(before)) {
    assert.equal(original.files[originalIndex].split(before).length, 2);
    assert.equal(candidate.files[candidateIndex].split(after).length, 2);
    original.files[originalIndex] = original.files[originalIndex].replace(before, after);
    candidate.files[candidateIndex] = candidate.files[candidateIndex].replace(after, before);
    console.log(`Expected API change: ${before} -> ${after}`);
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
const receiptLayouts = new Set();
try {
function checkStandalone(compiler, legacy, layout) {
  // No tsconfig, environment config or installed TypeScript: keep this graph cacheable.
  const invoke = (...args) => execFileSync(compiler, args, { cwd: cached });
  const floe = execFileSync(compiler, ['--version'], { encoding: 'utf8' }).startsWith('floe ');
  const ext = floe ? 'fl' : 'tg';
  // Dependency tracking (0.51) and the emit-mode key (0.52) each changed
  // the slot. Rollback must reuse the old slot, not allocate a third.
  if (!floe) receiptLayouts.add(layout);
  for (const suffix of ['fl', 'tg']) rmSync(join(cached, `src/index.${suffix}`), { force: true });
  rmSync(join(cached, 'out'), { recursive: true, force: true });
  for (const factor of [2, 2, 3, 2]) {
    writeFileSync(join(cached, `src/index.${ext}`), `${legacy ? "export let scale(n: number) -> number =" : "export fn scale(n: number): number"} { n * ${factor} }\n`);
    invoke('build', 'src', '--emit', 'js', '--out-dir', 'out');
    const stamps = readdirSync(join(cached, `${floe ? '.floe' : '.tangi'}/cache`)).filter(file => /^standalone-.*\.stamp$/.test(file));
    assert.equal(stamps.length, floe ? 1 : receiptLayouts.size, 'expected one receipt per cache layout');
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
  write('readings/reading.tg', `
export fn reading(xs: Array<number>, index: number): number {
    match xs[index] {
        Some(value) -> value,
        None -> -1,
    }
}
export fn count(pair: (string, number)): number { pair[1] }
`);
  execFileSync(cli, ['build', 'reading.tg', '--emit', 'js', '--out-dir', 'out'], { cwd: readings });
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
  write('modern.mts', `
import './consumer.mjs';
import { isSome, isNone, matchOption, unwrapOr, toNullable } from '@example/readings/helpers';
function present(value: unknown): {} | null {
  if (isSome(value)) return value;
  const absent: undefined = isNone(value) ? value : undefined;
  return toNullable(absent);
}
function describe(value: string | null | undefined): string {
  if (isNone(value)) {
    const absent: undefined = value;
    return 'None';
  }
  // @ts-expect-error a present null must not be narrowed away
  const text: string = value;
  return value === null ? 'null' : value;
}
const payload: string | null | undefined = JSON.parse('null');
// @ts-expect-error fallback preserves a present null
const lostNull: string | number = unwrapOr(payload, 3);
const matched: string | null = matchOption(payload, { Some: value => value, None: () => 'missing' });
if (matched !== null || unwrapOr(payload, 3) !== null || describe(payload) !== 'null'
    || present(null) !== null || present(undefined) !== null) throw Error('nullable payload lost');
for (const value of [null, false, 0, '', NaN]) {
  if (!isSome(value) || isNone(value) || !Object.is(unwrapOr(value, 'fallback'), value)
      || !Object.is(matchOption(value, { Some: value => value, None: () => 'missing' }), value)) {
    throw Error('present Option payload lost');
  }
}
if (!isNone(undefined) || isSome(undefined) || unwrapOr(undefined, 3) !== 3
    || matchOption(undefined, { Some: () => 'wrong', None: () => 'absent' }) !== 'absent') {
  throw Error('undefined absence lost');
}
`);
  write('package.json', JSON.stringify({
    name: '@example/readings', type: 'module', tangi: { source: 'lib', emit: 'js', outDir: 'output' },
    exports: { '.': { types: './output/index.d.ts', import: './output/index.js' } },
  }));
  write('tangi.jsonc', '{"runtime":"browser",}');
  mkdirSync(join(root, 'node_modules'));
  symlinkSync(resolve('node_modules/typescript'), join(root, 'node_modules/typescript'), 'junction');
  const migrate = direction => execFileSync(process.execPath, [resolve('scripts/compatibility-copy.mjs'), root, direction]);
  if (previous && execFileSync(previous, ['--version'], { encoding: 'utf8' }).startsWith('floe ')) migrate('floe');
  run(previous || cli, 'config', 'helpers');
  const published = () => Object.fromEntries(readdirSync(join(root, 'output'), { recursive: true, withFileTypes: true })
    .filter(entry => entry.isFile())
    .map(entry => [join(entry.parentPath, entry.name), readFileSync(join(entry.parentPath, entry.name))]));
  // Preserve caches, but regenerate outputs when switching compiler identities.
  for (const [step, compiler] of (previous ? [previous, cli, previous] : [cli]).entries()) {
    const version = execFileSync(compiler, ['--version'], { encoding: 'utf8' });
    const floe = version.startsWith('floe ');
    const extension = floe ? 'fl' : 'tg';
    const [major, minor] = version.trim().split(' ')[1].split('.').map(Number);
    const legacy = major === 0 && minor < 22;
    const client = major === 0 && minor < 27 ? 'legacy'
      : major === 0 && minor < 35 ? 'consumer' : 'modern';
    rmSync(join(root, 'lib'), { recursive: true, force: true });
    cpSync(`tests/compatibility/${major > 0 || minor >= 36 ? '0.36' : '0.12'}/src`, join(root, 'lib'), { recursive: true });
    // Keep ownership manifests isolated while testing the same public package.
    if (step) rmSync(join(root, 'output'), { recursive: true });
    migrate(floe ? 'floe' : 'tangi');
    const manifest = read('package.json');
    if (!legacy) run(compiler, 'check', 'lib', '--fix');
    const sample = read(`lib/sample.${extension}`);
    const entry = read(`lib/index.${extension}`);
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
    const layout = major > 0 || minor >= 52 ? 'emit-mode'
      : minor >= 51 ? 'dependency-aware' : 'legacy';
    checkStandalone(compiler, legacy, layout);
    // The configured package also needs to replace its implementation through public exports.
    write(`lib/index.${extension}`, entry.replace('scale(_, 2)', 'scale(_, 3)'));
    build(compiler, true);
    run(process.execPath, '--input-type=module', '-e', `
      import { reading } from '@example/readings';
      import { matchResult } from '@example/readings/helpers';
      const actual = matchResult(reading(3, 0), { Ok: n => n, Err: () => null });
      if (actual !== 9) throw Error('stale package after same-size edit: ' + actual);
    `);
    write(`lib/index.${extension}`, entry);
    build(compiler, true);
    run(process.execPath, `${client}.mjs`);
    const files = published();
    write(`lib/sample.${extension}`, `export ${legacy ? "let" : "const"} invalid: number = "wrong"\n`);
    build(compiler, false);
    assert.equal(read('package.json'), manifest);
    assert.deepEqual(published(), files, 'failed build modified published output');
    run('bun', `${client}.mjs`);
    write(`lib/sample.${extension}`, sample);
    build(compiler, true);
    run(process.execPath, `${client}.mjs`);
    console.log(`PASS ${['install', 'upgrade', 'rollback'][step]}: package API, timings, helper subpath, same-size edits, failure preservation and recovery`);
  }
} finally {
  rmSync(root, { recursive: true, force: true });
  rmSync(cached, { recursive: true, force: true });
}
