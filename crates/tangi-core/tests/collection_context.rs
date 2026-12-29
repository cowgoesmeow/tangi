#![cfg(feature = "native")]
use tangi_core::build::PackageCompiler;

#[test]
fn empty_and_populated_collections_keep_the_constructor_contract() {
    let tmp = tempfile::tempdir().unwrap();
    let compiler = PackageCompiler::new(tmp.path().to_owned());
    let source = r#"
export struct Batch<T> { rows: Array<T> }
export impl Batch<T> {
    fn new(rows: Array<T>): Batch<T> { Batch { rows } }
    fn transform<U>(self, f: (T) -> U): Batch<U> { Batch { rows: self.rows |> Array.map(f) } }
}
export fn empty(): Batch<number> { Batch.new([]) }
export fn labels(): Batch<string> { Batch.new([1, 2]).transform((n) => n.toString()) }
"#;
    let output = compiler.compile_file(&tmp.path().join("items.tg"), source.into());
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    for wrong in [
        source.replace("Batch.new([])", "Batch.new([true])"),
        source.replace("n.toString()", "n + 1"),
    ] {
        let bad = compiler.compile_file(&tmp.path().join("bad.tg"), wrong);
        assert!(bad.has_errors(), "{}", bad.code);
    }
}
