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
export fn display(customer: Public): string { customer.name }
export fn update(customer: Editable<Customer>): Option<string> { customer.name }
export fn nickname(customer: Required<Customer>): string | null { customer.nickname }
export fn note(customer: Partial<Customer>): Option<string | null> { customer.note }
export fn partialNickname(customer: Partial<Customer>): Option<string | null> { customer.nickname }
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
const patch: string | undefined = update({});
const absent: string | null = nickname({ id: 1, name: 'Ada', nickname: null, note: null });
// @ts-expect-error a required nullable field is not an optional string.
const missingNull: string | undefined = nickname({ id: 1, name: 'Ada', nickname: null, note: null });
// @ts-expect-error a required nullable field cannot be omitted.
nickname({ id: 1, name: 'Ada', note: null });
const omittedNote: string | null | undefined = note({});
const clearNote: string | null | undefined = note({ note: null });
const presentNote: string | null | undefined = note({ note: 'hello' });
const omittedNickname: string | null | undefined = partialNickname({});
const nullNickname: string | null | undefined = partialNickname({ nickname: null });
// @ts-expect-error reading an optional nullable field preserves present null.
const droppedNull: string | undefined = note({});
// @ts-expect-error reading an optional nullable field preserves absence.
const droppedAbsence: string | null = partialNickname({});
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

#[test]
fn configured_typescript_libs_do_not_hide_record_utility_checks_or_user_shadows() {
    // Keep the fixture below this workspace so TypeScript's normal ancestor
    // lookup finds the installed compiler and its real standard library.
    let dir = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
    let root = dir.path();
    fs::write(
        root.join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true,"target":"ES2022","module":"ESNext","moduleResolution":"bundler","lib":["ES2022"],"types":[]}}"#,
    )
    .unwrap();
    fs::write(
        root.join("crm.ts"),
        "export interface Customer { id: number; name: string; }",
    )
    .unwrap();
    let source = r#"
import { Customer } from "./crm"
typealias Public = Pick<Customer, "name">
export fn display(customer: Public): string { customer.name }
"#;
    let path = root.join("main.fl");
    fs::write(&path, source).unwrap();
    let compiled = PackageCompiler::new(root.to_owned())
        .in_revision()
        .compile_file(&path, source.into());
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
    fs::write(root.join("main.ts"), compiled.code).unwrap();
    fs::write(
        root.join("consumer.ts"),
        r#"
import { display } from "./main";
const name: string = display({ name: "Ada" });
// @ts-expect-error Selected fields keep their imported types.
display({ name: 42 });
void name;
"#,
    )
    .unwrap();
    let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules/typescript/bin/tsc");
    let checked = Command::new("bun")
        .arg(tsc)
        .args(["--noEmit", "--project"])
        .arg(root.join("tsconfig.json"))
        .output()
        .unwrap();
    assert!(
        checked.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );

    let invalid = source.replace("Pick<Customer, \"name\">", "Pick<Customer, \"missing\">");
    fs::write(&path, &invalid).unwrap();
    let compiled = PackageCompiler::new(root.to_owned())
        .in_revision()
        .compile_file(&path, invalid);
    assert!(
        compiled
            .diagnostics
            .iter()
            .any(|d| d.message.contains("has no field `missing`")),
        "{:?}",
        compiled.diagnostics
    );

    let shadow = r#"
typealias Pick<T> = { payload: T }
export fn payload(value: Pick<number>): number { value.payload }
"#;
    fs::write(&path, shadow).unwrap();
    let compiled = PackageCompiler::new(root.to_owned())
        .in_revision()
        .compile_file(&path, shadow.into());
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
}
