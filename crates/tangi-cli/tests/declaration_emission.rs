use std::{fs, path::Path, process::Command};

#[test]
fn public_contracts_survive_all_brand_default_and_optional_field_combinations() {
    use std::fmt::Write;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("package.json"), r#"{"type":"module"}"#).unwrap();
    let mut source =
        String::from("export brand Key = string\nexport fn identity<T>(value: T): T { value }\n");
    let mut consumer = String::from("import * as api from './types/index.js';\n");
    let mut runtime = String::from("import * as api from './runtime/index.js';\n");
    for mask in 0..8 {
        let key = if mask & 1 == 0 { "string" } else { "Key" };
        let default = if mask & 2 == 0 { "" } else { " = 4" };
        let note = if mask & 4 == 0 {
            "string"
        } else {
            "Option<string>"
        };
        writeln!(source, "#[derive(Eq, Patch)]\nexport struct Row{mask} {{ key: {key}, limit: number{default}, note: {note} }}\nexport const wire{mask} = Codec.derive<Mutation<Row{mask}>>({{ format: \"plain\" }})").unwrap();
        writeln!(consumer, "declare const row{mask}: api.Row{mask};\nconst value{mask}: api.Row{mask} = api.identity(row{mask});\nconst text{mask}: string = value{mask}.key;").unwrap();
        if mask & 1 != 0 {
            writeln!(consumer, "// @ts-expect-error a raw string is not a branded key\nconst wrong{mask}: api.Row{mask}['key'] = 'unvalidated';").unwrap();
        }
        if mask & 4 != 0 {
            writeln!(consumer, "// @ts-expect-error an omitted note must be handled\nconst required{mask}: string = value{mask}.note;").unwrap();
        } else {
            writeln!(consumer, "const required{mask}: string = value{mask}.note;").unwrap();
        }
        let limit = if mask & 2 == 0 { ", limit: 4" } else { "" };
        let label = if mask & 4 == 0 { ", note: 'ok'" } else { "" };
        writeln!(runtime, "{{ const result = api.wire{mask}.decode({{ key: 'id'{limit}{label} }}); if (!result.ok || api.Row{mask}(result.value).limit !== 4 || api.wire{mask}.encode(result.value).key !== 'id') throw Error('case {mask}: ' + JSON.stringify(result)); }}").unwrap();
    }
    fs::write(root.join("src/index.tg"), source).unwrap();
    build(root, "dts", "types");
    build(root, "js", "runtime");
    assert_eq!(
        fs::read(root.join("types/index.d.ts")).unwrap(),
        fs::read(root.join("runtime/index.d.ts")).unwrap()
    );
    fs::write(root.join("consumer.ts"), consumer).unwrap();
    fs::write(root.join("exercise.js"), runtime).unwrap();
    let tsc = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../node_modules/typescript/bin/tsc");
    assert!(
        Command::new("node")
            .current_dir(root)
            .arg(tsc)
            .args([
                "--noEmit",
                "--strict",
                "--module",
                "nodenext",
                "--target",
                "es2022",
                "consumer.ts"
            ])
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("node")
            .current_dir(root)
            .arg("exercise.js")
            .status()
            .unwrap()
            .success()
    );
}

fn build(root: &Path, mode: &str, output: &str) {
    let result = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root)
        .args([
            "build",
            "src/index.tg",
            "--emit",
            mode,
            "--out-dir",
            output,
            "--root-dir",
            "src",
        ])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}

#[test]
fn declaration_only_matches_deployment_without_publishing_runtime() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("package.json"), r#"{"type":"module"}"#).unwrap();
    fs::write(
        root.join("src/index.tg"),
        "export fn twice(value: number): number { value * 2 }\n",
    )
    .unwrap();
    build(root, "dts", "types");
    let declaration_stamp = fs::metadata(root.join("types/index.d.ts"))
        .unwrap()
        .modified()
        .unwrap();
    let map_stamp = fs::metadata(root.join("types/index.d.ts.map"))
        .unwrap()
        .modified()
        .unwrap();
    build(root, "dts", "types");
    assert_eq!(
        fs::metadata(root.join("types/index.d.ts"))
            .unwrap()
            .modified()
            .unwrap(),
        declaration_stamp
    );
    assert_eq!(
        fs::metadata(root.join("types/index.d.ts.map"))
            .unwrap()
            .modified()
            .unwrap(),
        map_stamp
    );
    build(root, "js", "runtime");
    assert_eq!(
        fs::read_to_string(root.join("types/index.d.ts")).unwrap(),
        fs::read_to_string(root.join("runtime/index.d.ts")).unwrap()
    );
    assert!(!root.join("types/index.js").exists());
    assert!(!root.join("types/index.ts").exists());
    let map: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join("types/index.d.ts.map")).unwrap()).unwrap();
    assert_eq!(map["file"], "index.d.ts");
    assert_eq!(map["sources"][0], "../src/index.tg");
    assert!(!map["mappings"].as_str().unwrap().is_empty());
    assert!(
        map.get("sourcesContent").is_none()
            || map["sourcesContent"]
                .as_array()
                .unwrap()
                .iter()
                .all(serde_json::Value::is_null)
    );
    let runtime_before = fs::read(root.join("runtime/index.js")).unwrap();
    fs::write(
        root.join("src/index.tg"),
        "export fn twice(value: number): number { value * 3 }\n",
    )
    .unwrap();
    build(root, "dts", "runtime");
    assert_eq!(
        fs::read(root.join("runtime/index.js")).unwrap(),
        runtime_before
    );
    build(root, "js", "runtime");
    assert_ne!(
        fs::read(root.join("runtime/index.js")).unwrap(),
        runtime_before
    );
}

#[test]
fn companion_checks_explicit_source_imports_without_publishing_sibling_implementations() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(
        root.join("src/helper.tg"),
        "export fn twice(n: number): number { n * 2 }\n",
    )
    .unwrap();
    fs::write(
        root.join("src/index.tg"),
        "import { twice } from \"./helper.tg\"\nexport const answer = twice(21)\n",
    )
    .unwrap();
    build(root, "ts", "out");
    assert!(
        fs::read_to_string(root.join("out/index.ts"))
            .unwrap()
            .contains("./helper.tg")
    );
    assert!(!root.join("out/helper.ts").exists());
}

#[test]
fn typescript_companion_points_to_its_own_declaration_map() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("package.json"), r#"{"type":"module"}"#).unwrap();
    fs::write(
        root.join("src/index.tg"),
        "export fn twice(value: number): number { value * 2 }\n",
    )
    .unwrap();
    build(root, "ts", "generated");
    let declaration = fs::read_to_string(root.join("generated/index.d.tg.ts")).unwrap();
    assert!(declaration.contains("sourceMappingURL=index.d.tg.ts.map"));
    let map: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join("generated/index.d.tg.ts.map")).unwrap())
            .unwrap();
    assert_eq!(map["file"], "index.d.tg.ts");
    assert_eq!(map["sources"][0], "../src/index.tg");
}

#[test]
#[cfg(unix)]
fn api_discovers_unbuilt_source_exports_and_subpaths() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let resolved = Command::new("node")
        .current_dir(repository)
        .args(["-p", "require.resolve('typescript/package.json')"])
        .output()
        .unwrap();
    assert!(
        resolved.status.success(),
        "repository TypeScript dependency required"
    );
    let manifest = String::from_utf8(resolved.stdout).unwrap();
    fs::create_dir(root.join("node_modules")).unwrap();
    std::os::unix::fs::symlink(
        Path::new(manifest.trim()).parent().unwrap(),
        root.join("node_modules/typescript"),
    )
    .unwrap();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("package.json"), r#"{"type":"module","exports":{".":{"source":"./src/index.tg","types":"./dist/index.d.ts","import":"./dist/index.js"},"./math":{"source":"./src/math.tg","types":"./dist/math.d.ts"}}}"#).unwrap();
    fs::write(root.join("src/index.tg"), concat!(
        "export fn identity(value: number): number { value }\n#[class]\nexport struct Profile { name: string }\nimpl Profile { export fn label(self): string { self.name } }\n#[derive(Patch)]\nexport struct Row { title: string }\n",
        "export type Team = \"mobility\" | \"attack\" | \"defense\"\nexport struct Mobile { speed: number }\nexport struct Flat { strength: number }\nexport fn createRoster(team: \"mobility\"): Mobile;\nexport fn createRoster(team: \"attack\" | \"defense\"): Flat;\nexport fn createRoster(team: Team) { match team { \"mobility\" -> Mobile { speed: 3 }, \"attack\" | \"defense\" -> Flat { strength: 8 } } }\n"
    )).unwrap();
    fs::write(
        root.join("src/math.tg"),
        "export fn twice(value: number): number { value * 2 }\n",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root)
        .args(["api", "snapshot"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let snapshot: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join("tangi-api.json")).unwrap()).unwrap();
    assert_eq!(snapshot["entries"]["."], "src/index.tg.d.ts");
    assert_eq!(snapshot["entries"]["./math"], "src/math.tg.d.ts");
    assert!(
        snapshot["files"]["src/math.tg.d.ts"]
            .as_str()
            .unwrap()
            .contains("twice")
    );
    assert!(!root.join("dist").exists());
    build(root, "dts", "types");
    fs::write(
        root.join("barrel.ts"),
        "export { identity, Profile, Row, createRoster } from './types/index.js';\n",
    )
    .unwrap();
    fs::write(root.join("consumer.tsx"), "import { identity, Profile, Row, createRoster } from './barrel.js';\nidentity(1);\ndeclare const profile: Profile;\nprofile.name;\nprofile.label();\nRow.patch;\nnew Profile({ name: \"visitor\" });\ncreateRoster('mobility').speed;\ncreateRoster('attack').strength;\n").unwrap();
    let navigation = Command::new("node")
        .current_dir(root)
        .args(["-e", r#"
const ts = require('typescript');
const fs = require('node:fs');
const path = require('node:path');
const file = path.resolve('consumer.tsx');
const text = fs.readFileSync(file, 'utf8');
const host = {
  getScriptFileNames: () => [file],
  getScriptVersion: () => '0',
  getScriptSnapshot: p => fs.existsSync(p) ? ts.ScriptSnapshot.fromString(fs.readFileSync(p, 'utf8')) : undefined,
  getCurrentDirectory: () => process.cwd(),
  getCompilationSettings: () => ({ strict: true, module: ts.ModuleKind.NodeNext, moduleResolution: ts.ModuleResolutionKind.NodeNext, jsx: ts.JsxEmit.Preserve }),
  getDefaultLibFileName: o => ts.getDefaultLibFilePath(o),
  fileExists: ts.sys.fileExists,
  readFile: ts.sys.readFile,
  readDirectory: ts.sys.readDirectory,
  directoryExists: ts.sys.directoryExists,
  realpath: ts.sys.realpath
};
const service = ts.createLanguageService(host);
function definitionAt(position, expected) {
  const definitions = service.getDefinitionAtPosition(file, position);
  if (!definitions?.length) throw Error('missing definition: ' + expected);
  // Match tsserver's project-level go-to-definition mapping. The raw
  // language service returns the declaration before the project maps it.
  const definition = definitions.map(d => ts.getMappedDocumentSpan(d, service.getSourceMapper(), ts.sys.fileExists))
    .find(d => d?.fileName.endsWith('/src/index.tg'));
  if (!definition) throw Error(expected + ': ' + JSON.stringify(definitions));
  const source = fs.readFileSync(definition.fileName, 'utf8');
  const selected = source.slice(definition.textSpan.start, definition.textSpan.start + definition.textSpan.length);
  if (!selected.includes(expected)) throw Error(expected + ': ' + JSON.stringify(definition) + ': ' + selected);
}
definitionAt(text.lastIndexOf('identity') + 1, 'identity');
definitionAt(text.indexOf('profile.name') + 'profile.'.length + 1, 'name');
definitionAt(text.indexOf('profile.label') + 'profile.'.length + 1, 'label');
// Constructors and derive members have no handwritten member; their source
// responsibility is the annotated declaration, not a synthetic TS artifact.
definitionAt(text.lastIndexOf('Profile') + 1, 'Profile');
definitionAt(text.indexOf('Row.patch') + 'Row.'.length + 1, 'Row');
definitionAt(text.indexOf("createRoster('mobility')") + 1, 'createRoster');
const overloadInfo = service.getQuickInfoAtPosition(file, text.indexOf("createRoster('mobility')") + 1);
if (!ts.displayPartsToString(overloadInfo?.displayParts).includes('Mobile')) throw Error('lost overload result');
"#])
        .output()
        .unwrap();
    assert!(
        navigation.status.success(),
        "{}",
        String::from_utf8_lossy(&navigation.stderr)
    );
}

#[test]
fn declaration_emit_rejects_an_unnameable_foreign_inferred_export() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("package.json"), r#"{"type":"module"}"#).unwrap();
    fs::write(
        root.join("src/foreign.ts"),
        "const key = Symbol();\nexport const value = { [key]: true };\n",
    )
    .unwrap();
    fs::write(
        root.join("src/index.tg"),
        "import { value } from \"./foreign\"\nexport fn reveal() { value }\n",
    )
    .unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root)
        .args([
            "build",
            "src/index.tg",
            "--emit",
            "dts",
            "--out-dir",
            "types",
            "--root-dir",
            "src",
        ])
        .output()
        .unwrap();
    assert!(
        !result.status.success(),
        "unnameable foreign export was silently widened"
    );
    assert!(!root.join("types/index.d.ts").exists());
    assert!(!root.join("types/index.js").exists());
}
