import { afterEach, expect, test } from "bun:test";
import { mkdtemp, mkdir, writeFile, rm, symlink, chmod, copyFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { dirname, join, relative } from "node:path";
import { bundledVersion, cachedCompiler, installCompiler, managedPath } from "../src/install";

const temporary: string[] = [];
afterEach(async () => {
  await Promise.all(temporary.splice(0).map((path) => rm(path, { recursive: true, force: true })));
});
async function storage(): Promise<string> {
  const path = await mkdtemp(join(tmpdir(), "floe-install-test-"));
  temporary.push(path);
  return path;
}

test("managed paths isolate versions and cannot escape storage", () => {
  const root = join(tmpdir(), "floe-path-test");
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
  await expect(installCompiler(root, "untrusted")).rejects.toThrow("No trusted Floe download");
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

// Optional local release fixture: no network dependency in the normal test suite.
const fixture = process.env.FLOE_INSTALL_TEST_BINARY;
test.skipIf(!fixture)(
  "pinned extracted release is accepted, then rejected after tampering",
  async () => {
    const root = await storage();
    const path = managedPath(root, bundledVersion);
    await mkdir(dirname(path), { recursive: true });
    await copyFile(fixture!, path);
    await chmod(path, 0o700);
    expect(await cachedCompiler(root, bundledVersion)).toBe(path);
    expect(await installCompiler(root, bundledVersion)).toBe(path);
    await writeFile(path, "modified");
    expect(await cachedCompiler(root, bundledVersion)).toBeUndefined();
  },
);
