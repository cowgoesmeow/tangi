#![cfg(feature = "native")]

use tangi_core::build::PackageCompiler;

#[test]
fn propagation_intrinsic_receivers_and_fallible_callbacks_evaluate_in_source_order() {
    let root = tempfile::tempdir().unwrap();
    let source = r#"
export fn run(r: Result<Result<number, string>, string>) {
    Ok((r?).map((x) => x + 1)?)
}
export fn ordered(
    receiver: () -> Result<Result<number, string>, string>,
    callback: () -> Result<(number) -> number, string>,
) {
    Ok((receiver()?).map(callback()?)?)
}
export fn promised(
    receiver: () -> Promise<Result<Result<number, string>, string>>,
    callback: () -> Result<(number) -> number, string>,
) {
    Ok((receiver().await?).map(callback()?)?)
}
"#;
    std::fs::write(root.path().join("producer.tg"), source).unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let output = compiler.compile_file(&root.path().join("producer.tg"), source.into());
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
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
        "{}\n{}{}",
        output.code,
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
    std::fs::write(root.path().join("run.ts"), r#"
import { run, ordered, promised } from './producer.ts';
const ok = <T>(value: T) => ({ ok: true as const, value });
const err = (error: string) => ({ ok: false as const, error });
function success(value: ReturnType<typeof run>, expected: number) {
    if (!value.ok || value.value !== expected) throw Error('success payload');
}
function failure(value: ReturnType<typeof run>, expected: string) {
    if (value.ok || value.error !== expected) throw Error('failure payload');
}
success(run(ok(ok(4))), 5);
failure(run(err('outer')), 'outer');
failure(run(ok(err('inner'))), 'inner');
for (const invoke of [ordered, promised]) {
    const events: string[] = [];
    const receiver = () => { events.push('receiver'); return ok(ok(4)); };
    const callback = () => { events.push('callback'); return ok((x: number) => {
        events.push('body'); return x + 1;
    }); };
    success(await invoke(receiver, callback), 5);
    if (events.join() !== 'receiver,callback,body') throw Error('source order or duplicate evaluation');
    events.length = 0;
    failure(await invoke(() => { events.push('receiver'); return err('outer'); }, callback), 'outer');
    if (events.join() !== 'receiver') throw Error('callback evaluated after failed receiver');
    events.length = 0;
    failure(await invoke(receiver, () => { events.push('callback'); return err('callback'); }), 'callback');
    if (events.join() !== 'receiver,callback') throw Error('mapper evaluated after failed callback');
}
const events: string[] = [];
success(await promised(async () => { events.push('receiver'); return ok(ok(8)); }, () => {
    events.push('callback'); return ok((x: number) => x * 2);
}), 16);
if (events.join() !== 'receiver,callback') throw Error('promised receiver order');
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
