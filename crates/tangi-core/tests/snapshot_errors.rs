//! Snapshot tests for Tangi error messages.
//!
//! Tests that parse errors and type checker diagnostics produce the expected
//! error output. Run `cargo insta review` to accept new snapshots.

use tangi_core::checker::Checker;
use tangi_core::diagnostic;
use tangi_core::parser::Parser;

/// Compile a source string and return rendered diagnostics (parse errors or type errors).
fn get_diagnostics(filename: &str, source: &str) -> String {
    match Parser::new(source).parse_program() {
        Err(errs) => {
            let diags = diagnostic::from_parse_errors(&errs);
            diagnostic::render_diagnostics(filename, source, &diags)
        }
        Ok(program) => {
            let diags = Checker::new().check(&program);
            if diags.is_empty() {
                return String::new();
            }
            diagnostic::render_diagnostics(filename, source, &diags)
        }
    }
}

fn error_fixture(name: &str) -> String {
    let path = format!("tests/fixtures/errors/{name}.tg");
    let source =
        std::fs::read_to_string(&path).unwrap_or_else(|_| panic!("failed to read fixture {path}"));
    get_diagnostics(&format!("{name}.tg"), &source)
}

#[test]
fn unknown_trait_points_at_the_original_impl_block() {
    let source = include_str!("fixtures/errors/trait_unknown.tg");
    let program = Parser::new(source).parse_program().expect("valid syntax");
    let diagnostics = Checker::new().check(&program);
    let mut errors = diagnostics
        .iter()
        .filter(|d| d.severity == diagnostic::Severity::Error);
    let error = errors.next().expect("unknown trait");
    assert_eq!(error.code.as_deref(), Some("E022"));
    let start = source.find("impl NonExistentTrait").expect("impl block");
    assert_eq!(
        error.span.start..error.span.end,
        start..source.trim_end().len()
    );
    assert!(errors.next().is_none(), "{diagnostics:?}");
}

// ── Parse Error Snapshots ───────────────────────────────────────

#[test]
fn snapshot_error_banned_let() {
    let output = error_fixture("banned_let");
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_error_banned_class() {
    let output = error_fixture("banned_class");
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_error_null_as_absence() {
    let output = error_fixture("null_as_absence");
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_error_reserved_word_binding() {
    let output = error_fixture("reserved_word_binding");
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_error_reserved_word_parameter() {
    let output = error_fixture("reserved_word_parameter");
    insta::assert_snapshot!(output);
}

// ── Type Checker Error Snapshots ────────────────────────────────

#[test]
fn snapshot_error_unused_import() {
    let output = get_diagnostics("test.tg", r#"import { useState } from "react""#);
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_error_unused_variable() {
    let output = get_diagnostics("test.tg", "const x = 42");
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_error_type_mismatch_comparison() {
    let output = get_diagnostics("test.tg", r#"const _x = 1 == "hello""#);
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_error_exported_missing_return_type() {
    let output = get_diagnostics("test.tg", "export function add(a: number, b: number) { a }");
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_error_unhandled_result() {
    let output = get_diagnostics("test.tg", "Ok(42)");
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_error_string_concat() {
    let output = get_diagnostics("test.tg", r#"const _x = "a" + "b""#);
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_error_banned_void() {
    let output = error_fixture("banned_void");
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_error_missing_return() {
    let output = get_diagnostics(
        "test.tg",
        "function getName(_id: string): string {\n  const _x = 42\n}",
    );
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_error_untrusted_import() {
    let output = get_diagnostics(
        "test.tg",
        "import { fetchUser } from \"some-lib\"\nconst _x = fetchUser(\"123\")",
    );
    insta::assert_snapshot!(output);
}

#[test]
fn explicit_result_try_requires_unwrapping_before_return() {
    // Explicit exception capture introduces the Result, not the import.
    let output = get_diagnostics(
        "test.tg",
        r#"import { transform } from "some-lib"
fn process(x: string): string {
    const result = Result.try(() => transform(x), mapErr: Error.fromUnknown)
    result
}"#,
    );
    assert!(output.contains("Result"), "{output}");
}

// ── Trait Error Snapshots ─────────────────────────────────────

#[test]
fn snapshot_error_trait_method_param_type_mismatch() {
    let output = get_diagnostics(
        "test.tg",
        r#"
trait Repo {
  fn create(self, input: number): string
}

struct MyRepo {}

impl Repo for MyRepo {
  fn create(self, input: string): string {
    input
  }
}
"#,
    );
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_error_trait_method_return_type_mismatch() {
    let output = get_diagnostics(
        "test.tg",
        r#"
trait Repo {
  fn create(self): number
}

struct MyRepo {}

impl Repo for MyRepo {
  fn create(self): string {
    "oops"
  }
}
"#,
    );
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_error_trait_missing_method() {
    let output = error_fixture("trait_missing_method");
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_error_trait_unknown() {
    let output = error_fixture("trait_unknown");
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_error_trait_default_method_not_required() {
    // Default methods should not be required in implementations
    let source = r#"
trait MatchesText {
  fn eq(self, other: string): boolean
  fn neq(self, other: string): boolean {
    !(self |> eq(other))
  }
}

struct User { name: string }

impl MatchesText for User {
  fn eq(self, other: string): boolean {
    self.name == other
  }
}
"#;
    let program = Parser::new(source)
        .parse_program()
        .expect("parse should succeed");
    let diags = Checker::new().check(&program);
    let errors: Vec<_> = diags
        .iter()
        .filter(|d| d.severity == diagnostic::Severity::Error)
        .collect();
    // Should produce no errors - neq has a default implementation
    assert!(
        errors.is_empty(),
        "Expected no errors but got: {:?}",
        errors.iter().map(|d| &d.message).collect::<Vec<_>>()
    );
}

#[test]
fn snapshot_error_unknown_named_argument() {
    let output = get_diagnostics(
        "test.tg",
        "fn add(a: number, b: number): number { a + b }\nconst _x = add(pooopy: 22)",
    );
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_error_todo_warning() {
    let output = get_diagnostics("test.tg", "fn process(x: number): number {\n  todo\n}");
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_error_member_access_on_non_record_type() {
    let output = get_diagnostics(
        "test.tg",
        "fn check(items: [number]): number {\n  items.gibberish\n}",
    );
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_error_no_cascade_from_undefined_name() {
    // When a name is undefined, the error type (Type::Error) should suppress
    // cascading "type mismatch" errors on downstream uses.
    let output = get_diagnostics("test.tg", "fn check(): number {\n  undefined_name + 1\n}");
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_error_no_cascade_from_invalid_field_access() {
    // When field access fails, Type::Error suppresses cascading errors
    // on the result (e.g. no "found <error>" type mismatch message).
    let output = get_diagnostics(
        "test.tg",
        "struct User { name: string }\nfn check(u: User): number {\n  u.missing_field\n}",
    );
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_error_trait_used_as_parameter_type() {
    let output = get_diagnostics(
        "test.tg",
        r#"
trait Repo {
  fn create(self): string
}

struct MyRepo {}

impl Repo for MyRepo {
  fn create(self): string { "ok" }
}

fn doThing(repo: Repo): string {
  "hi"
}
"#,
    );
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_error_trait_used_as_return_type() {
    let output = get_diagnostics(
        "test.tg",
        r#"
trait Repo {
  fn create(self): string
}

fn getRepo(): Repo {
  todo
}
"#,
    );
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_error_trait_used_in_const_annotation() {
    let output = get_diagnostics(
        "test.tg",
        r#"
trait Repo {
  fn create(self): string
}

const x: Repo = todo
"#,
    );
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_error_undefined_type_in_annotation() {
    let output = get_diagnostics("test.tg", r#"fn doThing(x: GhostType): string { "hi" }"#);
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_error_field_access_on_unknown_from_bad_annotation() {
    let output = get_diagnostics(
        "test.tg",
        r#"fn doThing(x: GhostType): string { x.someField }"#,
    );
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_error_passing_unknown_to_typed_param() {
    let output = get_diagnostics(
        "test.tg",
        r#"
fn takes(x: string): string { x }
fn doThing(x: GhostType): string { takes(x) }
"#,
    );
    insta::assert_snapshot!(output);
}
