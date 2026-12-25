use floe_core::{
    build::watch_program_signature,
    parser::{
        Parser,
        ast::{ItemKind, Program},
    },
};
use serde_json::Value;

// Compatibility oracle for the old allocation-heavy signature algorithm.
fn previous_signature(program: &Program) -> String {
    fn normalize(value: &mut Value) {
        match value {
            Value::Object(fields) => {
                fields.remove("span");
                fields.remove("id");
                for field in fields.values_mut() {
                    normalize(field);
                }
            }
            Value::Array(values) => {
                for value in values {
                    normalize(value);
                }
            }
            _ => {}
        }
    }
    let mut value = serde_json::to_value(program).unwrap();
    for (item, value) in program
        .items
        .iter()
        .zip(value["items"].as_array_mut().unwrap())
    {
        if let ItemKind::Function(function) = &item.kind
            && function.return_type.is_some()
            && function.params.iter().all(|param| param.type_ann.is_some())
        {
            value["kind"]["Function"]
                .as_object_mut()
                .unwrap()
                .remove("body");
        }
    }
    normalize(&mut value);
    serde_json::to_string(&value).unwrap()
}

#[test]
fn preserves_invalidation_contract() {
    let sources = [
        "export let f(x: number) -> number = { x + 1 }",
        "export let f(x: number) -> number = { x + 2 }",
        "export let f(x: string) -> string = { x }",
        "export let f(x: number = 1) -> number = { x }",
        "export let f(x: number = 2) -> number = { x }",
        "export let f(x: number) = { x + 1 }",
        "export let f(x: number) = { x + 2 }",
        "export let value = 1",
        "export let value = 2",
        "import { value } from \"./first\"\nexport let f() -> number = { value }",
        "import { value } from \"./second\"\nexport let f() -> number = { value }",
    ];
    let signatures: Vec<_> = sources
        .iter()
        .map(|source| {
            let program = Parser::parse(source).unwrap();
            let signature = watch_program_signature(&program).unwrap();
            assert_eq!(signature, previous_signature(&program));
            signature
        })
        .collect();
    assert_eq!(signatures[0], signatures[1]);
    for (left, right) in [(0, 2), (3, 4), (5, 6), (7, 8), (9, 10)] {
        assert_ne!(signatures[left], signatures[right]);
    }
}

#[test]
#[ignore = "targeted signature time measurement"]
fn signature_profile() {
    let mut source = String::from("export let f(x: number) -> number = {\n");
    for index in 0..500 {
        source.push_str(&format!("let local{index} = x + {index}\n"));
    }
    source.push_str("x\n}");
    let program = Parser::parse(&source).unwrap();
    let start = std::time::Instant::now();
    for _ in 0..30 {
        std::hint::black_box(previous_signature(std::hint::black_box(&program)));
    }
    let before = start.elapsed();
    let start = std::time::Instant::now();
    for _ in 0..30 {
        std::hint::black_box(watch_program_signature(std::hint::black_box(&program)));
    }
    eprintln!(
        "signature 500 locals / 30 iterations: previous={before:?}, optimized={:?}",
        start.elapsed()
    );
}

#[test]
#[ignore = "targeted standalone startup cost attribution"]
fn startup_profile() {
    use floe_core::build::{CacheStore, PackageCompiler};
    use std::time::Instant;

    let project = tempfile::tempdir().unwrap();
    let start = Instant::now();
    std::hint::black_box(PackageCompiler::new(project.path().to_owned()));
    let initialization = start.elapsed();
    let start = Instant::now();
    assert!(CacheStore::compiler_fingerprint().is_some());
    let executable = start.elapsed();
    let start = Instant::now();
    assert!(CacheStore::project_fingerprint(project.path()).is_some());
    let configuration = start.elapsed();
    let start = Instant::now();
    assert!(CacheStore::compiler_fingerprint().is_some());
    eprintln!(
        "startup attribution: initialize={initialization:?}, executable={executable:?}, config={configuration:?}, memoized_executable={:?}",
        start.elapsed()
    );
}
