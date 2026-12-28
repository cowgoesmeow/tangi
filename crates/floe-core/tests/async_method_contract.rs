#![cfg(feature = "native")]
use floe_core::build::PackageCompiler;
use std::fs;

#[test]
fn async_method_promises_and_trait_collisions_are_checked_before_emit() {
    let tmp = tempfile::tempdir().unwrap();
    let compiler = PackageCompiler::new(tmp.path().to_owned());
    let api = "export struct Counter { value: number }\nexport impl Counter { async fn read(self): number { self.value } }";
    fs::write(tmp.path().join("api.fl"), api).unwrap();
    for prelude in [api, "import { Counter } from \"./api\""] {
        for (result, valid) in [("number", false), ("Promise<number>", true)] {
            let source =
                format!("{prelude}\nexport fn readValue(c: Counter): {result} {{ c.read() }}");
            let result = compiler.compile_file(&tmp.path().join("use.fl"), source);
            assert_eq!(!result.has_errors(), valid, "{:?}", result.diagnostics);
        }
    }
    let collision = format!(
        "{api}\ntrait Read {{ fn read(self): number }}\nimpl Read for Counter {{ fn read(self): number {{ self.value }} }}"
    );
    let result = compiler.compile_file(&tmp.path().join("conflict.fl"), collision);
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.message.contains("conflicts with inherent method")),
        "{:?}",
        result.diagnostics
    );
}
