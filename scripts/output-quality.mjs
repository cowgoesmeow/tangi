// FLOE=/path/to/candidate FLOE_BASELINE=/path/to/installed node scripts/output-quality.mjs
// Baseline only: FLOE=/home/arslan/.local/bin/floe node scripts/output-quality.mjs --output /tmp/output-baseline.json
// Later: FLOE=/path/to/candidate node scripts/output-quality.mjs --compare /tmp/output-baseline.json
// raw_bytes includes the compiler's inline source map; gzip_bytes compresses minified JS.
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
import { transformSync } from 'esbuild';
import { fixtures } from './output-corpus.mjs';

export function structuralMetrics(js) {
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
    if (ts.isFunctionDeclaration(node) && node.parent === tree &&
        !node.modifiers?.some(modifier => modifier.kind === ts.SyntaxKind.ExportKeyword)) metrics.helper_declarations++;
    ts.forEachChild(node, child => visit(child, ts.isFunctionLike(child) ? 0 : ternaryDepth));
  }
  visit(tree);
  return metrics;
}

async function measure(binary, root) {
  const exec = (...args) => execFileSync(resolve(binary), args, { cwd: root, encoding: 'utf8' });
  const version = exec('--version').trim();
  writeFileSync(join(root, 'package.json'), '{"type":"module"}');
  const cases = [];
  for (const fixture of fixtures) {
    const source = `${fixture.name}.fl`;
    writeFileSync(join(root, source), fixture.source);
    exec('build', source, '--emit', 'js', '--out-dir', 'lib');
    const js = readFileSync(join(root, 'lib', `${fixture.name}.js`), 'utf8');
    const metrics = structuralMetrics(js);
    assert.equal(metrics.imports, 0, `${fixture.name} must not require a runtime module`);
    const minified = transformSync(js, { loader: 'js', format: 'esm', minify: true, sourcemap: false }).code;
    const oraclePath = join(root, `${fixture.name}-oracle.mjs`);
    const minPath = join(root, `${fixture.name}-min.mjs`);
    writeFileSync(oraclePath, fixture.oracle);
    writeFileSync(minPath, minified);
    const oracle = await import(pathToFileURL(oraclePath));
    // Check both the standalone emitted module and its minified equivalent.
    await fixture.check(await import(pathToFileURL(join(root, 'lib', `${fixture.name}.js`))), oracle);
    await fixture.check(await import(pathToFileURL(minPath)), oracle);
    const oracleMin = transformSync(fixture.oracle, { loader: 'js', format: 'esm', minify: true }).code;
    cases.push({ name: fixture.name, source_sha256: createHash('sha256').update(fixture.source).digest('hex'),
      raw_bytes: Buffer.byteLength(js), minified_bytes: Buffer.byteLength(minified),
      gzip_bytes: gzipSync(minified).length, ...metrics,
      oracle: { raw_bytes: Buffer.byteLength(fixture.oracle), minified_bytes: Buffer.byteLength(oracleMin),
        gzip_bytes: gzipSync(oracleMin).length, ...structuralMetrics(fixture.oracle) } });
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
      if (typeof value === 'number') delta[key] = value - previous[key];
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
const roots = [];
try {
  const builds = [];
  for (const binary of [process.env.FLOE_BASELINE, process.env.FLOE ?? 'target/ci/floe'].filter(Boolean)) {
    const root = mkdtempSync(join(tmpdir(), 'floe-output-quality-'));
    roots.push(root);
    builds.push(await measure(binary, root));
  }
  const candidate = builds.at(-1);
  const baseline = options.compare ? JSON.parse(readFileSync(options.compare, 'utf8')).builds.at(-1)
    : builds.length > 1 ? builds[0] : undefined;
  const result = { node: process.version, builds,
    ...(baseline ? { comparison: comparison(candidate, baseline) } : {}) };
  const json = JSON.stringify(result, null, 2);
  if (options.output) writeFileSync(options.output, `${json}\n`);
  console.log(json);
} finally {
  for (const root of roots) rmSync(root, { recursive: true, force: true });
}
