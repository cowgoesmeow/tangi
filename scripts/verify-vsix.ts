import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, mkdirSync, writeFileSync, readFileSync, rmSync, existsSync, copyFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { resolve, join } from "node:path";
import { repo, release, asset, editorVersion, assertEditorUpgrade, packVsix, verifyVsix } from "./pack-vsix";

const work = mkdtempSync(join(tmpdir(), "floe-editor-"));
const code = resolve(process.env.VSCODE ?? join(repo, "dist/vscode-runtime/VSCode-linux-x64/bin/code"));
const floe = resolve(process.env.FLOE ?? join(repo, "target/vsix/ci/floe"));
if (!existsSync(code) && !process.env.VSCODE) {
  const runtime = join(repo, "dist/vscode-runtime");
  mkdirSync(runtime, { recursive: true });
  execFileSync("curl", ["-fL", "--retry", "2", "https://update.code.visualstudio.com/1.110.0/linux-x64/stable", "-o", join(runtime, "code.tar.gz")], { stdio: "inherit", timeout: 120000 });
  execFileSync("tar", ["-xzf", join(runtime, "code.tar.gz"), "-C", runtime]);
}
assert(existsSync(code), "Set VSCODE to a disposable VS Code CLI (see editor guide)");
assert(existsSync(floe), "Set FLOE to the matching built CLI");
assert.equal(execFileSync(floe, ["--version"], { encoding: "utf8" }).trim(), `floe ${release}`);
const artifact = resolve(process.env.VSIX ?? join(repo, "dist/release", asset));
verifyVsix(artifact);
const run = (args: string[], env = process.env) => execFileSync("xvfb-run", ["-a", code, "--no-sandbox", "--disable-gpu", "--disable-workspace-trust", "--skip-welcome", "--skip-release-notes", "--user-data-dir", join(work, "profile"), "--extensions-dir", join(work, "extensions"), ...args], { encoding: "utf8", timeout: 90000, env });
try {
  mkdirSync(join(work, "driver"));
  mkdirSync(join(work, "project"));
  mkdirSync(join(work, "profile/User"), { recursive: true });
  writeFileSync(join(work, "driver/package.json"), JSON.stringify({ name: "floe-smoke-driver", publisher: "local", version: "1.0.0", engines: { vscode: "^1.85.0" } }));
  copyFileSync(join(repo, "scripts/vsix-smoke.cjs"), join(work, "driver/smoke.cjs"));
  const match = /^(\d+)\.(\d+)\.(\d+)-privfloe\.(\d+)$/.exec(release)!;
  // Exercise an actual lower installed version before upgrading the same profile.
  const old = `${match[1]}.${Number(match[2]) - 1}.${match[3]}-privfloe.${match[4]}`;
  const previous = process.env.PREVIOUS_VSIX ?? join(work, "previous.vsix");
  const previousRelease = process.env.PREVIOUS_RELEASE ?? old;
  assertEditorUpgrade(previousRelease, release);
  if (!process.env.PREVIOUS_VSIX) await packVsix(previous, old);
  verifyVsix(previous, previousRelease);
  for (const [file, version] of [[previous, previousRelease], [artifact, release]]) {
    writeFileSync(join(work, "profile/User/settings.json"), JSON.stringify({ ...(version === release ? { "floe.serverPath": floe } : {}), "extensions.autoUpdate": false, "extensions.autoCheckUpdates": false, "update.mode": "none", "telemetry.telemetryLevel": "off", "security.workspace.trust.enabled": false }));
    run(["--install-extension", file, "--force"]);
    writeFileSync(join(work, "project/main.fl"), 'fn greeting( name:string):string{ name }\nconst broken: number = "wrong"\ngre\n');
    const result = join(work, "result.json");
    rmSync(result, { force: true });
    const output = run([join(work, "project"), "--wait", "--verbose", "--extensionDevelopmentPath", join(work, "driver"), "--extensionTestsPath", join(work, "driver/smoke.cjs")], { ...process.env, PATH: `${resolve(floe, "..")}:${process.env.PATH}`, FLOE_SMOKE_MODULES: resolve(code, "../../resources/app/node_modules"), FLOE_SMOKE_PROJECT: join(work, "project"), FLOE_SMOKE_RESULT: result, FLOE_SMOKE_VERSION: editorVersion(version) });
    if (!existsSync(result)) console.error(output);
    assert(existsSync(result), "Editor smoke did not complete");
    console.log(readFileSync(result, "utf8"));
  }
  console.log(run(["--list-extensions", "--show-versions"]));
  console.log("Packaged VSIX clean-profile smoke and same-profile upgrade passed");
} finally { rmSync(work, { recursive: true, force: true }); }
