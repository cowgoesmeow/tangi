import { createHash } from "node:crypto";
import { createReadStream, createWriteStream } from "node:fs";
import { chmod, lstat, mkdir, mkdtemp, rename, rm } from "node:fs/promises";
import { get } from "node:https";
import { join } from "node:path";
import { execFile } from "node:child_process";
import { pipeline } from "node:stream/promises";
import { Transform } from "node:stream";

export const bundledVersion = "0.38.0-privfloe.1";

export const releases: Record<string, { archive: string; sha256: string; binarySha256: string }> = {
  "linux-x64": {
    archive: "floe-linux-x64.tar.gz",
    sha256: "d3658340aab92859cbb2e3e936a305a3e04453060792b23b3c4fabedc39d0fc0",
    binarySha256: "8acf15d543afc8a026e332cceae11f536c14cd780b852aeba12c9272d7ed9b06",
  },
  "linux-arm64": {
    archive: "floe-linux-arm64.tar.gz",
    sha256: "422a5eb59b383051198fe6386af6f28cb00da48d939cf8afd29b0e044853753f",
    binarySha256: "55a85cd7c06d3356ecf98b4d6e5bb4d18b7854e58d386675e41d9d339024bd00",
  },
  "win32-x64": {
    archive: "floe-windows-x64.zip",
    sha256: "b43a176d52bd705009e901b3dab479b49a1ab44bc1a87132dae367cf6f1b0bc3",
    binarySha256: "938c2bff76426c05d92cdc5d5cae5c985d0050f40a6f41960245b4167972d33f",
  },
};

function host(): string {
  return `${process.platform}-${process.arch}`;
}
function binaryName(): string {
  return process.platform === "win32" ? "floe.exe" : "floe";
}
function release(version: string) {
  return version === bundledVersion ? releases[host()] : undefined;
}

/** A stable location, including on hosts with no downloadable compiler. */
export function managedPath(storage: string, version: string): string {
  return join(storage, "compilers", `version-${encodeURIComponent(version)}`, host(), binaryName());
}

async function digest(path: string): Promise<string> {
  const hash = createHash("sha256");
  for await (const chunk of createReadStream(path)) hash.update(chunk);
  return hash.digest("hex");
}

/** Never execute a stale, modified, symlinked, or unpinned cached compiler. */
export async function cachedCompiler(
  storage: string,
  version: string,
): Promise<string | undefined> {
  const pinned = release(version);
  if (!pinned) return undefined;
  const path = managedPath(storage, version);
  try {
    const stat = await lstat(path);
    if (!stat.isFile() || (process.platform !== "win32" && (stat.mode & 0o111) === 0))
      return undefined;
    return (await digest(path)) === pinned.binarySha256 ? path : undefined;
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") return undefined;
    throw new Error(`Cannot validate cached Floe compiler at ${path}: ${String(error)}`);
  }
}

async function download(url: URL, path: string, signal: AbortSignal, redirects = 0): Promise<void> {
  if (url.protocol !== "https:")
    throw new Error("Floe download requires HTTPS, including redirects");
  if (redirects > 5) throw new Error("Too many Floe download redirects");
  await new Promise<void>((resolve, reject) => {
    const request = get(
      url,
      { signal, headers: { "User-Agent": "floe-vscode", "Accept-Encoding": "identity" } },
      (response) => {
        const status = response.statusCode ?? 0;
        if ([301, 302, 303, 307, 308].includes(status)) {
          response.destroy();
          const location = response.headers.location;
          if (!location) {
            reject(new Error("Floe download redirect has no Location"));
            return;
          }
          try {
            download(new URL(location, url), path, signal, redirects + 1).then(resolve, reject);
          } catch (error) {
            reject(error);
          }
          return;
        }
        if (status !== 200) {
          response.destroy();
          reject(new Error(`Floe download failed: HTTP ${status}`));
          return;
        }
        let bytes = 0;
        const bound = new Transform({
          transform(chunk: Buffer, _encoding, callback) {
            bytes += chunk.length;
            callback(
              bytes > 128 * 1024 * 1024 ? new Error("Floe archive exceeds 128 MiB limit") : null,
              chunk,
            );
          },
        });
        pipeline(response, bound, createWriteStream(path, { flags: "wx", mode: 0o600 }), {
          signal,
        }).then(resolve, reject);
      },
    );
    request.on("error", reject);
  });
}

/** Download and authenticate an explicitly pinned release before invoking system tar. */
export async function installCompiler(storage: string, version: string): Promise<string> {
  const pinned = release(version);
  if (!pinned) throw new Error(`No trusted Floe download for version ${version} on ${host()}`);
  const cached = await cachedCompiler(storage, version);
  if (cached) return cached;
  const target = managedPath(storage, version);
  const parent = join(target, "..");
  await mkdir(parent, { recursive: true, mode: 0o700 });
  const temporary = await mkdtemp(join(parent, ".install-"));
  const controller = new AbortController();
  const timer = setTimeout(
    () => controller.abort(new Error("Floe download timed out after 120 seconds")),
    120_000,
  );
  timer.unref();
  try {
    const archive = join(temporary, pinned.archive);
    await download(
      new URL(
        `https://github.com/cowgoesmeow/floe-releases/releases/download/v${version}/${pinned.archive}`,
      ),
      archive,
      controller.signal,
    );
    if ((await digest(archive)) !== pinned.sha256)
      throw new Error("Floe archive SHA-256 verification failed; refusing to extract");
    const tar =
      process.platform === "win32"
        ? join(process.env.SystemRoot ?? "C:\\Windows", "System32", "tar.exe")
        : "tar";
    await new Promise<void>((resolve, reject) => {
      execFile(
        tar,
        ["-xf", archive, "-C", temporary, binaryName()],
        { timeout: 30_000, maxBuffer: 1024 * 1024, windowsHide: true },
        (error) => {
          if (error)
            reject(new Error(`Cannot extract Floe compiler using ${tar}: ${error.message}`));
          else resolve();
        },
      );
    });
    const binary = join(temporary, binaryName());
    if (!(await lstat(binary)).isFile() || (await digest(binary)) !== pinned.binarySha256) {
      throw new Error("Extracted Floe compiler SHA-256 verification failed");
    }
    await chmod(binary, 0o700);
    await rename(binary, target);
    return target;
  } catch (error) {
    throw new Error(`Unable to install Floe ${version} on ${host()}: ${String(error)}`);
  } finally {
    clearTimeout(timer);
    await rm(temporary, { recursive: true, force: true });
  }
}
