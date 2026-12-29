#![cfg(feature = "native")]

use std::fs;
use tangi_core::build::{CompiledFile, PackageCompiler};

fn compile(declaration: &str, body: &str) -> CompiledFile {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("foreign.ts"), declaration).unwrap();
    let source = format!("import trusted {{ read }} from \"./foreign\"\n{body}");
    fs::write(root.join("main.tg"), &source).unwrap();
    PackageCompiler::new(root.to_owned())
        .in_revision()
        .compile_file(&root.join("main.tg"), source)
}

#[test]
fn optional_and_variadic_imported_tuples_explain_the_supported_alternative() {
    for declaration in [
        "export function read(): readonly [string, number?] { return ['beans']; }",
        "export function read(): readonly [string, ...number[]] { return ['beans', 2, 3]; }",
    ] {
        let compiled = compile(declaration, "export fn values() { read() }");
        let diagnostic = compiled
            .diagnostics
            .iter()
            .find(|diagnostic| diagnostic.code.as_deref() == Some("E059"))
            .unwrap_or_else(|| {
                panic!(
                    "expected representation diagnostic: {:?}",
                    compiled.diagnostics
                )
            });
        assert!(diagnostic.message.contains("tuple"), "{diagnostic:?}");
        assert!(
            diagnostic.message.contains("fixed tuple or array"),
            "{diagnostic:?}"
        );
        assert!(
            diagnostic.message.contains("TypeScript wrapper"),
            "{diagnostic:?}"
        );
        assert!(
            diagnostic.span.start < diagnostic.span.end,
            "{diagnostic:?}"
        );
    }
}

#[test]
fn fixed_tuple_and_array_wrappers_remain_supported() {
    for declaration in [
        "export function read(): readonly [string, number] { return ['beans', 2]; }",
        "export function read(): readonly number[] { return [2, 3]; }",
    ] {
        let compiled = compile(declaration, "export fn values() { read() }");
        assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
    }
}
