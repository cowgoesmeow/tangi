import assert from "node:assert/strict";
import { readFileSync, writeFileSync } from "node:fs";
import { runInNewContext } from "node:vm";
import ts from "typescript";
import { initSync, compile, version } from "../../.compiler/tangi_wasm.js";
import { digitsSchema, examples } from "./examples";
import api from "../../.compiler/api.json";

initSync({ module: readFileSync(new URL("../../.compiler/tangi_wasm_bg.wasm", import.meta.url)) });
const modules = new Set(api.map((entry) => entry.module));
assert.equal(examples.length, modules.size);
assert.equal(new Set(examples.map((example) => example.module)).size, modules.size);
assert.equal(new Set(api.map((entry) => `${entry.module}.${entry.name}`)).size, api.length);
const verified = [];
for (const example of examples) {
  assert.ok(modules.has(example.module));
  const compiled = compile(example.source);
  assert.ok(compiled.success, `${example.module}: ${JSON.stringify(compiled.diagnostics)}`);
  const typescript = compiled.output.replace(/^\/\/[#@]\s*sourceMappingURL=.*$/gm, "").trimEnd();
  const javascript = ts
    .transpileModule(typescript, {
      compilerOptions: {
        target: ts.ScriptTarget.ES2022,
        module: ts.ModuleKind.CommonJS,
        sourceMap: false,
        inlineSourceMap: false,
      },
    })
    .outputText.replace(/^\/\/[#@]\s*sourceMappingURL=.*$/gm, "")
    .trimEnd();
  const logs: string[] = [];
  const capture = (...values: unknown[]) =>
    logs.push(
      values
        .map((value) => (typeof value === "object" ? JSON.stringify(value) : String(value)))
        .join(" "),
    );
  const exports: Record<string, (fixture?: unknown) => unknown> = {};
  runInNewContext(
    javascript,
    {
      exports,
      console: { log: capture, debug: capture },
      Response,
      URL,
      URLSearchParams,
      AbortController,
      setTimeout,
      clearTimeout,
    },
    { timeout: 1000 },
  );
  const fixture =
    example.fixture === "response"
      ? new Response("A local response")
      : example.fixture === "record"
        ? { tea: 4, coffee: 6 }
        : example.fixture === "schema"
          ? digitsSchema()
          : undefined;
  const result = await exports.sample(fixture);
  assert.equal(String(result), example.expected, `${example.module} result`);
  if (example.module === "Debug") {
    assert.match(logs.join(""), /REDACTED/);
    assert.doesNotMatch(logs.join(""), /hidden-token/);
  }
  verified.push({ ...example, typescript, javascript, logs, compiler: version() });
}
writeFileSync(
  new URL("../../.compiler/examples.json", import.meta.url),
  JSON.stringify(verified, null, 2) + "\n",
);
console.log(
  `Tangi ${version()}: ${verified.length} fixed library examples compiled and executed; ${api.length} reference entries checked.`,
);
