//! Snapshot tests for Tangi codegen: .tg fixtures -> TypeScript output.
//!
//! Each test reads a .tg fixture file, parses + codegen, and compares
//! against an insta snapshot. Run `cargo insta review` to accept new snapshots.

use std::collections::HashMap;
use tangi_core::checker::{self, Checker};
use tangi_core::codegen::Codegen;
use tangi_core::parser::Parser;
use tangi_core::resolve::{ResolvedImports, TsconfigPaths};

fn compile(source: &str) -> String {
    let program = Parser::new(source)
        .parse_program()
        .expect("fixture should parse");
    let (_, expr_types, _, shadowed) = Checker::new().check_full(&program);
    let typed = checker::lower_to_typed(
        program,
        &expr_types,
        &std::collections::HashSet::new(),
        &shadowed,
        &Default::default(),
    );
    Codegen::new().preview_lowering(&typed).code
}

/// Compile `consumer` in a temp directory that also contains the named
/// sibling `.tg` files (for cross-file `import { ... } from "./name"`).
/// Returns the consumer's TypeScript output.
fn compile_cross_file(consumer: &str, siblings: &[(&str, &str)]) -> String {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path();
    for (name, source) in siblings {
        std::fs::write(root.join(format!("{name}.tg")), source).expect("write sibling");
    }
    let consumer_path = root.join("use.tg");
    std::fs::write(&consumer_path, consumer).expect("write consumer");

    let program = Parser::new(consumer)
        .parse_program()
        .expect("consumer should parse");
    let tsconfig = TsconfigPaths::default();
    let resolved: HashMap<String, ResolvedImports> =
        tangi_core::resolve::resolve_imports(&consumer_path, &program, &tsconfig);

    let (_, expr_types, _, shadowed) = Checker::with_imports(resolved.clone()).check_full(&program);
    let typed = checker::lower_to_typed(
        program,
        &expr_types,
        &std::collections::HashSet::new(),
        &shadowed,
        &resolved,
    );
    Codegen::with_imports(&resolved)
        .preview_lowering(&typed)
        .code
}

fn compile_fixture(name: &str) -> String {
    let path = format!("tests/fixtures/{name}.tg");
    let source =
        std::fs::read_to_string(&path).unwrap_or_else(|_| panic!("failed to read fixture {path}"));
    compile(&source)
}

#[cfg(feature = "native")]
#[test]
#[ignore = "requires bun and experiments/tsrs-interop npm dependencies"]
fn declarations_are_consumable_across_typescript_versions() {
    let experiment =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../experiments/tsrs-interop");
    let dir = tempfile::tempdir().unwrap();
    let code = compile(
        r#"
export type Person = { name: string, age: number }
export type OptionalPerson = Partial<Person>
export type People = Array<Person>
export type PersonIndex = Record<string, Person>
export fn identity<T>(value: T): T { value }
export fn greet(person: Person): string { person.name }
export fn optional(value: Option<string>): Option<string> { value }
export enum Outcome { Found { person: Person }, Missing, }
"#,
    );
    std::fs::write(dir.path().join("generated.d.ts"), declarations(code)).unwrap();
    // Every compiler consumes the same native-emitted declarations, without
    // access to the implementation or re-emission by the consumer compiler.
    // Bidirectional assignments catch widened returns and narrowed inputs.
    std::fs::write(
        dir.path().join("consumer.ts"),
        r#"
import { identity, greet, optional, type Person, type OptionalPerson, type People, type PersonIndex } from './generated.js';
declare const expectedIdentity: <T>(value: T) => T;
const identityForward: typeof expectedIdentity = identity;
const identityBackward: typeof identity = expectedIdentity;
declare const expectedGreet: (person: { name: string; age: number }) => string;
import type { Outcome } from './generated.js';
declare const outcome: Outcome;
if (outcome.__tag === 'Found') {
  const found: string = outcome.person.name;
  // @ts-expect-error narrowing must exclude the other arm's shape
  const missing: 'Missing' = outcome.__tag;
} else {
  const missing: 'Missing' = outcome.__tag;
  // @ts-expect-error payload is only present in the Found arm
  outcome.person;
}
const greetForward: typeof expectedGreet = greet;
const greetBackward: typeof greet = expectedGreet;
const person: Person = identity({ name: 'Ada', age: 37 });
const name: string = greet(person);
const maybe: string | undefined = optional(undefined);
// @ts-expect-error null is not None
optional(null);
// @ts-expect-error a generic call must not lose its inferred property types
const wrong: number = identity({ name: 'Ada' }).name;
// @ts-expect-error optional data may be undefined to a strict TS consumer
const required: string = optional(undefined);
// @ts-expect-error required properties remain required
greet({ name: 'Ada' });

// Exact optional properties distinguish omission from a present undefined.
const omitted: OptionalPerson = {};
const present: OptionalPerson = { name: 'Ada', age: 37 };
// @ts-expect-error omission does not permit explicitly undefined property values
const explicitUndefined: OptionalPerson = { name: undefined };
declare const optionalPerson: OptionalPerson;
const optionalName: string | undefined = optionalPerson.name;
// @ts-expect-error reading an optional property still requires an absence check
const requiredName: string = optionalPerson.name;
if (optionalPerson.name !== undefined) {
  const narrowedName: string = optionalPerson.name;
}

// Both array and index-signature reads include undefined until narrowed.
declare const people: People;
declare const index: PersonIndex;
const maybeArrayPerson: Person | undefined = people[0];
const maybeIndexPerson: Person | undefined = index['missing'];
// @ts-expect-error an unchecked array read is not a guaranteed element
const requiredArrayPerson: Person = people[0];
// @ts-expect-error an unchecked dictionary read is not a guaranteed entry
const requiredIndexPerson: Person = index['missing'];
const arrayPerson = people[0];
const indexPerson = index['missing'];
if (arrayPerson !== undefined && indexPerson !== undefined) {
  const arrayName: string = arrayPerson.name;
  const indexName: string = indexPerson.name;
}
"#,
    )
    .unwrap();
    for package in ["typescript-5-9", "typescript-6", "typescript"] {
        let compiler = experiment
            .join("node_modules")
            .join(package)
            .join("bin/tsc");
        assert!(
            compiler.exists(),
            "install experiments/tsrs-interop dependencies"
        );
        let output = std::process::Command::new("bun")
            .arg(&compiler)
            .args([
                "consumer.ts",
                "--noEmit",
                "--strict",
                "--exactOptionalPropertyTypes",
                "--noUncheckedIndexedAccess",
                "--target",
                "ES2022",
                "--module",
                "NodeNext",
                "--moduleResolution",
                "NodeNext",
                "--skipLibCheck",
                "false",
            ])
            .current_dir(dir.path())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{package}: {}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[cfg(feature = "native")]
fn declarations(code: String) -> String {
    // Resolve React from the same workspace dependencies as a real TSX consumer.
    let dir = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
    tangi_core::interop::native::Project::open(dir.path())
        .unwrap()
        .emit(
            &std::collections::BTreeMap::from([("main.tsx".into(), code)]),
            false,
        )
        .unwrap()
        .remove(std::path::Path::new("main.d.ts"))
        .unwrap()
}

#[test]
fn snapshot_contracts() {
    insta::assert_snapshot!(compile_fixture("contracts"));
}
#[test]
fn snapshot_contracts_model() {
    insta::assert_snapshot!(compile_fixture("model"));
}
#[test]
fn snapshot_nested_negation() {
    insta::assert_snapshot!(compile("export fn identity(x: number): number { - -x }"), @r#"
    export function identity(x: number): number {
      return -(-x);
    }
    "#);
}
#[test]
fn snapshot_hello() {
    let output = compile_fixture("hello");
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_pipes() {
    let output = compile_fixture("pipes");
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_match_expr() {
    let output = compile_fixture("match_expr");
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_match_option() {
    let output = compile_fixture("match_option");
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_result_option() {
    let output = compile_fixture("result_option");
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_functions() {
    let output = compile_fixture("functions");
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_types() {
    let output = compile_fixture("types");
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_positional_variants() {
    let output = compile_fixture("positional_variants");
    insta::assert_snapshot!(output);
}

/// A user union whose variants are named `Ok`, `Err`, `Some` or `None`
/// reads its own fields, and the builtin `Result` and `Option` keep theirs.
/// Regression test for #1532.
#[test]
fn snapshot_variant_name_collisions() {
    let output = compile_fixture("variant_name_collisions");
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_jsx_component() {
    let output = compile_fixture("jsx_component");
    insta::assert_snapshot!(output);
}

/// React 19 declares no global `JSX`, so codegen imports the namespace
/// into every emitted file that names `JSX.Element`. The import is
/// type-only, so it erases at build time and adds no runtime dependency
/// on React. Regression test for #1498.
#[cfg(feature = "native")]
#[test]
fn snapshot_jsx_element_import() {
    let name = "jsx_element_import";
    let code = compile_fixture(name);
    let mut output = format!("// ── {name}.tsx ──\n{code}\n// ── {name}.d.ts ──\n");
    output.push_str(&declarations(code));
    insta::assert_snapshot!(output);
}

#[cfg(feature = "native")]
#[test]
fn unexported_component_leaves_the_dts_import_out() {
    let code = compile("fn Badge(): JSX.Element { <span /> }\nexport const value = 1");
    let dts = declarations(code);
    assert!(
        dts.contains("value") && !dts.contains("JSX") && !dts.contains("Badge"),
        "{dts}"
    );
}

#[test]
fn snapshot_jsx_comment() {
    let output = compile_fixture("jsx_comment");
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_jsx_member_expr() {
    let output = compile_fixture("jsx_member_expr");
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_reserved_word_fields() {
    let output = compile_fixture("reserved_word_fields");
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_imports() {
    let output = compile_fixture("imports");
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_reexport() {
    let output = compile_fixture("reexport");
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_constructors() {
    let output = compile_fixture("constructors");
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_partial_application() {
    let output = compile_fixture("partial_application");
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_unit_type() {
    let output = compile_fixture("unit_type");
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_structural_equality() {
    let output = compile_fixture("structural_equality");
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_optional_record_contract() {
    let output = compile(
        r#"struct Row { id: Option<number>, name: string }
export fn same(x: Row, y: Row): boolean { x == y }
export fn decode(raw: unknown): Result<Row, Error> { parse<Row>(raw) }"#,
    );
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_stdlib() {
    let output = compile_fixture("stdlib");
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_dot_shorthand() {
    let output = compile_fixture("dot_shorthand");
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_for_blocks() {
    let output = compile_fixture("for_blocks");
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_try_expr() {
    let output = compile_fixture("try_expr");
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_trusted_import() {
    let output = compile_fixture("trusted_import");
    insta::assert_snapshot!(output);
}

#[test]
fn reserved_named_imports_preserve_runtime_bindings() {
    let output = compile(
        "import { type, type as arkType, default as factory } from \"pkg\"\n\
         export fn build() { (type(\"string\"), arkType(\"number\"), factory()) }",
    );
    assert!(
        output.contains("import { type as type, type as arkType, default as factory }"),
        "{output}"
    );
    let source = "import {type,type as arkType,default as factory} from \"pkg\"";
    let formatted = tangi_core::formatter::format(source).expect("reserved import formats");
    assert!(
        formatted.contains("{ type, type as arkType, default as factory }"),
        "{formatted}"
    );
    let program = Parser::new(&formatted)
        .parse_program()
        .expect("formatted import parses");
    let tangi_core::parser::ast::ItemKind::Import(import) = &program.items[0].kind else {
        panic!("expected import");
    };
    assert_eq!(import.specifiers[0].name, "type");
    assert_eq!(import.specifiers[1].alias.as_deref(), Some("arkType"));
    assert_eq!(import.specifiers[2].name, "default");
    assert_eq!(import.specifiers[2].alias.as_deref(), Some("factory"));
}

#[test]
fn snapshot_traits() {
    let output = compile_fixture("traits");
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_trait_constrained_generics_cross_file() {
    let output = compile_cross_file(
        r#"
import { Repo } from "./repo"
import { DrizzleRepo } from "./impl"

fn doWork<R: Repo>(repo: R, id: number): string {
    repo |> findById(id)
}

export fn run(): string {
    const repo = DrizzleRepo(db: "x")
    doWork(repo, 1)
}
"#,
        &[
            (
                "repo",
                r#"
export trait Repo {
    fn findById(self, id: number): string
}
"#,
            ),
            (
                "impl",
                r#"
import { Repo } from "./repo"
export struct DrizzleRepo { db: string }

impl Repo for DrizzleRepo {
    fn findById(self, id: number): string {
        "found"
    }
}
"#,
            ),
        ],
    );
    insta::assert_snapshot!(output);
}

/// A trait impl method is called from another module, so the module that
/// declares it exports it and the module that calls it imports it. Codegen
/// wrote neither before #1495: `types.ts` emitted a bare `function
/// Product__effectivePrice`, and `product.ts` called the name with no
/// import, so TypeScript reported TS2304 nine times over the store example.
///
/// Note that the impl method carries no `export` keyword here. A trait impl
/// exports every method, because the trait is what lets another module name
/// it.
#[test]
fn snapshot_trait_impl_across_modules() {
    const TYPES: &str = r#"
export struct Product { price: number, off: number }

export trait Discountable {
    fn effectivePrice(self): number
}

impl Discountable for Product {
    fn effectivePrice(self): number {
        self.price * (1 - self.off / 100)
    }
}
"#;

    // The module that declares the impl exports the method.
    let declaring = compile(TYPES);
    assert!(
        declaring.contains("export function Product__effectivePrice"),
        "the impl module must export the method, got:\n{declaring}"
    );

    // The module that calls it imports the same name.
    let output = compile_cross_file(
        r#"
import { Product, Discountable } from "./types"

export fn saving(p: Product): number {
    p.price - (p |> effectivePrice)
}
"#,
        &[("types", TYPES)],
    );
    assert!(
        output.contains("Product__effectivePrice, "),
        "the calling module must import the method, got:\n{output}"
    );
    insta::assert_snapshot!(output);
}

/// A trait name in an import list emits no runtime binding. A trait has no
/// runtime form and no TypeScript type, so `types.ts` exports nothing under
/// that name and the import line reported TS2305 before #1495.
///
/// The name still activates the impl, so the emitted import carries the
/// impl's method instead of the trait's name.
#[test]
fn snapshot_trait_import_emits_no_binding() {
    let output = compile_cross_file(
        r#"
import { Label } from "./label"
import { Tag } from "./tag"

export fn render(t: Tag): string {
    t |> label
}
"#,
        &[
            (
                "label",
                r#"
export trait Label {
    fn label(self): string
}
"#,
            ),
            (
                "tag",
                r#"
import { Label } from "./label"

export struct Tag { name: string }

impl Label for Tag {
    fn label(self): string {
        self.name
    }
}
"#,
            ),
        ],
    );
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_trait_constrained_generics() {
    let output = compile(
        r#"
trait Repo {
  fn create(self, input: string): string
  fn findById(self, id: number): string
}

struct DrizzleRepo {
  db: string,
}

impl Repo for DrizzleRepo {
  fn create(self, input: string): string {
    input
  }

  fn findById(self, id: number): string {
    "found"
  }
}

fn doWork<R: Repo>(repo: R, input: string): string {
  repo |> create(input)
}
"#,
    );
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_tuples() {
    let output = compile_fixture("tuples");
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_string_patterns() {
    let output = compile_fixture("string_patterns");
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_todo_unreachable() {
    let output = compile_fixture("todo_unreachable");
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_record_spread() {
    let output = compile_fixture("record_spread");
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_array_patterns() {
    let output = compile_fixture("array_patterns");
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_collect() {
    let output = compile_fixture("collect");
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_pipe_unwrap() {
    let output = compile_fixture("pipe_unwrap");
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_unicode_escapes() {
    let output = compile_fixture("unicode_escapes");
    insta::assert_snapshot!(output);
}

#[test]
fn snapshot_exported_type_precedence() {
    let output = compile(
        r#"
export type OptionalCallback = Option<() -> string>
export type CallbackUnion = (() -> string) | number
export type Combined = Intersect<{ left: string } | { right: number }, { tag: boolean }>
export type NullableArray = Array<Option<string>>
export type CallbackArray = Array<() -> string>
"#,
    );
    insta::assert_snapshot!(output);
}
