import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync, mkdirSync, writeFileSync, readFileSync, existsSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import assert from "node:assert/strict";
import { release, repo } from "./pack-vsix";
import { verifyReleaseAssets } from "./verify-release-assets";
import { authenticate, compare } from "../editors/vscode/src/manifest";

// VSIX and checksum checks. Repopulate previous versions on a clean checkout.
// VSIX and checksum checks. Retain the immutable history in site/public.
export function stageFeed(root: string, dir: string, key?: string) {
  verifyReleaseAssets(dir, key);
  const raw = readFileSync(join(dir, "manifest.json"), "utf8");
  const stable = join(root, "stable.json");
  if (existsSync(stable)) {
    const old = authenticate(readFileSync(stable, "utf8"), key);
    assert(compare(old.version, release) <= 0, "Cannot roll back stable metadata");
  }
  mkdirSync(join(root, release), { recursive: true });
  const immutable = join(root, release, "manifest.json");
  if (existsSync(immutable)) assert.equal(readFileSync(immutable, "utf8"), raw, "Release metadata is immutable");
  else writeFileSync(immutable, raw, { flag: "wx" });
  writeFileSync(stable, raw);
}
if (import.meta.main) {
  const dir = mkdtempSync(join(tmpdir(), "tangi-feed-"));
  try {
    const root = join(repo, "site/public/releases");
    const versions = execFileSync("gh", ["api", "--paginate", "repos/cowgoesmeow/tangi/releases", "--jq", '.[] | select(.draft == false and .prerelease == false) | .tag_name'], { encoding: "utf8" });
    for (const tag of versions.trim().split("\n")) {
      const version = tag.slice(1);
      if (!/^v\d+\.\d+\.\d+$/.test(tag) || compare(version, "0.40.0") < 0 || version === release) continue;
      assert(compare(version, release) < 0, "Newer stable release exists");
      const raw = execFileSync("gh", ["release", "download", tag, "-R", "cowgoesmeow/tangi", "-p", "manifest.json", "-O", "-"], { encoding: "utf8", maxBuffer: 32768 });
      assert.equal(authenticate(raw).version, version);
      mkdirSync(join(root, version), { recursive: true });
      const file = join(root, version, "manifest.json");
      if (existsSync(file)) assert.equal(readFileSync(file, "utf8"), raw);
      else writeFileSync(file, raw, { flag: "wx" });
    }
    execFileSync("gh", ["release", "download", "v" + release, "-R", "cowgoesmeow/tangi", "-D", dir]);
    stageFeed(root, dir);
  } finally { rmSync(dir, { recursive: true, force: true }); }
}
