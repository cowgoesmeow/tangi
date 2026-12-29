#![cfg(feature = "native")]

use tangi_core::build::PackageCompiler;

#[test]
fn function_contracts_cover_regular_async_and_propagation() {
    let source = r#"
export fn plain(value: number): number { value + 1 }
export fn checked(value: number): number
    requires value >= 0
    ensures result > value
    invariant value >= 0
{ const result = 99
  value + 1 }
export async fn asynchronous(value: number): number ensures result == value { value }
export fn propagated(value: Option<number>): Option<number>
    ensures result == value
{ Some(value?) }
"#;
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("contracts.tg");
    std::fs::write(&path, source).unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let output = compiler.compile_file(&path, source.into());
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    insta::assert_snapshot!(output.code.split("//# sourceMappingURL=").next().unwrap());
}
