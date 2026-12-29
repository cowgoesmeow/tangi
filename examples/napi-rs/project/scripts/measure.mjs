import { spawnSync } from 'node:child_process';
import { createRequire } from 'node:module';
import { performance } from 'node:perf_hooks';
const { increment, classify } = createRequire(import.meta.url)('../native/index.cjs');
const { tick } = await import('../dist/src/direct.js');
const { adapted } = await import('../dist/src/adapted.js');
function command(label, args) {
  const start = performance.now();
  const result = spawnSync(args[0], args.slice(1), { encoding: 'utf8' });
  if (result.status !== 0) throw new Error(result.stderr + result.stdout);
  console.log(JSON.stringify({ label, ms: +(performance.now() - start).toFixed(3) }));
}
command('native-noop-release', ['bun', 'run', 'build:native']);
command('tangi-check', ['tangi', 'check', 'src/']);
command('ordered-js-build', ['bun', 'scripts/build.mjs']);
const count = 200000;
for (const [label, fn] of [['js', value => (value + 1) >>> 0], ['native', increment], ['tangi-native', tick]]) {
  let value = 0;
  for (let i = 0; i < 10000; i++) value = fn(value);
  const start = performance.now();
  for (let i = 0; i < count; i++) value = fn(value);
  console.log(JSON.stringify({ label, count, nsPerCall: +((performance.now() - start) * 1e6 / count).toFixed(2), checksum: value }));
}
for (const [label, fn] of [['native-tagged', classify], ['tangi-adapter-tagged', adapted]]) {
  let checksum = 0;
  for (let i = 0; i < 10000; i++) checksum += fn('hello').value.length;
  const start = performance.now();
  for (let i = 0; i < 50000; i++) checksum += fn('hello').value.length;
  console.log(JSON.stringify({ label, count: 50000, nsPerCall: +((performance.now() - start) * 1e6 / 50000).toFixed(2), checksum }));
}
