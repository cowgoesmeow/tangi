#![cfg(feature = "native")]

use std::{fs, path::Path, process::Command};
use tangi_core::build::PackageCompiler;

#[test]
fn implicitly_async_mappers_lift_before_the_next_mapper() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let source = r#"
export fn run(x: Result<number, string>, load: (number) -> Promise<number>) {
    x.map((n) => load(n) |> await).map((n) => n + 1)
}
export fn nested(x: Result<number, string>) {
    x.map((n) => () => Promise.resolve(n) |> await)
}
export fn nestedFunction(x: Result<number, string>) {
    x.map((n) => {
        fn later(): Promise<number> { Promise.resolve(n) |> await }
        later
    })
}
"#;
    fs::write(root.join("main.tg"), source).unwrap();
    let compiled =
        PackageCompiler::new(root.to_owned()).compile_file(&root.join("main.tg"), source.into());
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
    fs::write(root.join("main.ts"), compiled.code).unwrap();
    fs::write(root.join("consumer.ts"), r#"
import { run, nested, nestedFunction } from './main';
type Result<T> = { ok: true; value: T } | { ok: false; error: string };
let calls = 0;
const loaded: Promise<Result<number>> = run({ ok: true, value: 3 }, async n => { calls++; return n * 2; });
if (JSON.stringify(await loaded) !== '{"ok":true,"value":7}' || calls !== 1) throw Error('implicit async mapping');
const skipped: Promise<Result<number>> = run({ ok: false, error: 'stop' }, async n => { calls++; return n; });
if (JSON.stringify(await skipped) !== '{"ok":false,"error":"stop"}' || calls !== 1) throw Error('failure branch');
const synchronous: Result<() => Promise<number>> = nested({ ok: true, value: 4 });
if (!synchronous.ok || await synchronous.value() !== 4) throw Error('nested arrow leaked async effect');
const localFunction: Result<() => Promise<number>> = nestedFunction({ ok: true, value: 5 });
if (!localFunction.ok || await localFunction.value() !== 5) throw Error('nested function leaked async effect');
"#).unwrap();
    let checked = Command::new("bun")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../node_modules/typescript/bin/tsc"))
        .args([
            "--strict",
            "--noEmit",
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
