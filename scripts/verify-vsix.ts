import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, mkdirSync, writeFileSync, readFileSync, rmSync, existsSync, copyFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { resolve, join } from "node:path";
import { repo, release, asset, editorVersion, assertEditorUpgrade, verifyVsix } from "./pack-vsix";
import { createHash } from "node:crypto";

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
const artifact = resolve(process.env.VSIX ?? join(repo, "dist/vsix", asset));
verifyVsix(artifact);
let profile = "fresh";
const run = (args: string[], env = process.env) => execFileSync("xvfb-run", ["-a", code, "--no-sandbox", "--disable-gpu", "--disable-workspace-trust", "--skip-welcome", "--skip-release-notes", "--user-data-dir", join(work, profile, "profile"), "--extensions-dir", join(work, profile, "extensions"), ...args], { encoding: "utf8", timeout: 90000, env });
try {
  mkdirSync(join(work, "driver"));
  mkdirSync(join(work, "project"));
  writeFileSync(join(work, "driver/package.json"), JSON.stringify({ name: "floe-smoke-driver", publisher: "local", version: "1.0.0", engines: { vscode: "^1.85.0" } }));
  copyFileSync(join(repo, "scripts/vsix-smoke.cjs"), join(work, "driver/smoke.cjs"));
  const stages = [{ profile: "fresh", file: artifact, version: release, compiler: floe }];
  if (!process.env.FLOE_SMOKE_TASKS_ONLY) {
    const version = "0.36.0-privfloe.2";
    assertEditorUpgrade(process.env.PREVIOUS_RELEASE ?? version, release);
    assert.equal(process.env.PREVIOUS_RELEASE ?? version, version, "Unexpected control release");
    const published = (name: string, hash: string, override?: string) => {
      const path = override ? resolve(override) : join(work, name);
      if (!override) execFileSync("curl", ["-fsSL", "--retry", "2", "-o", path,
        "https://github.com/cowgoesmeow/floe-releases/releases/download/v" + version + "/" + name]);
      assert.equal(createHash("sha256").update(readFileSync(path)).digest("hex"), hash, "Unexpected control: " + name);
      return path;
    };
    const file = published("floe-vscode-" + version + ".vsix", "70e1ed0ea0dcf27b7fe92366f5b64a1c7c19e76be487a36c7f5fe1243984ea99", process.env.PREVIOUS_VSIX);
    verifyVsix(file, version);
    if (!process.env.PREVIOUS_FLOE) {
      const archive = published("floe-linux-x64.tar.gz", "ed1e22b4884b2c9718bd3390573da247b012de8a20fcd6bbea39541a6c44ba08");
      execFileSync("tar", ["-xzf", archive, "-C", work, "floe"]);
    }
    const compiler = published("floe", "44472d4d4871a705e088deedaa965d5e24645ba7beffc48500801073461dcba1", process.env.PREVIOUS_FLOE ?? join(work, "floe"));
    const control = { profile: "upgrade", file, version, compiler };
    stages.push(control, { ...stages[0], profile: "upgrade" }, control);
    for (const key of Object.keys(process.env)) if (key.startsWith("MISE_")) delete process.env[key];
    for (const name of ["DATA", "CACHE", "CONFIG", "STATE"]) process.env["MISE_" + name + "_DIR"] = join(work, name);
    process.env.FLOE_PIN_LOG = join(work, "pinned.log");
    writeFileSync(process.env.FLOE_PIN_LOG, "");
    for (const stage of [control, stages[0]]) {
      const dir = join(work, stage.version);
      mkdirSync(join(dir, "bin"), { recursive: true });
      writeFileSync(join(dir, "bin/floe"), `#!/bin/sh
printf '%s %s %s\\n' '${stage.version}' "$1" "$PWD" >> "$FLOE_PIN_LOG"
exec "${stage.compiler}" "$@"
`, { mode: 0o755 });
      execFileSync("mise", ["link", "github:cowgoesmeow/floe-releases@" + stage.version, dir], {cwd: work});
    }
  }
  const bin = join(work, "bin");
  mkdirSync(bin);
  const started = join(work, "started");
  writeFileSync(join(bin, "floe"), `#!/bin/sh
if [ "$1" = lsp ]; then "$FLOE_TEST_CLI" --version >> "$FLOE_TEST_STARTED"; fi
if [ "$1" = check ] && [ -f .hold ]; then
  "$FLOE_TEST_CLI" "$@"
  status=$?
  touch .finished
  for n in $(seq 1 200); do [ -f .hold ] || exit "$status"; sleep 0.05; done
  exit 70
fi
exec "$FLOE_TEST_CLI" "$@"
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
    writeFileSync(join(work, "project/main.fl"), 'fn greeting( name:string):string{ name }\nconst broken: number = "wrong"\ngre\n');
    const result = join(work, "result.json");
    rmSync(result, { force: true });
    const output = run([join(work, "project"), "--wait", "--verbose", "--extensionDevelopmentPath", join(work, "driver"), "--extensionTestsPath", join(work, "driver/smoke.cjs")], { ...process.env, PATH: `${bin}:${process.env.PATH}`, FLOE_TEST_CLI: compiler, FLOE_SMOKE_CANDIDATE: version === release && stages.length > 1 ? JSON.stringify([stages[1].version, release]) : "", FLOE_TEST_STARTED: started, FLOE_SMOKE_MODULES: resolve(code, "../../resources/app/node_modules"), FLOE_SMOKE_PROJECT: join(work, "project"), FLOE_SMOKE_RESULT: result, FLOE_SMOKE_VERSION: editorVersion(version) });
    if (!existsSync(result)) {
      console.error(output);
      if (process.env.FLOE_PIN_LOG) console.error(readFileSync(process.env.FLOE_PIN_LOG, 'utf8'));
      console.error("Failed editor stage:", profile, version);
    }
    assert(existsSync(result), "Editor smoke did not complete");
    if (!process.env.FLOE_SMOKE_TASKS_ONLY) assert.deepEqual([...new Set(readFileSync(started, "utf8").trim().split("\n"))], ["floe " + version]);
    console.log(readFileSync(result, "utf8"));
  }
  console.log(run(["--list-extensions", "--show-versions"]));
  console.log(process.env.FLOE_SMOKE_TASKS_ONLY ? "Packaged VSIX task smoke passed" :
    "Packaged VSIX clean-profile, upgrade and rollback passed");
} finally { rmSync(work, { recursive: true, force: true }); }
