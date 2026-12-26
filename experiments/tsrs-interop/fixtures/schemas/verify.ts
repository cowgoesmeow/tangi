import assert from "node:assert/strict";
import { build, reject } from "../sdk";

build(import.meta.dir, "sdk.ts", ["--strict", "--skipLibCheck", "--noEmit", "--target", "ES2022", "--module", "ESNext", "--moduleResolution", "bundler", "consumer.ts", ".floe/main.ts", "sdk.ts"]);
// The build above creates this module; it cannot be loaded before build runs.
const api = await import("./.floe/main.ts");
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
reject([
  ["parseISO(date)", "parseISO(42)"],
  ["event.success", "event.missing", "E021", "event.".length],
  ["person.assert({ name: name, age: age }).name", "person.assert({ name: name, age: age }).missing", "E021", "person.assert({ name: name, age: age }).".length],
  ["greet(name, age)", "greet(1, age)"],
  ["greet(name, age)", 'greet(name, "bad")', "TS2345", 'greet(name, '.length],
  ["z.number()?.min(0)", 'z.number()?.min("zero")', "TS2345", 'z.number()?.min('.length],
  ["schema.parse({ name: name, age: age })", "schema.missing({ name: name, age: age })", "TS2339", 0],
]);
console.log("PASS: Zod, ArkType and Valibot inferred data and Result failures; date-fns and tRPC; strict consumers and negative spans");
