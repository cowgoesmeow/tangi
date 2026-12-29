import { verify } from "node:crypto";

// Ed25519 SPKI. A rotation must ship in a trusted extension before use.
export const publicKey = `-----BEGIN PUBLIC KEY-----
MCowBQYDK2VwAyEAN5a8Y6/6moJapf0lA0DMGiWcFKNIdI12aXosUojqmdo=
-----END PUBLIC KEY-----`;
export const archives = {
  "linux-x64": "tangi-linux-x64.tar.gz",
  "linux-arm64": "tangi-linux-arm64.tar.gz",
  "win32-x64": "tangi-windows-x64.zip",
};
export type Pin = { archive: string; sha256: string; binarySha256: string };
export type Manifest = {
  schema: 1; version: string; channel: "stable";
  platforms: Record<string, Pin & { host: string; arch: string; libc?: string; size: number }>;
};
export function compare(a: string, b: string) {
  for (const version of [a, b]) {
    if (!/^(?:0|[1-9]\d{0,8})(?:\.(?:0|[1-9]\d{0,8})){2}$/.test(version)) throw Error("Invalid release version");
  }
  const left = a.split(".").map(Number), right = b.split(".").map(Number);
  return left[0] - right[0] || left[1] - right[1] || left[2] - right[2];
}
export function authenticate(raw: string, key = publicKey): Manifest {
  if (Buffer.byteLength(raw) > 32768) throw Error("Oversized release metadata");
  const { signature, ...body } = JSON.parse(raw);
  if (typeof signature !== "string" || !verify(null, Buffer.from(JSON.stringify(body)), key, Buffer.from(signature, "base64")))
    throw Error("Invalid Tangi release signature");
  if (body.schema !== 1 || body.channel !== "stable" || typeof body.version !== "string" || !body.platforms || !Object.keys(body.platforms).length)
    throw Error("Unsupported Tangi release manifest");
  compare(body.version, body.version);
  for (const [platform, entry] of Object.entries(body.platforms as Manifest["platforms"])) {
    const [host, arch] = platform.split("-");
    if (!Object.prototype.hasOwnProperty.call(archives, platform) || entry.archive !== archives[platform as keyof typeof archives] ||
      entry.host !== host || entry.arch !== arch || entry.libc !== (host === "linux" ? "glibc" : undefined) ||
      !Number.isSafeInteger(entry.size) || entry.size <= 0 || entry.size > 128 * 1024 * 1024 ||
      ![entry.sha256, entry.binarySha256].every(hash => typeof hash === "string" && /^[0-9a-f]{64}$/.test(hash)))
      throw Error("Invalid compiler platform metadata: " + platform);
  }
  return body as Manifest;
}
