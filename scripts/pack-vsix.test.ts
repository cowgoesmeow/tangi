import { test, expect } from "bun:test";
import { mkdtempSync, mkdirSync, writeFileSync, readFileSync, readdirSync, copyFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { asset, editorVersion, packVsix, repo, verifyVsix, verifyCurrentVsix } from "./pack-vsix";
import { verifyInstallerPins, verifyReleaseAssets } from "./verify-release-assets";

test("release version mapping preserves rebuild order and rejects collisions", () => {
  expect(editorVersion("0.27.0-privfloe.1")).toBe("0.27.1");
  expect(editorVersion("0.26.0-privfloe.2")).toBe("0.26.101");
  expect(editorVersion("0.26.1-privfloe.1")).toBe("0.26.100001");
  for (const bad of ["0.26.0", "0.26.0-privfloe.0", "0.26.0-privfloe.1000", "0.26.1000-privfloe.1"]) expect(() => editorVersion(bad)).toThrow();
});

test("release allowlist fails closed for missing, stale, leaked and duplicate assets", async () => {
  const work = mkdtempSync(join(tmpdir(), "floe-assets-test-"));
  const dir = join(work, "assets");
  mkdirSync(dir);
  const sums = () => writeFileSync(join(dir, "SHA256SUMS"), readdirSync(dir).filter(p => p !== "SHA256SUMS").sort().map(p => `${createHash("sha256").update(readFileSync(join(dir, p))).digest("hex")}  ${p}`).join("\n") + "\n");
  try {
    await packVsix(join(dir, asset));
    const source = join(work, "cli"); mkdirSync(source);
    for (const file of ["floe", "floe.exe", "LICENSE", "THIRD-PARTY-NOTICES"]) writeFileSync(join(source, file), "fixture\n");
    for (const platform of ["x64", "arm64"]) execFileSync("tar", ["-czf", join(dir, `floe-linux-${platform}.tar.gz`), "-C", source, "floe", "LICENSE", "THIRD-PARTY-NOTICES"]);
    execFileSync("zip", ["-Xq", join(dir, "floe-windows-x64.zip"), "floe.exe", "LICENSE", "THIRD-PARTY-NOTICES"], { cwd: source });
    sums();
    verifyReleaseAssets(dir);
    const binarySha256 = createHash("sha256").update("fixture\n").digest("hex");
    const pin = (archive: string) => ({
      archive, sha256: createHash("sha256").update(readFileSync(join(dir, archive))).digest("hex"), binarySha256,
    });
    const linux = { "linux-x64": pin("floe-linux-x64.tar.gz"), "linux-arm64": pin("floe-linux-arm64.tar.gz") };
    const windows = pin("floe-windows-x64.zip");
    const pins = { ...linux, "win32-x64": windows };
    await verifyInstallerPins(dir, pins);
    for (const invalid of [linux, { ...linux, "windows-x64": windows }, {
      ...pins, "linux-x64": linux["linux-arm64"], "linux-arm64": linux["linux-x64"],
    }]) {
      await expect(verifyInstallerPins(dir, invalid)).rejects.toThrow("Installer platform mapping mismatch");
    }
    await expect(verifyInstallerPins(dir, { ...linux, "win32-x64": { ...windows, sha256: binarySha256 } })).rejects.toThrow("Installer archive mismatch");
    await expect(verifyInstallerPins(dir, { ...linux, "win32-x64": { ...windows, binarySha256: windows.sha256 } })).rejects.toThrow("Installer binary mismatch");
    await verifyCurrentVsix(join(dir, asset));
    const bundle = execFileSync("unzip", ["-p", join(dir, asset), "extension/out/extension.js"], { encoding: "utf8" });
    expect(bundle).not.toContain(repo);
    const helper = execFileSync("unzip", ["-p", join(dir, asset), "extension/out/terminateProcess.sh"]);
    expect(helper).toEqual(readFileSync(join(repo, "node_modules/vscode-languageclient/lib/node/terminateProcess.sh")));
    const original = readFileSync(join(dir, "SHA256SUMS"), "utf8");
    writeFileSync(join(dir, "SHA256SUMS"), original + original.split("\n")[0] + "\n");
    expect(() => verifyReleaseAssets(dir)).toThrow();
    writeFileSync(join(dir, "SHA256SUMS"), original.split("\n").slice(1).join("\n"));
    expect(() => verifyReleaseAssets(dir)).toThrow();
    writeFileSync(join(dir, "private.key"), "secret"); sums();
    expect(() => verifyReleaseAssets(dir)).toThrow();
    rmSync(join(dir, "private.key"));
    const clean = join(work, "clean.vsix"); copyFileSync(join(dir, asset), clean);
    const leak = join(work, "extension"); mkdirSync(leak);
    writeFileSync(join(leak, "credentials.env"), "private");
    execFileSync("zip", ["-q", join(dir, asset), "extension/credentials.env"], { cwd: work });
    sums(); expect(() => verifyReleaseAssets(dir)).toThrow();
    copyFileSync(clean, join(dir, asset));
    writeFileSync(join(leak, "package.json"), "{}");
    execFileSync("zip", ["-q", join(dir, asset), "extension/package.json"], { cwd: work });
    expect(() => verifyVsix(join(dir, asset))).toThrow();
    copyFileSync(clean, join(dir, asset));
    mkdirSync(join(leak, "out")); writeFileSync(join(leak, "out/extension.js"), "// stale runtime\n".repeat(10));
    execFileSync("zip", ["-q", join(dir, asset), "extension/out/extension.js"], { cwd: work });
    sums(); verifyReleaseAssets(dir);
    await expect(verifyCurrentVsix(join(dir, asset))).rejects.toThrow("Stale or modified VSIX entry");
    rmSync(join(dir, asset));
    expect(() => verifyReleaseAssets(dir)).toThrow();
  } finally { rmSync(work, { recursive: true, force: true }); }
});
