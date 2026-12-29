// Local staged adoption benchmark: real conversion, declarations and runtime; no speed thresholds.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, renameSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const repo = resolve(import.meta.dir, "..");
const binary = resolve(Bun.which(process.env.TANGI ?? "tangi") ?? process.env.TANGI ?? "tangi");
const root = mkdtempSync(join(tmpdir(), "tangi-migration-benchmark-"));
const typescript = join(repo, "node_modules/typescript/bin/tsc");
const modules = ["identity", "state", "service"] as const;
const sources = {
  identity: `export type Box<T> = { value: T };
export function identity<T>(value: T): T { return value; }
export function double(value: number): number { return value * 2; }
`,
  state: `import type { Box as Container } from './identity.js';
export type Ready<T> = { kind: 'ready'; value: T };
export interface Waiting { kind: 'waiting' }
export type State<T> = Ready<T> | Waiting;
export function preserve(value: State<string>): State<string> { return value; }
export function boxed(value: Container<string>): Container<string> { return value; }
`,
  service: `import { identity as local, double as twice } from './identity.js';
import { preserve as preserveState } from './state.js';
import type { State as Status } from './state.js';
export async function load(value: Promise<string>): Promise<string> {
  const first: string = await value;
  return local<string>(first);
}
export async function drain(value: Promise<string>): Promise<void> { await value; return; }
export function calculate(value: number): number { return twice(value) + 1; }
export function state(value: Status<string>): Status<string> { return preserveState(value); }
`,
};
const consumer = `import { load, drain, calculate, state } from './service.js';
import { identity } from './identity.js';
import type { Box } from './identity.js';
import { boxed } from './state.js';
import type { State } from './state.js';
const box: Box<string> = { value: 'payload' };
const variants: State<string>[] = [{ kind: 'ready', value: 'Ada' }, { kind: 'waiting' }];
const labels = variants.map(value => value.kind === 'ready' ? value.value : 'waiting');
if (boxed(box) !== box || identity<Box<string>>(box) !== box) throw Error('object identity');
for (const value of variants) if (state(value) !== value) throw Error('tag/payload identity');
const order: string[] = [];
let release!: (value: string) => void;
const input = new Promise<string>(resolve => { release = resolve; });
const pending = load(input).then(value => { order.push(value); return value; });
const drained = drain(input).then(value => { order.push('drained'); return value; });
await Promise.resolve();
if (order.length) throw Error('settled before input');
release('ready');
order.push('released');
await Promise.resolve();
order.push('resumed');
await Promise.resolve();
order.push('checkpoint');
const loaded = await pending;
if (await drained !== undefined) throw Error('void return');
const failure = Error('rejection');
try { await load(Promise.reject(failure)); throw Error('rejection lost'); }
catch (error) { if (error !== failure) throw error; }
try { await drain(Promise.reject(failure)); throw Error('drain rejection lost'); }
catch (error) { if (error !== failure) throw error; }
console.log(JSON.stringify({ loaded, labels, order, result: calculate(20), payload: box.value }));
`;
const write = (file: string, text: string) => writeFileSync(join(root, file), text);
const run = (executable: string, args: string[]) => execFileSync(executable, args, {
  cwd: root, encoding: "utf8", timeout: 30000, stdio: ["ignore", "pipe", "pipe"],
});
const tangi = (...args: string[]) => run(binary, args);
const tsc = (...files: string[]) => run(process.execPath, [typescript, "--ignoreConfig", "--strict", "--skipLibCheck", "false",
  "--target", "ES2022", "--module", "NodeNext", "--moduleResolution", "NodeNext", "--types", "node",
  ...files]);
const entries = (dir: string) => modules.flatMap(name => ["--entry", `${name === "service" ? "." : "./" + name}=${dir}/${name}.d.ts`]);
const rewrite = (source: string, migrated: readonly string[]) => {
  for (const name of migrated) {
    source = source.replaceAll(`'./${name}.js'`, `'../lib/${name}.js'`);
  }
  return source;
};
const stages: Record<string, string | number>[] = [];
try {
  mkdirSync(join(root, "node_modules"));
  for (const name of ["typescript", "@types"]) symlinkSync(join(repo, "node_modules", name), join(root, "node_modules", name));
  write("package.json", '{"private":true,"type":"module"}');
  write("tsconfig.json", JSON.stringify({ compilerOptions: { strict: true, target: "ES2022", module: "NodeNext", moduleResolution: "NodeNext", types: [] } }));
  mkdirSync(join(root, "src"));
  mkdirSync(join(root, "original"));
  for (const name of modules) write(`original/${name}.ts`, sources[name]);
  let baseline = "";
  for (let count = 0; count <= modules.length; count++) {
    const migrated = modules.slice(0, count);
    const stage: Record<string, string | number> = { stage: count === 0 ? "typescript" : count === modules.length ? "tangi-with-typescript-consumer" : `mixed-${count}`, migrated_modules: count };
    const start = performance.now();
    const measure = (key: string, action: () => void) => { const before = performance.now(); action(); stage[key + "_ms"] = performance.now() - before; };
    rmSync(join(root, "lib"), { recursive: true, force: true });
    // Keep conversion inputs unambiguous. Only the active implementations live under src/.
    measure("migration", () => {
      if (!count) return;
      const name = modules[count - 1];
      tangi("migrate", `original/${name}.ts`);
      renameSync(join(root, `original/${name}.tg`), join(root, `src/${name}.tg`));
      rmSync(join(root, `src/${name}.ts`));
    });
    // Redirect only after conversion/API validation against each untouched TS original.
    for (const name of migrated) {
      const file = `src/${name}.tg`;
      let text = readFileSync(join(root, file), "utf8");
      for (const dependency of migrated) text = text.replaceAll(`"./${dependency}.js"`, `"./${dependency}.tg"`);
      write(file, text);
    }
    measure("tangi_build", () => { if (count) tangi("build", "src", "--emit", "js", "--out-dir", "lib"); });
    for (const name of modules.slice(count)) write(`src/${name}.ts`, rewrite(sources[name], migrated));
    write("src/consumer.ts", rewrite(consumer, migrated));
    measure("strict_typescript", () => {
      tsc("--declaration", "--rootDir", "src", "--outDir", "lib", ...modules.slice(count).map(name => `src/${name}.ts`), "src/consumer.ts");
    });
    if (!count) {
      mkdirSync(join(root, "baseline"));
      for (const name of modules) for (const extension of ["js", "d.ts"]) write(`baseline/${name}.${extension}`, readFileSync(join(root, `lib/${name}.${extension}`), "utf8"));
      tangi("api", "snapshot", "-o", "baseline-api.json", ...entries("baseline"));
    }
    measure("declaration_api", () => {
      tangi("api", "check", "baseline-api.json", ...entries("lib"));
      tangi("api", "snapshot", "-o", "candidate-api.json", ...entries("lib"));
      tangi("api", "check", "candidate-api.json", ...entries("baseline"));
      const checks = modules.map(name => `declare const original_${name}: typeof import('./baseline/${name}.js');\ndeclare const candidate_${name}: typeof import('./lib/${name}.js');\nconst forward_${name}: typeof original_${name} = candidate_${name};\nconst backward_${name}: typeof candidate_${name} = original_${name};`).join("\n");
      write("contracts.ts", checks + `\nimport type { Box as B } from './baseline/identity.js';\nimport type { Box as C } from './lib/identity.js';\nimport type { State as S } from './baseline/state.js';\nimport type { State as T } from './lib/state.js';\ndeclare const b: B<string>; declare const c: C<string>;\ndeclare const s: S<string>; declare const t: T<string>;\nconst bc: B<string> = c; const cb: C<string> = b;\nconst st: S<string> = t; const ts: T<string> = s;\n`);
      tsc("--noEmit", "contracts.ts");
    });
    measure("runtime", () => {
      const output = run("node", ["lib/consumer.js"]).trim();
      if (!count) {
        baseline = output;
        assert.deepEqual(JSON.parse(output), { loaded: "ready", labels: ["Ada", "waiting"], order: ["released", "resumed", "ready", "drained", "checkpoint"], result: 41, payload: "payload" });
      } else assert.equal(output, baseline, "runtime changed during migration");
    });
    stage.total_ms = performance.now() - start;
    stages.push(stage);
  }
  console.log(JSON.stringify({ binary, compiler_version: tangi("--version").trim(), bun_version: Bun.version, node_version: run("node", ["--version"]).trim(), typescript_version: JSON.parse(readFileSync(join(repo, "node_modules/typescript/package.json"), "utf8")).version, stages, runtime: JSON.parse(baseline), retained_directory: process.env.TANGI_MIGRATION_KEEP === "1" ? root : null }, null, 2));
  if (process.env.TANGI_MIGRATION_KEEP !== "1") rmSync(root, { recursive: true, force: true });
} catch (error) {
  console.error(`Migration benchmark failed; fixture retained at ${root}`);
  throw error;
}
