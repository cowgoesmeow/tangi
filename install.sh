#!/bin/sh
# Install a verified compiler. Requires Node 22+ and system tar.
set -eu
exec node --input-type=module - install "${TANGI_VERSION:-latest}" "${INSTALL_DIR:-$HOME/.local/bin}" <<'TANGI_NODE'
import { verify, createHash } from 'node:crypto';
import { execFileSync } from 'node:child_process';
import { chmodSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { homedir } from 'node:os';
import assert from 'node:assert/strict';

const [mode, requested, destination] = process.argv.slice(2);
const key = `-----BEGIN PUBLIC KEY-----
MCowBQYDK2VwAyEAN5a8Y6/6moJapf0lA0DMGiWcFKNIdI12aXosUojqmdo=
-----END PUBLIC KEY-----`;
const exact = /^(0|[1-9]\d{0,8})(?:\.(0|[1-9]\d{0,8})){2}$/;
const version = requested.replace(/^v/, '');
assert(version === 'latest' || exact.test(version), 'Expected a stable version, e.g. 0.41.0');
const host = process.platform + '-' + process.arch;
const archive = { 'linux-x64': 'tangi-linux-x64.tar.gz', 'linux-arm64': 'tangi-linux-arm64.tar.gz', 'win32-x64': 'tangi-windows-x64.zip' }[host];
assert(archive && (process.platform !== 'linux' || process.report.getReport().header.glibcVersionRuntime), 'No verified binary for this host. Build Tangi from source.');
async function download(url, limit, redirect) {
  const response = await fetch(url, { redirect, signal: AbortSignal.timeout(120000) });
  assert(response.ok, 'Download failed: HTTP ' + response.status);
  const chunks = [];
  let length = 0;
  for await (const chunk of response.body) {
    length += chunk.length;
    assert(length <= limit, 'Download exceeds expected size');
    chunks.push(chunk);
  }
  return Buffer.concat(chunks);
}
const path = version === 'latest' ? 'stable.json' : version + '/manifest.json';
const {signature, ...body} = JSON.parse(await download('https://tangi.cowgoesmoo.org/releases/' + path, 32768, 'error'));
assert(verify(null, Buffer.from(JSON.stringify(body)), key, Buffer.from(signature, 'base64')), 'Invalid Tangi signature');
assert(body.schema === 1 && body.channel === 'stable' && exact.test(body.version) && (version === 'latest' || version === body.version), 'Unexpected release');
const pin = body.platforms[host];
assert(pin && pin.host === process.platform && pin.arch === process.arch && pin.archive === archive &&
  (process.platform !== 'linux' || pin.libc === 'glibc') && Number.isSafeInteger(pin.size) && pin.size > 0 && pin.size <= 134217728, 'Platform unavailable');
if (mode !== 'install') {
  const current = destination.split('.').map(Number);
  const next = body.version.split('.').map(Number);
  const diff = next.findIndex((v,i) => v !== current[i]);
  console.log('Installed: ' + destination + '; stable: ' + body.version);
  if (mode === 'check' || diff === -1 || next[diff] < current[diff]) process.exit(0);
}
const dir = mode === 'install' ? destination : join(homedir(), '.local', 'share', 'tangi', 'compilers', body.version, host);
const bytes = await download('https://github.com/cowgoesmeow/tangi/releases/download/v' + body.version + '/' + archive, pin.size, 'follow');
const hash = data => createHash('sha256').update(data).digest('hex');
assert(bytes.length === pin.size && hash(bytes) === pin.sha256, 'Compiler archive mismatch');
mkdirSync(dir, {recursive:true});
const temp = mkdtempSync(join(dir, '.tangi-'));
try {
  const bin = process.platform === 'win32' ? 'tangi.exe' : 'tangi';
  writeFileSync(join(temp, archive), bytes);
  execFileSync('tar', ['-xf', archive, bin], {cwd:temp});
  const file = join(temp, bin);
  assert(lstatSync(file).isFile() && hash(readFileSync(file)) === pin.binarySha256, 'Compiler mismatch');
  chmodSync(file, 0o755);
  assert.equal(execFileSync(file, ['--version'], {encoding:'utf8'}).trim(), 'tangi ' + body.version);
  renameSync(file, join(dir, bin));
  console.log('Installed Tangi ' + body.version + ' at ' + join(dir, bin));
} finally { rmSync(temp, {recursive:true, force:true}); }
TANGI_NODE
