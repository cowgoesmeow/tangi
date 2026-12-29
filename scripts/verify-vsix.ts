import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, mkdirSync, writeFileSync, readFileSync, rmSync, existsSync, copyFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { resolve, join } from "node:path";
import { repo, release, asset, editorVersion, assertEditorUpgrade, verifyVsix } from "./pack-vsix";
import { createHash } from "node:crypto";

const work = mkdtempSync(join(tmpdir(), "tangi-editor-"));
const code = resolve(process.env.VSCODE ?? join(repo, "dist/vscode-runtime/VSCode-linux-x64/bin/code"));
const tangi = resolve(process.env.TANGI ?? join(repo, "target/vsix/ci/tangi"));
if (!existsSync(code) && !process.env.VSCODE) {
  const runtime = join(repo, "dist/vscode-runtime");
  mkdirSync(runtime, { recursive: true });
  execFileSync("curl", ["-fL", "--retry", "2", "https://update.code.visualstudio.com/1.110.0/linux-x64/stable", "-o", join(runtime, "code.tar.gz")], { stdio: "inherit", timeout: 120000 });
  execFileSync("tar", ["-xzf", join(runtime, "code.tar.gz"), "-C", runtime]);
}
assert(existsSync(code), "Set VSCODE to a disposable VS Code CLI (see editor guide)");
assert(existsSync(tangi), "Set TANGI to the matching built CLI");
assert.equal(execFileSync(tangi, ["--version"], { encoding: "utf8" }).trim(), `tangi ${release}`);
const artifact = resolve(process.env.VSIX ?? join(repo, "dist/vsix", asset));
verifyVsix(artifact);
let profile = "fresh";
const run = (args: string[], env = process.env) => execFileSync("xvfb-run", ["-a", code, "--no-sandbox", "--disable-gpu", ...(profile === "restricted" ? [] : ["--disable-workspace-trust"]), "--skip-welcome", "--skip-release-notes", "--user-data-dir", join(work, profile, "profile"), "--extensions-dir", join(work, profile, "extensions"), ...args], { encoding: "utf8", timeout: 90000, env });
try {
  mkdirSync(join(work, "driver"));
  mkdirSync(join(work, "project"));
  writeFileSync(join(work, "driver/package.json"), JSON.stringify({ name: "tangi-smoke-driver", publisher: "local", version: "1.0.0", engines: { vscode: "^1.85.0" } }));
  copyFileSync(join(repo, "scripts/vsix-smoke.cjs"), join(work, "driver/smoke.cjs"));
  const stages = [{ profile: "fresh", file: artifact, version: release, compiler: tangi }];
  const previous = process.env.PREVIOUS_RELEASE;
  if (!process.env.TANGI_SMOKE_TASKS_ONLY && previous) {
    const version = previous;
    assertEditorUpgrade(version, release);
    // The first Tangi release has no same-identity predecessor. Future upgrade
    // checks use explicit, independently pinned local controls, never a guessed release.
    const controlFile = (name: string, path: string | undefined, hash: string | undefined) => {
      assert(path && hash && /^[a-f0-9]{64}$/.test(hash),
        `Set ${name} and ${name}_SHA256 for an authenticated local upgrade control`);
      const file = resolve(path);
      assert.equal(createHash("sha256").update(readFileSync(file)).digest("hex"), hash,
        "Unexpected control: " + name);
      return file;
    };
    const file = controlFile("PREVIOUS_VSIX", process.env.PREVIOUS_VSIX, process.env.PREVIOUS_VSIX_SHA256);
    verifyVsix(file, version);
    const compiler = controlFile("PREVIOUS_TANGI", process.env.PREVIOUS_TANGI, process.env.PREVIOUS_TANGI_SHA256);
    assert.equal(execFileSync(compiler, ["--version"], { encoding: "utf8" }).trim(), `tangi ${version}`);
    const control = { profile: "upgrade", file, version, compiler };
    stages.push(control, { ...stages[0], profile: "upgrade" }, control);
    for (const key of Object.keys(process.env)) if (key.startsWith("MISE_")) delete process.env[key];
    for (const name of ["DATA", "CACHE", "CONFIG", "STATE"]) process.env["MISE_" + name + "_DIR"] = join(work, name);
    process.env.TANGI_PIN_LOG = join(work, "pinned.log");
    writeFileSync(process.env.TANGI_PIN_LOG, "");
    for (const stage of [control, stages[0]]) {
      const dir = join(work, stage.version);
      mkdirSync(join(dir, "bin"), { recursive: true });
      writeFileSync(join(dir, "bin/tangi"), `#!/bin/sh
printf '%s %s %s\\n' '${stage.version}' "$1" "$PWD" >> "$TANGI_PIN_LOG"
exec "${stage.compiler}" "$@"
`, { mode: 0o755 });
      execFileSync("mise", ["link", "github:cowgoesmeow/tangi@" + stage.version, dir], {cwd: work});
    }
  }
  if (!process.env.TANGI_SMOKE_TASKS_ONLY) {
    profile = "restricted";
    mkdirSync(join(work, profile, "profile/User"), { recursive: true });
    writeFileSync(join(work, profile, "profile/User/settings.json"), JSON.stringify({ "security.workspace.trust.emptyWindow": false, "security.workspace.trust.untrustedFiles": "open", "extensions.autoUpdate": false, "update.mode": "none" }));
    copyFileSync(join(repo, "scripts/vsix-restricted.cjs"), join(work, "driver/restricted.cjs"));
    const single = join(work, "project/isolated.tg"), result = join(work, "restricted.result");
    writeFileSync(single, 'export fn greeting( name:string):string{ name }\nconst broken: number = "wrong"\n');
    run(["--install-extension", artifact]);
    const output = run([single, "--wait", "--verbose", "--extensionDevelopmentPath", join(work, "driver"), "--extensionTestsPath", join(work, "driver/restricted.cjs")], { ...process.env, PATH: "/usr/bin:/bin", TANGI_SINGLE: single, TANGI_RESULT: result });
    if (!existsSync(result)) console.error(output);
    console.log(readFileSync(result, "utf8"));
  }
  const bin = join(work, "bin");
  mkdirSync(bin);
  const started = join(work, "started");
  writeFileSync(join(bin, "tangi"), `#!/bin/sh
if [ "$1" = lsp ]; then "$TANGI_TEST_CLI" --version >> "$TANGI_TEST_STARTED"; fi
if [ "$1" = check ] && [ -f .hold ]; then
  "$TANGI_TEST_CLI" "$@"
  status=$?
  touch .finished
  for n in $(seq 1 200); do [ -f .hold ] || exit "$status"; sleep 0.05; done
  exit 70
fi
exec "$TANGI_TEST_CLI" "$@"
`, { mode: 0o755 });
  for (const stage of stages) {
    const { file, version, compiler } = stage;
    profile = stage.profile;
    mkdirSync(join(work, profile, "profile/User"), { recursive: true });
    rmSync(started, { force: true });
    writeFileSync(join(work, profile, "profile/User/settings.json"), JSON.stringify({ "extensions.autoUpdate": false, "extensions.autoCheckUpdates": false, "update.mode": "none", "telemetry.telemetryLevel": "off", "security.workspace.trust.enabled": false }));
    run(["--install-extension", file, "--force"]);
    rmSync(join(work, "project"), { recursive: true, force: true });
    mkdirSync(join(work, "project"));
    writeFileSync(join(work, "project/main.tg"), 'fn greeting( name:string):string{ name }\nconst broken: number = "wrong"\ngre\n');
    const result = join(work, "result.json");
    rmSync(result, { force: true });
    const output = run([join(work, "project"), "--wait", "--verbose", "--extensionDevelopmentPath", join(work, "driver"), "--extensionTestsPath", join(work, "driver/smoke.cjs")], { ...process.env, PATH: `${bin}:${process.env.PATH}`, TANGI_TEST_CLI: compiler, TANGI_SMOKE_CANDIDATE: version === release ? "1" : "", TANGI_SMOKE_PINS: version === release && stages.length > 1 ? JSON.stringify([stages[1].version, release]) : "", TANGI_TEST_STARTED: started, TANGI_SMOKE_MODULES: resolve(code, "../../resources/app/node_modules"), TANGI_SMOKE_PROJECT: join(work, "project"), TANGI_SMOKE_RESULT: result, TANGI_SMOKE_VERSION: editorVersion(version) });
    if (!existsSync(result)) {
      console.error(output);
      if (process.env.TANGI_PIN_LOG) console.error(readFileSync(process.env.TANGI_PIN_LOG, 'utf8'));
      console.error("Failed editor stage:", profile, version);
    }
    assert(existsSync(result), "Editor smoke did not complete");
    if (!process.env.TANGI_SMOKE_TASKS_ONLY) assert.deepEqual([...new Set(readFileSync(started, "utf8").trim().split("\n"))], ["tangi " + version]);
    console.log(readFileSync(result, "utf8"));
  }
  console.log(run(["--list-extensions", "--show-versions"]));
  console.log(process.env.TANGI_SMOKE_TASKS_ONLY ? "Packaged VSIX task smoke passed" :
    previous ? "Packaged VSIX clean-profile, upgrade and rollback passed" : "Packaged VSIX clean-profile passed");
} finally { rmSync(work, { recursive: true, force: true }); }
