import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { demos } from "../src/demos";
import { version } from "../package.json";

// The docs workspace can be older than the release it documents.
const cwd = resolve(process.env.FLOE_ROOT ?? "..");
const metadata = JSON.parse(
  execFileSync("cargo", ["metadata", "--locked", "--no-deps", "--format-version", "1"], {
    cwd,
    encoding: "utf8",
  }),
);
const compiler = metadata.packages.find((p: { name: string }) => p.name === "floe-wasm");
assert.equal(compiler?.version, version, `Set FLOE_ROOT to the Floe ${version} source checkout`);
const target = "wasm32-unknown-unknown";
execFileSync("cargo", ["build", "--locked", "--release", "--target", target, "-p", "floe-wasm"], {
  cwd,
  stdio: "inherit",
});
const wasm = resolve(metadata.target_directory, target, "release/floe_wasm.wasm");
execFileSync(
  process.env.WASM_BINDGEN ?? "wasm-bindgen",
  ["--target", "web", "--out-dir", ".compiler", wasm],
  {
    stdio: "inherit",
  },
);
// The bindings do not exist until wasm-bindgen finishes above.
const { initSync, compile } = await import("../.compiler/floe_wasm.js");
initSync({ module: readFileSync(".compiler/floe_wasm_bg.wasm") });
for (const demo of demos) {
  const result = compile(demo.source);
  assert(result.success && result.output.includes(demo.name), JSON.stringify(result.diagnostics));
  if (demo.name === "checkout") {
    assert.match(result.output, /if\s*\(/);
    assert.match(result.output, /subtotal >= 2000/);
    assert.doesNotMatch(result.output, /\(\s*\(\s*\)\s*=>/);
  }
}
const invalid = compile('export fn broken(): number { "wrong" }');
assert(
  !invalid.success && invalid.diagnostics.some((d: { severity: string }) => d.severity === "Error"),
);
console.log(`Floe ${version}: ${demos.length} playground examples and type diagnostics verified`);
