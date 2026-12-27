import { afterEach, describe, expect, test } from "bun:test";
import { chmod, mkdtemp, mkdir, rm, symlink, writeFile } from "node:fs/promises";
import { existsSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, isAbsolute, join } from "node:path";
import { discover } from "../src/discovery";
import { bundledVersion } from "../src/install";

const originalPath = process.env.PATH;
const installedMise = (originalPath ?? "")
  .split(delimiter)
  .filter(isAbsolute)
  .map((dir) => join(dir, "mise"))
  .find(existsSync);
const releaseCompiler = process.env.FLOE_DISCOVERY_TEST_COMPILER ?? "";
const dirs: string[] = [];
afterEach(async () => {
  process.env.PATH = originalPath;
  await Promise.all(dirs.splice(0).map((dir) => rm(dir, { recursive: true, force: true })));
});
async function directory() {
  const dir = await mkdtemp(join(tmpdir(), "floe-discovery-"));
  dirs.push(dir);
  return dir;
}
async function script(dir: string, name: string, body: string) {
  const path = join(dir, name);
  await writeFile(path, `#!/bin/sh\n${body}\n`);
  await chmod(path, 0o755);
  return path;
}
const options = () => ({
  serverPath: "",
  useMise: false,
  version: "0.26.0-privfloe.1",
  exact: false,
  cached: async () => undefined,
});

test("a project pin without mise cannot silently select a different PATH compiler", async () => {
  const cwd = await directory();
  await writeFile(
    join(cwd, "mise.toml"),
    '[tools]\n"github:cowgoesmeow/floe-releases" = "0.25.0-privfloe.1"\n',
  );
  await script(cwd, "floe", "echo floe 0.26.0-privfloe.1");
  process.env.PATH = cwd;
  await expect(discover({ ...options(), cwd, useMise: true })).rejects.toThrow("Install mise");
});

describe("compiler discovery", () => {
  test.skipIf(!existsSync(releaseCompiler))(
    "validates the installed release through its actual version command",
    async () => {
      const compiler = await discover({ ...options(), serverPath: releaseCompiler });
      expect(compiler).toEqual({
        path: releaseCompiler,
        version: bundledVersion,
        source: "Configured",
      });
    },
  );
  test("explicit floe resolves PATH and permits a different privfloe version unless exact", async () => {
    const dir = await directory();
    const path = await script(dir, "floe", "echo floe 0.25.0-privfloe.2");
    process.env.PATH = dir;
    expect(await discover({ ...options(), serverPath: "floe" })).toEqual({
      path,
      version: "0.25.0-privfloe.2",
      source: "Configured",
    });
    await expect(discover({ ...options(), serverPath: "floe", exact: true })).rejects.toThrow(
      "compiler.version requires",
    );
  });
  test("preserves executable symlinks used as argv-sensitive shims", async () => {
    const dir = await directory();
    const target = await script(
      dir,
      "tool",
      'case "$0" in */floe) echo floe 0.26.0-privfloe.1 ;; *) echo wrong-tool ;; esac',
    );
    await symlink(target, join(dir, "floe"));
    process.env.PATH = dir;
    expect((await discover(options()))?.path).toBe(join(dir, "floe"));
  });
  test("skips relative PATH entries and incompatible builds, then uses managed", async () => {
    const cwd = await directory();
    const bin = join(cwd, "bin");
    await mkdir(bin);
    await script(cwd, "floe", "echo floe 0.26.0-privfloe.1");
    await script(bin, "floe", "echo floe 0.25.0-privfloe.1");
    const managed = await script(cwd, "managed", "echo floe 0.26.0-privfloe.1");
    process.env.PATH = `:.:bin:${bin}`;
    expect((await discover({ ...options(), cwd, cached: async () => managed }))?.source).toBe(
      "Managed",
    );
  });
  test("accepts same minor privfloe PATH versions but exact falls back to managed", async () => {
    const dir = await directory();
    await script(dir, "floe", "echo floe 0.26.3-privfloe.5");
    process.env.PATH = dir;
    expect((await discover(options()))?.version).toBe("0.26.3-privfloe.5");
    expect(await discover({ ...options(), exact: true })).toBeUndefined();
  });
  test("a broken explicit selection cannot silently fall back", async () => {
    await expect(discover({ ...options(), serverPath: "/nonexistent/floe" })).rejects.toThrow(
      "Configured compiler not found",
    );
  });
  test.skipIf(!installedMise)("real mise ignores global tools in an unpinned project", async () => {
    const cwd = await directory();
    await symlink(installedMise!, join(cwd, "mise"));
    process.env.PATH = cwd;
    expect(await discover({ ...options(), cwd, useMise: true })).toBeUndefined();
  });
  test.skipIf(!installedMise)(
    "real mise reports an uninstalled project pin with actionable installation steps",
    async () => {
      const cwd = await directory();
      await writeFile(join(cwd, ".tool-versions"), "github:cowgoesmeow/floe-releases 0.0.0\n");
      await symlink(installedMise!, join(cwd, "mise"));
      process.env.PATH = cwd;
      await expect(discover({ ...options(), cwd, useMise: true })).rejects.toThrow("mise install");
    },
  );
  test("project selection wins over PATH and rejects an exact conflict", async () => {
    const cwd = await directory();
    const compiler = await script(cwd, "project-floe", "echo floe 0.25.0-privfloe.2");
    await script(cwd, "floe", "echo floe 0.26.0-privfloe.1");
    await script(
      cwd,
      "mise",
      `case "$1" in\nls) echo '{"github:cowgoesmeow/floe-releases":[{"installed":true,"version":"0.25.0-privfloe.2"}]}' ;;\nwhich) echo '${compiler}' ;;\nesac`,
    );
    process.env.PATH = cwd;
    expect((await discover({ ...options(), cwd, useMise: true }))?.source).toBe("mise");
    await expect(discover({ ...options(), cwd, useMise: true, exact: true })).rejects.toThrow(
      "compiler.version requires",
    );
  });
});
