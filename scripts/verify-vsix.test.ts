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
  const work = mkdtempSync(join(tmpdir(), "tangi-publish-smoke-test-"));
  try {
    const bin = join(work, "bin"); mkdirSync(bin);
    const source = join(work, "tagged");
    mkdirSync(join(source, "dist/release"), { recursive: true });
    const native = join(work, "native"); mkdirSync(native);
    writeFileSync(join(native, "tangi"), "fixture compiler");
    execFileSync("tar", ["-czf", join(source, "dist/release/tangi-linux-x64.tar.gz"), "-C", native, "tangi"]);
    const archive = join(work, "source.tar.gz");
    execFileSync("tar", ["-czf", archive, "-C", work, "tagged"]);
    executable(join(bin, "gh"), `
case "$1 $2" in
  'api repos/cowgoesmeow/tangi/git/ref/tags/v'*|'api repos/cowgoesmeow/tangi/commits/main') echo test-tag; exit 0;;
  'api repos/cowgoesmeow/tangi/tarball/test-tag') cat "$FIXTURE_SOURCE"; exit 0;;
  'release view') exit 1;;
esac
echo 'unexpected GitHub operation' >&2
exit 91`);
    executable(join(bin, "bun"), `
if [ "$1" = '-p' ]; then printf '%s\\n' "$FIXTURE_VERSION"; exit 0; fi
if [ "$1 $2" = 'run verify:vsix' ]; then
  if printenv TANGI_SMOKE_TASKS_ONLY >/dev/null; then exit 78; fi
  printf '%s\\n%s\\n%s\\n' "$PWD" "$VSIX" "$TANGI" > "$FIXTURE_RESULT"
  exit 37
fi
exit 0`);
    for (const command of ["mise", "xvfb-run", "curl"]) executable(join(bin, command), "exit 92");
    const result = join(work, "result");
    const inherited = join(work, "unrelated-same-version.vsix");
    const run = spawnSync("bash", [join(repo, "scripts/publish.sh"), join(repo, "CHANGELOG.md")], {
      encoding: "utf8", timeout: 10000,
      env: { ...process.env, PATH: `${bin}:${process.env.PATH}`, VSIX: inherited, TANGI_SMOKE_TASKS_ONLY: "1",
        FIXTURE_VERSION: release, FIXTURE_SOURCE: archive, FIXTURE_RESULT: result },
    });
    expect(run.status).toBe(37);
    const [cwd, vsix, tangi] = readFileSync(result, "utf8").trim().split("\n");
    expect(vsix).toBe(join(cwd, "dist/release", asset));
    expect(vsix).not.toBe(inherited);
    expect(tangi).toBe(join(cwd, "../native/tangi"));
  } finally { rmSync(work, { recursive: true, force: true }); }
});

test("upgrade smoke rejects equal/newer releases before starting VS Code", async () => {
  const work = mkdtempSync(join(tmpdir(), "tangi-upgrade-smoke-test-"));
  try {
    const code = join(work, "code");
    const marker = join(work, "editor-invoked");
    executable(code, 'touch "$FIXTURE_EDITOR_MARKER"; exit 93');
    const tangi = join(work, "tangi");
    executable(tangi, `printf 'tangi %s\\n' '${release}'`);
    const candidate = join(work, asset);
    await packVsix(candidate);
    const parts = release.split(".");
    const newerRelease = `${parts[0]}.${Number(parts[1]) + 1}.0`;
    const newer = join(work, "newer.vsix");
    await packVsix(newer, newerRelease);
    for (const [previous, previousRelease] of [[candidate, release], [newer, newerRelease]]) {
      const run = spawnSync(process.execPath, [join(repo, "scripts/verify-vsix.ts")], {
        encoding: "utf8", timeout: 10000,
        env: { ...process.env, VSCODE: code, TANGI: tangi, VSIX: candidate,
          PREVIOUS_VSIX: previous, PREVIOUS_RELEASE: previousRelease, FIXTURE_EDITOR_MARKER: marker },
      });
      expect(run.status).not.toBe(0);
      expect(run.stderr).toContain("Previous extension version must be strictly lower");
      expect(existsSync(marker)).toBe(false);
    }
    const relabelled = join(work, "relabelled.vsix");
    const prior = "0.38.0"; // Synthetic local control, not a published Tangi release.
    await packVsix(relabelled, prior);
    for (const file of [relabelled, join(work, "missing.vsix")]) {
      const rejected = spawnSync(process.execPath, [join(repo, "scripts/verify-vsix.ts")], {
        encoding: "utf8", timeout: 10000,
        env: { ...process.env, VSCODE: code, TANGI: tangi, VSIX: candidate,
          PREVIOUS_VSIX: file, PREVIOUS_VSIX_SHA256: "", PREVIOUS_RELEASE: prior, FIXTURE_EDITOR_MARKER: marker },
      });
      expect(rejected.status).not.toBe(0);
      expect(rejected.stderr).toContain("Set PREVIOUS_VSIX and PREVIOUS_VSIX_SHA256");
      expect(existsSync(marker)).toBe(false);
    }
    expect(() => assertEditorUpgrade("0.26.9", "0.26.10")).not.toThrow();
    expect(() => assertEditorUpgrade("0.25.0", release)).not.toThrow();
  } finally { rmSync(work, { recursive: true, force: true }); }
});
