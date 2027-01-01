import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { test } from "node:test";
import { parseBatch, report } from "../dist/readings.js";

test("temperature report keeps boundaries and rejects invalid batches", () => {
  for (const [inputs, expected] of [
    [["18", "22", "26"], "Readings: 3; mean: 22.0 C; at least 25 C: 1"],
    [["-50", "60"], "Readings: 2; mean: 5.0 C; at least 25 C: 1"],
    [["0"], "Readings: 1; mean: 0.0 C; at least 25 C: 0"],
    [[], "Error: provide at least one reading"],
    [[""], 'Error: invalid number: ""'],
    [["broken", "90"], 'Error: invalid number: "broken"'],
    [["Infinity"], 'Error: invalid number: "Infinity"'],
    [["61"], 'Error: outside -50..60 C: "61"'],
  ] as const) assert.equal(report([...inputs]), expected);
});

test("generic batch preserves record payloads, order, and first-error short circuit", () => {
  const trace: string[] = [];
  const parse = (raw: string) => {
    trace.push(raw);
    return raw === "bad" ? { ok: false as const, error: "station missing" }
      : { ok: true as const, value: { station: raw, reading: 0 } };
  };
  assert.deepEqual(parseBatch(["Bay", "Hill"], parse), {
    ok: true, value: [{ station: "Bay", reading: 0 }, { station: "Hill", reading: 0 }],
  });
  assert.deepEqual(trace, ["Bay", "Hill"]);
  trace.length = 0;
  assert.deepEqual(parseBatch(["Bay", "bad", "Hill"], parse), { ok: false, error: "station missing" });
  assert.deepEqual(trace, ["Bay", "bad"]);
  trace.length = 0;
  assert.deepEqual(parseBatch([], parse), { ok: false, error: "provide at least one reading" });
  assert.deepEqual(trace, []);
});

for (const runtime of ["node", "bun"]) {
  test(`${runtime} CLI accepts positional arguments and reports the first error`, () => {
    for (const [args, line] of [
      [["18", "22", "26"], "Readings: 3; mean: 22.0 C; at least 25 C: 1"],
      [[], "Error: provide at least one reading"],
      [["broken"], 'Error: invalid number: "broken"'],
      [["18", "broken", "100"], 'Error: invalid number: "broken"'],
    ] as const) {
      const flags = runtime === "node" ? ["--experimental-strip-types"] : [];
      const run = spawnSync(runtime, [...flags, "main.ts", ...args], { encoding: "utf8" });
      assert.equal(run.status, 0, run.stderr);
      assert.equal(run.stdout, line + "\n");
    }
  });
}
