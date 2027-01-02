#![cfg(feature = "native")]

use tangi_core::build::PackageCompiler;

fn compile(source: &str) -> tangi_core::build::CompiledFile {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("adoption.tg");
    std::fs::write(&path, source).unwrap();
    PackageCompiler::new(root.path().to_owned())
        .in_revision()
        .compile_file(&path, source.into())
}

#[test]
fn native_generic_promise_handlers_keep_awaited_binders_representable() {
    let source = r#"
export fn defer<T>(operation: () -> Promise<T>): Promise<T> {
    Promise.resolve().then(operation)
}
export fn map<T>(value: Promise<T>, work: (T) -> Promise<T>): Promise<T> {
    value.then(work)
}
export fn rethrow<T>(value: Promise<T>): Promise<T> {
    value.catch((error) => { throw error })
}
export fn deferUnit<T>(operation: () -> Promise<T>): Promise<T> {
    Promise.resolve(()).then(() => operation())
}
fn run<T>(operation: () -> Promise<T>): Promise<T> { operation() }
export fn unknownCallback(operation: () -> Promise<unknown>): Promise<unknown> { run(operation) }
export async fn unknownAwait(value: Promise<unknown>): unknown { value |> await }
export fn rejected(): Promise<never> { Promise.reject() }
"#;
    let result = compile(source);
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
}

#[test]
fn adoption_normalization_does_not_equate_independent_binders_or_bare_payloads() {
    for source in [
        "export fn wrong<T, U>(value: Promise<T>): Promise<U> { value }",
        "export fn wrong<T>(value: T): T { Promise.resolve(value) }",
        "export fn wrong<T, U>(operation: () -> Promise<T>): Promise<U> { Promise.resolve().then(operation) }",
        "export fn wrong(value: Promise<number>): Promise<string> { value }",
    ] {
        let result = compile(source);
        assert!(
            result.has_errors(),
            "accepted incompatible return: {source}"
        );
    }
}

#[test]
fn nominal_foreign_name_does_not_bind_an_unrelated_source_type_parameter() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("sdk.ts"), "export declare class T { private brand: void; }\nexport declare function read(): Promise<T>;\n").unwrap();
    let path = root.path().join("adoption.tg");
    let source = "import { read } from \"./sdk\"\nexport fn wrong<T>(): Promise<T> { read() }\n";
    std::fs::write(&path, source).unwrap();
    let result = PackageCompiler::new(root.path().to_owned())
        .in_revision()
        .compile_file(&path, source.into());
    assert!(
        result.has_errors(),
        "foreign nominal T was confused with the caller's T"
    );
}

#[test]
fn configured_check_file_rebinds_arrow_promise_results_to_the_enclosing_generic() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join("tsconfig.json"),
        r#"{
        "compilerOptions": {
            "strict": true, "target": "ESNext", "lib": ["ESNext", "DOM"],
            "module": "Preserve", "moduleResolution": "bundler", "noEmit": true,
            "skipLibCheck": true, "noUncheckedIndexedAccess": true,
            "noImplicitReturns": true, "noUnusedLocals": true, "noUnusedParameters": true
        }
    }"#,
    )
    .unwrap();
    let path = root.path().join("deferred.tg");
    let source = "export fn deferOperation<T>(operation: () -> Promise<T>): Promise<T> {\n    Promise.resolve().then(() => operation())\n}\nexport fn watchOperation<T>(promise: Promise<T>, settled: () -> ()): () {\n    Promise.detach(promise.finally(settled), (_error) => ())\n}\n";
    std::fs::write(&path, source).unwrap();
    let diagnostics = PackageCompiler::new(root.path().to_owned())
        .in_revision()
        .check_file(&path, source);
    assert!(
        !diagnostics
            .iter()
            .any(|diagnostic| diagnostic.severity == tangi_core::diagnostic::Severity::Error),
        "{diagnostics:?}"
    );
}
