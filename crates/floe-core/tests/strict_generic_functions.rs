#![cfg(feature = "native")]

use floe_core::build::PackageCompiler;

fn tsc(root: &std::path::Path, args: &[&str], entry: &str) {
    let compiler = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules/typescript/bin/tsc");
    let output = std::process::Command::new("node")
        .arg(compiler)
        .args([
            "--strict",
            "--skipLibCheck",
            "--target",
            "esnext",
            "--module",
            "esnext",
            "--moduleResolution",
            "bundler",
            "--allowImportingTsExtensions",
        ])
        .args(args)
        .arg(root.join(entry))
        .current_dir(root)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn inferred_generics_preserve_strict_source_and_declaration_consumers() {
    let root = tempfile::tempdir().unwrap();
    let source = r#"
export type Reply<T> = Ready(T) | Missing
export fn identity(value) { value }
export fn wrap(value) { Ready(value) }
export fn pair<T>(left: T, right) { (left, right) }
export fn numeric(value) { value + 1 }
export fn defaulted(value = 1) { value }
export fn annotated(value): number { value + 1 }
export async fn asynchronous(value) { value }
"#;
    std::fs::write(root.path().join("producer.fl"), source).unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let output = compiler.compile_file(&root.path().join("producer.fl"), source.into());
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    std::fs::write(root.path().join("producer.ts"), output.code).unwrap();
    let consumer = r#"
import { identity, wrap, pair, numeric, defaulted, annotated, asynchronous, type Reply } from './producer';
const text: string = identity('hello');
const number: number = identity(42);
const record: { id: number } = identity({ id: 1 });
const wrappedText: Reply<string> = wrap('hello');
const wrappedNumber: Reply<number> = wrap(42);
const tuple: readonly [string, number] = pair('hello', 42);
const incremented: number = numeric(1);
const defaultValue: number = defaulted();
const explicitReturn: number = annotated(1);
const awaited: Promise<string> = asynchronous('hello');
// @ts-expect-error identity must not erase the argument/result relationship
const wrongIdentity: number = identity('hello');
// @ts-expect-error wrapped payload must retain its argument type
const wrongWrapper: Reply<number> = wrap('hello');
// @ts-expect-error independent inferred and declared generics must not be conflated
const wrongTuple: readonly [number, string] = pair('hello', 42);
// @ts-expect-error constrained inference must reject incompatible arguments
numeric('hello');
// @ts-expect-error an explicit result annotation does not erase parameter inference
annotated('hello');
// @ts-expect-error asynchronous identity must retain its payload type
const wrongPromise: Promise<number> = asynchronous('hello');
"#;
    std::fs::write(root.path().join("consumer.ts"), consumer).unwrap();
    tsc(root.path(), &["--noEmit"], "consumer.ts");
    tsc(
        root.path(),
        &[
            "--declaration",
            "--emitDeclarationOnly",
            "--outDir",
            "declarations",
        ],
        "producer.ts",
    );
    std::fs::write(root.path().join("declarations/consumer.ts"), consumer).unwrap();
    tsc(
        &root.path().join("declarations"),
        &["--noEmit"],
        "consumer.ts",
    );
}

#[test]
fn inferred_generics_preserve_cross_module_floe_relationships() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join("producer.fl"),
        r#"
export type Reply<T> = Ready(T) | Missing
export fn identity(value) { value }
export fn wrap(value) { Ready(value) }
"#,
    )
    .unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let output = compiler.compile_file(
        &root.path().join("consumer.fl"),
        r#"
import { identity, wrap, Reply } from "./producer.fl"
export fn text(): string { identity("hello") }
export fn number(): number { identity(42) }
export fn wrappedText(): Reply<string> { wrap("hello") }
export fn wrappedNumber(): Reply<number> { wrap(42) }
"#
        .into(),
    );
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    let invalid = compiler.compile_file(
        &root.path().join("invalid.fl"),
        r#"
import { identity, wrap, Reply } from "./producer.fl"
export fn wrongIdentity(): number { identity("hello") }
export fn wrongWrapper(): Reply<number> { wrap("hello") }
"#
        .into(),
    );
    assert!(
        invalid.has_errors(),
        "cross-module inference erased payload types"
    );
    assert!(
        invalid
            .diagnostics
            .iter()
            .filter(|d| d.severity == floe_core::diagnostic::Severity::Error)
            .count()
            >= 2,
        "{:?}",
        invalid.diagnostics
    );
}

#[test]
fn unsupported_inferred_member_constraints_report_the_access() {
    let root = tempfile::tempdir().unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    for source in [
        "export fn field(value) { value.name }",
        "export fn discarded(value) { const result = value.name\n42 }",
    ] {
        let output = compiler.compile_file(&root.path().join("member.fl"), source.into());
        assert!(
            output.has_errors(),
            "unsupported member constraint was emitted"
        );
        let diagnostic = output
            .diagnostics
            .iter()
            .find(|d| {
                d.message
                    .contains("cannot infer a parameter type from member access")
            })
            .unwrap();
        assert_eq!(
            &source[diagnostic.span.start..diagnostic.span.end],
            "name",
            "{diagnostic:?}"
        );
    }
}

#[test]
fn unsupported_inferred_index_and_unknown_element_types_are_diagnosed() {
    let root = tempfile::tempdir().unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    for (source, message, blame) in [
        (
            "export fn indexed(value) { value[0] }",
            "cannot infer a parameter type from bracket access",
            "value[0]",
        ),
        (
            "export fn empty(value = []) { value }",
            "cannot infer a representable parameter type for `value`",
            "value",
        ),
        (
            "export fn added(left, right) { left + right }",
            "cannot infer a parameter type from arithmetic",
            "left",
        ),
    ] {
        let output = compiler.compile_file(&root.path().join("unsupported.fl"), source.into());
        assert!(output.has_errors(), "unsupported inference was emitted");
        let diagnostic = output
            .diagnostics
            .iter()
            .find(|d| d.message.contains(message))
            .unwrap();
        assert!(
            source[diagnostic.span.start..diagnostic.span.end].contains(blame),
            "{diagnostic:?}"
        );
    }
}
