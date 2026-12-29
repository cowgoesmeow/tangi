#![cfg(feature = "native")]

use tangi_core::build::PackageCompiler;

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
export enum Reply<T> { Ready(T), Missing, }
export fn identity(value) { value }
export fn wrap(value) { Ready(value) }
export fn pair<T>(left: T, right) { (left, right) }
export struct Box<T> { value: T }
export fn boxed(value) { Box { value: value } }
export fn usePair(x: number | null) { pair<string>("hello", x) }
export fn numeric(value) { value + 1 }
export fn defaulted(value = 1) { value }
export fn annotated(value): number { value + 1 }
export async fn asynchronous(value) { value }
export type Awaited = string
export async fn explicitlyGeneric<T>(value: T) { value }
export async fn leadingDefault(flag = true, value) { value }
export async fn forwardPromise(value: Promise<string>, flag = true) { value }
export async fn forwardNested(value: Promise<Promise<string>>, flag = true) { value }
export fn positive(value) { value > 0 }
export fn negative(value) { 0 > value }
export fn atLeast(value) { value >= 0 }
export fn atMost(value) { value <= 0 }
export fn before(value) { value < "z" }
struct Person { name: string }
export fn field({ name }: Person): string { name }
export fn defaultField({ name } = { name: "Ada" }) { name }
export fn defaultGreeting({ name } = { name: "Ada" }, greeting = name) { greeting }
"#;
    std::fs::write(root.path().join("producer.tg"), source).unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let output = compiler.compile_file(&root.path().join("producer.tg"), source.into());
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    std::fs::write(root.path().join("producer.ts"), output.code).unwrap();
    let consumer = r#"
import { identity, wrap, pair, numeric, defaulted, annotated, asynchronous, explicitlyGeneric, leadingDefault, forwardPromise, forwardNested, positive, negative, atLeast, atMost, before, field, defaultField, defaultGreeting, type Reply, type Awaited } from './producer';
import { boxed, usePair } from './producer';
const boxedNumber: number = boxed(5).value;
// @ts-expect-error a generic record field keeps the caller's type
const boxedText: string = boxed(5).value;
const nullablePair: readonly [string, number | null] = usePair(null);
// @ts-expect-error nullable trailing arguments cannot lose their null member
const nonnullPair: readonly [string, number] = usePair(1);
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
const comparison: boolean = positive(1) && negative(-1) && atLeast(0) && atMost(0) && before("a");
const named: string = field({ name: "hello" });
const flattened: Promise<string> = forwardPromise(Promise.resolve("hello"));
declare const nested: Promise<Promise<string>>;
const shadowedUtility: Awaited = "local alias";
const adopted: Promise<string> = asynchronous(Promise.resolve("hello"));
const adoptedNested: Promise<string> = asynchronous(nested);
const adoptedExplicit: Promise<string> = explicitlyGeneric(Promise.resolve("hello"));
const leadingDefaultResult: Promise<string> = leadingDefault(undefined, Promise.resolve("hello"));
const adoptedThenable: Promise<string> = asynchronous({ then(resolve: (value: string) => unknown) { resolve("hello"); } });
// @ts-expect-error a generic async result must adopt its promise input
const wronglyNested: Promise<Promise<string>> = asynchronous(Promise.resolve("hello"));
const deeplyFlattened: Promise<string> = forwardNested(nested);
const defaultName: string = defaultField();
const suppliedName: string = defaultField({ name: "Grace" });
const greeting: string = defaultGreeting();
// @ts-expect-error async returns adopt rather than nest promises
const wrongNesting: Promise<Promise<string>> = forwardPromise(Promise.resolve("hello"));
// @ts-expect-error inferred destructured defaults retain their field type
defaultField({ name: 42 });
// @ts-expect-error a numeric comparison must constrain the input type
positive("one");
// @ts-expect-error a string comparison must constrain the input type
before(1);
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
fn inferred_generics_preserve_cross_module_tangi_relationships() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join("producer.tg"),
        r#"
export enum Reply<T> { Ready(T), Missing, }
export fn identity(value) { value }
export fn wrap(value) { Ready(value) }
"#,
    )
    .unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let output = compiler.compile_file(
        &root.path().join("consumer.tg"),
        r#"
import { identity, wrap, Reply } from "./producer.tg"
export fn text(): string { identity("hello") }
export fn number(): number { identity(42) }
export fn wrappedText(): Reply<string> { wrap("hello") }
export fn wrappedNumber(): Reply<number> { wrap(42) }
"#
        .into(),
    );
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    let invalid = compiler.compile_file(
        &root.path().join("invalid.tg"),
        r#"
import { identity, wrap, Reply } from "./producer.tg"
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
            .filter(|d| d.severity == tangi_core::diagnostic::Severity::Error)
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
        let output = compiler.compile_file(&root.path().join("member.tg"), source.into());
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
        (
            "export fn compared(left, right) { left > right }",
            "cannot infer a parameter type from relational comparison",
            "left",
        ),
        (
            "export fn field({ name }) { name }",
            "cannot infer a destructured parameter type",
            "name",
        ),
        (
            "export fn field({ name }) { name[0] }",
            "cannot infer a destructured parameter type",
            "name",
        ),
    ] {
        let output = compiler.compile_file(&root.path().join("unsupported.tg"), source.into());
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

#[test]
fn async_inferred_generics_preserve_imported_promise_payloads() {
    let root = tempfile::tempdir().unwrap();
    let producer = r#"
export enum Reply<T> { Ready(T), Missing, }
export async fn asynchronous(value) { value }
export async fn wrap(value) { Ready(value) }
export async fn explicitNoAwait(value: number): number { value }
export fn implicitNoAwait(): Promise<string> { "hello" }
export fn forward(value: Promise<string>): Promise<string> { value }
export async fn forwardPromise(value: Promise<string>, flag = true) { value }
export async fn forwardNested(value: Promise<Promise<string>>, flag = true) { value }
"#;
    std::fs::write(root.path().join("producer.tg"), producer).unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let producer_output = compiler.compile_file(&root.path().join("producer.tg"), producer.into());
    assert!(
        !producer_output.has_errors(),
        "{:?}",
        producer_output.diagnostics
    );
    let valid = compiler.compile_file(
        &root.path().join("consumer.tg"),
        r#"
import { asynchronous, wrap, explicitNoAwait, implicitNoAwait, forwardPromise, forwardNested, Reply } from "./producer"
export fn promised(): Promise<string> { asynchronous("hello") }
export async fn awaited(): string { asynchronous("hello") |> await }
export fn wrapped(): Promise<Reply<number>> { wrap(42) }
export async fn awaitedWrapper(): Reply<string> { wrap("hello") |> await }
export fn explicitForwarder(): Promise<number> { explicitNoAwait(42) }
export fn implicitForwarder(): Promise<string> { implicitNoAwait() }
export fn flattened(value: Promise<string>): Promise<string> { forwardPromise(value) }
export fn flattenedNested(value: Promise<Promise<string>>): Promise<string> { forwardNested(value) }
"#
        .into(),
    );
    assert!(!valid.has_errors(), "{:?}", valid.diagnostics);
    std::fs::write(root.path().join("producer.ts"), producer_output.code).unwrap();
    std::fs::write(root.path().join("consumer.ts"), valid.code).unwrap();
    tsc(root.path(), &["--noEmit"], "consumer.ts");
    std::fs::write(
        root.path().join("driver.ts"),
        r#"
import { forward, implicitNoAwait, explicitNoAwait } from "./producer.ts";
const original = Promise.resolve("hello");
if (forward(original) !== original) throw new Error("forwarder changed promise identity");
if (await implicitNoAwait() !== "hello") throw new Error("implicit async payload");
if (await explicitNoAwait(42) !== 42) throw new Error("explicit async payload");
"#,
    )
    .unwrap();
    tsc(root.path(), &["--noEmit"], "driver.ts");
    let run = std::process::Command::new("bun")
        .arg(root.path().join("driver.ts"))
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    for (index, declaration) in [
        "export fn wrongSync(): string { asynchronous(\"hello\") }",
        "export fn wrongPayload(): Promise<number> { asynchronous(\"hello\") }",
        "export async fn wrongAwaited(): number { asynchronous(\"hello\") |> await }",
        "export fn wrongWrapped(): Promise<Reply<number>> { wrap(\"hello\") }",
    ]
    .into_iter()
    .enumerate()
    {
        let output = compiler.compile_file(
            &root.path().join(format!("invalid{index}.tg")),
            format!("import {{ asynchronous, wrap, Reply }} from \"./producer.tg\"\n{declaration}"),
        );
        assert!(
            output.has_errors(),
            "accepted invalid imported async result: {declaration}"
        );
    }
}

#[test]
fn deferred_members_are_revalidated_against_final_parameter_types() {
    let root = tempfile::tempdir().unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let source = "export fn broken(value) { const result = value.missing\nvalue + 1 }";
    let invalid = compiler.compile_file(&root.path().join("broken.tg"), source.into());
    assert!(
        invalid.has_errors(),
        "deferred member access escaped final validation"
    );
    let diagnostic = invalid
        .diagnostics
        .iter()
        .find(|d| d.message.contains(".missing") && d.message.contains("number"))
        .unwrap();
    assert_eq!(
        &source[diagnostic.span.start..diagnostic.span.end],
        "missing"
    );

    let valid_source = r#"
struct Person { name: string }
fn requirePerson(value: Person): Person { value }
export fn resolvedField(value) {
    const name = value.name
    const checked = requirePerson(value)
    name
}
"#;
    let valid = compiler.compile_file(&root.path().join("resolved.tg"), valid_source.into());
    assert!(!valid.has_errors(), "{:?}", valid.diagnostics);
    std::fs::write(root.path().join("resolved.ts"), valid.code).unwrap();
    std::fs::write(
        root.path().join("consumer.ts"),
        r#"
import { resolvedField } from "./resolved";
const name: string = resolvedField({ name: "Ada" });
// @ts-expect-error the late receiver constraint must remain in the public signature
resolvedField({ name: 42 });
"#,
    )
    .unwrap();
    tsc(root.path(), &["--noEmit"], "consumer.ts");
}

#[test]
fn destructured_defaults_preserve_cross_module_parameter_and_result_types() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join("producer.tg"),
        r#"
export fn field({ name } = { name: "Ada" }) { name }
"#,
    )
    .unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let valid = compiler.compile_file(
        &root.path().join("consumer.tg"),
        r#"
import { field } from "./producer.tg"
export fn defaultName(): string { field() }
"#
        .into(),
    );
    assert!(!valid.has_errors(), "{:?}", valid.diagnostics);
    for (index, declaration) in ["export fn wrongResult(): number { field() }"]
        .into_iter()
        .enumerate()
    {
        let output = compiler.compile_file(
            &root.path().join(format!("invalid{index}.tg")),
            format!("import {{ field }} from \"./producer.tg\"\n{declaration}"),
        );
        assert!(
            output.has_errors(),
            "invalid defaulted destructuring contract accepted: {declaration}"
        );
    }
}

#[test]
fn generic_async_adoption_flows_through_local_and_imported_calls() {
    let root = tempfile::tempdir().unwrap();
    let producer = r#"
export type Awaited = string
export async fn asynchronous(value) { value }
export async fn explicitlyGeneric<T>(value: T) { value }
"#;
    std::fs::write(root.path().join("producer.tg"), producer).unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let producer_output = compiler.compile_file(&root.path().join("producer.tg"), producer.into());
    assert!(
        !producer_output.has_errors(),
        "{:?}",
        producer_output.diagnostics
    );
    let source = r#"
import { asynchronous, explicitlyGeneric } from "./producer"
export async fn local(value) { value }
export fn importedPromise(value: Promise<string>): Promise<string> { asynchronous(value) }
export fn localPromise(value: Promise<string>): Promise<string> { local(value) }
export fn importedExplicit(value: Promise<string>): Promise<string> { explicitlyGeneric(value) }
export fn importedNested(value: Promise<Promise<string>>): Promise<string> { asynchronous(value) }
export fn localNested(value: Promise<Promise<string>>): Promise<string> { local(value) }
export async fn awaitedImported(value: Promise<string>): string { asynchronous(value) |> await }
"#;
    let valid = compiler.compile_file(&root.path().join("consumer.tg"), source.into());
    assert!(!valid.has_errors(), "{:?}", valid.diagnostics);
    std::fs::write(root.path().join("producer.ts"), producer_output.code).unwrap();
    std::fs::write(root.path().join("consumer.ts"), valid.code).unwrap();
    tsc(root.path(), &["--noEmit"], "consumer.ts");
    for (index, declaration) in [
        "export fn wrongImported(value: Promise<string>): Promise<Promise<string>> { asynchronous(value) }",
        "export fn wrongLocal(value: Promise<string>): Promise<Promise<string>> { local(value) }",
        "export fn wrongExplicit(value: Promise<string>): Promise<Promise<string>> { explicitlyGeneric(value) }",
        "export async fn wrongAwaited(value: Promise<string>): number { asynchronous(value) |> await }",
    ].into_iter().enumerate() {
        let output = compiler.compile_file(
            &root.path().join(format!("invalid{index}.tg")),
            format!("import {{ asynchronous, explicitlyGeneric }} from \"./producer.tg\"\nasync fn local(value) {{ value }}\n{declaration}"),
        );
        assert!(output.has_errors(), "accepted a nested generic async contract: {declaration}");
    }
    std::fs::write(root.path().join("driver.ts"), r#"
import { asynchronous } from "./producer.ts";
const events: string[] = [];
const result: Promise<string> = asynchronous({ then(resolve: (value: string) => unknown) { events.push("then"); resolve("adopted"); } });
events.push("called");
events.push(await result);
if (events.join(",") !== "called,then,adopted") throw new Error(events.join(","));
"#).unwrap();
    tsc(root.path(), &["--noEmit"], "driver.ts");
    let run = std::process::Command::new("bun")
        .arg(root.path().join("driver.ts"))
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
}

#[test]
fn deferred_members_reject_conflicting_inferred_uses() {
    let root = tempfile::tempdir().unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let source = r#"
struct Person { name: string }
fn requirePerson(value: Person): Person { value }
export fn broken(value) {
    const numeric = value.name * 2
    const checked = requirePerson(value)
    numeric
}
"#;
    let output = compiler.compile_file(&root.path().join("conflict.tg"), source.into());
    assert!(
        output.has_errors(),
        "conflicting deferred field use was accepted"
    );
    let error = output
        .diagnostics
        .iter()
        .find(|d| {
            d.message.contains("member `.name`")
                && d.message.contains("expected `number`, found `string`")
        })
        .unwrap();
    assert_eq!(&source[error.span.start..error.span.end], "name");
    let valid = compiler.compile_file(
        &root.path().join("numeric.tg"),
        r#"
struct Counter { count: number }
fn requireCounter(value: Counter): Counter { value }
export fn numeric(value) {
    const doubled = value.count * 2
    const checked = requireCounter(value)
    doubled
}
"#
        .into(),
    );
    assert!(!valid.has_errors(), "{:?}", valid.diagnostics);
    std::fs::write(root.path().join("numeric.ts"), valid.code).unwrap();
    std::fs::write(
        root.path().join("consumer.ts"),
        r#"
import { numeric } from "./numeric";
const value: number = numeric({ count: 2 });
// @ts-expect-error the late receiver constraint must keep its numeric field
numeric({ count: "two" });
"#,
    )
    .unwrap();
    tsc(root.path(), &["--noEmit"], "consumer.ts");
}

#[test]
fn annotated_async_returns_constrain_inferred_inputs_and_imports() {
    let root = tempfile::tempdir().unwrap();
    let producer = r#"
export enum Reply<T> { Ready(T), Missing, }
export async fn asNumber(value): number { value }
export async fn asText(value): string { value }
export async fn fromPromise(value: Promise<number>): number { value }
export async fn wrapped(value): Reply<number> { Ready(value) }
export async fn defaultNumber(value = 0): number { value }
export async fn constant(value): number { 42 }
export fn localNumber(): Promise<number> { asNumber(1) }
"#;
    std::fs::write(root.path().join("producer.tg"), producer).unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let output = compiler.compile_file(&root.path().join("producer.tg"), producer.into());
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    let imported = compiler.compile_file(
        &root.path().join("imported.tg"),
        r#"
import { asNumber, asText, fromPromise, wrapped, defaultNumber, constant, Reply } from "./producer"
export fn number(): Promise<number> { asNumber(1) }
export fn text(): Promise<string> { asText("hello") }
export fn promise(value: Promise<number>): Promise<number> { fromPromise(value) }
export fn reply(): Promise<Reply<number>> { wrapped(1) }
export fn defaultValue(): Promise<number> { defaultNumber() }
export fn ignoredInput(): Promise<number> { constant("ignored") }
"#
        .into(),
    );
    assert!(!imported.has_errors(), "{:?}", imported.diagnostics);
    std::fs::write(root.path().join("producer.ts"), output.code).unwrap();
    std::fs::write(root.path().join("imported.ts"), imported.code).unwrap();
    tsc(root.path(), &["--noEmit"], "imported.ts");
    let consumer = r#"
import { asNumber, asText, fromPromise, wrapped, defaultNumber, constant, type Reply } from "./producer";
const number: Promise<number> = asNumber(1);
const text: Promise<string> = asText("hello");
const promised: Promise<number> = fromPromise(Promise.resolve(1));
const reply: Promise<Reply<number>> = wrapped(1);
const defaultValue: Promise<number> = defaultNumber();
const ignoredInput: Promise<number> = constant("ignored");
// @ts-expect-error the explicit numeric result constrains the inferred input
asNumber("wrong");
// @ts-expect-error the string contract constrains the inferred input independently
asText(1);
// @ts-expect-error the constructor payload follows the explicit result contract
wrapped("wrong");
// @ts-expect-error a defaulted input must still satisfy its numeric contract
defaultNumber("wrong");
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
    for (index, declaration) in [
        "export fn wrongInput(): Promise<number> { asNumber(\"wrong\") }",
        "export fn wrongResult(): Promise<string> { asNumber(1) }",
        "export fn wrongText(): Promise<string> { asText(1) }",
        "export fn wrongPromise(value: Promise<string>): Promise<number> { fromPromise(value) }",
        "export fn wrongReply(): Promise<Reply<number>> { wrapped(\"wrong\") }",
        "export fn wrongDefault(): Promise<number> { defaultNumber(value: \"wrong\") }",
    ]
    .into_iter()
    .enumerate()
    {
        let output = compiler.compile_file(
            &root.path().join(format!("invalidImported{index}.tg")),
            format!("import {{ asNumber, asText, fromPromise, wrapped, defaultNumber, Reply }} from \"./producer.tg\"\n{declaration}"),
        );
        assert!(
            output.has_errors(),
            "invalid imported async contract accepted: {declaration}"
        );
    }
    for (index, source) in [
        "export async fn wrongDefault(value = \"wrong\"): number { value }",
        "export async fn wrongPromise(value: Promise<string>): number { value }",
        "export async fn wrongGeneric<T>(value: T): number { value }",
        "async fn asNumber(value): number { value }\nexport fn wrongLocal(): Promise<number> { asNumber(\"wrong\") }",
    ].into_iter().enumerate() {
        let output = compiler.compile_file(&root.path().join(format!("invalidLocal{index}.tg")), source.into());
        assert!(output.has_errors(), "invalid local async contract accepted: {source}");
    }
}

#[test]
fn inferred_array_results_preserve_compound_element_types() {
    let root = tempfile::tempdir().unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let output = compiler.compile_file(
        &root.path().join("producer.tg"),
        r#"
export fn keep(xs: Array<Option<number | null>>, flag = true) { xs }
export fn results(xs: Array<Result<number, string>>, flag = true) { xs }
export fn callbacks(xs: Array<(number) -> number>, flag = true) { xs }
"#
        .into(),
    );
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    std::fs::write(root.path().join("producer.ts"), output.code).unwrap();
    let consumer = r#"
import { keep, results, callbacks } from "./producer";
const optional: Array<number | null | undefined> = keep([1, null, undefined]);
const result: Array<{ ok: true; value: number } | { ok: false; error: string }> = results([{ ok: true, value: 1 }]);
const functions: Array<(value: number) => number> = callbacks([(value: number) => value + 1]);
// @ts-expect-error a nullable numeric element must not become an untyped array
keep(["wrong"]);
// @ts-expect-error a function element's result must retain its numeric contract
callbacks([(value: number) => String(value)]);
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
fn returned_lambdas_do_not_escape_unresolved_input_diagnostics() {
    let root = tempfile::tempdir().unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    for (index, (source, message, blame)) in [
        (
            "export fn make() { (value) => value.name }",
            "member access",
            "name",
        ),
        ("export fn make() { (a, b) => a + b }", "arithmetic", "+"),
        (
            "export fn make() { const selected = (value) => value.name\nselected }",
            "member access",
            "name",
        ),
        (
            "export fn make() { () => (value) => value.name }",
            "member access",
            "name",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let output = compiler.compile_file(
            &root.path().join(format!("unresolved{index}.tg")),
            source.into(),
        );
        assert!(
            output.has_errors(),
            "unresolved returned lambda was accepted: {source}"
        );
        let diagnostic = output
            .diagnostics
            .iter()
            .find(|d| {
                d.message.starts_with("cannot infer a parameter type from ")
                    && d.message.ends_with(message)
            })
            .unwrap();
        assert!(
            source[diagnostic.span.start..diagnostic.span.end].contains(blame),
            "{diagnostic:?}"
        );
    }
    let valid = compiler.compile_file(
        &root.path().join("typed.tg"),
        r#"
export fn make(): (number, number) -> number { (a, b) => a + b }
"#
        .into(),
    );
    assert!(!valid.has_errors(), "{:?}", valid.diagnostics);
    std::fs::write(root.path().join("typed.ts"), valid.code).unwrap();
    std::fs::write(
        root.path().join("consumer.ts"),
        r#"
import { make } from "./typed";
const add = make();
const sum: number = add(1, 2);
// @ts-expect-error contextual numeric inputs must remain checked
add("one", 2);
"#,
    )
    .unwrap();
    tsc(root.path(), &["--noEmit"], "consumer.ts");
}
