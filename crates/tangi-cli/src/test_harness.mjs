// Embedded in the CLI; also emitted for standalone project/CI execution.
import { createServer } from 'node:http';
import { readFile, realpath, writeFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import { dirname, resolve, sep } from 'node:path';

const manifestPath = resolve(process.argv[2] ?? 'manifest.json');
const root = await realpath(dirname(manifestPath));
const manifest = JSON.parse(await readFile(manifestPath, 'utf8'));
if (!manifest.suites.length) throw new Error('no selected suites in manifest');
const require = createRequire(resolve(manifest.project, 'package.json'));
let chromium;
try { ({ chromium } = require('playwright')); }
catch {
  try { ({ chromium } = require('@playwright/test')); }
  catch { throw new Error('browser/worker tests require project-provided playwright or @playwright/test; install it in this project, or use --browser-harness'); }
}
const workerSource = `onmessage = async ({ data: suites, ports: [report] }) => {
  try { report.postMessage({ results: await (${runSuites.toString()})(suites) }); }
  catch (error) { report.postMessage({ error: error.stack || String(error) }); }
};`;
const server = createServer(async (request, response) => {
  try {
    const pathname = decodeURIComponent(new URL(request.url, 'http://localhost').pathname);
    if (pathname === '/') { response.setHeader('content-type', 'text/html'); response.end('<!doctype html><title>Tangi generated tests</title>'); return; }
    if (pathname === '/__tangi_worker.mjs') { response.setHeader('content-type', 'text/javascript'); response.end(workerSource); return; }
    const file = await realpath(resolve(root, '.' + pathname));
    if (!file.startsWith(root + sep)) { response.writeHead(403).end(); return; }
    response.setHeader('content-type', file.endsWith('.json') || file.endsWith('.map') ? 'application/json' : 'text/javascript');
    response.end(await readFile(file));
  } catch { response.writeHead(404).end(); }
});
await new Promise((resolve, reject) => { server.once('error', reject); server.listen(0, '127.0.0.1', resolve); });
let browser;
let report;
try {
  browser = await chromium.launch({ headless: true });
  const page = await browser.newPage();
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  const suites = manifest.suites.map(suite => ({ ...suite, entry: '/' + suite.entry.split('/').map(encodeURIComponent).join('/') }));
  if (!['worker', 'browser'].includes(manifest.runtime)) throw new Error('browser harness requires browser or worker runtime');
  // Neither page timers nor registration callbacks can interrupt a blocked page.
  const evaluate = manifest.runtime === 'worker' ? runWorker : runSuites;
  let deadline;
  try {
    report = await Promise.race([
      page.evaluate(evaluate, suites),
      new Promise((_, reject) => {
        deadline = setTimeout(() => reject(new Error(`${manifest.runtime} lost or timed out after 30 seconds`)), 30000);
      }),
    ]);
  } finally { clearTimeout(deadline); }
  const { results, coverage } = report;
  let position = 0;
  for (const suite of suites) {
    for (const [index, test] of suite.cases.entries()) {
      const result = results[position++];
      if (result?.id !== suite.id || result.index !== index || result.name !== test.name ||
          !['passed', 'failed'].includes(result.status)) {
        throw new Error(`missing or invalid result for ${suite.id}: ${test.name}`);
      }
    }
  }
  if (position === 0 || position !== results.length) throw new Error('unexpected harness result count');
  await writeFile(resolve(root, 'results.json'), JSON.stringify({ version: 1, environment: manifest.environment, results, coverage }, null, 2));
  for (const result of results) console.log(`${result.status === 'passed' ? 'PASS' : 'FAIL'} ${result.name} [${manifest.environment}/${manifest.runtime}]${result.error ? '\n' + result.error : ''}`);
  if (results.some(result => result.status !== 'passed')) process.exitCode = 1;
} finally {
  await browser?.close();
  await new Promise(resolve => server.close(resolve));
}

async function runWorker(suites) {
  const worker = new Worker('/__tangi_worker.mjs', { type: 'module' });
  const { port1, port2 } = new MessageChannel();
  try {
    return await new Promise((resolve, reject) => {
      worker.onerror = event => reject(new Error(event.message));
      port1.onmessage = ({ data }) => data.error ? reject(new Error(data.error)) : resolve(data.results);
      worker.postMessage(suites, [port2]);
    });
  } finally {
    port1.close();
    worker.terminate();
  }
}

async function runSuites(suites) {
  const results = [];
  for (const suite of suites) {
    const callbacks = [];
    const entry = await import(suite.entry);
    await entry.register((name, callback) => callbacks.push({ name, callback }));
    if (callbacks.length !== suite.cases.length) throw new Error(`missing cases for ${suite.id}`);
    for (const [index, { name, callback }] of callbacks.entries()) {
      try {
        await callback();
        results.push({ id: suite.id, index, name, status: 'passed' });
      } catch (error) {
        results.push({ id: suite.id, index, name, status: 'failed', error: error.stack || String(error),
          failure_line: error.tangiPoint?.line ?? suite.cases[index].line,
          failure_column: error.tangiPoint?.byte_column ?? suite.cases[index].byte_column });
      }
    }
  }
  return { results, coverage: globalThis[Symbol.for('tangi.coverage')] ?? {} };
}
