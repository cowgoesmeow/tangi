#![cfg(feature = "native")]
use std::fs;
use tangi_core::build::PackageCompiler;

#[test]
fn async_method_promises_and_trait_collisions_are_checked_before_emit() {
    let tmp = tempfile::tempdir().unwrap();
    let compiler = PackageCompiler::new(tmp.path().to_owned());
    let api = "export struct Counter { value: number }\nexport impl Counter { async fn read(self): number { self.value } }";
    fs::write(tmp.path().join("api.tg"), api).unwrap();
    for prelude in [api, "import { Counter } from \"./api\""] {
        for (result, valid) in [("number", false), ("Promise<number>", true)] {
            let source =
                format!("{prelude}\nexport fn readValue(c: Counter): {result} {{ c.read() }}");
            let result = compiler.compile_file(&tmp.path().join("use.tg"), source);
            assert_eq!(!result.has_errors(), valid, "{:?}", result.diagnostics);
        }
    }
    let collision = format!(
        "{api}\ntrait Read {{ fn read(self): number }}\nimpl Read for Counter {{ fn read(self): number {{ self.value }} }}"
    );
    let result = compiler.compile_file(&tmp.path().join("conflict.tg"), collision);
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.message.contains("conflicts with inherent method")),
        "{:?}",
        result.diagnostics
    );
}

#[test]
fn generic_async_methods_adopt_promise_payloads_locally_and_across_imports() {
    let tmp = tempfile::tempdir().unwrap();
    let compiler = PackageCompiler::new(tmp.path().to_owned()).in_revision();
    let api = r#"
export struct Box<T> { value: T }
export impl Box<T> {
    async fn get(self): T { self.value }
    async fn identity(value: T): T { value }
    async fn inferred(self) { self.value }
    async fn inferredIdentity(value: T) { value }
    async fn mapped<U>(self, f: (T) -> U) { f(self.value) }
    async fn concrete(self) { 42 }
}
"#;
    fs::write(tmp.path().join("api.tg"), api).unwrap();
    let producer = compiler.compile_file(&tmp.path().join("api.tg"), api.into());
    assert!(!producer.has_errors(), "{:?}", producer.diagnostics);
    fs::write(tmp.path().join("api.ts"), producer.code).unwrap();
    for (name, prelude) in [
        ("local", api),
        ("imported", "import { Box } from \"./api\""),
    ] {
        let source = format!(
            r#"
{prelude}
export fn direct(box: Box<Promise<number>>): Promise<number> {{ box.get() }}
export fn unbound(box: Box<Promise<number>>): Promise<number> {{
    const get = Box.get
    get(box)
}}
export fn associated(value: Promise<number>): Promise<number> {{ Box.identity(value) }}
export fn nested(box: Box<Promise<Promise<number>>>): Promise<number> {{ box.get() }}
export fn inferred(box: Box<Promise<number>>): Promise<number> {{ box.inferred() }}
export fn inferredAssociated(value: Promise<number>): Promise<number> {{ Box.inferredIdentity(value) }}
export fn mapped(box: Box<number>): Promise<string> {{ box.mapped((n) => "mapped") }}
export fn concrete(box: Box<string>): Promise<number> {{ box.concrete() }}
"#
        );
        let result = compiler.compile_file(&tmp.path().join(format!("{name}.tg")), source);
        assert!(!result.has_errors(), "{:?}", result.diagnostics);
        fs::write(tmp.path().join(format!("{name}.ts")), result.code).unwrap();
        let invalid = format!(
            "{prelude}\nexport fn wrong(box: Box<Promise<number>>): Promise<string> {{ box.inferred() }}"
        );
        let invalid =
            compiler.compile_file(&tmp.path().join(format!("{name}_invalid.tg")), invalid);
        assert!(
            invalid.has_errors(),
            "{name}: inferred method result lost its payload type"
        );
    }
    fs::write(
        tmp.path().join("driver.ts"),
        r#"
import * as local from "./local.ts";
import * as imported from "./imported.ts";
for (const api of [local, imported]) {
    for (const value of [
        await api.direct({ value: Promise.resolve(42) }),
        await api.unbound({ value: Promise.resolve(42) }),
        await api.associated(Promise.resolve(42)),
        await api.nested({ value: Promise.resolve(Promise.resolve(42)) }),
        await api.inferred({ value: Promise.resolve(42) }),
        await api.inferredAssociated(Promise.resolve(42)),
        await api.concrete({ value: "ignored" }),
    ]) {
        if (value !== 42) throw Error("generic async promise adoption");
    }
    if (await api.mapped({ value: 42 }) !== "mapped") throw Error("inferred method generic result");
}
"#,
    )
    .unwrap();
    let output = std::process::Command::new("bun")
        .arg(tmp.path().join("driver.ts"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
