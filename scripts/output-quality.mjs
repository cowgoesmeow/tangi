// TANGI=/path/to/candidate TANGI_BASELINE=/path/to/installed node scripts/output-quality.mjs
// Baseline only: TANGI=/home/arslan/.local/bin/tangi node scripts/output-quality.mjs --output /tmp/output-baseline.json
// Later: TANGI=/path/to/candidate node scripts/output-quality.mjs --compare /tmp/output-baseline.json
// raw_bytes excludes inline source-map comments; gzip_bytes compresses the minified bundle.
// generated_temporaries is a naming heuristic; variables counts all AST declarations.
// Metrics are observations, not brittle snapshots or arbitrary performance thresholds.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { createHash } from 'node:crypto';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { gzipSync } from 'node:zlib';
import ts from 'typescript';
import { buildSync, transformSync } from 'esbuild';
import { fixtures } from './output-corpus.mjs';

// Increment whenever a metric's meaning or the report structure changes.
const measurementSchema = 1;

export function structuralMetrics(js, sourceFunctions) {
  const tree = ts.createSourceFile('emitted.js', js, ts.ScriptTarget.Latest, true, ts.ScriptKind.JS);
  assert.equal(tree.parseDiagnostics.length, 0, 'emitted JavaScript must parse');
  const metrics = { ast_nodes: 0, functions: 0, iifes: 0, variables: 0, generated_temporaries: 0,
    ternaries: 0, nested_ternaries: 0, max_ternary_depth: 0, ifs: 0, switches: 0,
    returns: 0, awaits: 0, helper_declarations: 0, imports: 0 };
  function unwrap(node) { while (ts.isParenthesizedExpression(node)) node = node.expression; return node; }
  function visit(node, ternaryDepth = 0) {
    metrics.ast_nodes++;
    if (ts.isFunctionLike(node)) metrics.functions++;
    if (ts.isCallExpression(node)) {
      const callee = unwrap(node.expression);
      if (ts.isArrowFunction(callee) || ts.isFunctionExpression(callee)) metrics.iifes++;
    }
    if (ts.isVariableDeclaration(node)) {
      metrics.variables++;
      if (ts.isIdentifier(node.name) && /^(?:_+|\$)|^(?:tmp|temp)\d/i.test(node.name.text)) metrics.generated_temporaries++;
    }
    if (ts.isConditionalExpression(node)) {
      metrics.ternaries++;
      if (ternaryDepth) metrics.nested_ternaries++;
      ternaryDepth++;
      metrics.max_ternary_depth = Math.max(metrics.max_ternary_depth, ternaryDepth);
    }
    if (ts.isIfStatement(node)) metrics.ifs++;
    if (ts.isSwitchStatement(node)) metrics.switches++;
    if (ts.isReturnStatement(node)) metrics.returns++;
    if (ts.isAwaitExpression(node)) metrics.awaits++;
    if (ts.isImportDeclaration(node)) metrics.imports++;
    if (sourceFunctions && ts.isFunctionDeclaration(node) && node.parent === tree && node.name &&
        !sourceFunctions.has(node.name.text) &&
        !node.modifiers?.some(modifier => modifier.kind === ts.SyntaxKind.ExportKeyword)) metrics.helper_declarations++;
    ts.forEachChild(node, child => visit(child, ts.isFunctionLike(child) ? 0 : ternaryDepth));
  }
  visit(tree);
  return metrics;
}

function executableOutput(emitted) {
  let sourceMapBytes = 0;
  const js = emitted.replace(/^[ \t]*\/\/[#@]\s*sourceMappingURL=data:application\/json[^\r\n]*(?:\r?\n|$)/gm, comment => {
    const encoded = comment.match(/;base64,([^\r\n]*)/);
    assert(encoded, 'expected a base64 inline source map');
    const map = Buffer.from(encoded[1], 'base64');
    JSON.parse(map.toString('utf8'));
    sourceMapBytes += map.length;
    return '';
  });
  return { js, source_map_bytes: sourceMapBytes,
    source_map_comment_bytes: Buffer.byteLength(emitted) - Buffer.byteLength(js) };
}

function bundle(js, root) {
  return buildSync({ stdin: { contents: js, loader: 'js', resolveDir: root, sourcefile: 'entry.js' },
    bundle: true, minify: true, format: 'esm', platform: 'neutral', target: 'esnext',
    sourcemap: false, write: false }).outputFiles[0].text;
}

async function measure(binary, root) {
  const exec = (...args) => execFileSync(resolve(binary), args, { cwd: root, encoding: 'utf8' });
  const version = exec('--version').trim();
  writeFileSync(join(root, 'package.json'), '{"type":"module"}');
  const cases = [];
  for (const fixture of fixtures) {
    const source = `${fixture.name}.tg`;
    writeFileSync(join(root, source), fixture.source);
    exec('build', source, '--emit', 'js', '--out-dir', 'lib');
    const emitted = readFileSync(join(root, 'lib', `${fixture.name}.js`), 'utf8');
    const { js, source_map_bytes, source_map_comment_bytes } = executableOutput(emitted);
    // Fixture source declarations are user functions, not compiler-generated helpers.
    const sourceFunctions = new Set([...fixture.source.matchAll(/\bfn\s+([A-Za-z_$][\w$]*)/g)].map(match => match[1]));
    const metrics = structuralMetrics(js, sourceFunctions);
    assert.equal(metrics.imports, 0, `${fixture.name} must not require a runtime module`);
    const minified = transformSync(js, { loader: 'js', format: 'esm', minify: true, sourcemap: false }).code;
    const bundled = bundle(js, join(root, 'lib'));
    const oraclePath = join(root, `${fixture.name}-oracle.mjs`);
    const minPath = join(root, `${fixture.name}-min.mjs`);
    const bundlePath = join(root, `${fixture.name}-bundle.mjs`);
    writeFileSync(oraclePath, fixture.oracle);
    writeFileSync(minPath, minified);
    writeFileSync(bundlePath, bundled);
    const oracle = await import(pathToFileURL(oraclePath));
    // Check both the standalone emitted module and its minified equivalent.
    await fixture.check(await import(pathToFileURL(join(root, 'lib', `${fixture.name}.js`))), oracle);
    await fixture.check(await import(pathToFileURL(minPath)), oracle);
    await fixture.check(await import(pathToFileURL(bundlePath)), oracle);
    const oracleMin = transformSync(fixture.oracle, { loader: 'js', format: 'esm', minify: true }).code;
    const oracleBundle = bundle(fixture.oracle, root);
    cases.push({ name: fixture.name, source_sha256: createHash('sha256').update(fixture.source).digest('hex'),
      emitted_bytes: Buffer.byteLength(emitted), source_map_bytes, source_map_comment_bytes,
      raw_bytes: Buffer.byteLength(js), minified_bytes: Buffer.byteLength(minified),
      bundle_bytes: Buffer.byteLength(bundled), gzip_bytes: gzipSync(bundled).length, ...metrics,
      oracle: { raw_bytes: Buffer.byteLength(fixture.oracle), minified_bytes: Buffer.byteLength(oracleMin),
        bundle_bytes: Buffer.byteLength(oracleBundle), gzip_bytes: gzipSync(oracleBundle).length,
        ...structuralMetrics(fixture.oracle) } });
  }
  return { version, cases };
}

function comparison(candidate, baseline) {
  return candidate.cases.map(item => {
    const previous = baseline.cases.find(entry => entry.name === item.name);
    assert(previous, `baseline is missing fixture ${item.name}`);
    const delta = {};
    assert.equal(item.source_sha256, previous.source_sha256, `baseline fixture ${item.name} has changed`);
    for (const [key, value] of Object.entries(item)) {
      if (typeof value === 'number') {
        assert(Number.isFinite(previous[key]), `baseline fixture ${item.name} has an invalid ${key} metric; regenerate the baseline`);
        delta[key] = value - previous[key];
      }
    }
    return { name: item.name, delta };
  });
}

const args = process.argv.slice(2);
const options = {};
for (let i = 0; i < args.length; i += 2) {
  assert(['--output', '--compare'].includes(args[i]) && args[i + 1], 'expected --output PATH or --compare PATH');
  options[args[i].slice(2)] = args[i + 1];
}
let savedBaseline;
if (options.compare) {
  const report = JSON.parse(readFileSync(options.compare, 'utf8'));
  assert.equal(report.measurement_schema, measurementSchema,
    'incompatible measurement schema; regenerate the 0.34 baseline with TANGI=/home/arslan/.local/bin/tangi node scripts/output-quality.mjs --output BASELINE.json');
  savedBaseline = report.builds.at(-1);
  assert(savedBaseline, 'saved baseline has no build; regenerate the baseline');
}
const roots = [];
try {
  const builds = [];
  for (const binary of [process.env.TANGI_BASELINE, process.env.TANGI ?? 'target/ci/tangi'].filter(Boolean)) {
    const root = mkdtempSync(join(tmpdir(), 'tangi-output-quality-'));
    roots.push(root);
    builds.push(await measure(binary, root));
  }
  const candidate = builds.at(-1);
  const baseline = savedBaseline ?? (builds.length > 1 ? builds[0] : undefined);
  const result = { measurement_schema: measurementSchema, node: process.version, builds,
    ...(baseline ? { comparison: comparison(candidate, baseline) } : {}) };
  const json = JSON.stringify(result, null, 2);
  if (options.output) writeFileSync(options.output, `${json}\n`);
  console.log(json);
} finally {
  for (const root of roots) rmSync(root, { recursive: true, force: true });
}
