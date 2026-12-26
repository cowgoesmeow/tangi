#![cfg(feature = "native")]

use floe_core::build::PackageCompiler;
use std::path::Path;

fn tsc(root: &Path, args: &[&str], entry: &str) {
    let compiler = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules/typescript/bin/tsc");
    let output = std::process::Command::new("node")
        .arg(compiler)
        .args(["--strict", "--skipLibCheck", "--target", "esnext", "--module", "esnext", "--moduleResolution", "bundler"])
        .args(args)
        .arg(entry)
        .current_dir(root)
        .output()
        .unwrap();
    assert!(output.status.success(), "{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
}

#[test]
fn mixed_explicit_generics_and_async_adoption_preserve_consumers() {
    let root = tempfile::tempdir().unwrap();
    let producer = r#"
export fn pair<T>(left: T, right) { (left, right) }
export async fn adopt<T>(value: T): T { value }
export fn wrap<T>(value: T) { adopt(value) }
export fn localPair(): (string, number) { pair<string>("hello", 42) }
export fn localForward(value: Promise<string>): Promise<string> { adopt(value) }
export fn localWrapped(value: Promise<string>): Promise<string> { wrap(value) }
export fn localFullPair(): (string, number) { pair<string, number>("hello", 42) }
export fn localNested(value: Promise<Promise<string>>): Promise<string> { adopt(value) }
export fn localNestedWrapped(value: Promise<Promise<string>>): Promise<string> { wrap(value) }
"#;
    std::fs::write(root.path().join("producer.fl"), producer).unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let output = compiler.compile_file(&root.path().join("producer.fl"), producer.into());
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    std::fs::write(root.path().join("producer.ts"), output.code).unwrap();
    let consumer = r#"
import { pair, adopt, wrap } from "./producer.fl"
export fn importedPair(): (string, number) { pair<string>("hello", 42) }
export fn forward(value: Promise<string>): Promise<string> { adopt(value) }
export fn wrapped(value: Promise<string>): Promise<string> { wrap(value) }
export fn importedFullPair(): (string, number) { pair<string, number>("hello", 42) }
export fn importedNested(value: Promise<Promise<string>>): Promise<string> { adopt(value) }
export fn importedNestedWrapped(value: Promise<Promise<string>>): Promise<string> { wrap(value) }
"#;
    let output = compiler.compile_file(&root.path().join("floe_consumer.fl"), consumer.into());
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    std::fs::write(root.path().join("floe_consumer.ts"), output.code.replace("./producer.fl", "./producer")).unwrap();
    let strict = r#"
import { pair, adopt, wrap, localPair, localForward, localWrapped } from './producer';
import { importedPair, forward, wrapped } from './floe_consumer';
const inferred: readonly [string, number] = pair('hello', 42);
const partial: readonly [string, unknown] = pair<string>('hello', 42);
const explicit: readonly [string, number] = pair<string, number>('hello', 42);
const local: readonly [string, number] = localPair();
const imported: readonly [string, number] = importedPair();
const value = Promise.resolve('hello');
const adopted: Promise<string> = adopt(value);
const explicitAdopted: Promise<string> = adopt<Promise<string>>(value);
const wrappedValue: Promise<string> = wrap(value);
const localResult: Promise<string> = localForward(value);
const localWrappedResult: Promise<string> = localWrapped(value);
const forwarded: Promise<string> = forward(value);
const wrappedResult: Promise<string> = wrapped(value);
declare const nested: Promise<Promise<string>>;
const deeplyAdopted: Promise<string> = adopt(nested);
const deeplyWrapped: Promise<string> = wrap(nested);
const thenable: Promise<string> = adopt({ then(resolve: (value: string) => unknown) { resolve('hello'); } });
// @ts-expect-error async adoption does not nest promises
const wrong: Promise<Promise<string>> = adopt(value);
// @ts-expect-error wrapper must retain adoption
const wrongWrapped: Promise<Promise<string>> = wrap(value);
// @ts-expect-error fully specified inputs remain checked
pair<string, number>('hello', false);
"#;
    std::fs::write(root.path().join("consumer.ts"), strict).unwrap();
    tsc(root.path(), &["--noEmit"], "consumer.ts");
    tsc(root.path(), &["--declaration", "--emitDeclarationOnly", "--outDir", "declarations"], "consumer.ts");
    std::fs::write(root.path().join("declarations/consumer.ts"), strict).unwrap();
    tsc(&root.path().join("declarations"), &["--noEmit"], "consumer.ts");
    tsc(root.path(), &["--outDir", "runtime"], "floe_consumer.ts");
    std::fs::write(root.path().join("runtime/package.json"), "{\"type\":\"module\"}").unwrap();
    let runtime = r#"
import { pair, adopt, wrap, localForward, localWrapped } from './producer.js';
import { importedPair, forward, wrapped } from './floe_consumer.js';
import assert from 'node:assert/strict';
assert.deepEqual(pair('hello', 42), ['hello', 42]);
assert.deepEqual(importedPair(), ['hello', 42]);
for (const fn of [adopt, wrap, localForward, localWrapped, forward, wrapped]) {
  const payload = { id: 1 };
  assert.equal(await fn(Promise.resolve(payload)), payload);
  assert.equal(await fn({ then(resolve) { resolve(Promise.resolve(payload)); } }), payload);
  const error = new Error('rejected');
  await assert.rejects(fn(Promise.reject(error)), value => value === error);
}
"#;
    // Node's ESM resolver requires extensions in emitted relative imports.
    let emitted = root.path().join("runtime/floe_consumer.js");
    let code = std::fs::read_to_string(&emitted).unwrap();
    std::fs::write(emitted, code.replace("\"./producer\"", "\"./producer.js\"")).unwrap();
    std::fs::write(root.path().join("runtime/check.mjs"), runtime).unwrap();
    let output = std::process::Command::new("node").arg("check.mjs").current_dir(root.path().join("runtime")).output().unwrap();
    assert!(output.status.success(), "{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
}

#[test]
fn trailing_arguments_preserve_empty_literals_and_contextual_partial_applications() {
    let root = tempfile::tempdir().unwrap();
    let source = r#"
export fn pair<T>(left: T, right) { (left, right) }
export fn emptyPair() { pair<string>("hello", []) }
export fn partial(): (number) -> (string, number) { pair<string>("hello", _) }
export fn fullyExplicit(): (number) -> (string, number) { pair<string, number>("hello", _) }
"#;
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let output = compiler.compile_file(&root.path().join("producer.fl"), source.into());
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    std::fs::write(root.path().join("producer.ts"), output.code).unwrap();
    let consumer = r#"
import { emptyPair, partial, fullyExplicit } from './producer';
const empty: readonly [string, unknown[]] = emptyPair();
const contextual: readonly [string, number] = partial()(42);
const explicit: readonly [string, number] = fullyExplicit()(42);
// @ts-expect-error empty literal inference must not invent a numeric payload
const wrongEmpty: readonly [string, number[]] = emptyPair();
// @ts-expect-error the contextual partial application retains its argument type
partial()('wrong');
"#;
    std::fs::write(root.path().join("consumer.ts"), consumer).unwrap();
    tsc(root.path(), &["--noEmit"], "consumer.ts");
    tsc(
        root.path(),
        &["--declaration", "--emitDeclarationOnly", "--outDir", "declarations"],
        "producer.ts",
    );
    std::fs::write(root.path().join("declarations/consumer.ts"), consumer).unwrap();
    tsc(&root.path().join("declarations"), &["--noEmit"], "consumer.ts");
}

#[test]
fn unresolved_or_unrepresentable_trailing_arguments_report_diagnostics() {
    let root = tempfile::tempdir().unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    for source in [
        r#"
fn pair<T>(left: T, right) { (left, right) }
const partial = pair<string>("hello", _)
"#,
        r#"
fn pair<T>(left: T, right) { (left, right) }
fn optional(value: number = 1): number { value }
const result = pair<string>("hello", optional)
"#,
    ] {
        let output = compiler.compile_file(&root.path().join("invalid.fl"), source.into());
        assert!(output.has_errors(), "unsupported trailing argument was emitted");
        let diagnostic = output
            .diagnostics
            .iter()
            .find(|diagnostic| {
                diagnostic.message == "cannot infer a representable trailing type argument"
            })
            .unwrap_or_else(|| panic!("{:?}", output.diagnostics));
        assert!(
            source[diagnostic.span.start..diagnostic.span.end].starts_with("pair<string>"),
            "{diagnostic:?}"
        );
    }
}
