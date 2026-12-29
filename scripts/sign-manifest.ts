import { sign } from "node:crypto";
import { statSync, writeFileSync, readFileSync } from "node:fs";
import { resolve, join } from "node:path";
import { authenticate, type Manifest } from "../editors/vscode/src/manifest";
import { archivePins, release } from "./pack-vsix";

export function inventory(dir: string): Manifest {
  const platforms = Object.fromEntries(Object.entries(archivePins(dir, true)).map(([platform, pin]) => {
    const [host, arch] = platform.split("-");
    return [platform, { host, arch, ...(host === "linux" ? { libc: "glibc" } : {}), ...pin, size: statSync(join(dir, pin.archive)).size }];
  }));
  return { schema: 1, version: release, channel: "stable", platforms };
}
export function signed(body: Manifest, key: Buffer) {
  const signature = sign(null, Buffer.from(JSON.stringify(body)), key).toString("base64");
  return JSON.stringify({ ...body, signature }) + "\n";
}
if (import.meta.main) {
  const dir = resolve(Bun.argv[2]);
  const raw = signed(inventory(dir), readFileSync(0));
  authenticate(raw);
  writeFileSync(join(dir, "manifest.json"), raw, { flag: "wx" });
}
