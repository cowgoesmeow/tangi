#![cfg(feature = "native")]

use tangi_core::build::PackageCompiler;

#[test]
fn propagation_bindings_do_not_shadow_source_or_sibling_plans() {
    let root = tempfile::tempdir().unwrap();
    let source = r#"
export fn repeated(value: Option<number>, $return0: number, $return1$result: number): Option<number> {
    const first = value?
    const second = value?
    Some(first + second + $return0 + $return1$result)
}
export fn outer(value: Option<number>): Option<number> {
    const x = value?
    fn inner(): number { x + 1 }
    Some(inner())
}
export fn option(load: () -> Option<number>): Option<number> { Some(load()?) }
"#;
    std::fs::write(root.path().join("producer.tg"), source).unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let output = compiler.compile_file(&root.path().join("producer.tg"), source.into());
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    // Option is already its payload: its checked binding needs no alias.
    assert!(!output.code.contains("const $return0 ="), "{}", output.code);
    let option = output
        .code
        .split("export function option")
        .nth(1)
        .expect("option export");
    assert!(!option.contains("$result"), "{}", output.code);
    std::fs::write(root.path().join("producer.ts"), &output.code).unwrap();
    let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules/typescript/bin/tsc");
    let checked = std::process::Command::new("node")
        .arg(tsc)
        .args([
            "--strict",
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
import { repeated, option, outer } from './producer.ts';
if (outer(1) !== 2 || outer(undefined) !== undefined) throw Error('captured payload');
if (repeated(3, 5, 7) !== 18) throw Error('shadowed source binding');
if (repeated(undefined, 5, 7) !== undefined) throw Error('missing early return');
let calls = 0;
if (option(() => { calls++; return 11; }) !== 11 || calls !== 1) throw Error('repeated payload evaluation');
if (option(() => { calls++; return undefined; }) !== undefined || calls !== 2) throw Error('missing guard');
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
