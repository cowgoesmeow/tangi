import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { renderToStaticMarkup } from "react-dom/server";
import { z } from "zod";
import { toNullable } from "../../../../crates/floe-cli/src/helpers.js";

const cli = process.env.FLOE
  ? resolve(process.env.FLOE)
  : resolve(import.meta.dir, "../../../../target/ci/floe");
const dependencies = resolve(import.meta.dir, "../../node_modules");
const workspace = mkdtempSync(join(tmpdir(), "floe-real-declarations-"));
const compilers = ["typescript-5-9", "typescript-6", "typescript"];
function run(exe: string, args: string[], status = 0) {
  const result = spawnSync(exe, args, { cwd: workspace, encoding: "utf8", timeout: 30000 });
  const output = (result.stdout + result.stderr).replace(/\x1b\[[0-9;]*m/g, "");
  assert.equal(result.status, status, `${exe} ${args.join(" ")}\n${output}`);
  return output;
}
const sdk = `import { Kysely, DummyDriver, PostgresAdapter, PostgresIntrospector, PostgresQueryCompiler, type Generated, type Insertable, type Selectable } from "kysely";
import { Hono } from "hono";
import { QueryClient, queryOptions } from "@tanstack/react-query";
import { createElement, type ReactElement } from "react";
interface Person { id: Generated<number>; name: string }
type Database = { person: Person };
const db = new Kysely<Database>({ dialect: {
  createAdapter: () => new PostgresAdapter(), createDriver: () => new DummyDriver(),
  createIntrospector: database => new PostgresIntrospector(database),
  createQueryCompiler: () => new PostgresQueryCompiler(),
}});
export function statement(input: Readonly<Insertable<Person>>) {
  return db.insertInto("person").values(input).returning(["id", "name"]).compile().sql;
}
export function projection(input: Readonly<Selectable<Person>>): Pick<Selectable<Person>, "id" | "name"> {
  return { id: input.id, name: input.name };
}
export function patch(input: Readonly<Partial<Pick<Selectable<Person>, "name">>>) {
  return input.name ?? "unchanged";
}
export function nested(input: ReadonlyArray<Pick<Selectable<Person>, "id" | "name">>) {
  return input.map(person => ({ person }));
}
export function emptyPatch(): Partial<Pick<Selectable<Person>, "name">> { return {}; }
export function nullableInput(): { name: string | null } { return { name: null }; }
export function field<K extends keyof Selectable<Person> = "name">(key: K): Selectable<Person>[K] {
  return ({ id: 7, name: "Ada" })[key];
}
export function mapField<K extends keyof Selectable<Person>, Output = Selectable<Person>[K]>(
  key: K, map: (value: Selectable<Person>[K]) => Output,
): Output {
  return map(({ id: 7, name: "Ada" })[key]);
}
export async function request(name: string) {
  const app = new Hono().get("/hello/:name", context => context.json({ name: context.req.param("name") }));
  const response = await app.request("/hello/" + encodeURIComponent(name));
  return { status: response.status, text: await response.text() };
}
export async function cached(id: number) {
  const client = new QueryClient();
  try {
    const options = queryOptions({ queryKey: ["person", id] as const, queryFn: async () => ({ id, name: "Ada" }) });
    return await client.fetchQuery(options);
  } finally { client.clear(); }
}
// JSX stays in TypeScript/React tooling; Floe consumes a concrete data boundary.
export function view(name: string): ReactElement { return createElement("strong", null, name); }
`;
const source = `import trusted { parseISO, format } from "date-fns"
import trusted { z } from "zod"
import trusted { statement, projection, patch, nested, emptyPatch, nullableInput, field, mapField, request, cached } from "./sdk"

export fn sql(name: string): string { statement({ name: name }) }
export fn explicitId(name: string): string { statement({ id: 7, name: name }) }
export fn projectedName(): string { projection({ id: 7, name: "Ada" }).name }
export fn projected() { projection({ id: 7, name: "Ada" }) }
export fn dateLabel(): string { format(parseISO("2026-12-25"), "yyyy-MM-dd") }
export fn transformedLength(input: string) {
    z.string().transform((text) => text.length).parse(input)
}
export fn partialName(): string { patch(emptyPatch()) }
export fn changedName(): string { patch({ name: "Grace" }) }
export fn nestedPeople() { nested([{ id: 7, name: "Ada" }]) }
export fn nullableName() { nullableInput() }
export fn schemaName() { z.object({ name: z.string().nullable() }).parse({ name: "Ada" }) }
export fn optionalName() { z.object({ name: z.string() }).partial().parse(emptyPatch()) }
export fn selectedName() { field("name") }
export fn selectedId() { field("id") }
export fn selectedLength() { mapField("name", (value) => value.length) }
export async fn hello(name: string): string {
    const response = request(name) |> Promise.await

    response.text
}
export async fn query(id: number): string {
    const person = cached(id) |> Promise.await

    person.name
}
`;
// Identical calls are checked independently against installed TS declarations
// and Floe; no substitute declarations or ts-expect-error escapes in the oracle.
const cases = [
  ['statement({ name: "Ada" })', true],
  ['statement({ id: 7, name: "Ada" })', true],
  ['patch({ name: "Grace" })', true],
  ['patch(emptyPatch())', true],
  ['patch({ name: 7 })', false, ["TS2322", "name:"], ["TS2322", "{ name:"]],
  ['nested([{ id: 7, name: "Ada" }])', true],
  ['nested([{ id: "bad", name: "Ada" }])', false, ["TS2322", "id:"], ["TS2322", '{ id:']],
  ['field("name")', true],
  ['field<"name">("name")', true],
  ['field<"name">("id")', false, ["TS2345", '"id"'], ["TS2345", '"id"']],
  ['field("id")', true],
  ['field("missing")', false, ["TS2345", '"missing"'], ["TS2345", '"missing"']],
  ['mapField("name", (value) => value.length)', true],
  ['mapField<"name">("name", (value) => value)', true],
  ['mapField<"name">("name", (value) => value.length)', false, ["TS2322", "value.length"], ["TS2322", "(value)"]],
  ['z.literal("ready").parse("ready")', true],
  ['z.literal(["ready", "failed"]).parse("failed")', true],
  ['z.literal({ invalid: true })', false, ["TS2769", "literal|{ invalid:"], ["TS2769", "{ invalid:"]],
  ['z.object({ name: z.string() }).partial().parse(emptyPatch())', true],
  ['z.object({ name: z.string().nullable() }).parse({ name: "Ada" })', true],
  ['statement({ id: "bad", name: "Ada" })', false, ["TS2322", "id:"], ["TS2322", '{ id:']],
  ['statement({ id: 7 })', false, ["TS2345|TS2741", '{ id:'], ["TS2741", '{ id:']],
  ['projection({ id: 7, name: "Ada" }).name', true],
  ['projection({ id: 7, name: "Ada" }).missing', false, ["TS2339", "missing"], ["E021", "missing"]],
  ['format(parseISO("2026-12-25"), "yyyy")', true],
  ['format(0, "yyyy")', true],
  ['format(true, "yyyy")', false, ["TS2345", "true"], ["TS2345", "true"]],
  ['z.string().transform((text) => text.length).parse("Ada")', true],
  ['z.string().transform((text) => text.missing).parse("Ada")', false, ["TS2339", "missing"], ["TS2339", "text.missing"]],
  ['parse(string(), "Ada")', true], ['parse(string(42), "Ada")', false, ["TS2345", "42"], ["TS2345", "42"]],
  ['z.string().min("two").parse("Ada")', false, ["TS2345", '"two"'], ["TS2345", '"two"']],
  ['request("Ada")', true], ['request(42)', false, ["TS2345", "42"], ["TS2345", "42"]],
  ['cached(7)', true], ['cached("7")', false, ["TS2345", '"7"'], ["TS2345", '"7"']],
] as const;
try {
  symlinkSync(dependencies, join(workspace, "node_modules"), "dir");
  writeFileSync(join(workspace, "package.json"), '{"type":"module"}');
  writeFileSync(join(workspace, "sdk.ts"), sdk);
  writeFileSync(join(workspace, "main.fl"), source);
  const compilerOptions = { strict: true, exactOptionalPropertyTypes: true, noUncheckedIndexedAccess: true,
    skipLibCheck: true, target: "ES2022", module: "ESNext", moduleResolution: "bundler", noEmit: true, types: [] };
  writeFileSync(join(workspace, "tsconfig.json"), JSON.stringify({ compilerOptions, files: ["oracle.ts", "sdk.ts"] }));
  const imports = 'import { format, parseISO } from "date-fns";\nimport { z } from "zod";\nimport { parse, string } from "valibot";\nimport { statement, projection, patch, nested, emptyPatch, nullableInput, field, mapField, request, cached } from "./sdk";\n';
  for (const [call, accepted, tsDiagnostic, floeDiagnostic] of cases) {
    writeFileSync(join(workspace, "oracle.ts"), imports + `export const result = ${call};\n`);
    for (const compiler of compilers) {
      const output = run(process.execPath, [join(dependencies, compiler, "bin/tsc"), "-p", "."], accepted ? 0 : 2);
      if (!accepted) {
        const [code, token] = tsDiagnostic!;
        assert(token.split("|").some(part => {
          const column = "export const result = ".length + call.indexOf(part) + 1;
          return code.split("|").some(value => output.includes(`oracle.ts(5,${column}): error ${value}:`));
        }), output);
      }
    }
    const floeImports = imports.replace(/import \{ ([^}]+) \} from "([^"]+)";\n/g, (_, names: string, module: string) => {
      const used = names.split(", ").filter(name => new RegExp(`(?<![\\w.])${name}\\b`).test(call));
      return used.length ? `import trusted { ${used.join(", ")} } from "${module}"\n` : "";
    });
    writeFileSync(join(workspace, "case.fl"), floeImports + `export fn result() { ${call} }\n`);
    const output = run(cli, ["check", "case.fl"], accepted ? 0 : 1);
    assert(!output.includes("[W004]"), output);
    if (!accepted) {
      const [code, token] = floeDiagnostic!;
      const line = floeImports.split("\n").length;
      const column = "export fn result() { ".length + call.indexOf(token) + 1;
      assert(output.includes(`[${code}]`) && output.includes(`case.fl:${line}:${column}`) && output.includes(call), output);
    }
  }
  assert(!run(cli, ["check", "main.fl"]).includes("[W004]"));
  run(cli, ["build", "main.fl"]);
  const declarations = readFileSync(join(workspace, ".floe/main.d.fl.ts"), "utf8");
  run(cli, ["build", "main.fl"]);
  assert.equal(readFileSync(join(workspace, ".floe/main.d.fl.ts"), "utf8"), declarations);
  copyFileSync(join(workspace, "sdk.ts"), join(workspace, ".floe/sdk.ts"));
  writeFileSync(join(workspace, "consumer.ts"), `import * as api from "./.floe/main.d.fl";
type Equal<A, B> = (<T>() => T extends A ? 1 : 2) extends (<T>() => T extends B ? 1 : 2) ? true : false;
type Assert<T extends true> = T;
type Contracts = [
  Assert<Equal<typeof api.sql, (name: string) => string>>,
  Assert<Equal<typeof api.explicitId, (name: string) => string>>,
  Assert<Equal<typeof api.projectedName, () => string>>,
  Assert<Equal<typeof api.projected, () => { id: number; name: string }>>,
  Assert<Equal<typeof api.dateLabel, () => string>>,
  Assert<Equal<typeof api.transformedLength, (input: string) => number>>,
  Assert<Equal<typeof api.partialName, () => string>>,
  Assert<Equal<typeof api.changedName, () => string>>,
  Assert<Equal<typeof api.nestedPeople, () => { person: { id: number; name: string } }[]>>,
  Assert<Equal<typeof api.nullableName, () => { name: string | undefined }>>,
  Assert<Equal<typeof api.schemaName, () => { name: string | undefined }>>,
  Assert<Equal<ReturnType<typeof api.optionalName>["name"], string | undefined>>,
  Assert<Equal<typeof api.selectedName, () => string>>,
  Assert<Equal<typeof api.selectedId, () => number>>,
  Assert<Equal<typeof api.selectedLength, () => number>>,
  Assert<Equal<typeof api.hello, (name: string) => Promise<string>>>,
  Assert<Equal<typeof api.query, (id: number) => Promise<string>>>
];
const optional: { name?: string | undefined } = api.optionalName();
const omitted: ReturnType<typeof api.optionalName> = {};
const present: ReturnType<typeof api.optionalName> = { name: "Ada" };
// @ts-expect-error generated declarations preserve callback-inferred number returns
const wrong: string = api.transformedLength("Ada");
// @ts-expect-error generated query input is numeric
api.query("7");
// @ts-expect-error generated HTTP input is text
api.hello(42);
// @ts-expect-error nullability must survive declaration generation
const nonnull: { name: string } = api.nullableName();
// @ts-expect-error optional schema fields cannot become required
const required: { name: string } = api.optionalName();
// @ts-expect-error unchecked indexed access must not manufacture an element
const first: { person: { id: number; name: string } } = api.nestedPeople()[0];
`);
  writeFileSync(join(workspace, "tsconfig.json"), JSON.stringify({ compilerOptions, files: ["consumer.ts", ".floe/main.ts", "sdk.ts"] }));
  for (const compiler of compilers) run(process.execPath, [join(dependencies, compiler, "bin/tsc"), "-p", "."]);
  // Pack precisely what a consumer receives, then typecheck without the source
  // project's generated implementation or SDK in the TypeScript input graph.
  writeFileSync(join(workspace, ".floe/package.json"), JSON.stringify({
    name: "floe-interop-stress", version: "1.0.0", type: "module",
    exports: { ".": { types: "./main.d.fl.ts", default: "./main.ts" } },
  }));
  const archive = JSON.parse(run("npm", ["pack", "./.floe", "--ignore-scripts", "--json"]))[0].filename;
  const installed = join(workspace, "packed/node_modules/floe-interop-stress");
  mkdirSync(installed, { recursive: true });
  run("tar", ["-xzf", archive, "-C", installed, "--strip-components=1"]);
  symlinkSync(dependencies, join(installed, "node_modules"), "dir");
  writeFileSync(join(workspace, "packed/package.json"), '{"type":"module"}');
  writeFileSync(join(workspace, "packed/consumer.ts"),
    readFileSync(join(workspace, "consumer.ts"), "utf8").replace("./.floe/main.d.fl", "floe-interop-stress"));
  writeFileSync(join(workspace, "tsconfig.json"), JSON.stringify({
    compilerOptions, files: ["packed/consumer.ts"],
  }));
  for (const compiler of compilers) run(process.execPath, [join(dependencies, compiler, "bin/tsc"), "-p", "."]);
  // Both module paths depend on the newly created temporary workspace.
  const api = await import(join(workspace, ".floe/main.ts"));
  assert.equal(api.sql("Ada"), 'insert into "person" ("name") values ($1) returning "id", "name"');
  assert.equal(api.explicitId("Ada"), 'insert into "person" ("id", "name") values ($1, $2) returning "id", "name"');
  assert.equal(api.projectedName(), "Ada");
  assert.deepEqual(api.projected(), { id: 7, name: "Ada" });
  assert.equal(api.dateLabel(), "2026-12-25");
  assert.equal(api.partialName(), "unchanged");
  assert.equal(api.changedName(), "Grace");
  assert.deepEqual(api.nestedPeople(), [{ person: { id: 7, name: "Ada" } }]);
  assert.deepEqual(api.nullableName(), { name: undefined });
  assert.deepEqual(api.schemaName(), { name: "Ada" });
  assert.deepEqual(
    z.object({ name: z.string().nullable() }).parse({ name: toNullable(api.nullableName().name) }),
    { name: null },
  );
  assert.equal(api.selectedName(), "Ada");
  assert.equal(api.selectedId(), 7);
  assert.equal(api.selectedLength(), 3);
  assert.deepEqual(api.optionalName(), {});
  assert.equal(api.transformedLength("Ada"), 3);
  assert.equal(await api.hello("Ada / 雪"), '{"name":"Ada / 雪"}');
  assert.equal(await api.query(7), "Ada");
  const adapter = await import(join(workspace, "sdk.ts"));
  assert.equal(renderToStaticMarkup(adapter.view(await api.query(7))), "<strong>Ada</strong>");
  console.log("PASS: real declarations; TS 5.9/6/7 acceptance parity, nested/partial mapped inputs, literal overloads, nullable/optional schemas, strict packed consumers, runtime SQL/HTTP/React/TanStack");
} finally {
  rmSync(workspace, { recursive: true, force: true });
}
