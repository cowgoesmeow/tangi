import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { test } from "node:test";

async function withServer(runtime: string, database: string, run: (base: string) => Promise<void>) {
  const child = spawn(runtime, ["dist/src/server.js"], {
    env: { ...process.env, PORT: "0", TASK_DB: database },
    stdio: ["ignore", "pipe", "inherit"],
    timeout: 10000,
  });
  const exited = once(child, "exit");
  try {
    const lines = createInterface({ input: child.stdout });
    const [url] = await Promise.race([
      once(lines, "line"),
      exited.then(([code]) => { throw new Error(`Server exited before listening: ${code}`); }),
    ]);
    assert.match(url, /^http:\/\/127\.0\.0\.1:\d+$/);
    await run(url);
  } finally {
    child.kill();
    await exited;
  }
}

for (const runtime of ["node", "bun"]) {
  test(`${runtime}: mixed HTTP service validates, stores and reopens tasks`, async (t) => {
    const dir = await mkdtemp(join(tmpdir(), "floe-tasks-"));
    t.after(() => rm(dir, { recursive: true, force: true }));
    const database = join(dir, "tasks.sqlite");
    const title = "O'Brien".padEnd(100, "x");
    let location = "";
    await withServer(runtime, database, async (base) => {
      const post = (body: string) => fetch(base + "/tasks", {
        method: "POST", headers: { "content-type": "application/json" }, body,
      });
      assert.equal(await (await fetch(base + "/hello")).text(), "hello");
      assert.equal((await fetch(base + "/tasks/missing")).status, 404);
      for (const [body, status, error] of [
        ["{", 400, "InvalidJson"],
        ["null", 422, "InvalidBody"],
        ["{}", 422, "InvalidBody"],
        [JSON.stringify({ title: 1 }), 422, "InvalidBody"],
        [JSON.stringify({ title: "   " }), 422, "EmptyTitle"],
        [JSON.stringify({ title: title + "!" }), 422, "TitleTooLong"],
      ] as const) {
        const response = await post(body);
        assert.equal(response.status, status, body);
        assert.deepEqual(await response.json(), { error });
      }
      const created = await post(JSON.stringify({ id: "client", title: "  " + title + " " }));
      assert.equal(created.status, 201);
      location = created.headers.get("location") ?? "";
      assert.match(location, /^\/tasks\/[a-f0-9-]{36}$/);
      assert.deepEqual(await created.json(), { id: location.slice(7), title });
      const duplicate = await post(JSON.stringify({ title }));
      assert.equal(duplicate.status, 409);
      assert.deepEqual(await duplicate.json(), { error: "DuplicateTitle" });
    });
    await withServer(runtime, database, async (base) => {
      const saved = await fetch(base + location);
      assert.equal(saved.status, 200);
      assert.deepEqual(await saved.json(), { id: location.slice(7), title });
    });
  });
}
