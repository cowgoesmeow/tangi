import assert from "node:assert/strict";
import { build, reject } from "../sdk";

build(import.meta.dir, "sdk.ts", ["--strict", "--skipLibCheck", "--noEmit", "--target", "ES2022", "--module", "ESNext", "--moduleResolution", "bundler", "consumer.ts", "sdk.ts"]);
// The build above creates this module; it cannot be loaded before build runs.
const api = await import("./.floe/main.ts");
assert.equal(api.label("Ada", 37), "Ada");
assert.throws(() => api.label("Ada", -1));
assert.equal(api.errorStatus(), 403);
assert.equal(await api.greeting("Ada", 37), "hello:Ada:37");
await assert.rejects(api.greeting("Ada", -1), { code: "BAD_REQUEST" });
await assert.rejects(api.forbidden(), { code: "FORBIDDEN", message: "blocked" });
reject([
  ["person.assert({ name: name, age: age }).name", "person.assert({ name: name, age: age }).missing", "E021", 0],
  ["greet(name, age)", "greet(1, age)"],
  ["greet(name, age)", 'greet(name, "bad")', "TS2345", 'greet(name, '.length],
]);
console.log("PASS: direct ArkType and tRPC adapter; strict declarations, runtime validation and rejection spans");
