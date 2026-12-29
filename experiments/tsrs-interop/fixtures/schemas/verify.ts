import assert from "node:assert/strict";
import { build, reject } from "../sdk";
import { execFileSync } from "node:child_process";
import { resolve } from "node:path";
import { renderToStaticMarkup } from "react-dom/server";

const cli = resolve(process.env.TANGI ?? "target/ci/tangi");
const strict = ["--strict", "--skipLibCheck", "--noEmit", "--target", "ES2022", "--module", "ESNext", "--moduleResolution", "bundler", "--jsx", "react-jsx"];
build(import.meta.dir, "sdk.ts", [...strict, "consumer.ts", ".tangi/main.ts", "sdk.ts"]);
const options = { stdio: "inherit", timeout: 30000 } as const;
execFileSync(cli, ["fmt", "--check", "view.tg"], options);
execFileSync(cli, ["build", "view.tg"], options);
for (const version of ["typescript-5-9", "typescript-6", "typescript"]) {
  execFileSync(process.execPath, [`../../node_modules/${version}/bin/tsc`, ...strict, "consumer.ts", ".tangi/main.ts", ".tangi/view.tsx", "sdk.ts"], options);
}
// The build above creates this module; it cannot be loaded before build runs.
const api = await import("./.tangi/main.ts");
assert.equal(api.validEvent("Meeting", "2024-02-29"), true);
assert.equal(api.validEvent("Meeting", "2025-02-29"), false);
assert.equal(api.validEvent(42, "2024-02-29"), false);
assert.equal(api.label("Ada", 37), "Ada");
assert.throws(() => api.label("Ada", -1));
assert.equal(api.errorStatus(), 403);
assert.equal(await api.greeting("Ada", 37), "hello:Ada:37");
await assert.rejects(api.greeting("Ada", -1), { code: "BAD_REQUEST" });
await assert.rejects(api.forbidden(), { code: "FORBIDDEN", message: "blocked" });
for (const validate of [api.zodUser, api.arkUser]) {
  assert.deepEqual(validate("Ada", 37), { ok: true, value: { name: "Ada", age: 37 } });
  for (const [name, age] of [["Ada", -1], [42, 37], ["Ada", "37"]] as const) {
    const result = validate(name as string, age as number);
    assert.equal(result.ok, false);
    if (!result.ok) assert(result.error instanceof Error);
  }
}
assert.deepEqual(api.valibotEvent("Meeting"), { ok: true, value: { title: "Meeting" } });
const invalidEvent = api.valibotEvent(42);
assert.equal(invalidEvent.ok, false);
if (!invalidEvent.ok) assert(invalidEvent.error instanceof Error);
// The TSX module is generated above, so a static import would run before it exists.
const view = await import("./.tangi/view.tsx");
assert.deepEqual(view.validatedTitle("Meeting"), { ok: true, value: "Meeting" });
const invalidTitle = view.validatedTitle(42);
assert.equal(invalidTitle.ok, false);
if (!invalidTitle.ok) assert(invalidTitle.error instanceof Error);
assert.equal(renderToStaticMarkup(view.ValidatorView()), "<span>Validation</span>");
reject([
  ["parseISO(date)", "parseISO(42)"],
  ["event.success", "event.missing", "E021", "event.".length],
  ["person.assert({ name: name, age: age }).name", "person.assert({ name: name, age: age }).missing", "E021", "person.assert({ name: name, age: age }).".length],
  ["greet(name, age)", "greet(1, age)"],
  ["greet(name, age)", 'greet(name, "bad")', "TS2345", 'greet(name, '.length],
  ["z.number()?.min(0)", 'z.number()?.min("zero")', "TS2345", 'z.number()?.min('.length],
  ["schema.parse({ name: name, age: age })", "schema.missing({ name: name, age: age })", "TS2339", 0],
]);
console.log("PASS: Zod, ArkType and Valibot inferred data and Result failures; real React TSX; TS 5.9/6/7 strict consumers and negative spans");
