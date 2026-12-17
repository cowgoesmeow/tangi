// Run the generated integrations outside the checkout, with a package-local CLI.
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const repo = resolve(import.meta.dir, "..");
const cli = resolve(process.env.FLOE ?? "target/ci/floe");
const bun = process.execPath;
const root = mkdtempSync(join(tmpdir(), "floe tools "));
const app = join(root, "library");
const bin = join(app, "node_modules/.bin");
const options = { cwd: app, encoding: "utf8", timeout: 30000,
  env: { ...process.env, PATH: bin + ":" + process.env.PATH } } as const;
const write = (file: string, text: string) => writeFileSync(join(app, file), text);
const run = (...args: string[]) => execFileSync(bun, args, options).trim();
const floe = (...args: string[]) => execFileSync(cli, args, options).trim();
const read = (file: string) => readFileSync(join(app, file), "utf8");
const tools = ["bun", "bun-build", "esbuild", "tsdown", "bunup", "vite"];
const commands = {
  bun: ["floe/bun-build.ts"],
  esbuild: ["floe/esbuild-build.ts"],
  tsdown: ["run", "tsdown"],
  bunup: ["run", "bunup"],
  vite: ["run", "vite", "build"],
};
try {
  execFileSync(cli, ["init", "library", "--template", "library"], { cwd: root });
  mkdirSync(bin, { recursive: true });
  for (const pkg of ["vite", "esbuild", "tsdown", "bunup", "rolldown"]) {
    symlinkSync(join(repo, "node_modules", pkg), join(app, "node_modules", pkg));
    symlinkSync(join(repo, "node_modules/.bin", pkg), join(bin, pkg));
  }
  // Count real module compiles so aliases cannot quietly double the work.
  const log = join(root, "calls");
  writeFileSync(join(bin, "floe"), `#!/bin/sh
printf '%s\\n' "$*" >> "$FLOE_LOG"
tee -a "$FLOE_LOG" | "$FLOE_BIN" "$@"
`, { mode: 0o755 });
  Object.assign(options.env, { FLOE_LOG: log, FLOE_BIN: cli });
  write("src/index.fl", 'import { inc } from "./dep"\nexport let answer() -> number = { inc(41) }\n');
  write("src/dep.fl", 'export let inc(n: number) -> number = { n + 1 }\nexport let unused() -> string = { "TREE_SHAKE_ME" }\n');
  write("vite.config.ts", `import {defineConfig} from 'vite'
export default defineConfig({build:{sourcemap:true,outDir:'dist/vite',lib:{entry:'src/index.fl',formats:['es'],fileName:()=> 'index.js'}}})`);
  floe("add", ...tools, "--dry-run");
  floe("add", ...tools);
  assert.match(floe("add", ...tools), /already configured/);
  const runtime = ["--preload", "./floe/preload.ts", "-e", 'import {answer} from "./src/index.fl"; console.log(answer())'];
  assert.equal(run(...runtime), "42");
  for (const [tool, args] of Object.entries(commands)) {
    writeFileSync(log, "");
    run(...args);
    const dir = "dist/" + tool;
    const files = readdirSync(join(app, dir));
    const js = dir + "/" + files.find(file => /\.m?js$/.test(file));
    assert.doesNotMatch(read(js), /TREE_SHAKE_ME|@floeorg|--module-json|node:child_process/);
    const map = JSON.parse(read(js + ".map"));
    assert(map.sources.some((source: string) => source.endsWith("dep.fl")), tool);
    assert.equal(run("-e", `import {answer} from "./${js}"; console.log(answer())`), "42", tool);
    const [session, ...requests] = readFileSync(log, "utf8").trim().split("\n");
    assert.match(session, /--module-session/, tool);
    assert.deepEqual(requests.map(line => JSON.parse(line)).sort(),
      ["dep.fl", "index.fl"].map(file => join(app, "src", file)), tool);
    console.log("PASS", tool, "runtime, map, dependency, tree shaking, one compile/module");
  }
  for (const tool of ["tsdown", "bunup"]) {
    const child = Bun.spawn([join(bin, tool), "--watch"], {
      cwd: app, env: options.env, stdout: "pipe", stderr: "inherit",
    });
    const timer = setTimeout(() => child.kill(), 15000);
    try {
      let output = "";
      let changed = false;
      for await (const chunk of child.stdout) {
        output += new TextDecoder().decode(chunk);
        if (!changed && /Watching for file changes|Rebuilt in/.test(output)) {
          changed = true;
          output = "";
          write("src/dep.fl", "export let inc(n: number) -> number = { n + 4 }\n");
        } else if (changed && /Rebuild completed|Rebuilt in/.test(output)) break;
      }
      assert(changed && /Rebuild completed|Rebuilt in/.test(output), tool + " watch: " + output);
      const dir = "dist/" + tool;
      const file = readdirSync(join(app, dir)).find(name => /\.m?js$/.test(name));
      assert.equal(run("-e", `import {answer} from "./${dir}/${file}"; console.log(answer())`), "45", tool);
      console.log("PASS", tool, "watch dependency rebuild");
    } finally {
      clearTimeout(timer);
      child.kill();
      await child.exited;
      write("src/dep.fl", "export let inc(n: number) -> number = { n + 1 }\n");
    }
  }
  write("src/dep.fl", "export let inc(n: number) -> number = { n + 2 }\n");
  assert.equal(run(...runtime), "43");
  // Publish using Floe's typed ESM graph, not a second compilation inside a bundler.
  floe("build", "src", "--emit", "js", "--out-dir", "release");
  writeFileSync(log, "");
  run("floe/esbuild-build.ts", "release/index.js");
  assert.equal(readFileSync(log, "utf8"), "", "prebuilt JS must not invoke Floe");
  mkdirSync(join(app,"release/bundle"));
  write("release/bundle/index.js",read("dist/esbuild/index.js"));
  write("release/bundle/index.js.map",read("dist/esbuild/index.js.map"));
  write("release/package.json", JSON.stringify({name:"@fixture/math",version:"1.0.0",type:"module",
    files:["*.js","*.js.map","*.d.ts","bundle"],exports:{".":{types:"./index.d.ts",import:"./bundle/index.js"}}}));
  const pack = join(root, "math.tgz");
  execFileSync(bun, ["pm", "pack", "--filename", pack], {...options, cwd:join(app,"release")});
  writeFileSync(join(root, "package.json"), JSON.stringify({type:"module",dependencies:{"@fixture/math":"file:"+pack}}));
  execFileSync(bun,["install","--ignore-scripts"],{...options,cwd:root});
  assert(!readdirSync(join(root, "node_modules/@fixture/math")).includes(".floe-manifest.json"));
  writeFileSync(join(root,"consumer.ts"), `import {answer} from "@fixture/math";
const n: number = answer();
// @ts-expect-error exported results must not widen to any
const bad: string = answer();
console.log(n);`);
  execFileSync(bun,[join(repo,"node_modules/typescript/bin/tsc"),"--strict","--noEmit","--module","nodenext","consumer.ts"],{...options,cwd:root});
  assert.equal(execFileSync(bun,["consumer.ts"],{...options,cwd:root}).trim(),"43");
  write("src/index.fl", "export let broken() -> number = { \"wrong\" }\n");
  for (const args of [runtime, ...Object.values(commands)]) {
    const result = spawnSync(bun, args, options);
    assert.notEqual(result.status, 0, args.join(" "));
    assert.match(result.stderr + result.stdout, /E001/, args.join(" "));
  }
  console.log("PASS Bun preload, diagnostics and installed typed library");
} finally { rmSync(root, {recursive:true,force:true}); }
