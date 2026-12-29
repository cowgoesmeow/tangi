import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, rmSync, readdirSync, writeFileSync, mkdirSync, copyFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
const temp = mkdtempSync(join(tmpdir(), 'tangi-napi-'));
function run(command, args, options = {}) {
  const result = spawnSync(command, args, { encoding: 'utf8', ...options });
  assert.equal(result.status, 0, `${command}: ${result.stdout}\n${result.stderr}`);
  process.stdout.write(result.stdout);
}
try {
  run('bun', ['pm', 'pack', '--destination', temp]);
  const archive = readdirSync(temp).find(name => name.endsWith('.tgz'));
  const packed = join(temp, 'node_modules', '@tangi-example', 'native');
  mkdirSync(packed, { recursive: true });
  run('tar', ['xzf', join(temp, archive), '--strip-components=1', '-C', packed]);
  for (const runtime of ['node', 'bun']) run(runtime, ['scripts/probe.mjs', packed]);
  // An external package stays out of Tangi's relative JS emit graph. Exercise
  // its public types and loader without a TS adapter or access to Rust sources.
  writeFileSync(join(temp, 'package.json'), JSON.stringify({
    private: true, type: 'module', dependencies: { '@tangi-example/native': '0.0.0' },
  }));
  writeFileSync(join(temp, 'consumer.tg'), `import trusted { classify, later } from "@tangi-example/native"
import trusted { tagged, settled, Reply } from "@tangi-example/native/adapter"
export fn checked(input: string): string {
    tagged(input).tag
}
export fn safe(input: string): Promise<Reply> {
    settled(input)
}
export fn classifyInput(input: string): string {
    classify(input).value
}
export fn deferred(input: string): Promise<string> {
    later(input)
}
`);
  run('tangi', ['check', 'consumer.tg'], { cwd: temp });
  run('tangi', ['build', 'consumer.tg', '--emit', 'js', '--out-dir', 'dist'], { cwd: temp });
  writeFileSync(join(temp, 'check.mjs'), `import assert from 'node:assert/strict';
import { classifyInput, deferred, checked, safe } from './dist/consumer.js';
assert.equal(checked(''), 'failure');
assert.equal(checked('ok'), 'success');
assert.deepEqual(await safe('reject'), { tag: 'failure', value: 'requested rejection' });
assert.equal(classifyInput('native'), 'NATIVE');
assert.equal(classifyInput(''), 'empty input');
assert.equal(await deferred('async'), 'ASYNC');
await assert.rejects(deferred('reject'), /requested rejection/);
`);
  for (const runtime of ['node', 'bun']) run(runtime, ['check.mjs'], { cwd: temp });
  // Use fresh processes and an isolated copy: never rename the live developer binary.
  const broken = join(temp, 'broken');
  mkdirSync(broken);
  copyFileSync('native/index.cjs', join(broken, 'index.cjs'));
  for (const runtime of ['node', 'bun']) {
    const load = () => spawnSync(runtime, ['-e', `require(${JSON.stringify(join(broken, 'index.cjs'))})`], { encoding: 'utf8', env: { ...process.env, NAPI_RS_FORCE_WASI: '', NAPI_RS_NATIVE_LIBRARY_PATH: '' } });
    let result = load();
    assert.notEqual(result.status, 0);
    assert.match(result.stderr, /Cannot find native binding|Cannot find module/);
    const binary = readdirSync('native').find(name => name.endsWith('.node'));
    writeFileSync(join(broken, binary), 'not a native library');
    result = load();
    assert.notEqual(result.status, 0);
    assert.match(result.stderr, /file too short|invalid ELF|Cannot find native binding|not a valid|dlopen/i);
    rmSync(join(broken, binary));
    console.log(`${runtime}: missing and incompatible binary failures preserved`);
  }
} finally { rmSync(temp, { recursive: true, force: true }); }
