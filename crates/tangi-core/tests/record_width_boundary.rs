#![cfg(feature = "native")]

use std::{fs, path::Path, process::Command};
use tangi_core::build::PackageCompiler;

#[test]
fn adapted_bound_records_keep_extra_own_enumerable_properties() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("foreign.ts"), r#"
export const marker = Symbol('extra');
export function inspect(input: { id: number; label?: string }): string {
  if (Object.hasOwn(input, 'label')) throw Error('undefined label was not omitted');
  const extra = Object.getOwnPropertyDescriptor(input, 'extra');
  const symbol = Object.getOwnPropertyDescriptor(input, marker);
  if (extra?.value !== 42 || !extra.enumerable) throw Error('extra own property lost');
  if (symbol?.value !== 'symbol' || !symbol.enumerable) throw Error('extra symbol lost');
  if (Object.hasOwn(input, 'hidden') || Object.hasOwn(input, 'inherited')) throw Error('copied non-enumerable or inherited property');
  return `${input.id}:${extra.value}`;
}
"#).unwrap();
    let source = r#"
import trusted { inspect } from "./foreign"
type Wider = { id: number, label: Option<string>, extra: number }
export fn relay(input: Wider): string {
    const bound = input
    inspect(bound)
}
"#;
    fs::write(root.join("main.tg"), source).unwrap();
    let compiled = PackageCompiler::new(root.to_owned())
        .in_revision()
        .compile_file(&root.join("main.tg"), source.into());
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
    fs::write(root.join("main.ts"), compiled.code).unwrap();
    fs::write(
        root.join("consumer.ts"),
        r#"
import { relay } from './main.ts';
import { marker } from './foreign.ts';
let ids = 0, labels = 0, extras = 0, symbols = 0;
const input = {
  get id() { if (++ids !== 1) throw Error('repeated id'); return 1; },
  get label(): undefined { if (++labels !== 1) throw Error('repeated label'); return undefined; },
  get extra() { if (++extras !== 1) throw Error('repeated extra'); return 42; },
  get [marker]() { if (++symbols !== 1) throw Error('repeated symbol'); return 'symbol'; },
};
Object.defineProperty(input, 'hidden', { get() { throw Error('read non-enumerable'); } });
Object.setPrototypeOf(input, { get inherited() { throw Error('read inherited'); } });
if (relay(input) !== '1:42') throw Error('bound width conversion');
if (ids !== 1 || labels !== 1 || extras !== 1 || symbols !== 1) throw Error('getter counts');
if (!Object.hasOwn(input, 'label')) throw Error('mutated input');
"#,
    )
    .unwrap();
    let checked = Command::new("bun")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../node_modules/typescript/bin/tsc"))
        .args([
            "--strict",
            "--exactOptionalPropertyTypes",
            "--noUncheckedIndexedAccess",
            "--noEmit",
            "--skipLibCheck",
            "--target",
            "ES2022",
            "--module",
            "esnext",
            "--moduleResolution",
            "bundler",
            "--allowImportingTsExtensions",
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
