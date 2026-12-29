#![cfg(feature = "native")]

//! Opt-in npm integration corpus. Install with
//! `cd experiments/tsrs-interop && bun install --frozen-lockfile`, then run
//! `cargo test -p tangi-core --test foreign_corpus -- --ignored`.

use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
};
use tangi_core::interop::native::Project;

const REFERENCE: &str = r#"
import { API, SignatureKind } from 'typescript/async';
const [root, file, queriesJSON] = process.argv.slice(1);
const source = await Bun.stdin.text();
const api = new API({cwd: root});
try {
const snapshot = await api.createSnapshot({openProjects:[root + '/tsconfig.json']});
const {program,checker} = snapshot.getConfiguredProject(root + '/tsconfig.json');
const shapes = [];
for (const [name, properties] of JSON.parse(queriesJSON)) {
  const offset = source.indexOf('const ' + name) + 'const '.length;
  let type = await checker.getTypeAtPosition(file, offset);
  for (const property of properties) {
    const symbol = await checker.getPropertyOfType(type, property);
    if (!symbol) throw new Error('Missing property: ' + name + '.' + property);
    type = await checker.getTypeOfSymbol(symbol);
  }
  shapes.push({ flags: type.flags, signatures: (await checker.getSignaturesOfType(type, SignatureKind.Call)).length });
}
const diagnostics = (await program.getSemanticDiagnostics(file))
  .map(d => ({code: d.code, start: Buffer.byteLength(source.slice(0, d.pos)),
    end: Buffer.byteLength(source.slice(0, d.end))}));
console.log(JSON.stringify({shapes, diagnostics}));
await snapshot.dispose();
} finally { await api.close(); }
"#;

struct Corpus {
    _dir: tempfile::TempDir,
    root: PathBuf,
    experiment: PathBuf,
}

impl Corpus {
    fn new(legacy: bool) -> Self {
        let experiment = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../experiments/tsrs-interop")
            .canonicalize()
            .unwrap();
        assert!(
            experiment.join("node_modules/typescript").exists(),
            "Install corpus dependencies: cd experiments/tsrs-interop && bun install --frozen-lockfile"
        );
        let dir = tempfile::Builder::new()
            .prefix("foreign-corpus-")
            .tempdir_in(&experiment)
            .unwrap();
        let root = dir.path().to_path_buf();
        let fixture = experiment.join("fixtures/foreign");
        fs::write(root.join("package.json"), r#"{"type":"module"}"#).unwrap();
        fs::write(
            root.join("tsconfig.json"),
            serde_json::to_vec(&json!({
                "extends": fixture.join("tsconfig.base.json"),
                "compilerOptions": {
                    "module": if legacy { "CommonJS" } else { "NodeNext" },
                    "moduleResolution": if legacy { "Node10" } else { "NodeNext" },
                    "types": ["node", "bun"],
                    "paths": {"@foreign/model": [fixture.join("workspace/index.ts")]},
                    "customConditions": if legacy { Value::Null } else { json!(["tangi"]) }
                },
                "files": ["probe.ts"]
            }))
            .unwrap(),
        )
        .unwrap();
        Self {
            _dir: dir,
            root,
            experiment,
        }
    }

    fn package(&self, name: &str, manifest: Value, files: &[(&str, &str)]) {
        let root = self.root.join("node_modules").join(name);
        fs::create_dir_all(&root).unwrap();
        fs::write(
            root.join("package.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        for (name, source) in files {
            let path = root.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, source).unwrap();
        }
    }

    fn check(&self, source: &str, queries: &[(&str, &[&str], u64)], codes: &[u32]) {
        let file = self.root.join("probe.ts");
        // Persisting also lets the reference compiler discover the configured root file.
        fs::write(&file, source).unwrap();
        let query_json = serde_json::to_string(
            &queries
                .iter()
                .map(|(name, path, _)| (name, path))
                .collect::<Vec<_>>(),
        )
        .unwrap();
        let mut child = Command::new("bun")
            .current_dir(&self.experiment)
            .args(["--eval", REFERENCE])
            .arg(&self.root)
            .arg(&file)
            .arg(query_json)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(source.as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "TypeScript reference failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let reference: Value = serde_json::from_slice(&output.stdout).unwrap();
        let mut project = Project::open(&self.root).unwrap();
        let snapshot = project.snapshot(&file, source).unwrap();
        for (index, (name, properties, expected)) in queries.iter().enumerate() {
            let marker = format!("const {name}");
            let byte = source.find(&marker).unwrap() + "const ".len();
            let mut ty = snapshot.type_at(byte).unwrap();
            for property in *properties {
                ty = ty.property(property).unwrap();
            }
            // Require a concrete expected category, not merely agreement on `any`.
            assert_ne!(ty.flags() & expected, 0, "{name}.{properties:?}");
            assert_ne!(
                reference["shapes"][index]["flags"].as_u64().unwrap() & expected,
                0,
                "TypeScript reference shape for {name}.{properties:?}"
            );
            assert_eq!(
                ty.signature_count().unwrap(),
                reference["shapes"][index]["signatures"].as_u64().unwrap() as usize,
                "Callable overload shape for {name}.{properties:?}"
            );
        }
        let diagnostics = snapshot.diagnostics().unwrap();
        let actual: Vec<_> = diagnostics
            .iter()
            .map(|d| (d.code, d.start, d.end))
            .collect();
        let mut actual = actual;
        let mut expected: Vec<_> = reference["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| {
                (
                    d["code"].as_u64().unwrap() as u32,
                    d["start"].as_u64().unwrap() as usize,
                    d["end"].as_u64().unwrap() as usize,
                )
            })
            .collect();
        actual.sort_unstable();
        expected.sort_unstable();
        assert_eq!(
            actual, expected,
            "native diagnostics must match TypeScript byte spans"
        );
        let mut actual_codes: Vec<_> = actual.iter().map(|d| d.0).collect();
        actual_codes.sort_unstable();
        let mut codes = codes.to_vec();
        codes.sort_unstable();
        assert_eq!(actual_codes, codes);
        for diagnostic in diagnostics {
            assert!(!diagnostic.message.is_empty());
            assert!(source.is_char_boundary(diagnostic.start));
            assert!(source.is_char_boundary(diagnostic.end));
        }
    }
}

const STRING: u64 = 32;
const NUMBER: u64 = 64;
const OBJECT: u64 = 1 << 20;

#[test]
#[ignore = "requires bun and experiments/tsrs-interop npm dependencies"]
fn npm_shapes_and_diagnostics_match_typescript() {
    let corpus = Corpus::new(false);
    let mut source =
        fs::read_to_string(corpus.experiment.join("fixtures/foreign/probe.ts")).unwrap();
    source.push_str(
        r#"
import { Buffer } from 'node:buffer';
import { file } from 'bun';
export const nodeBuffer = Buffer.from('hello');
export const nodeSize = nodeBuffer.byteLength;
export const bunFile = file('hello.txt');
export const bunText = bunFile.text();
"#,
    );
    corpus.check(
        &source,
        &[
            ("generic", &["name"], STRING),
            ("generic", &["count"], NUMBER),
            ("stringCall", &[], STRING),
            ("numberCall", &[], NUMBER),
            ("user", &["name"], STRING),
            ("user", &["age"], NUMBER),
            ("app", &["fetch"], OBJECT),
            ("state", &["0", "count"], NUMBER),
            ("state", &["1"], OBJECT),
            ("stateCount", &[], NUMBER),
            ("date", &["getTime"], OBJECT),
            ("formatted", &[], STRING),
            ("workspace", &["name"], STRING),
            ("workspace", &["count"], NUMBER),
            ("row", &["name"], STRING),
            ("drizzleRow", &["name"], STRING),
            ("effectValue", &[], STRING),
            ("aiText", &["then"], OBJECT),
            ("aiStream", &["getReader"], OBJECT),
            ("nodeSize", &[], NUMBER),
            ("bunText", &["then"], OBJECT),
            ("bunFile", &["size"], NUMBER),
        ],
        &[],
    );
    source.push_str(
        r#"
// Astral code point before diagnostics: 𐐀
const wrongNumber: number = 'no';
user.missingProperty;
addDays(new Date(), 'tomorrow');
state[1]({ count: 'wrong' });
app.get('/', c => c.get('unknownVariable'));
"#,
    );
    corpus.check(&source, &[], &[2322, 2339, 2345, 2322, 2769, 2769]);
}

#[test]
#[ignore = "requires bun and experiments/tsrs-interop npm dependencies"]
fn strict_optional_indexing_and_package_inference_match_typescript() {
    let corpus = Corpus::new(false);
    let config_file = corpus.root.join("tsconfig.json");
    let mut config: Value = serde_json::from_slice(&fs::read(&config_file).unwrap()).unwrap();
    config["compilerOptions"]["exactOptionalPropertyTypes"] = json!(true);
    config["compilerOptions"]["noUncheckedIndexedAccess"] = json!(true);
    fs::write(config_file, serde_json::to_vec(&config).unwrap()).unwrap();
    let source = r#"
import { z } from 'zod';
import { useState } from 'react';
import { addDays } from 'date-fns';
const schema = z.discriminatedUnion('kind', [
  z.object({ kind: z.literal('user'), name: z.string() }),
  z.object({ kind: z.literal('count'), count: z.number() }),
]);
const parsed = schema.parse({});
export const label = parsed.kind === 'user' ? parsed.name : parsed.count.toString();
export const count = parsed.kind === 'count' ? parsed.count : 0;
export const state = useState(() => ({ label: 'Ada', count: 1 }));
state[1](previous => ({ label: previous.label, count: previous.count + 1 }));
export const inferred = state[0].count;
export const lazy = useState<string>();
export const date = addDays(new Date(), 1);
interface Options { label?: string }
const omitted: Options = {};
const present: Options = { label: 'Ada' };
const invalid: Options = { label: undefined };
declare const rows: Array<{ name: string }>;
export const indexed = rows[0];
const unsafe: { name: string } = rows[0];
declare const dictionary: Record<string, number>;
const unsafeEntry: number = dictionary['absent'];
"#;
    corpus.check(
        source,
        &[
            ("label", &[], STRING),
            ("count", &[], NUMBER),
            ("state", &["0", "label"], STRING),
            ("inferred", &[], NUMBER),
            ("lazy", &["1"], OBJECT),
            ("date", &["getTime"], OBJECT),
            ("indexed", &[], 134_217_728),
        ],
        &[2375, 2322, 2322],
    );
}

#[test]
#[ignore = "requires bun and experiments/tsrs-interop npm dependencies"]
fn package_conditions_match_typescript() {
    let corpus = Corpus::new(false);
    corpus.package(
        "corpus-conditions",
        json!({
            "name": "corpus-conditions", "type": "module", "exports": {
                ".": {"tangi": {"types": "./tangi.d.ts"}, "types": "./fallback.d.ts"},
                "./nested": {"types": "./nested.d.ts"}
            }
        }),
        &[
            (
                "tangi.d.ts",
                "export declare const selected: { custom: string };",
            ),
            (
                "fallback.d.ts",
                "export declare const selected: { fallback: number };",
            ),
            ("nested.d.ts", "export { selected } from './tangi.js';"),
        ],
    );
    corpus.check("import { selected } from 'corpus-conditions';\nimport { selected as nested } from 'corpus-conditions/nested';\nexport const condition = selected.custom;\nexport const reexport = nested.custom;\n", &[("condition", &[], STRING), ("reexport", &[], STRING)], &[]);
}

#[test]
#[ignore = "requires bun and experiments/tsrs-interop npm dependencies"]
fn package_types_versions_match_typescript() {
    let corpus = Corpus::new(true);
    corpus.package(
        "corpus-versions",
        json!({
            "name": "corpus-versions", "types": "index.d.ts",
            "typesVersions": {">=7.0": {"*": ["modern/*"]}}
        }),
        &[
            (
                "index.d.ts",
                "export declare const selected: { legacy: number };",
            ),
            (
                "modern/index.d.ts",
                "export declare const selected: { modern: string };",
            ),
        ],
    );
    corpus.check(
        "import { selected } from 'corpus-versions';\nexport const versioned = selected.modern;\n",
        &[("versioned", &[], STRING)],
        &[],
    );
}

#[cfg(unix)]
#[test]
#[ignore = "requires bun and experiments/tsrs-interop npm dependencies"]
fn linked_workspace_reexport_matches_typescript() {
    let corpus = Corpus::new(false);
    let package = corpus.root.join("packages/model");
    fs::create_dir_all(&package).unwrap();
    fs::write(
        package.join("package.json"),
        r#"{"name":"@local/model","type":"module","exports":{".":{"types":"./index.d.ts"}}}"#,
    )
    .unwrap();
    fs::write(
        package.join("index.d.ts"),
        "export { identity } from './identity.js';",
    )
    .unwrap();
    fs::write(
        package.join("identity.d.ts"),
        "export declare function identity<T>(arg:T):T;",
    )
    .unwrap();
    let scope = corpus.root.join("node_modules/@local");
    fs::create_dir_all(&scope).unwrap();
    std::os::unix::fs::symlink(package, scope.join("model")).unwrap();
    corpus.check(
        "import {identity} from '@local/model'; export const linked = identity({ id: 1 });",
        &[("linked", &["id"], NUMBER)],
        &[],
    );
}
