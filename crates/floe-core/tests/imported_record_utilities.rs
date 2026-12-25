#![cfg(feature = "native")]

use floe_core::build::PackageCompiler;
use std::{fs, process::Command};

#[test]
fn imported_record_utilities_compile_for_strict_typescript_consumers() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("crm.ts"),
        "export interface Customer { id: number; name: string; nickname: string | null; note?: string | null; }",
    )
    .unwrap();
    let source = r#"
import { Customer } from "./crm"
typealias Editable<T> = Partial<Omit<T, "id">>
typealias Public = Pick<Customer, OneOf<"id", "name">>
export typealias Selected<K> = Pick<Customer, Extract<K, "name">>
export let display(customer: Public) -> string = { customer.name }
export let update(customer: Editable<Customer>) -> Option<string> = { customer.name }
export let nickname(customer: Required<Customer>) -> Option<string> = { customer.nickname }
export let note(customer: Partial<Customer>) -> Settable<string> = { customer.note }
export let partialNickname(customer: Partial<Customer>) -> Option<string> = { customer.nickname }
"#;
    fs::write(root.join("main.fl"), source).unwrap();
    let compiled = PackageCompiler::new(root.to_owned())
        .in_revision()
        .compile_file(&root.join("main.fl"), source.into());
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
    fs::write(root.join("main.ts"), compiled.code).unwrap();
    fs::write(
        root.join("consumer.ts"),
        r#"
import { display, update, nickname, note, partialNickname } from './main';
import type { Selected } from './main';
const selected: Selected<'name' | 'id'> = { name: 'Ada' };
// @ts-expect-error Extract excludes id from the selected keys.
const extra: Selected<'name' | 'id'> = { name: 'Ada', id: 1 };
const label: string = display({ id: 1, name: 'Ada' });
const patch: string | null | undefined = update({});
const absent: string | null | undefined = nickname({ id: 1, name: 'Ada', nickname: null, note: null });
const omittedNote: string | null | undefined = note({});
const clearNote: string | null | undefined = note({ note: null });
const presentNote: string | null | undefined = note({ note: 'hello' });
const omittedNickname: string | null | undefined = partialNickname({});
const nullNickname: string | null | undefined = partialNickname({ nickname: null });
// @ts-expect-error Pick must retain the selected property's type.
display({ id: 1, name: 42 });
// @ts-expect-error Omit must remove the identifier from patch inputs.
update({ id: 1 });
void [label, patch, absent];
"#,
    )
    .unwrap();
    let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules/typescript/bin/tsc");
    let checked = Command::new("bun")
        .arg(tsc)
        .args([
            "--strict",
            "--exactOptionalPropertyTypes",
            "--noEmit",
            "--target",
            "es2022",
            "--module",
            "esnext",
            "--moduleResolution",
            "bundler",
            "--skipLibCheck",
        ])
        .arg(root.join("consumer.ts"))
        .output()
        .unwrap();
    assert!(
        checked.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
}
