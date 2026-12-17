// Networked, opt-in. Use a disposable destination so browser checks can follow.
import { strict as assert } from "node:assert";
import { existsSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";

const destination = process.argv[2];
if (!destination) throw new Error("usage: bun scripts/verify-react.ts <empty-directory>");
const root = resolve(destination);
mkdirSync(root, { recursive: true });
assert.deepEqual(readdirSync(root), []);

function run(cwd: string, ...cmd: string[]) {
  const result = Bun.spawnSync(cmd, { cwd, stdout: "inherit", stderr: "inherit" });
  assert.equal(result.exitCode, 0, cmd.join(" "));
}

for (const template of ["react", "tanstack"]) {
  const react = template === "react";
  const name = "existing-" + template;
  const existing = join(root, name);
  const fresh = join(root, "new " + template);
  mkdirSync(fresh);
  if (react) {
    run(fresh, "floe", "init", "--template", "react");
    run(root, "bun", "x", "create-vite@9.4.1", name, "--template", "react-ts", "--no-interactive", "--no-immediate");
  } else {
    run(root, "floe", "init", fresh, "--template", template);
    run(root, "bun", "x", "@tanstack/cli@0.72.16", "create", name, "--framework", "React", "--build-tool", "vite", "--package-manager", "bun", "--blank", "--no-install", "--no-git", "--no-intent", "--non-interactive");
  }
  run(existing, "bun", "install");
  run(existing, "floe", "add", template, "--dry-run");
  run(existing, "floe", "add", template);
  assert(!existsSync(join(existing, "floe.jsonc")), "add must preserve legacy runtime discovery");
  const config = readFileSync(join(fresh, "floe.jsonc"), "utf8");
  assert.match(config, /\/\//);
  assert(!existsSync(join(fresh, "floe.json")));
  assert.match(config, react ? /"runtime": "browser"/ : /"client": "browser"/);
  assert.match(config, /"types": \["react"\]/);
  if (!react) assert.match(config, /"server": "node"/);
  for (const app of [fresh, existing]) {
    run(app, "floe", "add", template);
    run(app, "floe", "fmt", "--check", "src");
    for (const script of ["floe:fmt", "floe:check", "floe:build", "build"]) run(app, "bun", "run", script);
    const check = ["bun", "x", "tsc", ...(react ? ["-b"] : ["--noEmit"])];
    run(app, ...check);
    const entry = join(app, react ? "src/App.tsx" : "src/routes/index.tsx");
    const source = readFileSync(entry, "utf8");
    try {
      writeFileSync(entry, source.replace('label="Floe count"', 'label={42}'));
      const invalid = Bun.spawnSync(check, { cwd: app });
      assert.notEqual(invalid.exitCode, 0);
      assert.match(invalid.stdout.toString() + invalid.stderr.toString(), /TS2322:.*number.*string/);
    } finally {
      writeFileSync(entry, source);
    }
    run(app, ...check);
    console.log("Verified", app);
  }
}
