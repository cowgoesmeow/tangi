#![cfg(feature = "native")]

use tangi_core::build::PackageCompiler;

#[test]
fn tail_propagation_returns_selected_values_without_result_slots() {
    let root = tempfile::tempdir().unwrap();
    let source = r#"
export fn choose(flag: boolean, load: () -> Option<number>): Option<number> {
    if flag { Some(load()?) } else { Some(9) }
}
export fn select(tag: number, load: () -> Option<number>): Option<number> {
    match tag { 0 -> Some(load()?), _ -> Some(8) }
}
export fn result(flag: boolean, load: () -> Result<number, string>): Result<number, string> {
    if flag { Ok(load()?) } else { Ok(7) }
}
export fn tailError(Error: number, tag: number, load: () -> Option<number>): Option<number> {
    match tag { 0 -> Some(load()?), tag -> Some(tag + Error) }
}
export fn valueError(Error: number, tag: number, load: () -> Option<number>): Option<number> {
    const value = match tag { 0 -> load()?, _ -> Error }
    Some(value + 1)
}
"#;
    std::fs::write(root.path().join("producer.tg"), source).unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let output = compiler.compile_file(&root.path().join("producer.tg"), source.into());
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    assert!(!output.code.contains("$if:"), "{}", output.code);
    let tail_code = output
        .code
        .split("export function valueError")
        .next()
        .unwrap();
    assert!(!tail_code.contains("$match:"), "{}", output.code);
    assert!(!tail_code.contains("break $return"), "{}", output.code);
    std::fs::write(root.path().join("producer.ts"), &output.code).unwrap();
    let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules/typescript/bin/tsc");
    let checked = std::process::Command::new("node")
        .arg(tsc)
        .args([
            "--strict",
            "--allowUnreachableCode",
            "false",
            "--skipLibCheck",
            "--noEmit",
            "--target",
            "esnext",
            "--module",
            "esnext",
            "producer.ts",
        ])
        .current_dir(root.path())
        .output()
        .unwrap();
    assert!(
        checked.status.success(),
        "{}{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
    std::fs::write(root.path().join("run.ts"), r#"
import { choose, select, result, tailError, valueError } from './producer.ts';
let calls = 0;
const load = () => { calls++; return 3; };
if (choose(false, load) !== 9 || select(1, load) !== 8 || calls !== 0) throw Error('unselected effect');
if (choose(true, load) !== 3 || select(0, load) !== 3 || calls !== 2) throw Error('selected effect');
if (choose(true, () => undefined) !== undefined || select(0, () => undefined) !== undefined) throw Error('absence');
const failure = { ok: false as const, error: 'failed' };
if (result(true, () => failure) !== failure) throw Error('failure identity');
let reads = 0;
const success = { ok: true as const, get value() { reads++; return 4; } };
const value = result(true, () => success);
if (!value.ok || value.value !== 4 || reads !== 1) throw Error('payload evaluated twice');
if (tailError(7, 2, load) !== 9 || tailError(7, 0, load) !== 3) throw Error('tail match Error shadow');
if (valueError(7, 2, load) !== 8 || valueError(7, 0, load) !== 4) throw Error('value match Error shadow');
if (tailError(7, 0, () => undefined) !== undefined || valueError(7, 0, () => undefined) !== undefined) throw Error('shadowed propagation absence');
const thrown = {};
try { choose(true, () => { throw thrown; }); throw Error('not thrown'); } catch (error) { if (error !== thrown) throw error; }
"#).unwrap();
    let run = std::process::Command::new("bun")
        .arg("run.ts")
        .current_dir(root.path())
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
}
