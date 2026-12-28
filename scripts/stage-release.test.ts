import { test, expect } from "bun:test";
import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { stageRelease } from "./stage-release";

test("refresh removes the previous VSIX only with a complete owned destination", () => {
  const root = mkdtempSync(join(tmpdir(), "floe-stage-"));
  const old = join(root, "release"), next = join(root, "out");
  try {
    for (const [dir, minor] of [[old, 36], [next, 37]] as const) {
      mkdirSync(dir);
      const files = ["floe-linux-x64.tar.gz", "floe-linux-arm64.tar.gz", "floe-windows-x64.zip", "floe-vscode-0." + minor + ".0-privfloe.1.vsix"];
      writeFileSync(join(dir, "SHA256SUMS"), files.map(name => {
        const bytes = name + minor;
        writeFileSync(join(dir, name), bytes);
        return createHash("sha256").update(bytes).digest("hex") + "  " + name;
      }).join("\n"));
    }
    const original = readdirSync(old).sort(), candidate = readdirSync(next).sort();
    const foreign = join(old, "notes");
    writeFileSync(foreign, "keep");
    expect(() => stageRelease(next, old)).toThrow(/unrecognized/);
    expect(readFileSync(foreign, "utf8")).toBe("keep");
    rmSync(foreign);
    expect(() => stageRelease(join(root, "missing"), old)).toThrow();
    expect(readdirSync(old).sort()).toEqual(original);
    stageRelease(next, old);
    expect(readdirSync(old).sort()).toEqual(candidate);
  } finally { rmSync(root, { recursive: true, force: true }); }
});
