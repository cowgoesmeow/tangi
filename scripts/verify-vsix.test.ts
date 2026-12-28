import { test, expect } from "bun:test";
import { execFileSync, spawnSync } from "node:child_process";
import { mkdtempSync, mkdirSync, writeFileSync, readFileSync, existsSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { repo, release, asset, packVsix, assertEditorUpgrade } from "./pack-vsix";

function executable(path: string, script: string) {
  writeFileSync(path, `#!/bin/sh\nset -eu\n${script}\n`, { mode: 0o755 });
}

test("publisher smoke overrides an inherited VSIX before any public upload", () => {
  const work = mkdtempSync(join(tmpdir(), "floe-publish-smoke-test-"));
  try {
    const bin = join(work, "bin"); mkdirSync(bin);
    const source = join(work, "tagged");
    mkdirSync(join(source, "dist/release"), { recursive: true });
    const native = join(work, "native"); mkdirSync(native);
    writeFileSync(join(native, "floe"), "fixture compiler");
    execFileSync("tar", ["-czf", join(source, "dist/release/floe-linux-x64.tar.gz"), "-C", native, "floe"]);
    const archive = join(work, "source.tar.gz");
    execFileSync("tar", ["-czf", archive, "-C", work, "tagged"]);
    executable(join(bin, "gh"), `
if [ "$1" = api ]; then cat "$FIXTURE_SOURCE"; exit 0; fi
if [ "$1 $2" = 'release view' ]; then
  if [ "$5" = cowgoesmeow/privfloe ]; then printf 'false\\n'; exit 0; fi
  exit 1
fi
echo 'unexpected GitHub operation' >&2
exit 91`);
    executable(join(bin, "bun"), `
if [ "$1" = '-p' ]; then printf '%s\\n' "$FIXTURE_VERSION"; exit 0; fi
if [ "$1 $2" = 'run verify:vsix' ]; then
  if printenv FLOE_SMOKE_TASKS_ONLY >/dev/null; then exit 78; fi
  printf '%s\\n%s\\n%s\\n' "$PWD" "$VSIX" "$FLOE" > "$FIXTURE_RESULT"
  exit 37
fi
exit 0`);
    for (const command of ["mise", "xvfb-run", "curl"]) executable(join(bin, command), "exit 92");
    const result = join(work, "result");
    const inherited = join(work, "unrelated-same-version.vsix");
    const run = spawnSync("bash", [join(repo, "scripts/publish.sh")], {
      encoding: "utf8", timeout: 10000,
      env: { ...process.env, PATH: `${bin}:${process.env.PATH}`, VSIX: inherited, FLOE_SMOKE_TASKS_ONLY: "1",
        FIXTURE_VERSION: release, FIXTURE_SOURCE: archive, FIXTURE_RESULT: result },
    });
    expect(run.status).toBe(37);
    const [cwd, vsix, floe] = readFileSync(result, "utf8").trim().split("\n");
    expect(vsix).toBe(join(cwd, "dist/release", asset));
    expect(vsix).not.toBe(inherited);
    expect(floe).toBe(join(cwd, "../native/floe"));
  } finally { rmSync(work, { recursive: true, force: true }); }
});

test("upgrade smoke rejects equal/newer releases before starting VS Code", async () => {
  const work = mkdtempSync(join(tmpdir(), "floe-upgrade-smoke-test-"));
  try {
    const code = join(work, "code");
    const marker = join(work, "editor-invoked");
    executable(code, 'touch "$FIXTURE_EDITOR_MARKER"; exit 93');
    const floe = join(work, "floe");
    executable(floe, `printf 'floe %s\\n' '${release}'`);
    const candidate = join(work, asset);
    await packVsix(candidate);
    const parts = release.split(".");
    const newerRelease = `${parts[0]}.${Number(parts[1]) + 1}.0-privfloe.1`;
    const newer = join(work, "newer.vsix");
    await packVsix(newer, newerRelease);
    for (const [previous, previousRelease] of [[candidate, release], [newer, newerRelease]]) {
      const run = spawnSync(process.execPath, [join(repo, "scripts/verify-vsix.ts")], {
        encoding: "utf8", timeout: 10000,
        env: { ...process.env, VSCODE: code, FLOE: floe, VSIX: candidate,
          PREVIOUS_VSIX: previous, PREVIOUS_RELEASE: previousRelease, FIXTURE_EDITOR_MARKER: marker },
      });
      expect(run.status).not.toBe(0);
      expect(run.stderr).toContain("Previous extension version must be strictly lower");
      expect(existsSync(marker)).toBe(false);
    }
    const relabelled = join(work, "relabelled.vsix");
    const prior = "0.36.0-privfloe.2";
    await packVsix(relabelled, prior);
    for (const file of [relabelled, join(work, "missing.vsix")]) {
      const rejected = spawnSync(process.execPath, [join(repo, "scripts/verify-vsix.ts")], {
        encoding: "utf8", timeout: 10000,
        env: { ...process.env, VSCODE: code, FLOE: floe, VSIX: candidate,
          PREVIOUS_VSIX: file, PREVIOUS_RELEASE: prior, FIXTURE_EDITOR_MARKER: marker },
      });
      expect(rejected.status).not.toBe(0);
      expect(rejected.stderr).toMatch(file === relabelled ? /Unexpected control/ : /ENOENT/);
      expect(existsSync(marker)).toBe(false);
    }
    expect(() => assertEditorUpgrade("0.26.9-privfloe.999", "0.26.10-privfloe.1")).not.toThrow();
    expect(() => assertEditorUpgrade("0.25.0-privfloe.1", release)).not.toThrow();
  } finally { rmSync(work, { recursive: true, force: true }); }
});
