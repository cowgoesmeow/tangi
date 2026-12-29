#![cfg(feature = "native")]

use std::{fs, process::Command};
use tangi_core::build::PackageCompiler;

const DECLARATION: &str = r#"
export function select<T, U>(options: {
  query?: ((context: { meta: Record<string, unknown> }) => T) | symbol;
  select?: (value: T) => U;
}): U {
  if (typeof options.query !== 'function' || !options.select) throw Error('missing callback');
  return options.select(options.query({ meta: {} }));
}
export function callbackFor<T>(options: { query: () => T; select?: (value: T) => number }) {
  return options;
}
"#;

const SOURCE: &str = r#"
import trusted { select, callbackFor } from "./foreign"
export fn nextId() {
  select({ query: () => ({ id: 7, name: "Ada" }), select: (person) => person.id + 1 })
}
export fn identity() {
  select({ query: () => ({ id: 7, name: "Ada" }), select: (person) => (person.id) })
}
export fn callback() {
  callbackFor({ query: () => ({ id: 7 }), select: (person) => person.id + 1 }).select
}
"#;

#[test]
fn grouped_generic_callback_producers_preserve_inference_and_strict_exports() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("foreign.ts"), DECLARATION).unwrap();
    fs::write(root.join("main.tg"), SOURCE).unwrap();
    let compiled = PackageCompiler::new(root.to_owned())
        .in_revision()
        .compile_file(&root.join("main.tg"), SOURCE.into());
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
    fs::write(root.join("main.ts"), compiled.code).unwrap();
    fs::write(root.join("consumer.ts"), r#"
import { nextId, identity, callback } from './main';
type Equal<A, B> = (<T>() => T extends A ? 1 : 2) extends (<T>() => T extends B ? 1 : 2) ? true : false;
type Assert<T extends true> = T;
type Contracts = [Assert<Equal<typeof nextId, () => number>>, Assert<Equal<typeof identity, () => number>>];
// @ts-expect-error Generic callback result must not become any.
const wrong: string = nextId();
const select = callback()!;
const selected: number = select({ id: 7 });
// @ts-expect-error The optional callback retains its input contract.
select({ id: 'wrong' });
// @ts-expect-error The optional callback result must not become any.
const wrongSelected: string = select({ id: 7 });
if (selected !== 8) throw Error('incorrect optional callback result');
if (nextId() !== 8 || identity() !== 7) throw Error('incorrect generic result');
"#).unwrap();
    let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules/typescript/bin/tsc");
    let checked = Command::new("bun")
        .arg(tsc)
        .args([
            "--noEmit",
            "--strict",
            "--skipLibCheck",
            "--target",
            "ES2022",
            "--module",
            "ESNext",
            "--moduleResolution",
            "bundler",
        ])
        .arg(root.join("consumer.ts"))
        .output()
        .unwrap();
    assert!(
        checked.status.success(),
        "{}{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
    let ran = Command::new("bun")
        .arg(root.join("consumer.ts"))
        .output()
        .unwrap();
    assert!(
        ran.status.success(),
        "{}{}",
        String::from_utf8_lossy(&ran.stdout),
        String::from_utf8_lossy(&ran.stderr)
    );
}

#[test]
fn grouped_generic_callback_producers_reject_unknown_fields() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("foreign.ts"), DECLARATION).unwrap();
    let source = SOURCE.replace("person.id + 1", "person.missing");
    fs::write(root.join("main.tg"), &source).unwrap();
    let compiled = PackageCompiler::new(root.to_owned())
        .in_revision()
        .compile_file(&root.join("main.tg"), source);
    assert!(compiled.has_errors());
    assert!(
        compiled
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message.contains("missing")),
        "{:?}",
        compiled.diagnostics
    );
    assert!(
        !compiled
            .diagnostics
            .iter()
            .any(|diagnostic| matches!(diagnostic.code.as_deref(), Some("E009" | "E051"))),
        "{:?}",
        compiled.diagnostics
    );
}
