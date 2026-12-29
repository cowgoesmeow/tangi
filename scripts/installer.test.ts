import { test, expect } from "bun:test";
import { generateKeyPairSync, createHash } from "node:crypto";
import { execFileSync, spawnSync } from "node:child_process";
import { mkdtempSync, writeFileSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { publicKey } from "../editors/vscode/src/manifest";
import { signed } from "./sign-manifest";

test.skipIf(process.platform !== "linux")("installer rejects altered binaries without replacing the prior installation", () => {
  const dir = mkdtempSync(join(tmpdir(), "tangi-install-test-"));
  try {
    const keys = generateKeyPairSync("ed25519");
    const script = readFileSync(join(import.meta.dir, "../install.sh"), "utf8").replace(publicKey, keys.publicKey.export({ type: "spki", format: "pem" }).toString().trim());
    const bin = join(dir, "tangi"), tar = join(dir, "test.tar.gz");
    writeFileSync(bin, '#!/bin/sh\necho tangi 0.40.1\n', { mode: 0o755 });
    execFileSync("tar", ["-czf", tar, "-C", dir, "tangi"]);
    const hash = (file: string) => createHash("sha256").update(readFileSync(file)).digest("hex");
    const platform = "linux-" + process.arch;
    const pin = { host: "linux", arch: process.arch, libc: "glibc", archive: "tangi-" + platform + ".tar.gz", size: readFileSync(tar).length, sha256: hash(tar), binarySha256: hash(bin) };
    writeFileSync(bin, "prior");
    writeFileSync(join(dir, "network.cjs"), 'global.fetch = async url => new Response(require("node:fs").readFileSync(url.endsWith(".json") ? "manifest.json" : "test.tar.gz"));');
    const install = () => {
      writeFileSync(join(dir, "manifest.json"), signed({ schema: 1, channel: "stable", version: "0.40.1", platforms: { [platform]: pin } }, Buffer.from(keys.privateKey.export({ type: "pkcs8", format: "pem" }))));
      return spawnSync("sh", ["-c", script], { cwd: dir, encoding: "utf8", env: { ...process.env, INSTALL_DIR: dir, TANGI_VERSION: "v0.40.1", NODE_OPTIONS: "--require ./network.cjs" } });
    };
    const good = pin.binarySha256;
    pin.binarySha256 = "a".repeat(64);
    expect(install().stderr).toContain("Compiler mismatch");
    expect(readFileSync(bin, "utf8")).toBe("prior");
    pin.binarySha256 = good;
    expect(install().status).toBe(0);
    expect(hash(bin)).toBe(good);
  } finally { rmSync(dir, { recursive: true, force: true }); }
});
