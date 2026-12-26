// Run with Node or Bun on the target OS, after both versions are public.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

const versions = process.argv.slice(2);
assert.equal(versions.length, 2, 'Pass previous and current versions without v');
for (const version of versions) assert.match(version, /^\d+\.\d+\.\d+-privfloe\.\d+$/);
assert.notEqual(...versions);
const platform = `${process.platform}-${process.arch}`;
assert.ok(['linux-x64', 'linux-arm64', 'win32-x64'].includes(platform), platform);
const root = mkdtempSync(join(tmpdir(), 'floe-install-'));
try {
  const cwd = join(root, 'Café project');
  mkdirSync(cwd);
  const env = { ...process.env };
  for (const key of Object.keys(env)) if (key.startsWith('MISE_')) delete env[key];
  for (const name of ['DATA', 'CACHE', 'CONFIG', 'STATE']) env[`MISE_${name}_DIR`] = join(root, name);
  const run = (command, ...args) => execFileSync(command, args, { cwd, env, encoding: 'utf8', timeout: 120000 }).trim();
  const tool = 'github:cowgoesmeow/floe-releases';
  writeFileSync(join(cwd, 'package.json'), '{"type":"module"}');
  for (const [step, version] of [versions[0], versions[1], versions[0]].entries()) {
    const [major, minor] = version.split('.').map(Number);
    const legacy = major === 0 && minor < 22;
    writeFileSync(join(cwd, 'sample.fl'), legacy
      ? 'export let twice(n: number) -> number = { n * 2 }\n'
      : 'export fn twice(n: number): number { n * 2 }\n');
    writeFileSync(join(cwd, 'main.fl'), `import { twice } from "./sample"\nexport ${legacy ? 'let' : 'const'} answer = twice(21)\n`);
    const spec = `${tool}@${version}`;
    if (step < 2) run('mise', 'install', spec);
    const floe = (...args) => run('mise', 'exec', spec, '--', 'floe', ...args);
    assert.equal(floe('--version'), `floe ${version}`);
    floe('check', 'main.fl');
    const output = `build ${step}`;
    floe('build', '.', '--emit', 'js', '--out-dir', output);
    assert.equal(run(process.execPath, '-e', `import('./${output}/main.js').then(m => console.log(m.answer))`), '42');
    console.log(`PASS ${platform} ${['install', 'upgrade', 'rollback'][step]} ${version}`);
  }
} finally {
  rmSync(root, { force: true, recursive: true });
}
