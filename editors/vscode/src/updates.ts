import type { Memento } from "vscode";
import { authenticate, compare, type Manifest } from "./manifest";

const origin = "https://tangi.cowgoesmoo.org/releases/";
const day = 24 * 60 * 60 * 1000;
type Snapshot = { raw: string; etag?: string };
export class Updates {
  private pending?: Promise<Manifest | undefined>;
  constructor(private store: Memento, private request = fetch, private clock = Date.now, private key?: string) {}

  async remember(raw: string, version?: string, previous?: Snapshot) {
    const manifest = authenticate(raw, this.key);
    if (version && manifest.version !== version) throw Error("Unexpected Tangi version");
    if (previous && compare(manifest.version, authenticate(previous.raw, this.key).version) < 0) throw Error("Stale release metadata");
    const key = "release:" + manifest.version;
    const existing = this.store.get<string>(key);
    if (existing === undefined) await this.store.update(key, raw);
    else if (existing !== raw) throw Error("Previously verified release has changed");
    return manifest;
  }
  saved(version: string) {
    const raw = this.store.get<string>("release:" + version);
    if (!raw) return;
    const manifest = authenticate(raw, this.key);
    if (manifest.version !== version) throw Error("Stored release version mismatch");
    return manifest;
  }
  latest() {
    const snapshot = this.store.get<Snapshot>("stable");
    return snapshot && authenticate(snapshot.raw, this.key);
  }
  check(manual: boolean) {
    if (this.pending) return this.pending;
    if (!manual && this.clock() - this.store.get("checkedAt", 0) < day) return Promise.resolve(undefined);
    return this.pending = this.load().finally(() => { this.pending = undefined; });
  }
  async pinned(version: string) {
    compare(version, version);
    return this.saved(version) ?? await this.load(version);
  }
  private async load(version?: string) {
    if (!version) await this.store.update("checkedAt", this.clock());
    const previous = version ? undefined : this.store.get<Snapshot>("stable");
    const response = await this.request(origin + (version ? version + "/manifest.json" : "stable.json"), {
      redirect: "error", signal: AbortSignal.timeout(10000),
      headers: previous?.etag ? { "If-None-Match": previous.etag } : {},
    });
    if (response.status === 304 && previous) return authenticate(previous.raw, this.key);
    if (!response.ok || !response.body) throw Error("Release metadata unavailable (HTTP " + response.status + ")");
    const reader = response.body.getReader();
    const chunks: Buffer[] = [];
    let total = 0;
    try {
      for (;;) {
        const { done, value } = await reader.read();
        if (done) break;
        total += value.length;
        if (total > 32768) throw Error("Oversized release metadata");
        chunks.push(Buffer.from(value));
      }
    } finally { await reader.cancel(); }
    const raw = Buffer.concat(chunks).toString("utf8");
    const current = await this.remember(raw, version, previous);
    if (!version) await this.store.update("stable", { raw, etag: response.headers.get("etag") ?? undefined });
    return current;
  }
}
