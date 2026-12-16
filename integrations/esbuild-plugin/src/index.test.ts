import { describe, it, before, after } from "node:test";
import assert from "node:assert/strict";
import { build, context } from "esbuild";
import { mkdtempSync, mkdirSync, writeFileSync, rmSync, readFileSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import floe from "./index.ts";

describe("@floeorg/esbuild-plugin", () => {
  let projectDir: string;

  before(() => {
    projectDir = mkdtempSync(join(tmpdir(), "floe-esbuild-test-"));
    mkdirSync(join(projectDir, "src", "nested"), { recursive: true });
    writeFileSync(join(projectDir, "package.json"), `{"name":"test","type":"module"}`);
    writeFileSync(
      join(projectDir, "src", "app.ts"),
      `import { hello } from "./nested/helper";\nexport const out = hello("world");\n`,
    );
    writeFileSync(
      join(projectDir, "src", "nested", "helper.fl"),
      `export let hello(name: string) -> string = {\n    \`Hello, \${name}!\`\n}\n`,
    );
  });

  after(() => {
    rmSync(projectDir, { recursive: true, force: true });
  });

  it("resolves extensionless imports to .fl and bundles the compiled TS", async () => {
    const outfile = join(projectDir, "out.js");
    const result = await build({
      entryPoints: [join(projectDir, "src", "app.ts")],
      bundle: true,
      format: "esm",
      outfile,
      plugins: [floe()],
      absWorkingDir: projectDir,
      logLevel: "silent",
    });
    assert.equal(result.errors.length, 0);

    const bundle = readFileSync(outfile, "utf8");
    assert.match(bundle, /Hello, \$\{name\}/);
    assert.match(bundle, /hello\("world"\)/);
  });

  it("respects user-written .ts siblings over .fl", async () => {
    mkdirSync(join(projectDir, "src", "ts-wins"), { recursive: true });
    writeFileSync(
      join(projectDir, "src", "ts-wins", "shared.ts"),
      `export const kind = "ts";\n`,
    );
    writeFileSync(
      join(projectDir, "src", "ts-wins", "shared.fl"),
      `export let _kind: string = "fl"\n`,
    );
    writeFileSync(
      join(projectDir, "src", "entry.ts"),
      `import { kind } from "./ts-wins/shared";\nexport const out = kind;\n`,
    );

    const outfile = join(projectDir, "out2.js");
    await build({
      entryPoints: [join(projectDir, "src", "entry.ts")],
      bundle: true,
      format: "esm",
      outfile,
      plugins: [floe()],
      absWorkingDir: projectDir,
      logLevel: "silent",
    });

    const bundle = readFileSync(outfile, "utf8");
    assert.match(bundle, /kind = "ts"/);
    assert.doesNotMatch(bundle, /_kind = "fl"/);
  });

  it("uses compiler package resolutions, maps and fresh dependency results on rebuild", async () => {
    const library = join(projectDir, "library");
    mkdirSync(library, { recursive: true });
    mkdirSync(join(projectDir, "node_modules", "@fixture"), { recursive: true });
    symlinkSync(library, join(projectDir, "node_modules", "@fixture", "library"), "dir");
    writeFileSync(join(library, "package.json"), JSON.stringify({
      name: "@fixture/library", type: "module",
      exports: { ".": { floe: "./index.fl", import: "./index.js" } },
    }));
    const dependency = join(library, "index.fl");
    writeFileSync(dependency, "export let value() -> number = { 41 }\n");
    writeFileSync(join(library, "index.js"), "export const value = () => 999;\n");
    const source = join(projectDir, "src", "mapped.fl");
    writeFileSync(source, 'import { value } from "@fixture/library"\nexport let answer() -> number = { value() + 1 }\n');
    const entry = join(projectDir, "src", "mapped.ts");
    writeFileSync(entry, 'export { answer } from "./mapped.fl"; export { answer as again } from "./mapped";\n');
    const compiler = floe();
    const session = await context({
      entryPoints: [entry], bundle: true, format: "esm", write: false,
      sourcemap: "external", outfile: join(projectDir, "mapped.js"),
      plugins: [compiler], logLevel: "silent",
    });
    try {
      async function evaluate(expected: number) {
        const result = await session.rebuild();
        const code = result.outputFiles!.find(file => file.path.endsWith(".js"))!.text;
        // The bundle is generated at runtime, so it cannot be statically imported.
        const module = await import("data:text/javascript;base64," + Buffer.from(code).toString("base64"));
        assert.equal(module.answer(), expected);
        assert.equal(module.again(), expected);
        const map = JSON.parse(result.outputFiles!.find(file => file.path.endsWith(".map"))!.text);
        assert.ok(map.sources.some((source: string) => source.endsWith("mapped.fl")));
        assert.ok(map.sourcesContent.includes(readFileSync(source, "utf8")));
      }
      await evaluate(42);
      writeFileSync(dependency, "export let value() -> number = { 43 }\n");
      await evaluate(44);
      writeFileSync(source, "export let answer( -> = {\n");
      await assert.rejects(session.rebuild(), /mapped\.fl/);
      writeFileSync(source, "export let answer() -> number = { 45 }\n");
      await evaluate(45);
    } finally {
      await session.dispose();
    }
  });

});
