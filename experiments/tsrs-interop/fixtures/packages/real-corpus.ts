import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { copyFileSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

// Real installed packages only: the SDK owns framework lifecycle, never substitutes declarations.
const cli = process.env.TANGI ? resolve(process.env.TANGI) : resolve(import.meta.dir, "../../../../target/ci/tangi");
const dependencies = resolve(import.meta.dir, "../../node_modules");
const workspace = mkdtempSync(join(tmpdir(), "tangi-five-packages-"));
function run(exe: string, args: string[], expected = 0) {
  const result = spawnSync(exe, args, { cwd: workspace, encoding: "utf8", timeout: 30000 });
  const output = (result.stdout + result.stderr).replace(/\x1b\[[0-9;]*m/g, "");
  assert.equal(result.status, expected, `${exe} ${args.join(" ")}\n${output}`);
  return output;
}
const sdk = `import { sqliteTable, integer, text } from "drizzle-orm/sqlite-core";
import { eq, getTableName } from "drizzle-orm";
import { SQLiteSyncDialect } from "drizzle-orm/sqlite-core";
import { Hono } from "hono";
import { QueryClient, queryOptions, hashKey } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { createElement } from "react";
const people = sqliteTable("people", { id: integer("id").primaryKey(), name: text("name").notNull() });
export function tableName(): string { return getTableName(people); }
export function predicate(id: number) {
  const [parameter] = new SQLiteSyncDialect().sqlToQuery(eq(people.id, id)).params;
  if (typeof parameter !== "number") throw new TypeError("expected a numeric SQL parameter");
  return parameter;
}
export function render(value: string): string { return renderToStaticMarkup(createElement("strong", {}, value)); }
export function queryKey(id: number): string { return hashKey(["person", id]); }
export async function request(name: string): Promise<string> {
  const app = new Hono().get("/hello/:name", c => c.json({ name: c.req.param("name") }));
  const response = await app.request("/hello/" + encodeURIComponent(name));
  if (response.status !== 200) throw new Error("unexpected HTTP status");
  return response.text();
}
export async function cached(id: number): Promise<number> {
  const client = new QueryClient();
  let calls = 0;
  const options = queryOptions({ queryKey: ["person", id] as const, staleTime: Infinity,
    queryFn: async () => { calls++; return { id }; } });
  try {
    await client.fetchQuery(options);
    const person = await client.fetchQuery(options);
    if (calls !== 1) throw new Error("query cache did not reuse the fresh value");
    return person.id;
  } finally { client.clear(); }
}
`;
const imports = `import trusted { z } from "zod"
import trusted { tableName, predicate, render, queryKey, request, cached } from "./sdk"
import trusted { queryOptions } from "@tanstack/react-query"
`;
const source = imports + `
export fn parsed(value: string) { z.string().trim().min(1).transform((text) => text.length).parse(value) }
export fn table(): string { tableName() }
export fn parameter(id: number): number { predicate(id) }
export fn view(value: string): string { render(value) }
export fn key(id: number): string { queryKey(id) }
export async fn hello(name: string): string { request(name) |> Promise.await }
export async fn query(id: number): number { cached(id) |> Promise.await }
export fn directOptions() {
  queryOptions({ queryKey: ["person"], queryFn: () => ({ id: 7, name: "Ada" }),
    select: (person) => person.id + 1 }).select
}
`;
const compilerOptions = { strict: true, exactOptionalPropertyTypes: true, noUncheckedIndexedAccess: true,
  skipLibCheck: true, target: "ES2022", module: "ESNext", moduleResolution: "bundler", noEmit: true, types: [] };
try {
  symlinkSync(dependencies, join(workspace, "node_modules"), "dir");
  writeFileSync(join(workspace, "package.json"), '{"type":"module"}');
  writeFileSync(join(workspace, "sdk.ts"), sdk);
  writeFileSync(join(workspace, "tsconfig.json"), JSON.stringify({ compilerOptions, files: ["sdk.ts"] }));
  writeFileSync(join(workspace, "main.tg"), source);
  run(cli, ["check", "main.tg"]);
  run(cli, ["build", "main.tg"]);
  copyFileSync(join(workspace, "sdk.ts"), join(workspace, ".tangi/sdk.ts"));
  writeFileSync(join(workspace, "consumer.ts"), `import * as api from "./.tangi/main.d.tg";
type Equal<A, B> = (<T>() => T extends A ? 1 : 2) extends (<T>() => T extends B ? 1 : 2) ? true : false;
type Assert<T extends true> = T;
type Contracts = [
  Assert<Equal<typeof api.parsed, (value: string) => number>>,
  Assert<Equal<typeof api.table, () => string>>,
  Assert<Equal<typeof api.parameter, (id: number) => number>>,
  Assert<Equal<typeof api.view, (value: string) => string>>,
  Assert<Equal<typeof api.key, (id: number) => string>>,
  Assert<Equal<typeof api.hello, (name: string) => Promise<string>>>,
  Assert<Equal<typeof api.query, (id: number) => Promise<number>>>,
  Assert<Equal<Parameters<NonNullable<ReturnType<typeof api.directOptions>>>[0], { id: number; name: string }>>,
  Assert<Equal<ReturnType<NonNullable<ReturnType<typeof api.directOptions>>>, number>>
];
// @ts-expect-error Zod transform output must not leak any
const badOutput: string = api.parsed("Ada");
// @ts-expect-error Drizzle parameter remains numeric
api.parameter("7");
// @ts-expect-error React input remains text
api.view(7);
// @ts-expect-error Hono request input remains text
api.hello(7);
// @ts-expect-error TanStack cache input remains numeric
api.query("7");
// @ts-expect-error Direct generic callback input has no missing field
type MissingDirect = Parameters<NonNullable<ReturnType<typeof api.directOptions>>>[0]["missing"];
// @ts-expect-error Direct generic result must not become any
const badDirect: string = api.directOptions()!({ id: 7, name: "Ada" });
`);
  writeFileSync(join(workspace, "tsconfig.json"), JSON.stringify({ compilerOptions,
    files: ["consumer.ts", ".tangi/main.ts", "sdk.ts"] }));
  for (const compiler of ["typescript-5-9", "typescript-6", "typescript"]) {
    run(process.execPath, [join(dependencies, compiler, "bin/tsc"), "-p", "."]);
  }
  // Every invalid call is also independently rejected by the real TS declarations.
  const negativeImports = imports + 'import trusted { getTableName } from "drizzle-orm"\n';
  for (const call of [
    'z.string().min("one")', 'getTableName(42)', 'predicate("7")',
    'render(42)', 'queryKey("7")', 'request(42)', 'cached("7")',
    'queryOptions({ queryKey: ["person"], queryFn: () => ({ id: 7, name: "Ada" }), select: (person) => person.missing })',
  ]) {
    const usedImports = negativeImports.replace(/import trusted \{ ([^}]+) \} from "([^"]+)"\n/g,
      (_, names: string, module: string) => {
        const used = names.split(", ").filter(name => new RegExp(`(?<![\\w.])${name}\\s*[.(]`).test(call));
        return used.length ? `import trusted { ${used.join(", ")} } from "${module}"\n` : "";
      });
    writeFileSync(join(workspace, "invalid.tg"), usedImports + `export fn invalid() { ${call} }\n`);
    const output = run(cli, ["check", "invalid.tg"], 1);
    assert(!output.includes("[E009]") && !output.includes("[E051]"), output);
    assert(output.includes("invalid.tg:") && /\[TS\d+\]|\[E001\]|\[E021\]/.test(output), output);
    if (call.includes("person.missing")) {
      assert(/\[TS2339\][^\n]*['"]missing['"][^\n]*does not exist/.test(output), output);
    }
    const tsImports = usedImports.replaceAll("import trusted", "import").replace(/from "([^"]+)"\n/g, 'from "$1";\n');
    writeFileSync(join(workspace, "invalid.ts"), tsImports + `export const invalid = ${call};\n`);
    writeFileSync(join(workspace, "negative.json"), JSON.stringify({ compilerOptions, files: ["invalid.ts", "sdk.ts"] }));
    for (const compiler of ["typescript-5-9", "typescript-6", "typescript"]) {
      const diagnostics = run(process.execPath, [join(dependencies, compiler, "bin/tsc"), "-p", "negative.json"], 2);
      const code = call.includes("person.missing") ? "TS2339" : "TS2345";
      assert(diagnostics.includes(`invalid.ts(2,`) && diagnostics.includes(`error ${code}:`), diagnostics);
    }
  }
  // The generated module path is selected by the disposable workspace at runtime.
  const api = await import(join(workspace, ".tangi/main.ts"));
  assert.equal(api.parsed("  Ada  "), 3);
  assert.throws(() => api.parsed("  "), /too_small/);
  assert.equal(api.table(), "people");
  assert.equal(api.parameter(0), 0);
  assert.equal(api.parameter(42), 42);
  assert.equal(api.view("<Ada>&"), "<strong>&lt;Ada&gt;&amp;</strong>");
  assert.equal(api.view(""), "<strong></strong>");
  assert.equal(api.key(0), '["person",0]');
  assert.deepEqual(JSON.parse(await api.hello("Ada & Grace")), { name: "Ada & Grace" });
  assert.equal(await api.query(0), 0);
  assert.equal(await api.query(42), 42);
  assert.equal(api.directOptions()({ id: 7, name: "Ada" }), 8);
  console.log("PASS: Zod, Drizzle, Hono, React and TanStack real declarations, strict consumers, negative controls and runtime behavior");
} finally {
  rmSync(workspace, { recursive: true, force: true });
}
