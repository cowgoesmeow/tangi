import assert from "node:assert/strict";
import { mkdtempSync, mkdirSync, symlinkSync, writeFileSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { resolve, join } from "node:path";
import { spawnSync } from "node:child_process";
import * as linked from "./package";

const cli = resolve(process.env.TANGI ?? "target/debug/tangi");
const tsc = resolve(import.meta.dir, "../../node_modules/typescript/bin/tsc");
const workspace = mkdtempSync(join(tmpdir(), "tangi-language-"));
const failures: string[] = [];
const run = (exe: string, args: string[]) => spawnSync(exe, args, { cwd: workspace, encoding: "utf8", timeout: 30000 });
const clean = (text: string) => text.replace(/\x1b\[[0-9;]*m/g, "");
const importsFor = (expression: string) => {
  const names = Object.keys(linked).filter(name => expression.includes(name + "("));
  return `import trusted { ${names.join(", ")} } from "@fixture/language"\n`;
};
const positives = [
  ['constraint', 'number', 'constrained({ id: 7 }).id', 7],
  ['overloadNumber', 'number', 'overloaded(12)', 12],
  ['overloadString', 'string', 'overloaded("hello")', 'hello'],
  ['callback', 'number', 'contextual((value) => value * 2)', 42],
  ['readonlyField', 'number', 'fields().id', 7],
  ['conditionalText', 'string', 'conditional("hello")', 'text'],
  ['conditionalNumber', 'string', 'conditional(1)', 'other'],
  ['unionResult', 'number', 'consumeResult(result())', 42],
  ['genericDefault', 'string', 'match defaulted() { Some(value) -> value, None -> "missing" }', 'missing'],
  ['optionalField', 'string', 'match fields().label { Some(value) -> value, None -> "missing" }', 'missing'],
  ['nullableField', 'string', 'match Option.fromNullable(nullable("hello")) { Some(value) -> value, None -> "missing" }', 'hello'],
  ['nullableNone', 'string', 'match Option.fromNullable(nullable(null)) { Some(value) -> value, None -> "missing" }', 'missing'],
] as const;
try {
  mkdirSync(join(workspace, "node_modules/@fixture"), { recursive: true });
  symlinkSync(join(import.meta.dir, "package"), join(workspace, "node_modules/@fixture/language"), "dir");
  writeFileSync(join(workspace, "package.json"), '{"type":"module"}');
  assert.equal(linked.defaulted(), undefined);
  assert.equal(linked.fields().label, undefined);
  assert.equal(linked.nullable(null), null);
  const combined = positives.map(([name, type, expression]) => `export fn ${name}(): ${type} {\n    ${expression}\n}\n`).join('\n');
  writeFileSync(join(workspace, 'combined.tg'), importsFor(combined) + combined);
  for (const stage of ["fmt", "check"]) {
    const result = run(cli, [stage, "combined.tg"]);
    assert.equal(result.status, 0, clean(result.stdout + result.stderr));
  }
  const combinedBuild = run(cli, ['build', 'combined.tg']);
  if (combinedBuild.status !== 0) failures.push('combined positive: ' + clean(combinedBuild.stdout + combinedBuild.stderr));
  else {
    assert(readdirSync(join(workspace, '.tangi')).includes('combined.d.tg.ts'));
    // This generated module's directory is selected at runtime.
    const api = await import(join(workspace, '.tangi/combined.ts'));
    for (const [name, , , expected] of positives) assert.equal(api[name](), expected, name);
  }
  {
    writeFileSync(join(workspace, 'consumer.ts'), `import { ${positives.map(([name]) => name).join(', ')} } from "./.tangi/combined.d.tg";
import { constrained, defaulted, overloaded, contextual, fields, nullable, conditional, result, unsafeUnknown } from "@fixture/language";
type Equal<A, B> = (<T>() => T extends A ? 1 : 2) extends (<T>() => T extends B ? 1 : 2) ? true : false;
type Assert<T extends true> = T;
${positives.map(([name, type]) => `type ${name} = Assert<Equal<typeof ${name}, () => ${type}>>;
// @ts-expect-error emitted wrapper accepts no arguments
${name}(1);`).join('\n')}
const defaults = defaulted();
type Default = Assert<Equal<typeof defaults, string | undefined>>;
const optional = fields().label;
type Optional = Assert<Equal<typeof optional, string | undefined>>;
const nullValue = nullable(null);
type Nullable = Assert<Equal<typeof nullValue, string | null>>;
const conditionalValue = conditional("hello");
type Conditional = Assert<Equal<typeof conditionalValue, "text">>;
const union = result();
if (union.kind === "ok") { const exact: number = union.value; }
// @ts-expect-error generic constraint
constrained({ id: "bad" });
// @ts-expect-error overload rejection
overloaded(true);
// @ts-expect-error contextual callback rejection
contextual(value => value.toUpperCase());
// @ts-expect-error readonly assignment
fields().id = 2;
// @ts-expect-error optional field requires narrowing
const required: string = fields().label;
// @ts-expect-error nullable value requires narrowing
const nonnull: string = nullable(null);
// @ts-expect-error conditional result is exact
const wrongConditional: "other" = conditional("hello");
// @ts-expect-error discriminated union requires narrowing
const unguarded: number = result().value;
// @ts-expect-error unknown cannot escape unchecked
const unsafe: number = unsafeUnknown();
`);
    writeFileSync(join(workspace, 'tsconfig.json'), JSON.stringify({ compilerOptions: { strict: true, noEmit: true, target: 'ES2022', module: 'ESNext', moduleResolution: 'bundler', types: [], skipLibCheck: false }, files: ['consumer.ts'] }));
    const checked = run(process.execPath, [tsc, '-p', '.']);
    if (checked.status !== 0) failures.push('strict declaration consumer: ' + checked.stdout + checked.stderr);
  }
  const negatives = [
    ["constraint", 'constrained({ id: "bad" })', "TS2322"],
    ["default", "defaulted()", "E001", "string"],
    ["conditional", 'conditional("hello")', "E001"],
    ["overload", "overloaded(true)", "TS2769"],
    ["callback", "contextual((value) => value.toUpperCase())", "TS2339"],
    ["optional", "fields().label", "E001", "string"],
    ["nullable", 'nullable("hello")', "E001", "string"],
    ["union", "result().value", "E021"],
    ["any", "unsafeAny()", "E059"],
    ["unknown", "unsafeUnknown()", "E059"],
  ];
  for (const [name, expression, code, type = "number"] of negatives) {
    const file = `${name}.tg`;
    writeFileSync(join(workspace, file), importsFor(expression) + `export fn invalid(): ${type} {\n    ${expression}\n}\n`);
    const checked = run(cli, ['check', file]);
    const diagnostic = clean(checked.stdout + checked.stderr);
    if (checked.status !== 1 || !diagnostic.includes(`[${code}]`) || !diagnostic.includes(`${file}:3:`) || !diagnostic.includes(expression)) failures.push(`${name} negative: status=${checked.status}\n${diagnostic}`);
  }
  assert.deepEqual(failures, [], failures.join('\n'));
  console.log('PASS: linked language package runtime, strict declaration consumer and Tangi negatives');
} finally { rmSync(workspace, { recursive: true, force: true }); }
