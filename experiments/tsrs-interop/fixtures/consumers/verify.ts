import assert from "node:assert/strict";
import { build, reject } from "../sdk";

build(import.meta.dir, "sdk.ts");
const api = await import("./.tangi/main.ts");
assert.equal(api.kysely(7), "RawNode:Ada:7");
assert.equal(api.drizzle("Lin"), "people:Lin");
assert.equal(api.zustand(2), 2);
assert.equal(api.zustand(-1), 1);
assert.equal(await api.ai("hello"), "hello!");
assert.equal(api.effect(21), 42);
reject([
  ["selected(id)", 'selected("bad")'], ["inserted(name)", "inserted(1)"],
  ["increment(step)", 'increment("bad")'], ["stream(text)", "stream(1)"], ["doubled(value)", 'doubled("bad")'],
]);
console.log("PASS: five typed projections, runtime values and invalid Tangi arguments");
