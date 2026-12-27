import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { chmodSync, mkdtempSync, mkdirSync, readFileSync, writeFileSync, copyFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

export const repo = resolve(import.meta.dir, "..");
export const release = JSON.parse(readFileSync(join(repo, "integrations/core/package.json"), "utf8")).version as string;
const editor = JSON.parse(readFileSync(join(repo, "editors/vscode/package.json"), "utf8"));
export function editorVersion(version: string): string {
  const match = /^(\d+)\.(\d+)\.(\d+)-privfloe\.([1-9]\d*)$/.exec(version);
  assert(match, `Unsupported release version: ${version}`);
  const [, major, minor, patch, rebuild] = match;
  assert(Number(patch) < 1000 && Number(rebuild) < 1000, "VSIX version component overflow");
  // Reserve 100 VSIX revisions per CLI rebuild for editor-only releases.
  const first = Number(patch) * 100000 + (Number(rebuild) - 1) * 100 + 1;
  const prefix = `${Number(major)}.${Number(minor)}.`;
  if (version !== editor.floeRelease) return `${prefix}${first}`;
  const revision = Number(editor.version.split(".")[2]);
  assert(editor.version === `${prefix}${revision}` && revision >= first && revision < first + 100);
  return editor.version as string;
}
export function assertEditorUpgrade(previous: string, candidate: string) {
  const before = editorVersion(previous).split(".").map(Number);
  const after = editorVersion(candidate).split(".").map(Number);
  const differing = before.findIndex((part, index) => part !== after[index]);
  assert(differing !== -1 && before[differing] < after[differing],
    "Previous extension version must be strictly lower than the candidate");
}
export const asset = `floe-vscode-${release}.vsix`;
const helper = "extension/out/terminateProcess.sh";
const legacyFiles = ["extension.vsixmanifest", "[Content_Types].xml", ...["package.json", "README.md", "out/extension.js", "LICENSE", "THIRD-PARTY-NOTICES", "language-configuration.json", "syntaxes/floe.tmLanguage.json", "snippets/floe.json", "icons/floe-icon.png", "icons/logo.svg"].map(p => `extension/${p}`)].sort();
export const files = [...legacyFiles, helper].sort();
const run = (command: string, args: string[], cwd = repo) => execFileSync(command, args, { cwd, encoding: "utf8" });
export function verifyVsix(path: string, version = release) {
  const entries = run("unzip", ["-Z1", resolve(path)]).trim().split("\n").sort();
  const expected = version !== release && !entries.includes(helper) ? legacyFiles : files;
  assert.deepEqual(entries, expected, "Unexpected or missing VSIX contents");
  const manifest = JSON.parse(run("unzip", ["-p", resolve(path), "extension/package.json"]));
  const metadata = run("zipinfo", ["-l", resolve(path)]).split("\n").filter(line => /^[bcdlps-][rwx-]{9}/.test(line));
  assert.equal(metadata.length, expected.length, "Invalid VSIX metadata");
  if (expected === files) {
    assert(metadata.some(line => line.startsWith("-rwx") && line.endsWith(helper)), "Missing executable language client helper");
  }
  assert(metadata.every(line => line.startsWith("-")), "Non-regular VSIX entry");
  assert.equal(manifest.publisher, "cowgoesmoo");
  assert.equal(manifest.name, "floe");
  assert.equal(manifest.version, editorVersion(version));
  assert.equal(manifest.floeRelease, version);
  assert.equal(manifest.main, "./out/extension.js");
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
  const dir = mkdtempSync(join(tmpdir(), "floe-vsix-reference-"));
  try {
    const reference = join(dir, "current.vsix");
    await packVsix(reference);
    for (const file of files) {
      const selector = file.replaceAll("[", "[[]");
      const actual = execFileSync("unzip", ["-p", resolve(path), selector]);
      const expected = execFileSync("unzip", ["-p", reference, selector]);
      assert(actual.equals(expected), `Stale or modified VSIX entry: ${file}`);
    }
  } finally { rmSync(dir, { recursive: true, force: true }); }
}
export async function packVsix(out: string, version = release) {
  const work = mkdtempSync(join(tmpdir(), "floe-vsix-"));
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
    manifest.version = editorVersion(version); manifest.floeRelease = version;
    writeFileSync(join(extension, "package.json"), JSON.stringify(manifest, null, 2));
    copyFileSync(join(repo, "LICENSE"), join(extension, "LICENSE"));
    // Resolve the language client's shutdown helper beside the installed
    // bundle. Bun otherwise inlines the build machine's node_modules path.
    const build = await Bun.build({
      entrypoints: [join(source, "src/extension.ts")], target: "node", format: "cjs",
      external: ["vscode"], minify: true,
      define: { __dirname: "extensionDirectory" }, banner: "const extensionDirectory = __dirname;",
    });
    assert(build.success, String(build.logs));
    mkdirSync(join(extension, "out"));
    writeFileSync(join(extension, "out/extension.js"), await build.outputs[0].text());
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
    writeFileSync(join(extension, "THIRD-PARTY-NOTICES"), notices);
    writeFileSync(join(work, "[Content_Types].xml"), '<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="md" ContentType="text/markdown"/><Default Extension="json" ContentType="application/json"/><Default Extension="js" ContentType="application/javascript"/><Default Extension="sh" ContentType="application/x-sh"/><Default Extension="vsixmanifest" ContentType="text/xml"/><Default Extension="png" ContentType="image/png"/><Default Extension="svg" ContentType="image/svg+xml"/><Default Extension="" ContentType="text/plain"/></Types>');
    writeFileSync(join(work, "extension.vsixmanifest"), `<?xml version="1.0"?>
<PackageManifest Version="2.0.0" xmlns="http://schemas.microsoft.com/developer/vsx-schema/2011">
  <Metadata>
    <Identity Language="en-US" Version="${manifest.version}" Id="${manifest.name}" Publisher="${manifest.publisher}"/>
    <DisplayName>${Bun.escapeHTML(manifest.displayName)}</DisplayName>
    <Description xml:space="preserve">${Bun.escapeHTML(manifest.description)}</Description>
    <Tags>floe,language server,typescript</Tags><Categories>Programming Languages</Categories><GalleryFlags>Public</GalleryFlags>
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
  const out = resolve(Bun.argv[2] ?? join(repo, "dist/release", asset));
  await packVsix(out);
  console.log(out);
}
