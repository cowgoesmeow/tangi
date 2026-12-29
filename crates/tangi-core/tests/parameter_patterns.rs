#![cfg(feature = "native")]
use std::fs;
use tangi_core::build::PackageCompiler;

#[test]
fn contextual_callback_destructuring_preserves_aliases_and_types() {
    let tmp = tempfile::tempdir().unwrap();
    let compiler = PackageCompiler::new(tmp.path().to_owned());
    let source = r#"
struct Reading { value: number, label: string }
fn read({ value: current }: Reading): number { current }
fn apply(row: Reading, f: (Reading) -> number): number { f(row) }
export fn total(): number {
    const item = Reading { value: 21, label: "first" }
    read(item) + apply(item, ({ value: delta }) => delta)
}"#;
    let compiled = compiler.compile_file(&tmp.path().join("main.tg"), source.into());
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
    fs::write(
        tmp.path().join("main.ts"),
        format!(
            "{}\nif (total() !== 42) throw Error('alias');",
            compiled.code
        ),
    )
    .unwrap();
    assert!(
        std::process::Command::new("bun")
            .arg(tmp.path().join("main.ts"))
            .status()
            .unwrap()
            .success()
    );
    let wrong = compiler.compile_file(
        &tmp.path().join("bad.tg"),
        source.replace("value: delta", "label: delta"),
    );
    assert!(wrong.has_errors(), "callback must return a number");
}
