use std::process::Command;

#[test]
fn migrated_initializers_preserve_random_call_order_and_optional_payload_identity() {
    let dir = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
    let source = r#"
const seed: number = 4, offset: number = readSeed();
export const saved = inner;
export const first: number = forward(), second: number = Math.random();
function readSeed(): number { return seed; }
function forward(): ReturnValue { return inner() + offset; }
export function inner(): number { return Math.random(); }
type ReturnValue = number;
export interface Data { count: number; value?: string }
export function identity(data: Data): Data { return data; }
export function count(data: Data): number { return data.count; }
"#;
    std::fs::write(dir.path().join("package.json"), "{\"type\":\"module\"}").unwrap();
    std::fs::write(dir.path().join("tsconfig.json"), r#"{"compilerOptions":{"strict":true,"exactOptionalPropertyTypes":true,"target":"ESNext","types":[]}}"#).unwrap();
    std::fs::write(dir.path().join("input.ts"), source).unwrap();
    for args in [
        vec!["migrate", "input.ts"],
        vec!["build", "input.tg", "--emit", "js", "--out-dir", "lib"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_tangi"))
            .current_dir(dir.path())
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let output = Command::new("node").current_dir(dir.path()).args(["--input-type=module", "-e", r#"
import assert from 'node:assert/strict';
import fs from 'node:fs';
import ts from 'typescript';
const original = ts.transpileModule(fs.readFileSync('input.ts', 'utf8'), {compilerOptions: {module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ESNext}}).outputText;
const saved = Math.random;
try {
  const observations = [];
  for (const specifier of ['data:text/javascript,' + encodeURIComponent(original), './lib/input.js']) {
    const calls = [];
    Math.random = () => { const result = (calls.length + 1) / 8; calls.push(result); return result; };
    // Test boundary: module initializers must run after installing the observation hook.
    const api = await import(specifier);
    assert.deepEqual(Object.keys(api).sort(), ['count', 'first', 'identity', 'inner', 'saved', 'second']);
    assert.equal(api.saved, api.inner);
    assert.equal(api.saved.name, 'inner');
    for (const input of [{count: 1}, {count: 2, value: undefined}, {count: 3, value: ''}]) {
      const keys = Object.keys(input);
      assert.equal(api.identity(input), input);
      assert.deepEqual(Object.keys(input), keys);
      assert.equal(api.count(input), input.count);
    }
    observations.push({first: api.first, second: api.second, savedResult: api.saved(), calls});
  }
  assert.deepEqual(observations[0], {first: 4.125, second: 0.25, savedResult: 0.375, calls: [0.125, 0.25, 0.375]});
  assert.deepEqual(observations[1], observations[0]);
} finally { Math.random = saved; }
"#]).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("input.ts")).unwrap(),
        source
    );
}
