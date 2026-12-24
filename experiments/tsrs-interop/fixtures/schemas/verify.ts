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
reject([
  ["parseISO(date)", "parseISO(42)"],
  ["event.success", "event.missing", "E021", "event.".length],
  ["person.assert({ name: name, age: age }).name", "person.assert({ name: name, age: age }).missing", "E021", "person.assert({ name: name, age: age }).".length],
  ["greet(name, age)", "greet(1, age)"],
  ["greet(name, age)", 'greet(name, "bad")', "TS2345", 'greet(name, '.length],
]);
console.log("PASS: direct ArkType, Valibot, date-fns subpaths and tRPC adapter; strict output, runtime validation and rejection spans");
