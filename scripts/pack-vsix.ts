import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { chmodSync, existsSync, lstatSync, mkdtempSync, mkdirSync, readFileSync, writeFileSync, copyFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { createHash } from "node:crypto";
import type { ReleasePins } from "../editors/vscode/src/install";
import { archives } from "../editors/vscode/src/manifest";
import { notices as rustNotices } from "./notices";
export { archives };

export const repo = resolve(import.meta.dir, "..");
export const release = JSON.parse(readFileSync(join(repo, "integrations/core/package.json"), "utf8")).version as string;
const editor = JSON.parse(readFileSync(join(repo, "editors/vscode/package.json"), "utf8"));
export function editorVersion(version: string): string {
  assert(/^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/.test(version),
    `Unsupported release version: ${version}`);
  assert(version.split(".").every(part => Number.isSafeInteger(Number(part)) && Number(part) <= 2147483647),
    "VSIX version component overflow");
  if (version === editor.tangiRelease && editor.version !== version) return editorVersion(editor.version);
  return version;
}
export function assertEditorUpgrade(previous: string, candidate: string) {
  const before = editorVersion(previous).split(".").map(Number);
  const after = editorVersion(candidate).split(".").map(Number);
  const differing = before.findIndex((part, index) => part !== after[index]);
  assert(differing !== -1 && before[differing] < after[differing],
    "Previous extension version must be strictly lower than the candidate");
}
export const asset = `tangi-vscode-${editorVersion(release)}.vsix`;
const helper = "extension/out/terminateProcess.sh";
const legacyFiles = ["extension.vsixmanifest", "[Content_Types].xml", ...["package.json", "README.md", "out/extension.js", "LICENSE", "THIRD-PARTY-NOTICES", "language-configuration.json", "syntaxes/tangi.tmLanguage.json", "snippets/tangi.json", "icons/tangi-icon.png", "icons/logo.svg"].map(p => `extension/${p}`)].sort();
const previousFiles = [...legacyFiles, helper, "extension/compiler-pins.json"].sort();
const wasmFiles = ["tangi_wasm.js", "tangi_wasm_bg.wasm"];
export const files = [...previousFiles, ...wasmFiles.map(file => "extension/out/" + file), "extension/manifest.json"].sort();
const run = (command: string, args: string[], cwd = repo) =>
  execFileSync(command, args, { cwd, encoding: "utf8", timeout: 30_000, maxBuffer: 8 * 1024 * 1024 });

/** Never extract paths or execute a candidate binary while computing pins. */
export function archivePins(dir: string, required = false): ReleasePins {
  if (!required && !Object.values(archives).some(name => existsSync(join(dir, name)))) return {};
  return Object.fromEntries(Object.entries(archives).map(([platform, archive]) => {
    const path = resolve(dir, archive);
    const stat = lstatSync(path);
    assert(stat.isFile() && stat.size <= 128 * 1024 * 1024, `Invalid release archive: ${archive}`);
    const zip = archive.endsWith(".zip");
    const binary = zip ? "tangi.exe" : "tangi";
    const entries = run(zip ? "unzip" : "tar", zip ? ["-Z1", path] : ["-tzf", path]).trim().split("\n");
    assert.deepEqual(entries.sort(), [binary, "LICENSE", "THIRD-PARTY-NOTICES"].sort(),
      `Unexpected archive contents: ${archive}`);
    const metadata = run(zip ? "zipinfo" : "tar", zip ? ["-l", path] : ["-tvzf", path])
      .split("\n").filter(line => /^[bcdlps-][rwx-]{9}/.test(line));
    assert.equal(metadata.length, 3, `Invalid archive metadata: ${archive}`);
    assert(metadata.every(line => line.startsWith("-")), `Non-regular archive entry: ${archive}`);
    const bytes = execFileSync(zip ? "unzip" : "tar",
      zip ? ["-p", path, binary] : ["-xOzf", path, binary],
      { timeout: 30_000, maxBuffer: 128 * 1024 * 1024 });
    assert(bytes.length > 0, `Empty compiler: ${archive}`);
    return [platform, { archive,
      sha256: createHash("sha256").update(readFileSync(path)).digest("hex"),
      binarySha256: createHash("sha256").update(bytes).digest("hex") }];
  }));
}
export function vsixPins(path: string, version = release): ReleasePins {
  const metadata = JSON.parse(run("unzip", ["-p", resolve(path), "extension/compiler-pins.json"]));
  assert.equal(metadata.version, version, "Installer release differs from VSIX manifest");
  return metadata.pins;
}
export function verifyVsix(path: string, version = release) {
  const entries = run("unzip", ["-Z1", resolve(path)]).trim().split("\n").sort();
  const expected = version !== release && !entries.includes("extension/manifest.json") ? previousFiles : files;
  assert.deepEqual(entries, expected, "Unexpected or missing VSIX contents");
  const manifest = JSON.parse(run("unzip", ["-p", resolve(path), "extension/package.json"]));
  const metadata = run("zipinfo", ["-l", resolve(path)]).split("\n").filter(line => /^[bcdlps-][rwx-]{9}/.test(line));
  assert.equal(metadata.length, expected.length, "Invalid VSIX metadata");
  if (expected === files) {
    assert(metadata.some(line => line.startsWith("-rwx") && line.endsWith(helper)), "Missing executable language client helper");
  }
  assert(metadata.every(line => line.startsWith("-")), "Non-regular VSIX entry");
  assert.equal(manifest.publisher, "cowgoesmoo");
  assert.equal(manifest.name, "tangi");
  assert.equal(manifest.version, editorVersion(version));
  assert.equal(manifest.tangiRelease, version);
  assert.equal(manifest.main, "./out/extension.js");
  vsixPins(path, version);
  const xml = run("unzip", ["-p", resolve(path), "extension.vsixmanifest"]);
  assert(xml.includes(`Version="${editorVersion(version)}"`) && xml.includes(`Id="${manifest.name}" Publisher="${manifest.publisher}"`));
  assert(xml.includes(`<DisplayName>${Bun.escapeHTML(manifest.displayName)}</DisplayName>`));
  assert(xml.includes(`<Description xml:space="preserve">${Bun.escapeHTML(manifest.description)}</Description>`));
  assert(xml.includes('Type="Microsoft.VisualStudio.Services.Content.Details" Path="extension/README.md"'));
  assert(run("unzip", ["-p", resolve(path), "extension/README.md"]).includes(manifest.homepage));
  for (const file of ["LICENSE", "THIRD-PARTY-NOTICES", "out/extension.js"]) assert(run("unzip", ["-p", resolve(path), `extension/${file}`]).length > 100);
  run("unzip", ["-tq", resolve(path)]);
}
export async function verifyCurrentVsix(path: string) {
  const dir = mkdtempSync(join(tmpdir(), "tangi-vsix-reference-"));
  try {
    const reference = join(dir, "current.vsix");
    await packVsix(reference, release, dirname(resolve(path)));
    for (const file of files) {
      const selector = file.replaceAll("[", "[[]");
      const options = { maxBuffer: 8 * 1024 * 1024 };
      const actual = execFileSync("unzip", ["-p", resolve(path), selector], options);
      const expected = execFileSync("unzip", ["-p", reference, selector], options);
      assert(actual.equals(expected), `Stale or modified VSIX entry: ${file}`);
    }
  } finally { rmSync(dir, { recursive: true, force: true }); }
}
export async function packVsix(out: string, version = release, archiveDirectory = dirname(resolve(out))) {
  const pins = archivePins(archiveDirectory);
  const work = mkdtempSync(join(tmpdir(), "tangi-vsix-"));
  try {
    const source = join(repo, "editors/vscode");
    const extension = join(work, "extension");
    mkdirSync(extension);
    for (const file of legacyFiles.filter(p => p.startsWith("extension/")).map(p => p.slice(10)).filter(p => !["package.json", "out/extension.js", "THIRD-PARTY-NOTICES", "LICENSE"].includes(p))) {
      mkdirSync(resolve(extension, file, ".."), { recursive: true });
      copyFileSync(join(source, file), join(extension, file));
    }
    const manifest = JSON.parse(readFileSync(join(source, "package.json"), "utf8"));
    delete manifest.scripts; delete manifest.devDependencies; delete manifest.dependencies;
    manifest.version = editorVersion(version); manifest.tangiRelease = version;
    writeFileSync(join(extension, "package.json"), JSON.stringify(manifest, null, 2));
    writeFileSync(join(extension, "compiler-pins.json"), JSON.stringify({ version, pins }));
    const inventory = join(archiveDirectory, "manifest.json");
    if (existsSync(inventory)) copyFileSync(inventory, join(extension, "manifest.json"));
    else writeFileSync(join(extension, "manifest.json"), "null");
    copyFileSync(join(repo, "LICENSE"), join(extension, "LICENSE"));
    // Resolve the language client's shutdown helper beside the installed
    // bundle. Bun otherwise inlines the build machine's node_modules path.
    const build = await Bun.build({
      entrypoints: [join(source, "src/extension.ts")], target: "node", format: "cjs",
      external: ["vscode"], minify: true,
      define: { __dirname: "extensionDirectory", __TANGI_RELEASE_PINS__: JSON.stringify(pins),
        __TANGI_RELEASE_VERSION__: JSON.stringify(version) },
      banner: "const extensionDirectory = __dirname;",
    });
    assert(build.success, String(build.logs));
    mkdirSync(join(extension, "out"));
    writeFileSync(join(extension, "out/extension.js"), await build.outputs[0].text());
    for (const file of wasmFiles) copyFileSync(join(repo, "target/editor-wasm", file), join(extension, "out", file));
    const client = require.resolve("vscode-languageclient/package.json", { paths: [source] });
    copyFileSync(resolve(client, "../lib/node/terminateProcess.sh"), join(work, helper));
    chmodSync(join(work, helper), 0o755);
    const packages = ["vscode-languageclient", "vscode-languageserver-protocol", "vscode-languageserver-types", "vscode-jsonrpc", "semver", "minimatch", "brace-expansion", "balanced-match"];
    const notices = packages.map(name => {
      const entry = require.resolve(`${name}/package.json`, { paths: [source] });
      const dir = resolve(entry, "..");
      const license = ["License.txt", "LICENSE", "LICENSE.txt", "LICENSE.md"].find(p => require("node:fs").existsSync(join(dir, p)));
      assert(license, `Missing license for ${name}`);
      return `${name}\n${readFileSync(join(dir, license), "utf8")}`;
    }).join("\n\n");
    writeFileSync(join(extension, "THIRD-PARTY-NOTICES"), notices + "\n\n" + rustNotices("wasm32-unknown-unknown", "tangi-wasm"));
    writeFileSync(join(work, "[Content_Types].xml"), '<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="wasm" ContentType="application/wasm"/><Default Extension="md" ContentType="text/markdown"/><Default Extension="json" ContentType="application/json"/><Default Extension="js" ContentType="application/javascript"/><Default Extension="sh" ContentType="application/x-sh"/><Default Extension="vsixmanifest" ContentType="text/xml"/><Default Extension="png" ContentType="image/png"/><Default Extension="svg" ContentType="image/svg+xml"/><Default Extension="" ContentType="text/plain"/></Types>');
    writeFileSync(join(work, "extension.vsixmanifest"), `<?xml version="1.0"?>
<PackageManifest Version="2.0.0" xmlns="http://schemas.microsoft.com/developer/vsx-schema/2011">
  <Metadata>
    <Identity Language="en-US" Version="${manifest.version}" Id="${manifest.name}" Publisher="${manifest.publisher}"/>
    <DisplayName>${Bun.escapeHTML(manifest.displayName)}</DisplayName>
    <Description xml:space="preserve">${Bun.escapeHTML(manifest.description)}</Description>
    <Tags>tangi,language server,typescript</Tags><Categories>Programming Languages</Categories><GalleryFlags>Public</GalleryFlags>
    <Properties>
      <Property Id="Microsoft.VisualStudio.Code.Engine" Value="${manifest.engines.vscode}"/>
      <Property Id="Microsoft.VisualStudio.Services.Links.Source" Value="${manifest.repository.url}"/>
      <Property Id="Microsoft.VisualStudio.Services.Links.Getstarted" Value="${manifest.homepage}"/>
    </Properties>
    <License>extension/LICENSE</License><Icon>extension/${manifest.icon}</Icon>
  </Metadata>
  <Installation><InstallationTarget Id="Microsoft.VisualStudio.Code"/></Installation><Dependencies/>
  <Assets>
    <Asset Type="Microsoft.VisualStudio.Code.Manifest" Path="extension/package.json" Addressable="true"/>
    <Asset Type="Microsoft.VisualStudio.Services.Content.Details" Path="extension/README.md" Addressable="true"/>
    <Asset Type="Microsoft.VisualStudio.Services.Icons.Default" Path="extension/${manifest.icon}" Addressable="true"/>
    <Asset Type="Microsoft.VisualStudio.Services.Content.License" Path="extension/LICENSE" Addressable="true"/>
  </Assets>
</PackageManifest>`);
    mkdirSync(resolve(out, ".."), { recursive: true });
    rmSync(out, { force: true });
    run("touch", ["-t", "198001010000", ...files], work);
    run("zip", ["-Xq", resolve(out), ...files], work);
    verifyVsix(out, version);
  } finally { rmSync(work, { recursive: true, force: true }); }
}
if (import.meta.main) {
  const out = resolve(Bun.argv[2] ?? join(repo, "dist/vsix", asset));
  await packVsix(out);
  console.log(out);
}
