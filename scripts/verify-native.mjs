// Native host only. Published: <previous> <current>; staged: <previous> <current> --staged <previous-archives> <current-archives>.
import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { hostname, release, tmpdir } from 'node:os';

const [previous, current, mode, oldPath, newPath, ...extra] = process.argv.slice(2);
assert(previous && current && !extra.length, 'Pass previous and current versions; optionally --staged <previous-install> <current-install>');
assert.equal(previous, '0.38.0-privfloe.1', 'Use the actual previous Floe release');
assert.match(current, /^\d+\.\d+\.\d+$/);
assert.notEqual(previous, current);
assert(!mode || (mode === '--staged' && oldPath && newPath), 'Invalid staged arguments');
const platform = `${process.platform}-${process.arch}`;
assert.ok(['linux-x64', 'linux-arm64', 'win32-x64'].includes(platform), platform);
const root = mkdtempSync(join(tmpdir(), 'tangi-install-'));
console.log(JSON.stringify({ platform, host: hostname(), kernel: release(), mode: mode ? 'staged' : 'published', root }));
try {
  const cwd = join(root, 'Café project');
  mkdirSync(cwd);
  const env = { ...process.env };
  for (const key of Object.keys(env)) if (key.startsWith('MISE_')) delete env[key];
  for (const name of ['DATA', 'CACHE', 'CONFIG', 'STATE']) env[`MISE_${name}_DIR`] = join(root, name);
  // A just-published pinned version can precede mise's mirror. Ask GitHub
  // directly for release metadata; staged rehearsals use only local URLs.
  if (!mode) env.MISE_USE_VERSIONS_HOST = 'false';
  const run = (command, ...args) => execFileSync(command, args, { cwd, env, encoding: 'utf8', timeout: 120000 }).trim();
  const identity = version => version === previous ? 'floe' : 'tangi';
  const tool = version => mode ? `http:${identity(version)}` : version === previous ? 'github:cowgoesmeow/floe-releases' : 'github:cowgoesmeow/tangi';
  if (mode) {
    for (const [version, path] of [[previous, oldPath], [current, newPath]]) {
      const directory = resolve(path);
      const name = platform === 'win32-x64' ? `${identity(version)}-windows-x64.zip` : `${identity(version)}-${platform}.tar.gz`;
      const archive = join(directory, name);
      const entries = readFileSync(join(directory, 'SHA256SUMS'), 'utf8').trim().split(/\r?\n/)
        .filter(line => line.endsWith('  ' + name));
      assert.equal(entries.length, 1, 'Expected one checksum for ' + name);
      const checksum = entries[0].split(' ')[0];
      assert.equal(createHash('sha256').update(readFileSync(archive)).digest('hex'), checksum, name);
      run('mise', 'install', tool(version) + '[url=' + pathToFileURL(archive).href + ',checksum=sha256:' + checksum + ']@' + version);
    }
  }
  writeFileSync(join(cwd, 'package.json'), '{"type":"module"}');
  const good = 'export fn twice(n: number): number { n * 2 }\n';
  for (const [step, version] of [previous, current, previous].entries()) {
    const name = identity(version);
    const extension = name === 'floe' ? 'fl' : 'tg';
    for (const ext of ['fl', 'tg']) {
      rmSync(join(cwd, `sample.${ext}`), { force: true });
      rmSync(join(cwd, `main.${ext}`), { force: true });
    }
    writeFileSync(join(cwd, `sample.${extension}`), good);
    writeFileSync(join(cwd, `main.${extension}`), 'import { twice } from "./sample"\nexport const answer = twice(21)\n');
    const spec = `${tool(version)}@${version}`;
    if (!mode && step < 2) run('mise', 'install', spec);
    const tangi = (...args) => run('mise', 'exec', spec, '--', name, ...args);
    assert.equal(tangi('--version'), `${name} ${version}`);
    tangi('check', `main.${extension}`);
    const output = `build-${step}`;
    tangi('build', '.', '--emit', 'js', '--out-dir', output);
    const execute = () => run(process.execPath, '-e', `import('./${output}/main.js').then(m => console.log(m.answer))`);
    assert.equal(execute(), '42');
    const artifact = readFileSync(join(cwd, output, 'sample.js'));
    writeFileSync(join(cwd, `sample.${extension}`), 'export fn twice(n: number): number { missingValue }\n');
    const failure = spawnSync('mise', ['exec', spec, '--', name, 'build', '.', '--emit', 'js', '--out-dir', output], { cwd, env, encoding: 'utf8', timeout: 120000 });
    assert.equal(failure.error, undefined);
    assert.notEqual(failure.status, 0, 'Invalid edit unexpectedly built');
    assert.match(failure.stdout + failure.stderr, /missingValue/);
    assert.deepEqual(readFileSync(join(cwd, output, 'sample.js')), artifact, 'Failed edit replaced last good output');
    assert.equal(execute(), '42');
    writeFileSync(join(cwd, `sample.${extension}`), good.replace('n * 2', 'n * 3'));
    tangi('build', '.', '--emit', 'js', '--out-dir', output);
    assert.equal(execute(), '63');
    writeFileSync(join(cwd, `sample.${extension}`), good);
    tangi('build', '.', '--emit', 'js', '--out-dir', output);
    assert.equal(execute(), '42');
    console.log(`PASS ${platform} ${['install', 'upgrade', 'rollback'][step]} ${version}: last-good output and repair`);
  }
} finally {
  rmSync(root, { force: true, recursive: true });
}
