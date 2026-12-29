// Networked, opt-in. Use a disposable destination so browser checks can follow.
import { strict as assert } from "node:assert";
import { existsSync, mkdirSync, readFileSync, readdirSync, unlinkSync, writeFileSync } from "node:fs";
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
    run(fresh, "tangi", "init", "--template", "react");
    run(root, "bun", "x", "create-vite@9.4.1", name, "--template", "react-ts", "--no-interactive", "--no-immediate");
  } else {
    run(root, "tangi", "init", fresh, "--template", template);
    run(root, "bun", "x", "@tanstack/cli@0.72.16", "create", name, "--framework", "React", "--build-tool", "vite", "--package-manager", "bun", "--blank", "--no-install", "--no-git", "--no-intent", "--non-interactive");
  }
  run(existing, "bun", "install");
  run(existing, "tangi", "add", template, "--dry-run");
  run(existing, "tangi", "add", template);
  assert(!existsSync(join(existing, "tangi.jsonc")), "add must preserve legacy runtime discovery");
  const config = readFileSync(join(fresh, "tangi.jsonc"), "utf8");
  assert.match(config, /\/\//);
  assert(!existsSync(join(fresh, "tangi.json")));
  assert.match(config, react ? /"runtime": "browser"/ : /"client": "browser"/);
  assert.match(config, /"types": \["react"\]/);
  if (!react) assert.match(config, /"server": "node"/);
  for (const app of [fresh, existing]) {
    run(app, "tangi", "add", template);
    run(app, "tangi", "fmt", "--check", "src");
    for (const script of ["tangi:fmt", "tangi:check", "tangi:build", "build"]) run(app, "bun", "run", script);
    const check = ["bun", "x", "tsc", ...(react ? ["-b"] : ["--noEmit"])];
    run(app, ...check);
    const entry = join(app, react ? "src/App.tsx" : "src/routes/index.tsx");
    const source = readFileSync(entry, "utf8");
    try {
      writeFileSync(entry, source.replace('title="Publish with Tangi"', 'title={42}'));
      const invalid = Bun.spawnSync(check, { cwd: app });
      assert.notEqual(invalid.exitCode, 0);
      assert.match(invalid.stdout.toString() + invalid.stderr.toString(), /TS2322:.*number.*string/);
    } finally {
      writeFileSync(entry, source);
    }
    run(app, ...check);
    // Execute emitted domain code as a real typed consumer, without browser globals.
    // Configured web projects do not admit Bun as a compilation target.
    // Execute their actual build; legacy apps also exercise preload resolution.
    if (app === existing) run(app, "tangi", "add", "bun");
    const probe = join(app, "verify-domain.ts");
    try {
      writeFileSync(probe, `
import { strict as assert } from "node:assert";
import { initialReview, transition, statusLabel, canSubmit, canApprove, pendingTitles, submitAction, approveAction, resetAction } from "${app === existing ? "./src/review.tg" : "./.tangi/src/review.ts"}";
  const Submit = submitAction(), Approve = approveAction(), Reset = resetAction();
  let state = initialReview();
  assert.equal(statusLabel(state), "Draft");
  assert.equal(canSubmit(state), true);
  assert.equal(canApprove(state), false);
  assert.equal(statusLabel(transition(state, Approve)), "Draft");
  state = transition(state, Submit);
  assert.equal(statusLabel(state), "In review");
  assert.equal(canSubmit(state), false);
  assert.equal(canApprove(state), true);
  assert.equal(statusLabel(transition(state, Submit)), "In review");
  state = transition(state, Approve);
  assert.equal(statusLabel(state), "Published");
  assert.equal(canSubmit(state), false);
  assert.equal(canApprove(state), false);
  assert.equal(statusLabel(transition(state, Submit)), "Published");
  assert.equal(statusLabel(transition(state, Approve)), "Published");
  assert.equal(statusLabel(transition(state, Reset)), "Draft");
  assert.equal(statusLabel(transition(transition(initialReview(), Submit), Reset)), "Draft");
  const items = [{ title: "First", complete: false }, { title: "Done", complete: true }, { title: "Last", complete: false }];
  assert.deepEqual(pendingTitles(items), ["First", "Last"]);
  assert.deepEqual(pendingTitles([]), []);
  assert.deepEqual(items, [{ title: "First", complete: false }, { title: "Done", complete: true }, { title: "Last", complete: false }]);
`);
      if (app === existing) run(app, "bun", "--preload", "./tangi/preload.ts", probe);
      else run(app, "bun", probe);
    } finally {
      unlinkSync(probe);
    }
    console.log("Verified", app);
  }
}
