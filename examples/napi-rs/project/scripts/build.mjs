import { spawnSync } from 'node:child_process';
import { copyFileSync, readdirSync } from 'node:fs';
function run(command, args) {
  const result = spawnSync(command, args, { stdio: 'inherit' });
  if (result.status !== 0) throw new Error(`${command} failed (${result.status})`);
}
// Include both src/ and its sibling CommonJS loader in the deploy graph.
run('tangi', ['build', 'src/', '--root-dir', '.', '--emit', 'js', '--out-dir', 'dist']);
// The generated loader selects a binary dynamically, outside the JS graph.
for (const name of readdirSync('native')) {
  if (name.endsWith('.node')) copyFileSync(`native/${name}`, `dist/native/${name}`);
}
