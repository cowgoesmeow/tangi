#![cfg(feature = "native")]

use floe_core::build::PackageCompiler;
use std::{fs, process::Command};

#[test]
fn private_defaults_keep_producer_scope_and_consumer_evaluation_order() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("effects.ts"), "export const limit = 4; export const events: number[] = []; export function record(value: number): number { events.push(value); return value; }").unwrap();
    let files = [
        (
            "producer",
            r#"
import { record, limit as importedLimit } from "./effects.ts"
let timeout = 30
let next() -> number = { record(timeout) }
type Inner = { n: number = 7 }
type Config = {
    input: number,
    delay: number = next(),
    retries: number = record(3),
    nested: Inner = Inner {},
    limit: number = importedLimit,
    optional: Settable<string> = Unchanged,
}
export typealias Settings = Config
"#,
        ),
        (
            "middle",
            r#"
import { Settings as Private } from "./producer"
export typealias Forward = Private
"#,
        ),
        ("barrel", "export { Forward as Public } from \"./middle\""),
        (
            "main",
            r#"
import { record } from "./effects.ts"
import { Settings as Renamed } from "./producer"
import { Public as RenamedAgain } from "./barrel"
import { Settings as OtherName } from "./producer"
let timeout = 900
let importedLimit = 999
let next() -> number = { timeout }
type Config = { unrelated: string }
typealias Local = RenamedAgain
typealias Combined = Renamed & OtherName
export let combined() = { Combined { input: record(14) } }
export let omitted() = { Renamed { input: record(8) } }
export let forwarded() = { Local { input: record(9) } }
export let explicit() = { RenamedAgain { input: record(10), delay: record(11), retries: record(12), optional: Unchanged } }
export let spread() = {
    let seed = Renamed { input: record(20), delay: 21, retries: 22 }
    RenamedAgain { input: record(23), ..seed }
}
export let consumer() -> number = { next() }
"#,
        ),
    ];
    for (name, source) in files {
        fs::write(root.join(format!("{name}.fl")), source).unwrap();
    }
    let compiler = PackageCompiler::new(root.to_owned()).in_revision();
    for (name, source) in files {
        let output = compiler.compile_file(&root.join(format!("{name}.fl")), source.into());
        assert!(
            !output.has_errors(),
            "{name}: {:?}\n{}",
            output.diagnostics,
            output.code
        );
        fs::write(root.join(format!("{name}.ts")), output.code).unwrap();
    }
    fs::write(root.join("driver.ts"), r#"
import { events } from './effects.ts';
import { omitted, forwarded, explicit, spread, consumer, combined } from './main.ts';
function expectEvents(expected: number[]) {
  if (JSON.stringify(events) !== JSON.stringify(expected)) throw Error(`events: ${events}, expected: ${expected}`);
  events.length = 0;
}
expectEvents([]);
for (let i = 0; i < 2; i++) {
  const value = omitted();
  if (value.delay !== 30 || value.retries !== 3 || Object.hasOwn(value, 'optional')) throw Error('private default scope');
  if (value.limit !== 4) throw Error('imported producer constant');
  if (value.nested.n !== 7) throw Error('nested producer default');
  expectEvents([8, 30, 3]);
}
const through = forwarded();
if (through.delay !== 30 || through.retries !== 3) throw Error('forwarded defaults');
expectEvents([9, 30, 3]);
const supplied = explicit();
if (supplied.delay !== 11 || supplied.retries !== 12 || Object.hasOwn(supplied, 'optional')) throw Error('explicit defaults');
expectEvents([10, 11, 12]);
const copied = spread();
if (copied.input !== 23 || copied.delay !== 21 || copied.retries !== 22) throw Error('spread');
expectEvents([20, 23]);
const intersection = combined();
if (intersection.delay !== 30 || intersection.retries !== 3) throw Error('aliased intersection defaults');
expectEvents([14, 30, 3]);
if (consumer() !== 900) throw Error('consumer capture');
"#).unwrap();
    let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules/typescript/bin/tsc");
    let checked = Command::new("bun")
        .arg(tsc)
        .args([
            "--strict",
            "--exactOptionalPropertyTypes",
            "--noEmit",
            "--skipLibCheck",
            "--allowImportingTsExtensions",
            "--target",
            "ES2022",
            "--module",
            "ESNext",
            "--moduleResolution",
            "bundler",
        ])
        .arg(root.join("driver.ts"))
        .output()
        .unwrap();
    assert!(
        checked.status.success(),
        "{}{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
    let ran = Command::new("bun")
        .arg(root.join("driver.ts"))
        .output()
        .unwrap();
    assert!(
        ran.status.success(),
        "{}{}",
        String::from_utf8_lossy(&ran.stdout),
        String::from_utf8_lossy(&ran.stderr)
    );
}
