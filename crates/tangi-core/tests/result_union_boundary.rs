#![cfg(feature = "native")]

use std::{fs, process::Command};
use tangi_core::build::PackageCompiler;

#[test]
fn result_union_boundary_consumers_require_matching_runtime_tags() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("foreign.ts"),
        r#"
export function valid(fail: boolean): { ok: false; error: string } | { ok: true; value: number } {
  return fail ? { ok: false, error: 'failed' } : { ok: true, value: 42 };
}
export function reversed(): { ok: false; value: number } | { ok: true; error: string } {
  return { ok: true, error: 'not a success payload' };
}
export function optional(): { ok: true; value?: number } | { ok: false; error: string } {
  return { ok: true };
}
"#,
    )
    .unwrap();
    let compiler = PackageCompiler::new(root.to_owned()).in_revision();
    let source = r#"
import { valid } from "./foreign.ts"
export fn consume(fail: boolean): number {
    match valid(fail) {
        Ok(value) -> value,
        Err(_) -> 0,
    }
}
"#;
    let output = compiler.compile_file(&root.join("positive.tg"), source.into());
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    fs::write(root.join("positive.ts"), output.code).unwrap();
    fs::write(root.join("driver.ts"), "import { consume } from './positive.ts'; if (consume(false) !== 42 || consume(true) !== 0) throw Error('Result payload mismatch');").unwrap();
    let run = Command::new("bun")
        .arg(root.join("driver.ts"))
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );

    for name in ["reversed", "optional"] {
        let source = format!(
            r#"
import {{ {name} }} from "./foreign.ts"
export fn consume(): number {{
    match {name}() {{
        Ok(value) -> value,
        Err(_) -> 0,
    }}
}}
"#
        );
        let output = compiler.compile_file(&root.join(format!("{name}.tg")), source);
        assert!(
            output.has_errors(),
            "{name} allowed an undefined Result payload"
        );
    }
}

#[test]
fn result_union_literal_projection_preserves_boolean_consumers() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("flags.ts"),
        r#"
export function settings(state: number): { enabled?: boolean } {
  return state === 0 ? {} : { enabled: state === 1 };
}
export function nullable(state: number): boolean | null {
  return state === 0 ? null : state === 1;
}
export function singleton(): true { return true; }
export function literalRecord(): { enabled: false; optional?: true } {
  return { enabled: false, optional: true };
}
export const state: { active: true; a: number } | { active: false; b: string } =
  Math.random() < 0 ? { active: true, a: 1 } : { active: false, b: 'off' };
"#,
    )
    .unwrap();
    let source = r#"
import { settings, nullable, singleton, literalRecord, state } from "./flags.ts"
const retained = state
export fn retainedActive(): boolean { !retained.active }
export fn enabled(state: number): boolean {
    match settings(state).enabled {
        Some(value) -> !value,
        None -> false,
    }
}
export fn nullableEnabled(state: number): boolean {
    match Option.fromNullable(nullable(state)) {
        Some(value) -> !value,
        None -> false,
    }
}
export fn single(): boolean { !singleton() }
export fn record(): boolean { !literalRecord().enabled }
export fn optionalLiteral(): boolean {
    match literalRecord().optional {
        Some(value) -> !value,
        None -> true,
    }
}
"#;
    let compiler = PackageCompiler::new(root.to_owned()).in_revision();
    let output = compiler.compile_file(&root.join("consumer.tg"), source.into());
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    fs::write(root.join("consumer.ts"), output.code).unwrap();
    fs::write(
        root.join("driver.ts"),
        r#"
import { enabled, nullableEnabled, single, record, optionalLiteral, retainedActive } from './consumer.ts';
if (retainedActive() !== true) throw Error('merged boolean discriminant');
for (const read of [enabled, nullableEnabled]) {
  if (read(0) !== false || read(1) !== false || read(2) !== true) throw Error('boolean union payload');
}
if (single() !== false || record() !== true || optionalLiteral() !== false) throw Error('singleton boolean widening');
"#,
    )
    .unwrap();
    let run = Command::new("bun")
        .arg(root.join("driver.ts"))
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
}
