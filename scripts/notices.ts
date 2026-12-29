import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readdirSync, readFileSync, statSync } from "node:fs";
import { dirname, join } from "node:path";

const cargo = (...args: string[]) => execFileSync("cargo", [...args, "--locked"], {
  cwd: join(import.meta.dir, ".."),
  encoding: "utf8", maxBuffer: 32 * 1024 * 1024,
}).trim();
const read = (file: string) => readFileSync(file, "utf8");

// Collect the target's actual normal dependencies, not every workspace/dev crate.
export function notices(host: string, crate: "tangi" | "tangi-wasm" = "tangi") {
  const tree = cargo("tree", "-p", crate, "--target", host, "-e", "normal", "--prefix", "none", "--format", "{p}");
  const required = new Set(tree.split("\n").map(line => line.split(" ", 2).join(" ")));
  const { packages } = JSON.parse(cargo("metadata", "--format-version", "1", "--filter-platform", host));
  const texts = new Map<string, string[]>();
  for (const pkg of packages) {
    const id = pkg.name + " v" + pkg.version;
    if (!required.delete(id) || !pkg.source) continue;
    const dir = dirname(pkg.manifest_path);
    const files = readdirSync(dir).sort().filter(f => /^(license|licence|notice|copying|copyright)/i.test(f) && statSync(join(dir, f)).isFile());
    const paths = files.map(f => join(dir, f));
    // These MIT crates omit the repository license from their crates.io archives.
    if (!files.length) {
      const repo = new URL(pkg.repository).pathname;
      const name = repo.startsWith("/oxc-project/") ? "oxc" : repo === "/Nugine/simd" ? "simd" : repo === "/ebkalderon/tower-lsp" ? "tower-lsp" : null;
      assert(name && pkg.license.includes("MIT"), "No license found for " + id);
      paths.push(join(import.meta.dir, "licenses", name + "-MIT"));
    }
    const text = paths.map(read).join("\n");
    assert(text.trim(), "Empty notice for " + id);
    const group = texts.get(text) ?? [];
    group.push(id + " — " + pkg.license);
    texts.set(text, group);
  }
  assert.equal(required.size, 0, "Unaccounted crates: " + [...required]);
  return [...texts].map(([text, ids]) => ids.sort().join("\n") + "\n\n" + text).sort().join("\n\n");
}
