import assert from "node:assert/strict";
import { build, reject } from "../sdk";

build(import.meta.dir, "sdk.ts", ["--strict", "--skipLibCheck", "--noEmit", "--target", "ES2022", "--module", "ESNext", "--moduleResolution", "bundler", "consumer.ts", "sdk.ts"]);
const api = await import("./.floe/main.ts");
assert.equal(await api.router("42"), "/items/42");
assert.equal(await api.query(7), "7:item:7");
assert.equal(api.form("Ada"), "Ada");
assert.equal(api.start("Ada"), "server:Ada");
assert.equal(api.valibot("  Ada  "), "Ada");
assert.throws(() => api.valibot(" "));
assert.equal(api.zod(21), 42);
assert.throws(() => api.zod(-1));
assert.equal(await api.elysia(7), '200:{"id":7,"framework":"elysia"}');
assert.equal(await api.hono("Ada"), "hello:Ada");
assert.equal(api.bun("界a"), 3);
reject([
    ["routerPath(id)", "routerPath(1)"], ["queryValue(id)", 'queryValue("bad")'],
    ["formValue(name)", "formValue(1)"], ["startValue(value)", "startValue(1)"],
    ["valibotValue(value)", "valibotValue(1)"], ["zodValue(value)", 'zodValue("bad")'],
    ["elysiaValue(id)", 'elysiaValue("bad")'], ["honoValue(name)", "honoValue(1)"],
    ["stringWidth(value)", "stringWidth(1)"],
]);
console.log("PASS: Router, Query, Form, Start, Valibot, Zod, Elysia, Hono adapters; Bun direct import; strict emitted declarations, runtime and nine TS2345 locations");
