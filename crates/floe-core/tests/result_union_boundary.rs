#![cfg(feature = "native")]

use floe_core::build::PackageCompiler;
use std::{fs, process::Command};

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
export let consume(fail: boolean) -> number = {
    match valid(fail) {
        Ok(value) -> value,
        Err(_) -> 0,
    }
}
"#;
    let output = compiler.compile_file(&root.join("positive.fl"), source.into());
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
export let consume() -> number = {{
    match {name}() {{
        Ok(value) -> value,
        Err(_) -> 0,
    }}
}}
"#
        );
        let output = compiler.compile_file(&root.join(format!("{name}.fl")), source);
        assert!(
            output.has_errors(),
            "{name} allowed an undefined Result payload"
        );
    }
}
