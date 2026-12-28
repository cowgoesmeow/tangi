import assert from "node:assert/strict";
import { test } from "node:test";
import { confirm } from "../dist/confirm.js";

test("confirmation awaits lookup before saving and preserves present falsy values", async () => {
  const trace: string[] = [];
  let release!: (value: number) => void;
  const pending = new Promise<number>((resolve) => { release = resolve; });
  const result = confirm(
    async () => { trace.push("lookup"); const id = await pending; trace.push("found"); return id; },
    async (id) => { trace.push(`save:${id}`); return ""; },
  );
  assert.deepEqual(trace, ["lookup"]);
  release(0);
  assert.deepEqual(await result, { ok: true, value: "" });
  assert.deepEqual(trace, ["lookup", "found", "save:0"]);
});

test("missing account skips save; missing receipt remains a domain error", async () => {
  let writes = 0;
  const save = async () => { writes++; return undefined; };
  assert.deepEqual(await confirm(async () => undefined, save), { ok: false, error: "missing account" });
  assert.equal(writes, 0);
  assert.deepEqual(await confirm(async () => 7, save), { ok: false, error: "expired" });
  assert.equal(writes, 1);
});

test("dependency rejection propagates without later effects or error translation", async () => {
  const failure = new Error("database unavailable");
  let writes = 0;
  await assert.rejects(confirm(async () => { throw failure; }, async () => { writes++; return "receipt"; }),
    (error) => error === failure);
  assert.equal(writes, 0);
  await assert.rejects(confirm(async () => 7, async () => { throw failure; }), (error) => error === failure);
});
