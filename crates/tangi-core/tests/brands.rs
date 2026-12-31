#![cfg(feature = "native")]

use tangi_core::build::PackageCompiler;

#[test]
fn brands_require_construction_and_widen_only_in_the_allowed_direction() {
    let root = tempfile::tempdir().unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let good = compiler.compile_file(
        &root.path().join("good.tg"),
        r#"
brand UserId = string
brand Box<T> = Array<T>
export fn make(raw: string): UserId { UserId(raw) }
export fn raw(id: UserId): string { id }
export fn generic(): Box<number> { Box([1, 2]) }
"#
        .into(),
    );
    assert!(!good.has_errors(), "{:?}", good.diagnostics);
    for (name, body) in [
        ("raw", "export fn wrong(): UserId { \"raw\" }"),
        ("other", "export fn wrong(id: TeamId): UserId { id }"),
        ("field", "export fn wrong() { User { id: \"raw\" } }"),
    ] {
        let source = format!(
            "brand UserId = string\nbrand TeamId = string\nstruct User {{ id: UserId }}\n{body}"
        );
        let bad = compiler.compile_file(&root.path().join(format!("{name}.tg")), source);
        assert!(bad.has_errors(), "{name}: {:?}", bad.diagnostics);
    }
}

#[test]
fn validation_is_fallible_even_for_constants_and_literal_checks_are_bounded() {
    let root = tempfile::tempdir().unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let prefix = r#"
fn positive(n: number): boolean { n > 0 }
#[validate(positive, message: "positive", code: "positive")]
brand Positive = number
"#;
    let good = compiler.compile_file(&root.path().join("good.tg"), format!("{prefix}\nconst minimum = 1\nexport fn checked(): Positive {{ Positive.literal(minimum + 2) }}"));
    assert!(!good.has_errors(), "{:?}", good.diagnostics);
    for (name, body) in [
        ("fallible", "export fn wrong(): Positive { Positive(1) }"),
        (
            "invalid",
            "export fn wrong(): Positive { Positive.literal(-1) }",
        ),
        (
            "runtime",
            "export fn wrong(n: number): Positive { Positive.literal(n) }",
        ),
    ] {
        let bad = compiler.compile_file(
            &root.path().join(format!("{name}.tg")),
            format!("{prefix}\n{body}"),
        );
        assert!(bad.has_errors(), "{name}: {:?}", bad.diagnostics);
    }
}

#[test]
fn imported_brands_keep_identity_through_reexports_and_aliases() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join("ids.tg"),
        "export brand UserId = string\nexport fn make(raw: string): UserId { UserId(raw) }",
    )
    .unwrap();
    std::fs::write(
        root.path().join("other.tg"),
        "export brand UserId = string\nexport fn makeOther(raw: string): UserId { UserId(raw) }",
    )
    .unwrap();
    std::fs::write(
        root.path().join("barrel.tg"),
        "export { UserId, make } from \"./ids\"",
    )
    .unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let good = compiler.compile_file(
        &root.path().join("good.tg"),
        r#"
import { UserId as Id, make } from "./barrel"
export fn same(): Id { make("id") }
export fn direct(): Id { Id("id") }
"#
        .into(),
    );
    assert!(!good.has_errors(), "{:?}", good.diagnostics);
    let bad = compiler.compile_file(
        &root.path().join("bad.tg"),
        r#"
import { UserId } from "./barrel"
import { makeOther } from "./other"
export fn wrong(): UserId { makeOther("id") }
"#
        .into(),
    );
    assert!(bad.has_errors(), "{:?}", bad.diagnostics);
}

#[test]
fn direct_property_generation_never_bypasses_brand_validation() {
    let root = tempfile::tempdir().unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    for source in [
        "brand Id = string\nproperty \"brand\"(id: Id) { assert true }",
        "brand Id = string\nstruct User { id: Id }\nproperty \"record\"(user: User) { assert true }",
        "#[opaque]\nbrand Secret = string\nproperty \"opaque\"(secret: Secret) { assert true }",
    ] {
        let output = compiler.compile_file(&root.path().join("property.tg"), source.into());
        assert!(output.has_errors(), "{:?}", output.diagnostics);
        assert!(
            output
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.message.contains("cannot generate")),
            "{:?}",
            output.diagnostics
        );
    }
}

#[test]
fn typescript_brand_constructors_validate_once_and_keep_typed_errors() {
    let root = tempfile::tempdir().unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let output = compiler.compile_file(
        &root.path().join("model.tg"),
        r#"
export brand UserId = string
export brand TeamId = string
#[validate((n) => n > 0, message: "positive", code: "positive")]
#[validate((n) => n < 10, message: "small", code: "small")]
export brand Positive = number
fn value(n: number): boolean { n > 0 }
#[validate(value)]
export brand NamedPositive = number
#[opaque]
export brand Secret = string
export fn secret(raw: string): Secret { Secret(raw) }
"#
        .into(),
    );
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    std::fs::write(root.path().join("model.ts"), output.code).unwrap();
    std::fs::write(
        root.path().join("driver.ts"),
        r#"
import { UserId, TeamId, Positive, NamedPositive, secret, type Secret } from './model.ts';
const id: UserId = UserId('one');
const widened: string = id;
// @ts-expect-error raw representation is not a brand
const raw: UserId = 'one';
// @ts-expect-error unrelated brands are not interchangeable
const other: UserId = TeamId('one');
const valid = Positive(3);
if (!valid.ok || valid.value !== 3) throw Error('success');
const first = Positive(-1);
if (first.ok || first.error.code !== 'positive') throw Error('first validator');
const second = Positive(12);
if (second.ok || second.error.code !== 'small') throw Error('second validator');
if (!NamedPositive(2).ok || NamedPositive(-2).ok) throw Error('named validator capture');
const hidden: Secret = secret('private');
// @ts-expect-error opaque brands do not widen publicly
const leak: string = hidden;
if (widened !== 'one') throw Error('wrapper allocation');
"#,
    )
    .unwrap();
    let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules/typescript/bin/tsc");
    let checked = std::process::Command::new("node")
        .arg(tsc)
        .args([
            "--strict",
            "--noEmit",
            "--skipLibCheck",
            "--target",
            "esnext",
            "--module",
            "esnext",
            "--moduleResolution",
            "bundler",
            "--allowImportingTsExtensions",
        ])
        .arg(root.path().join("driver.ts"))
        .output()
        .unwrap();
    assert!(
        checked.status.success(),
        "{}{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
    let runtime = std::process::Command::new("bun")
        .arg(root.path().join("driver.ts"))
        .output()
        .unwrap();
    assert!(
        runtime.status.success(),
        "{}",
        String::from_utf8_lossy(&runtime.stderr)
    );
}

#[test]
fn private_named_validators_keep_imported_constructors_fallible() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join("positive.tg"),
        r#"
fn positive(n: number): boolean { n > 0 }
#[validate(positive, message: "positive", code: "positive")]
export brand Positive = number
"#,
    )
    .unwrap();
    std::fs::write(
        root.path().join("barrel.tg"),
        "export { Positive } from \"./positive\"",
    )
    .unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let good = compiler.compile_file(
        &root.path().join("good.tg"),
        r#"
import { Positive as Count } from "./barrel"
export fn make(n: number) { Count(n) }
export fn literal(): Count { Count.literal(3) }
"#
        .into(),
    );
    assert!(!good.has_errors(), "{:?}", good.diagnostics);
    let bad = compiler.compile_file(
        &root.path().join("bad.tg"),
        r#"
import { Positive } from "./barrel"
export fn unchecked(): Positive { Positive(1) }
"#
        .into(),
    );
    assert!(bad.has_errors(), "{:?}", bad.diagnostics);
}

#[test]
fn sequential_async_and_fallible_checks_preserve_original_errors() {
    let root = tempfile::tempdir().unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let output = compiler.compile_file(
        &root.path().join("checked.tg"),
        r#"
export enum Failure { TooLarge }
fn small(n: number): Result<(), Failure> {
    if n < 10 { Ok(()) } else { Err(TooLarge) }
}
async fn available(n: number): boolean { n != 7 }
#[validate((n) => n > 0, message: "positive", code: "positive")]
#[validate(small)]
#[validate(available, message: "available", code: "available")]
export brand Checked = number
export async fn construct(n: number) { Checked(n).await }
"#
        .into(),
    );
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    std::fs::write(root.path().join("checked.ts"), output.code).unwrap();
    std::fs::write(root.path().join("driver.ts"), r#"
import { Checked } from './checked.ts';
const valid = await Checked(3);
if (!valid.ok || valid.value !== 3) throw Error('valid');
const typed = await Checked(12);
if (typed.ok || !('__tag' in typed.error) || typed.error.__tag !== 'TooLarge') throw Error('typed error');
const unavailable = await Checked(7);
if (unavailable.ok || !('code' in unavailable.error) || unavailable.error.code !== 'available') throw Error('async bool');
"#).unwrap();
    let runtime = std::process::Command::new("bun")
        .arg(root.path().join("driver.ts"))
        .output()
        .unwrap();
    assert!(
        runtime.status.success(),
        "{}",
        String::from_utf8_lossy(&runtime.stderr)
    );
}

#[test]
fn opaque_records_and_enums_hide_representation_from_typescript() {
    let root = tempfile::tempdir().unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let output = compiler.compile_file(
        &root.path().join("opaque.tg"),
        r#"
#[opaque]
export struct Account { balance: number }
#[opaque]
export enum Token { Empty, Present(string) }
export fn account(): Account { Account { balance: 3 } }
export fn balance(account: Account): number { account.balance }
export fn token(): Token { Present("secret") }
export fn text(token: Token): string { match token { Empty -> "", Present(value) -> value } }
"#
        .into(),
    );
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    std::fs::write(root.path().join("opaque.ts"), output.code).unwrap();
    std::fs::write(
        root.path().join("driver.ts"),
        r#"
import { account, balance, token, text, type Account, type Token } from './opaque.ts';
const a: Account = account();
if (balance(a) !== 3 || text(token()) !== 'secret') throw Error('private projection');
// @ts-expect-error no public fields
const leak = a.balance;
// @ts-expect-error structural construction is private
const forged: Account = { balance: 3 };
// @ts-expect-error enum representation is private
const tag = token().__tag;
// @ts-expect-error enum construction is private
const forgedToken: Token = { __tag: 'Empty' };
"#,
    )
    .unwrap();
    let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules/typescript/bin/tsc");
    let checked = std::process::Command::new("node")
        .arg(tsc)
        .args([
            "--strict",
            "--noEmit",
            "--skipLibCheck",
            "--target",
            "esnext",
            "--module",
            "esnext",
            "--moduleResolution",
            "bundler",
            "--allowImportingTsExtensions",
        ])
        .arg(root.path().join("driver.ts"))
        .output()
        .unwrap();
    assert!(
        checked.status.success(),
        "{}{}\n{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr),
        std::fs::read_to_string(root.path().join("opaque.ts")).unwrap()
    );
}

#[test]
fn named_lambda_validators_share_the_constructor_input_context() {
    let root = tempfile::tempdir().unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let output = compiler.compile_file(
        &root.path().join("lambda.tg"),
        r#"
const minimum = 0
const positive = (n: number) => n > minimum
#[validate(positive, message: "positive")]
export brand Positive = number
export fn make(n: number) { Positive(n) }
export fn literal(): Positive { Positive.literal(3) }
"#
        .into(),
    );
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
}

#[test]
fn imported_opaque_brands_never_widen_or_expose_their_constructor() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join("secret.tg"),
        r#"
#[opaque]
export brand Secret = string
export fn make(raw: string): Secret { Secret(raw) }
"#,
    )
    .unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    for (name, body) in [
        ("widen", "export fn leak(): string { make(\"secret\") }"),
        (
            "construct",
            "export fn forge(): Secret { Secret(\"secret\") }",
        ),
        (
            "literal",
            "export fn forge(): Secret { Secret.literal(\"secret\") }",
        ),
    ] {
        let output = compiler.compile_file(
            &root.path().join(format!("{name}.tg")),
            format!("import {{ Secret, make }} from \"./secret\"\n{body}"),
        );
        assert!(output.has_errors(), "{name}: {:?}", output.diagnostics);
    }
}

#[test]
fn literal_evaluation_does_not_confuse_shadowed_runtime_values_with_constants() {
    let root = tempfile::tempdir().unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let output = compiler.compile_file(
        &root.path().join("shadow.tg"),
        r#"
const n = 1
#[validate((n) => n > 0)]
brand Positive = number
export fn unsafe(n: number): Positive { Positive.literal(n) }
"#
        .into(),
    );
    assert!(output.has_errors(), "{:?}", output.diagnostics);
}

#[test]
fn literal_validation_uses_definition_scope_for_functions_and_constants() {
    let root = tempfile::tempdir().unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    for (name, declarations) in [
        (
            "named",
            "const limit = 10\nfn valid(n: number): boolean { n >= limit }",
        ),
        ("constant", "const minimum = 10\nconst limit = minimum"),
        (
            "lambda",
            "const limit = 10\nconst valid = (n: number) => n >= limit",
        ),
        (
            "constant_expression",
            "const minimum = 10\nconst limit = minimum + 0",
        ),
    ] {
        let parameter = if name.starts_with("constant") {
            "minimum"
        } else {
            "limit"
        };
        let predicate = if name.starts_with("constant") {
            format!("{parameter} >= limit")
        } else {
            format!("valid({parameter})")
        };
        for (value, rejected) in [(1, true), (10, false)] {
            let output = compiler.compile_file(
                &root.path().join(format!("{name}_{value}.tg")),
                format!("{declarations}\n#[validate(({parameter}) => {predicate})]\nbrand Positive = number\nexport const checked = Positive.literal({value})"),
            );
            assert_eq!(
                output.has_errors(),
                rejected,
                "{name}: {:?}",
                output.diagnostics
            );
        }
    }
}
