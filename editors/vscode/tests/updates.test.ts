import { test, expect } from "bun:test";
import { generateKeyPairSync } from "node:crypto";
import { Updates } from "../src/updates";
import { signed } from "../../../scripts/sign-manifest";

test("updates coalesce, cache for a day, revalidate, survive offline and refuse rollback", async () => {
  const { publicKey, privateKey } = generateKeyPairSync("ed25519");
  const key = Buffer.from(privateKey.export({ type: "pkcs8", format: "pem" }));
  const record = (version: string) => signed({ version, channel: "stable", schema: 1, platforms: {
    "linux-x64": { host: "linux", arch: "x64", libc: "glibc", archive: "tangi-linux-x64.tar.gz", size: 12, sha256: "a".repeat(64), binarySha256: "b".repeat(64) },
  } }, key);
  const data = new Map();
  const store = { get: (name: string, fallback: unknown) => data.get(name) ?? fallback, update: async (name: string, value: unknown) => { data.set(name, value); } };
  let now = 100000000, calls = 0;
  let reply = new Response(record("0.40.2"), { headers: { etag: '"v2"' } });
  const request = async (url: string, init: RequestInit) => {
    if (++calls === 2) expect(init.headers).toEqual({ "If-None-Match": '"v2"' });
    if (calls === 3) throw Error("offline");
    return reply;
  };
  const updates = new Updates(store as never, request as never, () => now, publicKey.export({ type: "spki", format: "pem" }).toString());
  const first = updates.check(false);
  expect(updates.check(true)).toBe(first);
  expect((await first)?.version).toBe("0.40.2");
  await updates.remember(record("0.40.0"), "0.40.0");
  expect((await updates.pinned("0.40.0")).version).toBe("0.40.0");
  await expect(updates.remember(record("0.40.1"), "0.40.0")).rejects.toThrow("Unexpected");
  now += 86399999;
  expect(await updates.check(false)).toBeUndefined();
  expect(calls).toBe(1);
  now++;
  reply = new Response(null, { status: 304 });
  expect((await updates.check(false))?.version).toBe("0.40.2");
  await expect(updates.check(true)).rejects.toThrow("offline");
  expect((await updates.pinned("0.40.2")).version).toBe("0.40.2");
  reply = new Response(record("0.40.1"));
  await expect(updates.check(true)).rejects.toThrow("Stale");
  reply = new Response(record("0.40.1"));
  await expect(updates.pinned("0.40.3")).rejects.toThrow("Unexpected");
  expect(updates.latest()?.version).toBe("0.40.2");
});
