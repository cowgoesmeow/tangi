import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { cpSync, mkdtempSync, readFileSync, writeFileSync, symlinkSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { resolve, join } from 'node:path';
const root = resolve('.');
const temp = mkdtempSync(join(tmpdir(), 'tangi-napi-declarations-'));
function run(args, expected = 0) {
  const start = performance.now();
  const result = spawnSync(args[0], args.slice(1), { cwd: temp, encoding: 'utf8' });
  if (expected === 0) assert.equal(result.status, 0, result.stdout + result.stderr);
  else assert.notEqual(result.status, 0, 'stale declaration unexpectedly accepted');
  console.log(JSON.stringify({ command: args.join(' '), ms: +(performance.now() - start).toFixed(2), status: result.status }));
  return result;
}
try {
  for (const name of ['package.json', 'tsconfig.json', 'src', 'scripts']) cpSync(name, join(temp, name), { recursive: true });
  cpSync('rust', join(temp, 'rust'), { recursive: true, filter: path => !path.includes('/target') });
  symlinkSync(join(root, 'node_modules'), join(temp, 'node_modules'), 'dir');
  run(['bun', 'run', 'build']);
  const source = join(temp, 'rust/src/lib.rs');
  await new Promise((resolve, reject) => {
    const watcher = spawn('bun', ['scripts/watch.mjs'], { cwd: temp, stdio: ['ignore', 'pipe', 'pipe'] });
    let output = '';
    let changed = false;
    const timeout = setTimeout(() => finish(new Error(`watch timed out: ${output}`)), 20000);
    function finish(error) {
      clearTimeout(timeout);
      watcher.kill();
      if (error) reject(error); else resolve();
    }
    const collect = chunk => {
      output += chunk;
      if (!changed && output.includes('watch: build ready')) {
        changed = true;
        output = '';
        writeFileSync(source, readFileSync(source, 'utf8').replace('increment(value: u32)', 'increment(value: String)').replace('value.wrapping_add(1)', 'value.len() as u32'));
      } else if (changed && output.includes('watch: build failed')) {
        try {
          assert.match(output, /number.*string|string.*number/s);
          assert.match(output, /native -> declarations -> Tangi -> adapter/);
          console.log('watch: initial build ready; Rust declaration edit rejected stale caller after native rebuild');
          finish();
        } catch (error) { finish(error); }
      }
    };
    watcher.stdout.on('data', collect);
    watcher.stderr.on('data', collect);
    watcher.on('error', finish);
  });
  const result = run(['tangi', 'check', 'src/'], 1);
  assert.match(result.stdout + result.stderr, /number.*string|string.*number/s);
  console.log('fresh napi declaration change rejected the stale Tangi number caller');
} finally { rmSync(temp, { recursive: true, force: true }); }
