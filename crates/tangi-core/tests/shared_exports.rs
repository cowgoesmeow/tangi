#![cfg(feature = "native")]
use std::fs;

use tangi_core::build::PackageCompiler;

#[test]
fn shared_exports_compare_public_types_not_internal_values() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("tangi.jsonc"),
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
    let shared = root.join("public.tg");
    let exposed = "export const result = platformValue";
    for name in ["left", "right"] {
        let errors = compiler.check_file(&root.join(format!("public.{name}.tg")), exposed);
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
    let stable = "const _internal = platformValue\nexport const result = 1";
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
        let data = "export struct Data { value: string }";
        fs::write(root.join("types.tg"), data).unwrap();
        fs::write(
            root.join("b.tg"),
            format!("{data}\nexport fn other(): Data {{ Data {{ value: \"other\" }} }}"),
        )
        .unwrap();
        fs::write(root.join("a.tg"), format!("{first}\n{second}\nexport fn make(): Data {{ Data {{ value: \"ok\" }} }}\nexport fn text(): string {{ other().value }}")).unwrap();
        let errors = PackageCompiler::new(root.to_owned()).in_revision().check_file(&root.join("main.tg"),
            "import { Data } from \"./types\"\nimport { make } from \"./a\"\nexport fn read(): Data { make() }");
        assert!(errors.is_empty(), "{errors:?}");
    }
}

#[test]
fn nested_and_forwarded_signatures_use_type_origins_not_syntax_or_function_paths() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let data = "export struct Data { value: string }";
    fs::write(root.join("types.tg"), data).unwrap();
    fs::write(root.join("a.tg"), "import { Data } from \"./types\"\nstruct Wrapper { child: Data }\nexport fn make(): Data { Data { value: \"ok\" } }\nexport fn wrap(): Wrapper { Wrapper { child: make() } }").unwrap();
    fs::write(
        root.join("b.tg"),
        format!("{data}\nexport fn other(): Data {{ Data {{ value: \"other\" }} }}"),
    )
    .unwrap();
    let compiler = PackageCompiler::new(root.to_owned()).in_revision();
    let path = root.join("main.tg");
    let source = "import { Data } from \"./types\"\nimport { make, wrap } from \"./a\"\nimport { other } from \"./b\"\nexport fn read(): Data { make() }\nexport fn nested(): Data { wrap().child }\nexport fn text(): string { other().value }";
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
    fs::write(root.join("a.tg"), "export struct Data { value: string }\nexport fn make(): Data { Data { value: \"ok\" } }\nexport const item: Data = Data { value: \"ok\" }").unwrap();
    fs::write(
        root.join("b.tg"),
        "struct Data { value: number }\nexport fn other(): Data { Data { value: 1 } }",
    )
    .unwrap();
    let compiler = PackageCompiler::new(root.to_owned()).in_revision();
    let path = root.join("main.tg");
    let source = "import { Data, make, item } from \"./a\"\nimport { other } from \"./b\"\nexport fn read(): Data { make() }\nexport fn constant(): Data { item }\nexport fn pair(): (string, number) { (make().value, other().value) }";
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
        fs::write(root.join(format!("{name}.tg")), format!(
            "struct Inner {{ value: {ty} }}\nstruct {name} {{ child: Inner }}\nexport const item: {name} = {name} {{ child: Inner {{ value: {literal} }} }}"
        )).unwrap();
    }
    fs::write(
        root.join("both.tg"),
        "export { item as left } from \"./Left\"\nexport { item as right } from \"./Right\"",
    )
    .unwrap();
    let errors = PackageCompiler::new(root.to_owned()).in_revision().check_file(&root.join("main.tg"),
        "import { left, right } from \"./both\"\nexport fn pair(): (string, number) { (left.child.value, right.child.value) }");
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn annotated_values_keep_field_types_through_renamed_exports() {
    for visibility in ["", "export "] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for (file, ty, literal) in [("a.tg", "string", "\"ok\""), ("b.tg", "number", "1")] {
            fs::write(
            root.join(file),
            format!(
                "{visibility}struct Data {{ value: {ty} }}\nexport const item: Data = Data {{ value: {literal} }}"
            ),
        )
        .unwrap();
        }
        fs::write(
            root.join("both.tg"),
            "export { item as left } from \"./a\"\nexport { item as right } from \"./b\"",
        )
        .unwrap();
        let compiler = PackageCompiler::new(root.to_owned()).in_revision();
        let path = root.join("main.tg");
        let source = "import { left as first, right } from \"./both\"\nexport fn read(): (string, number) { (first.value, right.value) }";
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
            &root.join("direct.tg"),
            "import { Data, item } from \"./a\"\nexport fn read(): Data { item }",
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
        tmp.path().join("producer.tg"),
        "struct Detail { label: string }\nstruct Meta { detail: Detail }\nstruct Box<T> { value: T, meta: Meta }\nexport fn read(box: Box<string>): string { box.value }",
    )
    .unwrap();
    let compiler = PackageCompiler::new(tmp.path().to_owned());
    let path = tmp.path().join("main.tg");
    for local in ["", "type Meta = { detail: number }\n"] {
        let source = format!(
            "import {{ read }} from \"./producer\"\n{local}const _result = read({{ value: \"ok\", meta: {{ detail: {{ label: \"producer\" }} }} }})"
        );
        let result = compiler.compile_file(&path, source);
        assert!(!result.has_errors(), "{:?}", result.diagnostics);
        let bad = format!(
            "import {{ read }} from \"./producer\"\n{local}const _result = read({{ value: \"ok\", meta: {{ detail: 42 }} }})"
        );
        assert!(compiler.compile_file(&path, bad).has_errors());
    }
}

#[test]
fn imported_recursive_generic_records_have_bounded_private_dependency_resolution() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(
        tmp.path().join("producer.tg"),
        "struct Meta { next: Option<Meta> }\nstruct Box<T> { value: T, meta: Meta }\nexport fn read(box: Box<string>): string { box.value }",
    )
    .unwrap();
    let compiler = PackageCompiler::new(tmp.path().to_owned());
    let result = compiler.compile_file(
        &tmp.path().join("main.tg"),
        "import { read } from \"./producer\"\nconst _result = read({ value: \"ok\", meta: { next: None } })".into(),
    );
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
}

#[test]
fn imported_generic_signatures_isolate_each_producers_private_types() {
    let tmp = tempfile::tempdir().unwrap();
    for (module, suffix, label_type) in [("a", "A", "string"), ("b", "B", "number")] {
        fs::write(
            tmp.path().join(format!("{module}.tg")),
            format!(
                "struct Meta {{ label: {label_type} }}\nstruct Box{suffix}<T> {{ value: T, meta: Meta }}\nexport fn read{suffix}(box: Box{suffix}<string>): string {{ box.value }}"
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
        fs::write(tmp.path().join("barrel.tg"), barrel).unwrap();
        fs::write(
            tmp.path().join("chain.tg"),
            "export { readA as forwardedA, readB } from \"./barrel\"",
        )
        .unwrap();
        for imports in [
            imports,
            "import { readA, readB } from \"./barrel\"".into(),
            "import { forwardedA as readA, readB } from \"./chain\"".into(),
        ] {
            let valid = format!(
                "{imports}\nconst _a = readA({{ value: \"ok\", meta: {{ label: \"a\" }} }})\nconst _b = readB({{ value: \"ok\", meta: {{ label: 42 }} }})"
            );
            let path = tmp.path().join("main.tg");
            let result = compiler.compile_file(&path, valid);
            assert!(!result.has_errors(), "{:?}", result.diagnostics);
            for (reader, label) in [("readA", "42"), ("readB", "\"a\"")] {
                let invalid = format!(
                    "{imports}\nconst _bad = {reader}({{ value: \"ok\", meta: {{ label: {label} }} }})"
                );
                assert!(compiler.compile_file(&path, invalid).has_errors());
            }
        }
    }
}
