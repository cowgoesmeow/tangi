import { afterEach, expect, test } from "bun:test";
import { mkdtemp, mkdir, writeFile, rm, symlink } from "node:fs/promises";
import { createHash } from "node:crypto";
import { tmpdir } from "node:os";
import { dirname, join, relative } from "node:path";
import { bundledVersion, cachedCompiler, installCompiler, managedPath, releases } from "../src/install";

const temporary: string[] = [];
afterEach(async () => {
  await Promise.all(temporary.splice(0).map((path) => rm(path, { recursive: true, force: true })));
});
async function storage(): Promise<string> {
  const path = await mkdtemp(join(tmpdir(), "tangi-install-test-"));
  temporary.push(path);
  return path;
}

test("managed paths isolate versions and cannot escape storage", () => {
  const root = join(tmpdir(), "tangi-path-test");
  const first = managedPath(root, bundledVersion);
  expect(first).not.toBe(managedPath(root, "another-version"));
  expect(relative(root, managedPath(root, "../../outside")).startsWith("..")).toBe(false);
  expect(first).toContain(`${process.platform}-${process.arch}`);
});

test("unpinned versions cannot be installed or selected from cache", async () => {
  const root = await storage();
  const path = managedPath(root, "untrusted");
  await mkdir(dirname(path), { recursive: true });
  await writeFile(path, "not a compiler", { mode: 0o700 });
  expect(await cachedCompiler(root, "untrusted")).toBeUndefined();
  await expect(installCompiler(root, "untrusted")).rejects.toThrow("No trusted Tangi download");
});

test("missing and modified managed compilers are never selected", async () => {
  const root = await storage();
  expect(await cachedCompiler(root, bundledVersion)).toBeUndefined();
  const path = managedPath(root, bundledVersion);
  await mkdir(dirname(path), { recursive: true });
  await writeFile(path, "tampered compiler", { mode: 0o700 });
  expect(await cachedCompiler(root, bundledVersion)).toBeUndefined();
});

test.skipIf(process.platform === "win32")("symlinked compilers are never selected", async () => {
  const root = await storage();
  const path = managedPath(root, bundledVersion);
  await mkdir(dirname(path), { recursive: true });
  const other = join(root, "other");
  await writeFile(other, "compiler", { mode: 0o700 });
  await symlink(other, path);
  expect(await cachedCompiler(root, bundledVersion)).toBeUndefined();
});

test("source candidates refuse managed installation without archive pins", async () => {
  const root = await storage();
  await expect(installCompiler(root, bundledVersion)).rejects.toThrow("No trusted Tangi download");
});

test("a pinned cached compiler is accepted, then rejected after tampering", async () => {
  const root = await storage();
  const path = managedPath(root, bundledVersion);
  const host = `${process.platform}-${process.arch}`;
  const bytes = "locally authenticated compiler fixture";
  releases[host] = {
    archive: "fixture.tar.gz",
    sha256: createHash("sha256").update("archive fixture").digest("hex"),
    binarySha256: createHash("sha256").update(bytes).digest("hex"),
  };
  try {
    await mkdir(dirname(path), { recursive: true });
    await writeFile(path, bytes, { mode: 0o700 });
    expect(await cachedCompiler(root, bundledVersion)).toBe(path);
    expect(await installCompiler(root, bundledVersion)).toBe(path);
    await writeFile(path, "modified");
    expect(await cachedCompiler(root, bundledVersion)).toBeUndefined();
  } finally { delete releases[host]; }
});
