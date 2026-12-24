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
fn signatures_ignore_incidental_transitive_names_in_either_import_order() {
    let types = "import { Data } from \"./types\"";
    let values = "import { other } from \"./b\"";
    for (first, second) in [(types, values), (values, types)] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let data = "export type Data = { value: string }";
        fs::write(root.join("types.fl"), data).unwrap();
        fs::write(
            root.join("b.fl"),
            format!("{data}\nexport let other() -> Data = {{ Data {{ value: \"other\" }} }}"),
        )
        .unwrap();
        fs::write(root.join("a.fl"), format!("{first}\n{second}\nexport let make() -> Data = {{ Data {{ value: \"ok\" }} }}\nexport let text() -> string = {{ other().value }}")).unwrap();
        let errors = PackageCompiler::new(root.to_owned()).in_revision().check_file(&root.join("main.fl"),
            "import { Data } from \"./types\"\nimport { make } from \"./a\"\nexport let read() -> Data = { make() }");
        assert!(errors.is_empty(), "{errors:?}");
    }
}

#[test]
fn nested_and_forwarded_signatures_use_type_origins_not_syntax_or_function_paths() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let data = "export type Data = { value: string }";
    fs::write(root.join("types.fl"), data).unwrap();
    fs::write(root.join("a.fl"), "import { Data } from \"./types\"\ntype Wrapper = { child: Data }\nexport let make() -> Data = { Data { value: \"ok\" } }\nexport let wrap() -> Wrapper = { Wrapper { child: make() } }").unwrap();
    fs::write(
        root.join("b.fl"),
        format!("{data}\nexport let other() -> Data = {{ Data {{ value: \"other\" }} }}"),
    )
    .unwrap();
    let compiler = PackageCompiler::new(root.to_owned()).in_revision();
    let path = root.join("main.fl");
    let source = "import { Data } from \"./types\"\nimport { make, wrap } from \"./a\"\nimport { other } from \"./b\"\nexport let read() -> Data = { make() }\nexport let nested() -> Data = { wrap().child }\nexport let text() -> string = { other().value }";
    let good = compiler.check_file(&path, source);
    assert!(good.is_empty(), "{good:?}");
    let bad = compiler.check_file(&path, &source.replace("{ make() }", "{ other() }"));
    assert!(
        bad.iter().any(|d| d.code.as_deref() == Some("E001")),
        "{bad:?}"
    );
}

#[test]
fn selected_record_stays_nominal_when_another_producer_shadows_it() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("a.fl"), "export type Data = { value: string }\nexport let make() -> Data = { Data { value: \"ok\" } }\nexport let item: Data = Data { value: \"ok\" }").unwrap();
    fs::write(
        root.join("b.fl"),
        "type Data = { value: number }\nexport let other() -> Data = { Data { value: 1 } }",
    )
    .unwrap();
    let compiler = PackageCompiler::new(root.to_owned()).in_revision();
    let path = root.join("main.fl");
    let source = "import { Data, make, item } from \"./a\"\nimport { other } from \"./b\"\nexport let read() -> Data = { make() }\nexport let constant() -> Data = { item }\nexport let pair() -> (string, number) = { (make().value, other().value) }";
    let good = compiler.check_file(&path, source);
    assert!(good.is_empty(), "{good:?}");
    let bad = compiler.check_file(&path, &source.replace("{ make() }", "{ other() }"));
    assert!(
        bad.iter().any(|d| d.code.as_deref() == Some("E001")),
        "{bad:?}"
    );
}

#[test]
fn nested_annotations_keep_each_producers_inner_type() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for (name, ty, literal) in [("Left", "string", "\"ok\""), ("Right", "number", "1")] {
        fs::write(root.join(format!("{name}.fl")), format!(
            "type Inner = {{ value: {ty} }}\ntype {name} = {{ child: Inner }}\nexport let item: {name} = {name} {{ child: Inner {{ value: {literal} }} }}"
        )).unwrap();
    }
    fs::write(
        root.join("both.fl"),
        "export { item as left } from \"./Left\"\nexport { item as right } from \"./Right\"",
    )
    .unwrap();
    let errors = PackageCompiler::new(root.to_owned()).in_revision().check_file(&root.join("main.fl"),
        "import { left, right } from \"./both\"\nexport let pair() -> (string, number) = { (left.child.value, right.child.value) }");
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn annotated_values_keep_field_types_through_renamed_exports() {
    for visibility in ["", "export "] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for (file, ty, literal) in [("a.fl", "string", "\"ok\""), ("b.fl", "number", "1")] {
            fs::write(
            root.join(file),
            format!(
                "{visibility}type Data = {{ value: {ty} }}\nexport let item: Data = Data {{ value: {literal} }}"
            ),
        )
        .unwrap();
        }
        fs::write(
            root.join("both.fl"),
            "export { item as left } from \"./a\"\nexport { item as right } from \"./b\"",
        )
        .unwrap();
        let compiler = PackageCompiler::new(root.to_owned()).in_revision();
        let path = root.join("main.fl");
        let source = "import { left as first, right } from \"./both\"\nexport let read() -> (string, number) = { (first.value, right.value) }";
        let good = compiler.check_file(&path, source);
        assert!(good.is_empty(), "{good:?}");
        let bad = compiler.check_file(
            &path,
            &source.replace("(string, number)", "(number, string)"),
        );
        assert!(
            bad.iter().any(|d| d.code.as_deref() == Some("E001")),
            "{bad:?}"
        );
        let direct = compiler.check_file(
            &root.join("direct.fl"),
            "import { Data, item } from \"./a\"\nexport let read() -> Data = { item }",
        );
        if visibility.is_empty() {
            assert!(
                direct.iter().any(|d| d.code.as_deref() == Some("E044")),
                "{direct:?}"
            );
        } else {
            assert!(direct.is_empty(), "{direct:?}");
        }
    }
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

#[test]
fn imported_generic_signatures_isolate_each_producers_private_types() {
    let tmp = tempfile::tempdir().unwrap();
    for (module, suffix, label_type) in [("a", "A", "string"), ("b", "B", "number")] {
        fs::write(
            tmp.path().join(format!("{module}.fl")),
            format!(
                "type Meta = {{ label: {label_type} }}\ntype Box{suffix}<T> = {{ value: T, meta: Meta }}\nexport let read{suffix}(box: Box{suffix}<string>) -> string = {{ box.value }}"
            ),
        )
        .unwrap();
    }
    let compiler = PackageCompiler::new(tmp.path().to_owned());
    for order in [["a", "b"], ["b", "a"]] {
        let imports = order
            .map(|module| {
                let name = if module == "a" { "readA" } else { "readB" };
                format!("import {{ {name} }} from \"./{module}\"")
            })
            .join("\n");
        let barrel = order
            .map(|module| {
                let name = if module == "a" { "readA" } else { "readB" };
                format!("export {{ {name} }} from \"./{module}\"")
            })
            .join("\n");
        fs::write(tmp.path().join("barrel.fl"), barrel).unwrap();
        fs::write(
            tmp.path().join("chain.fl"),
            "export { readA as forwardedA, readB } from \"./barrel\"",
        )
        .unwrap();
        for imports in [
            imports,
            "import { readA, readB } from \"./barrel\"".into(),
            "import { forwardedA as readA, readB } from \"./chain\"".into(),
        ] {
            let valid = format!(
                "{imports}\nlet _a = readA({{ value: \"ok\", meta: {{ label: \"a\" }} }})\nlet _b = readB({{ value: \"ok\", meta: {{ label: 42 }} }})"
            );
            let path = tmp.path().join("main.fl");
            let result = compiler.compile_file(&path, valid);
            assert!(!result.has_errors(), "{:?}", result.diagnostics);
            for (reader, label) in [("readA", "42"), ("readB", "\"a\"")] {
                let invalid = format!(
                    "{imports}\nlet _bad = {reader}({{ value: \"ok\", meta: {{ label: {label} }} }})"
                );
                assert!(compiler.compile_file(&path, invalid).has_errors());
            }
        }
    }
}
