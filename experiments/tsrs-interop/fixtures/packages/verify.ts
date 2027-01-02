import assert from "node:assert/strict";
import { mkdtempSync, symlinkSync, writeFileSync, readFileSync, rmSync, copyFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { spawnSync } from "node:child_process";

const cli = process.env.TANGI
  ? resolve(process.env.TANGI)
  : resolve(import.meta.dir, "../../../../target/ci/tangi");
const dependencies = resolve(import.meta.dir, "../../node_modules");
const workspace = mkdtempSync(join(tmpdir(), "tangi-package-corpus-"));
function run(exe: string, args: string[], status = 0) {
  const result = spawnSync(exe, args, { cwd: workspace, encoding: "utf8", timeout: 30000 });
  const output = (result.stdout + result.stderr).replace(/\x1b\[[0-9;]*m/g, "");
  assert.equal(result.status, status, `${exe} ${args.join(" ")}\n${output}`);
  return output;
}
const source = `import { differenceInCalendarDays, parseISO } from "date-fns"
import { parse, string } from "valibot"
import { z } from "zod"
import { storeValue, effectValue, cachedReading } from "./sdk"

export fn days(): number {
    differenceInCalendarDays(parseISO("2026-12-25"), parseISO("2026-12-20"))
}

export fn label(value: string): string {
    parse(string(), value)
}

export fn state(value: number): number { storeValue(value) }
export fn effect(value: string): string { effectValue(value) }
export fn trimmedLength(input: string) {
    z.string().trim().transform((text) => text.length).parse(input)
}
export fn reading(input: number) { cachedReading(input) }
`;
const sdk = `import { createStore } from "zustand/vanilla";
import { Effect } from "effect";
import { QueryClient, queryOptions } from "@tanstack/react-query";
export function cachedReading(input: number) {
  const client = new QueryClient({ defaultOptions: { queries: { gcTime: Infinity } } });
  const options = queryOptions({
    queryKey: ["reading", input] as const,
    queryFn: async () => ({ value: input, label: "sample" }),
    initialData: { value: input, label: "sample" },
  });
  // The key carries the result type through both cache operations.
  client.setQueryData(options.queryKey, options.initialData);
  const result = client.getQueryData(options.queryKey);
  if (!result) throw new Error("missing reading");
  return result.value;
}
export function storeValue(value: number): number {
  const store = createStore(() => ({ value }));
  store.setState({ value: value + 1 });
  return store.getState().value;
}
export function effectValue(value: string): string {
  return Effect.runSync(Effect.map(Effect.succeed(value), text => text.toUpperCase()));
}
export function unsupported(): { payload: { count: bigint } } {
  return { payload: { count: 1n } };
}
export function unknownValue(): unknown { return 1; }
// Deliberately unsafe signature: the corpus verifies E059 rejects it.
export function anyValue(): any { return 1; }
export function symbolValue(): symbol { return Symbol("token"); }
export function bigintValue(): bigint { return 1n; }
const token: unique symbol = Symbol("token");
export function uniqueSymbol(): typeof token { return token; }
type Recursive = { value: number; next: Recursive };
export function recursiveValue(): Recursive {
  const result: Recursive = { value: 1, get next() { return result; } };
  return result;
}
`;
try {
  symlinkSync(dependencies, join(workspace, "node_modules"), "dir");
  writeFileSync(join(workspace, "package.json"), '{"type":"module"}');
  writeFileSync(join(workspace, "sdk.ts"), sdk);
  writeFileSync(join(workspace, "main.tg"), source);
  writeFileSync(join(workspace, "tsconfig.json"), JSON.stringify({ compilerOptions: {
    strict: true, exactOptionalPropertyTypes: true, noUncheckedIndexedAccess: true,
    noEmit: true, target: "ES2022", module: "ESNext", moduleResolution: "bundler",
    types: [], skipLibCheck: true,
  }, files: ["consumer.ts", ".tangi/main.ts", "sdk.ts"] }));
  run(cli, ["check", "main.tg"]);
  run(cli, ["build", "main.tg"]);
  const declaration = readFileSync(join(workspace, ".tangi/main.d.tg.ts"), "utf8");
  run(cli, ["build", "main.tg"]);
  assert.equal(readFileSync(join(workspace, ".tangi/main.d.tg.ts"), "utf8"), declaration,
    "repeated builds must preserve declaration bytes");
  copyFileSync(join(workspace, "sdk.ts"), join(workspace, ".tangi/sdk.ts"));
  writeFileSync(join(workspace, "consumer.ts"), `import * as api from "./.tangi/main.d.tg";
type Equal<A, B> = (<T>() => T extends A ? 1 : 2) extends (<T>() => T extends B ? 1 : 2) ? true : false;
type Assert<T extends true> = T;
type Days = Assert<Equal<typeof api.days, () => number>>;
type Label = Assert<Equal<typeof api.label, (value: string) => string>>;
type State = Assert<Equal<typeof api.state, (value: number) => number>>;
type Effect = Assert<Equal<typeof api.effect, (value: string) => string>>;
type Transformed = Assert<Equal<typeof api.trimmedLength, (input: string) => number>>;
type Cached = Assert<Equal<typeof api.reading, (input: number) => number>>;
// @ts-expect-error the cache cannot accept a string key component
api.reading("42");
// @ts-expect-error exported declaration must reject the wrong input
api.label(1);
// @ts-expect-error exported declaration must retain number results
const wrong: string = api.state(1);
`);
  for (const compiler of ["typescript-5-9", "typescript-6", "typescript"]) {
    run(process.execPath, [join(dependencies, compiler, "bin/tsc"), "-p", "."]);
  }
  // The generated module lives in a runtime-selected temporary directory.
  const api = await import(join(workspace, ".tangi/main.ts"));
  assert.equal(api.days(), 5);
  assert.equal(api.label("Ada"), "Ada");
  assert.equal(api.state(41), 42);
  assert.equal(api.effect("hello"), "HELLO");
  assert.equal(api.trimmedLength("  Ada "), 3);
  assert.equal(api.trimmedLength(" "), 0);
  assert.equal(api.reading(0), 0);
  assert.equal(api.reading(42), 42);
  for (const [name, detail] of [
    ["unsupported", "bigint"], ["unknownValue", "any or unknown"],
    ["anyValue", "any or unknown"], ["bigintValue", "bigint"],
    ["recursiveValue", "recursive or oversized"],
  ] as const) {
    writeFileSync(join(workspace, "invalid.tg"), `import { ${name} } from "./sdk"\nexport fn invalid(): number { ${name}() }\n`);
    const output = run(cli, ["check", "invalid.tg"], 1);
    assert(output.includes("[E059]") && output.includes(detail) && output.includes("invalid.tg:2:"), output);
    assert(output.includes("wrapper"), output);
    if (name === "unsupported") assert(output.includes("field `payload`: field `count`"), output);
  }
  // Symbols now cross the native value boundary. Neither ordinary nor
  // unique symbols may silently satisfy a numeric return contract.
  for (const name of ["symbolValue", "uniqueSymbol"]) {
    const source = `import { ${name} } from "./sdk"\nexport fn key(): symbol { ${name}() }\n`;
    writeFileSync(join(workspace, "key.tg"), source);
    run(cli, ["check", "key.tg"]);
    writeFileSync(join(workspace, "invalid.tg"), source.replace(": symbol", ": number"));
    const output = run(cli, ["check", "invalid.tg"], 1);
    assert(output.includes("[E001]") && output.includes("found `symbol`") && output.includes("invalid.tg:2:"), output);
  }
  for (const [call, invalid] of [
    ['parseISO("2026-12-25")', 'parseISO(42)'],
    ["parse(string(), value)", "parse(string(42), value)"],
    ["storeValue(value)", 'storeValue("bad")'],
    ["effectValue(value)", "effectValue(42)"],
    ["cachedReading(input)", 'cachedReading("bad")'],
  ] as const) {
    writeFileSync(join(workspace, "invalid.tg"), source.replace(call, invalid));
    const output = run(cli, ["check", "invalid.tg"], 1);
    assert(output.includes("TS2345") || output.includes("E001"), output);
    assert(output.includes("invalid.tg:"), output);
  }
  writeFileSync(join(workspace, "invalid.tg"), source.replace("text.length", "text.missing"));
  const callback = run(cli, ["check", "invalid.tg"], 1);
  assert(callback.includes("missing") && callback.includes("invalid.tg:"), callback);
  console.log("PASS: date-fns, Valibot, Zod transforms, TanStack Query, Zustand and Effect; runtime, stable declarations, three strict TS consumers and unsupported diagnostics");
} finally {
  rmSync(workspace, { recursive: true, force: true });
}
