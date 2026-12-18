#![cfg(feature = "native")]
use std::fs;

use floe_core::build::PackageCompiler;

#[test]
fn shared_exports_compare_public_types_not_internal_values() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("floe.jsonc"),
        r#"{"environments":{
        "left":{"runtime":"es","types":["./left.d.ts"]},
        "right":{"runtime":"es","types":["./right.d.ts"]}
    }}"#,
    )
    .unwrap();
    fs::write(
        root.join("left.d.ts"),
        "declare const platformValue: number;",
    )
    .unwrap();
    fs::write(
        root.join("right.d.ts"),
        "declare const platformValue: string;",
    )
    .unwrap();
    let compiler = PackageCompiler::new(root.to_owned()).in_revision();
    let shared = root.join("public.fl");
    let exposed = "export let result = platformValue";
    for name in ["left", "right"] {
        let errors = compiler.check_file(&root.join(format!("public.{name}.fl")), exposed);
        assert!(errors.is_empty(), "{errors:?}");
    }
    let errors = compiler.check_file(&shared, exposed);
    assert!(
        errors
            .iter()
            .any(|d| d.code.as_deref() == Some("E_SHARED_EXPORT")
                && d.message.contains("left")
                && d.message.contains("right")
                && d.message.contains("result")),
        "{errors:?}"
    );
    assert!(compiler.compile_file(&shared, exposed.into()).has_errors());
    let stable = "let _internal = platformValue\nexport let result = 1";
    let errors = compiler.check_file(&shared, stable);
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn imported_generic_records_keep_transitive_private_fields_in_producer_scope() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(
        tmp.path().join("producer.fl"),
        "type Detail = { label: string }\ntype Meta = { detail: Detail }\ntype Box<T> = { value: T, meta: Meta }\nexport let read(box: Box<string>) -> string = { box.value }",
    )
    .unwrap();
    let compiler = PackageCompiler::new(tmp.path().to_owned());
    let path = tmp.path().join("main.fl");
    for local in ["", "typealias Meta = { detail: number }\n"] {
        let source = format!(
            "import {{ read }} from \"./producer\"\n{local}let _result = read({{ value: \"ok\", meta: {{ detail: {{ label: \"producer\" }} }} }})"
        );
        let result = compiler.compile_file(&path, source);
        assert!(!result.has_errors(), "{:?}", result.diagnostics);
        let bad = format!(
            "import {{ read }} from \"./producer\"\n{local}let _result = read({{ value: \"ok\", meta: {{ detail: 42 }} }})"
        );
        assert!(compiler.compile_file(&path, bad).has_errors());
    }
}

#[test]
fn imported_recursive_generic_records_have_bounded_private_dependency_resolution() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(
        tmp.path().join("producer.fl"),
        "type Meta = { next: Option<Meta> }\ntype Box<T> = { value: T, meta: Meta }\nexport let read(box: Box<string>) -> string = { box.value }",
    )
    .unwrap();
    let compiler = PackageCompiler::new(tmp.path().to_owned());
    let result = compiler.compile_file(
        &tmp.path().join("main.fl"),
        "import { read } from \"./producer\"\nlet _result = read({ value: \"ok\", meta: { next: None } })".into(),
    );
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
}
