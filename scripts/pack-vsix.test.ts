import { test, expect } from "bun:test";
import { mkdtempSync, mkdirSync, writeFileSync, readFileSync, readdirSync, copyFileSync, rmSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { archivePins, asset, editorVersion, packVsix, repo, verifyVsix, verifyCurrentVsix, vsixPins } from "./pack-vsix";
import { verifyInstallerPins, verifyReleaseAssets } from "./verify-release-assets";
import { generateKeyPairSync } from "node:crypto";
import { inventory, signed } from "./sign-manifest";
import { authenticate } from "../editors/vscode/src/manifest";
import { stageFeed } from "./stage-feed";

test("plain release versions are preserved and invalid semver is rejected", () => {
  expect(editorVersion("0.39.0")).toBe("0.39.0");
  expect(editorVersion("0.40.1")).toBe("0.40.1");
  for (const bad of ["0.38.0-privfloe.1", "0.39.0-tangi.1", "0.039.0", "0.39", "2147483648.0.0"])
    expect(() => editorVersion(bad)).toThrow();
});

test("candidate packaging fails closed for partial, symlinked and unsafe archives", async () => {
  const work = mkdtempSync(join(tmpdir(), "tangi-pins-test-"));
  try {
    expect(archivePins(work)).toEqual({});
    const candidate = join(work, asset);
    await packVsix(candidate);
    expect(vsixPins(candidate)).toEqual({});
    const source = join(work, "source");
    mkdirSync(source);
    writeFileSync(join(source, "tangi"), "fixture");
    writeFileSync(join(source, "LICENSE"), "license");
    writeFileSync(join(source, "THIRD-PARTY-NOTICES"), "notices");
    const archive = join(work, "tangi-linux-x64.tar.gz");
    execFileSync("tar", ["-czf", archive, "-C", source, "tangi", "LICENSE", "THIRD-PARTY-NOTICES"]);
    expect(() => archivePins(work)).toThrow(); // A partial platform set is never published.
    rmSync(join(source, "tangi"));
    symlinkSync("LICENSE", join(source, "tangi"));
    execFileSync("tar", ["-czf", archive, "-C", source, "tangi", "LICENSE", "THIRD-PARTY-NOTICES"]);
    expect(() => archivePins(work)).toThrow("Non-regular archive entry");
    const real = join(work, "archive");
    copyFileSync(archive, real);
    rmSync(archive);
    symlinkSync(real, archive);
    expect(() => archivePins(work)).toThrow("Invalid release archive");
  } finally { rmSync(work, { recursive: true, force: true }); }
});

test("release allowlist fails closed for missing, stale, leaked and duplicate assets", async () => {
  const work = mkdtempSync(join(tmpdir(), "tangi-assets-test-"));
  const dir = join(work, "assets");
  mkdirSync(dir);
  const sums = () => writeFileSync(join(dir, "SHA256SUMS"), readdirSync(dir).filter(p => p !== "SHA256SUMS").sort().map(p => `${createHash("sha256").update(readFileSync(join(dir, p))).digest("hex")}  ${p}`).join("\n") + "\n");
  try {
    const source = join(work, "cli"); mkdirSync(source);
    for (const file of ["tangi", "tangi.exe", "LICENSE", "THIRD-PARTY-NOTICES"]) writeFileSync(join(source, file), "fixture\n");
    for (const platform of ["x64", "arm64"]) execFileSync("tar", ["-czf", join(dir, `tangi-linux-${platform}.tar.gz`), "-C", source, "tangi", "LICENSE", "THIRD-PARTY-NOTICES"]);
    execFileSync("zip", ["-Xq", join(dir, "tangi-windows-x64.zip"), "tangi.exe", "LICENSE", "THIRD-PARTY-NOTICES"], { cwd: source });
    const { publicKey, privateKey } = generateKeyPairSync("ed25519");
    const pub = publicKey.export({ type: "spki", format: "pem" }).toString();
    const key = Buffer.from(privateKey.export({ type: "pkcs8", format: "pem" }));
    const manifest = inventory(dir);
    const raw = signed(manifest, key);
    expect(authenticate(raw, pub)).toEqual(manifest);
    expect(() => authenticate(raw)).toThrow("signature");
    expect(() => authenticate(raw.replace("linux-x64", "linux-arm64"), pub)).toThrow("signature");
    expect(() => authenticate(signed({ ...manifest, schema: 2 } as never, key), pub)).toThrow("Unsupported");
    writeFileSync(join(dir, "manifest.json"), raw);
    await packVsix(join(dir, asset));
    sums();
    verifyReleaseAssets(dir, pub);
    const feed = join(work, "releases");
    stageFeed(feed, dir, pub);
    expect(readFileSync(join(feed, "stable.json"), "utf8")).toBe(raw);
    const immutable = join(feed, manifest.version, "manifest.json");
    expect(readFileSync(immutable, "utf8")).toBe(raw);
    writeFileSync(immutable, "conflict");
    expect(() => stageFeed(feed, dir, pub)).toThrow("immutable");
    const binarySha256 = createHash("sha256").update("fixture\n").digest("hex");
    const pin = (archive: string) => ({
      archive, sha256: createHash("sha256").update(readFileSync(join(dir, archive))).digest("hex"), binarySha256,
    });
    const linux = { "linux-x64": pin("tangi-linux-x64.tar.gz"), "linux-arm64": pin("tangi-linux-arm64.tar.gz") };
    const windows = pin("tangi-windows-x64.zip");
    const pins = { ...linux, "win32-x64": windows };
    expect(vsixPins(join(dir, asset))).toEqual(pins);
    for (const pin of Object.values(pins)) {
      expect(execFileSync("unzip", ["-p", join(dir, asset), "extension/out/extension.js"], { encoding: "utf8" }))
        .toContain(pin.binarySha256);
    }
    await verifyInstallerPins(dir, pins);
    for (const invalid of [linux, { ...linux, "windows-x64": windows }, {
      ...pins, "linux-x64": linux["linux-arm64"], "linux-arm64": linux["linux-x64"],
    }]) {
      await expect(verifyInstallerPins(dir, invalid)).rejects.toThrow("Installer platform mapping mismatch");
    }
    await expect(verifyInstallerPins(dir, { ...linux, "win32-x64": { ...windows, sha256: binarySha256 } })).rejects.toThrow("Installer archive mismatch");
    await expect(verifyInstallerPins(dir, { ...linux, "win32-x64": { ...windows, binarySha256: windows.sha256 } })).rejects.toThrow("Installer binary mismatch");
    // The publisher verifies from the archive directory, outside the source tree.
    execFileSync(process.execPath, ["-e", 'import {verifyCurrentVsix} from ' + JSON.stringify(join(repo, 'scripts/pack-vsix.ts')) + '; await verifyCurrentVsix(' + JSON.stringify(join(dir, asset)) + ')'], { cwd: dir });
    const bundle = execFileSync("unzip", ["-p", join(dir, asset), "extension/out/extension.js"], { encoding: "utf8" });
    expect(bundle).not.toContain(repo);
    const helper = execFileSync("unzip", ["-p", join(dir, asset), "extension/out/terminateProcess.sh"]);
    expect(helper).toEqual(readFileSync(join(repo, "node_modules/vscode-languageclient/lib/node/terminateProcess.sh")));
    const original = readFileSync(join(dir, "SHA256SUMS"), "utf8");
    writeFileSync(join(dir, "SHA256SUMS"), original + original.split("\n")[0] + "\n");
    expect(() => verifyReleaseAssets(dir, pub)).toThrow();
    writeFileSync(join(dir, "SHA256SUMS"), original.split("\n").slice(1).join("\n"));
    expect(() => verifyReleaseAssets(dir, pub)).toThrow();
    writeFileSync(join(dir, "private.key"), "secret"); sums();
    expect(() => verifyReleaseAssets(dir, pub)).toThrow();
    rmSync(join(dir, "private.key"));
    const clean = join(work, "clean.vsix"); copyFileSync(join(dir, asset), clean);
    const leak = join(work, "extension"); mkdirSync(leak);
    writeFileSync(join(leak, "credentials.env"), "private");
    execFileSync("zip", ["-q", join(dir, asset), "extension/credentials.env"], { cwd: work });
    sums(); expect(() => verifyReleaseAssets(dir, pub)).toThrow();
    copyFileSync(clean, join(dir, asset));
    writeFileSync(join(leak, "package.json"), "{}");
    execFileSync("zip", ["-q", join(dir, asset), "extension/package.json"], { cwd: work });
    expect(() => verifyVsix(join(dir, asset))).toThrow();
    copyFileSync(clean, join(dir, asset));
    mkdirSync(join(leak, "out")); writeFileSync(join(leak, "out/extension.js"), "// stale runtime\n".repeat(10));
    execFileSync("zip", ["-q", join(dir, asset), "extension/out/extension.js"], { cwd: work });
    sums(); verifyReleaseAssets(dir, pub);
    await expect(verifyCurrentVsix(join(dir, asset))).rejects.toThrow("Stale or modified VSIX entry");
    rmSync(join(dir, asset));
    expect(() => verifyReleaseAssets(dir, pub)).toThrow();
  } finally { rmSync(work, { recursive: true, force: true }); }
});
