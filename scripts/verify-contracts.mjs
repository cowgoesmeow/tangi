// Exercise a published package, including what happens when the next build fails.
import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';

const cli = resolve(process.argv[2]);
const tsc = resolve('node_modules/typescript/bin/tsc');
const root = mkdtempSync(join(tmpdir(), 'floe-contracts-'));
const write = (file, data) => writeFileSync(join(root, file), data);
const read = file => readFileSync(join(root, file), 'utf8');
const run = (binary, ...args) => execFileSync(binary, args, { cwd: root, stdio: 'inherit' });
function build(success) {
  const result = spawnSync(cli, ['build', '--timings=json'], { cwd: join(root, 'lib'), encoding: 'utf8' });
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
  cpSync('tests/compatibility/0.12/src', join(root, 'lib'), { recursive: true });
  cpSync('tests/compatibility/0.13/consumer.mts', join(root, 'consumer.mts'));
  write('package.json', JSON.stringify({
    name: '@example/readings', type: 'module', floe: { source: 'lib', emit: 'js', outDir: 'output' },
    exports: { '.': { types: './output/index.d.ts', import: './output/index.js' } },
  }));
  write('floe.jsonc', '{"runtime":"browser",}');
  run(cli, 'config', 'helpers');
  const manifest = read('package.json');
  build(true);
  run(process.execPath, tsc, '--strict', '--module', 'nodenext', '--target', 'es2022', '--exactOptionalPropertyTypes', '--noUncheckedIndexedAccess', 'consumer.mts');
  run(process.execPath, 'consumer.mjs');
  write('lib/sample.fl', 'export let invalid: number = "wrong"\n');
  build(false);
  assert.equal(read('package.json'), manifest);
  run('bun', 'consumer.mjs');
  console.log('PASS package configuration, timing reports, helper subpath and last successful output');
} finally {
  rmSync(root, { recursive: true, force: true });
}
