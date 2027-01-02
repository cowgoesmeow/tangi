use super::{emit_projection_checked, emit_typed, run_projection_checked};
use crate::checker::Checker;
use crate::diagnostic::Severity;
use crate::parser::Parser;

fn errors(source: &str) -> Vec<String> {
    let program = Parser::new(source)
        .parse_program()
        .expect("valid class syntax");
    Checker::new()
        .check(&program)
        .into_iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .map(|diagnostic| diagnostic.message)
        .collect()
}

#[test]
fn constructor_finally_must_allow_for_failed_initialization() {
    let source = r#"
fn load(): string { "ok" }
fn consume(code: string): () { () }
#[class(Error)]
struct Fault { code: string }
impl Fault {
    fn constructor() {
        super("fault")
        try { self.code = load() } finally { consume(self.code) }
    }
}
"#;
    let messages = errors(source);
    assert!(
        messages
            .iter()
            .any(|m| m.contains("read before initialization")),
        "{messages:?}"
    );
    let safe = source.replace(
        "try { self.code = load() }",
        "self.code = load()\n        try { () }",
    );
    assert!(errors(&safe).is_empty(), "{:?}", errors(&safe));
    let before_super = source.replace(
        "super(\"fault\")\n        try {",
        "try { super(\"fault\")\n",
    );
    assert!(
        errors(&before_super)
            .iter()
            .any(|m| m.contains("before super"))
    );
}

#[test]
fn class_contract_methods_are_contextual_and_live_on_the_prototype() {
    let source = r#"
type Greeting = { greet: (string) -> string }
#[class]
#[satisfies(Greeting)]
export struct Greeter { prefix: string }
impl Greeter { export fn greet(self, name) { `${self.prefix}${name}` } }
export const greeter = Greeter { prefix: "Hello " }
"#;
    assert!(errors(source).is_empty(), "{:?}", errors(source));
    let output = run_projection_checked(
        source,
        r#"console.log(greeter instanceof Greeter, greeter.greet("Ada"), Object.hasOwn(greeter, "greet"), Object.hasOwn(Greeter.prototype, "greet"));"#,
    );
    assert_eq!(output.trim(), "true Hello Ada false true");
}

#[test]
fn ordinary_impl_methods_do_not_pretend_to_be_runtime_contract_members() {
    let messages = errors(
        "type Readable = { read: () -> string }\n#[satisfies(Readable)]\nstruct Document {}\nimpl Document { fn read(self): string { \"text\" } }",
    );
    assert!(
        messages
            .iter()
            .any(|message| message.contains("missing runtime member `read`")),
        "{messages:?}"
    );
}

#[test]
fn unused_struct_contracts_check_function_fields_and_incompatible_methods() {
    let missing = errors(
        "type Handler = { run: (number) -> string }\n#[class]\n#[satisfies(Handler)]\nstruct Service {}\nimpl Service { fn run(self, value) { value + 1 } }",
    );
    assert!(
        missing.iter().any(|message| message.contains("contract")),
        "{missing:?}"
    );
    let good = errors(
        "type Handler = { run: (number) -> string }\n#[satisfies(Handler)]\nstruct Service { run: (number) -> string, extra: boolean = true }",
    );
    assert!(good.is_empty(), "{good:?}");
}

#[test]
fn private_storage_is_not_a_javascript_property_and_defaults_are_per_instance() {
    let source = r#"
#[class]
export struct Counter { private values: Array<number> = [] }
impl Counter {
    export fn count(self): number { self.values.length }
    export fn add(self, value: number): number { self.values.push(value) }
}
export const first = Counter {}
export const second = Counter {}
"#;
    let output = run_projection_checked(
        source,
        r#"first.add(7); console.log(first.count(), second.count(), Object.keys(first).length, JSON.stringify(first));"#,
    );
    assert_eq!(output.trim(), "1 0 0 {}");
    let private_read = errors(&format!("{source}\nexport const exposed = first.values"));
    assert!(
        private_read
            .iter()
            .any(|message| message.contains("private field")),
        "{private_read:?}"
    );
    let record = Parser::new("struct Record { private value: string }").parse_program();
    assert!(record.is_err(), "record privacy must be rejected");
}

#[test]
fn required_private_storage_requires_an_associated_factory() {
    let source = r#"
#[class]
export struct Vault { private secret: string }
impl Vault {
    export fn create(secret: string): Vault { Vault { secret } }
    export fn reveal(self): string { self.secret }
}
export const vault = Vault.create("kept")
"#;
    let output = run_projection_checked(
        source,
        "console.log(vault.reveal(), JSON.stringify(vault));",
    );
    assert_eq!(output.trim(), "kept {}");
    let messages = errors(&format!(
        "{source}\nexport const forbidden = Vault {{ secret: \"leak\" }}"
    ));
    assert!(
        messages
            .iter()
            .any(|message| message.contains("cannot construct `Vault` outside its class")),
        "{messages:?}"
    );
    let emitted = emit_projection_checked(source);
    assert!(emitted.contains("private constructor"), "{emitted}");
}

#[test]
fn native_error_subclasses_map_super_arguments_and_keep_error_identity() {
    let source = r#"
#[class(Error)]
export struct MissingError { message: string, name: string = "MissingError" }
impl MissingError {
    fn constructor(self.message) { super(message) }
    export fn describe(self): string { self.message }
}
export fn make(message: string): MissingError { MissingError(message) }
"#;
    let output = run_projection_checked(
        source,
        r#"let calls = 0; const error = make((calls++, "missing")); console.log(error instanceof MissingError, error instanceof Error, error.message, error.name, error.describe(), calls);"#,
    );
    assert_eq!(output.trim(), "true true missing MissingError missing 1");
    let invalid = source.replace("super(message)", "super(self.message)");
    let messages = errors(&invalid);
    assert!(
        messages
            .iter()
            .any(|message| message.contains("before super")),
        "{messages:?}"
    );
}

#[test]
fn class_inheritance_preserves_base_prototypes_and_contract_members() {
    let source = r#"
type Readable = { read: () -> string }
#[class]
export struct Base { text: string = "base" }
impl Base { export fn read(self): string { self.text } }
#[class(Base)]
#[satisfies(Readable)]
export struct Child { extra: boolean = true }
export const child = Child {}
"#;
    let output = run_projection_checked(
        source,
        "console.log(child instanceof Child, child instanceof Base, child.read(), child.extra);",
    );
    assert_eq!(output.trim(), "true true base true");
}

#[test]
fn positional_constructor_parameters_are_not_implicitly_storage() {
    let source = r#"
#[class(Error)]
export struct ServiceError {
    readonly code: string,
    details: Option<string>,
    name: string = "Error",
    private values: Array<number> = [],
}
impl ServiceError {
    fn constructor(self.code, message: string, self.details = None) {
        super(message)
        self.name = "ServiceError"
    }
    export fn count(self): number { self.values.length }
    export fn add(self, value: number): number { self.values.push(value) }
}
export fn reordered(tick: (string) -> string): ServiceError {
    ServiceError(message: tick("message"), code: tick("code"))
}
"#;
    let output = run_projection_checked(
        source,
        r#"
const events: string[] = [];
const first = reordered(value => (events.push(value), value));
const second = new ServiceError("E_IO", "read failed");
first.add(1);
console.log(first instanceof ServiceError, first instanceof Error, first.code, first.message,
  first.name, first.details, first.count(), second.count(), events.join(), Object.keys(first).includes("values"));
"#,
    );
    assert_eq!(
        output.trim(),
        "true true code message ServiceError undefined 1 0 message,code false"
    );
    let consumer = strict_consumer(
        source,
        "",
        r#"
const error: ServiceError = new ServiceError("E_IO", "read failed");
const code: string = error.code;
// @ts-expect-error explicit constructors are positional, not field objects
new ServiceError({ code: "E_IO", message: "read failed" });
// @ts-expect-error ordinary parameters retain their declared types
new ServiceError("E_IO", 123);
// @ts-expect-error code is readonly outside initialization
error.code = "changed";
"#,
    );
    assert!(
        consumer.status.success(),
        "{}",
        String::from_utf8_lossy(&consumer.stdout)
    );
}

#[test]
fn constructor_definite_assignment_tracks_successful_branches_and_failure() {
    let prefix = "#[class(Error)]\nstruct Fault { readonly code: string }\nimpl Fault { fn constructor(flag: boolean) { ";
    for body in [
        "super(\"failed\")\nif flag { self.code = \"A\" } else { self.code = \"B\" }",
        "if flag { throw \"failed\" } else { super(\"failed\")\nself.code = \"B\" }",
        "if flag { super(\"a\") } else { super(\"b\") }\nself.code = \"C\"",
    ] {
        let source = format!("{prefix}{body} }} }}");
        assert!(
            errors(&source).is_empty(),
            "{source}\n{:?}",
            errors(&source)
        );
    }
    for (body, expected) in [
        ("super(\"failed\")", "does not initialize field"),
        (
            "if flag { super(\"a\")\nself.code = \"A\" } else { 0 }",
            "every successful path",
        ),
        ("self.code = \"A\"\nsuper(\"failed\")", "before super"),
        ("super(self.code)\nself.code = \"A\"", "before super"),
        (
            "super(\"a\")\nsuper(\"b\")\nself.code = \"A\"",
            "exactly once",
        ),
        (
            "super(\"a\")\nself.code = \"A\"\nself.code = \"B\"",
            "already initialized",
        ),
    ] {
        let source = format!("{prefix}{body} }} }}");
        let messages = errors(&source);
        assert!(
            messages.iter().any(|message| message.contains(expected)),
            "{source}\n{messages:?}"
        );
    }
}

#[test]
fn constructor_field_bindings_reject_unknown_duplicate_and_wrong_defaults() {
    for (params, expected) in [
        ("self.missing", "unknown constructor field"),
        ("self.code, self.code", "duplicate constructor parameter"),
        ("self.code = 123", "constructor default"),
        ("code: string", "does not initialize field"),
    ] {
        let source = format!(
            "#[class(Error)]\nstruct Fault {{ code: string }}\nimpl Fault {{ fn constructor({params}) {{ super(\"failed\") }} }}"
        );
        let messages = errors(&source);
        assert!(
            messages.iter().any(|message| message.contains(expected)),
            "{source}\n{messages:?}"
        );
    }
}

#[test]
fn inherited_positional_constructor_preserves_base_arguments_and_identity() {
    let source = r#"
#[class(Error)]
export struct BaseFault { readonly code: string }
impl BaseFault { fn constructor(self.code, message: string) { super(message) } }
#[class(BaseFault)]
export struct ChildFault { private values: Array<number> = [] }
impl ChildFault { export fn size(self): number { self.values.length } }
export fn child(): ChildFault { ChildFault("E_IO", "failed") }
"#;
    let output = run_projection_checked(
        source,
        r#"
const error = child();
console.log(error instanceof ChildFault, error instanceof BaseFault, error instanceof Error, error.code, error.message, error.size());
"#,
    );
    assert_eq!(output.trim(), "true true true E_IO failed 0");
    let invalid = source.replace("private values: Array<number> = []", "required: number");
    let messages = errors(&invalid);
    assert!(
        messages
            .iter()
            .any(|message| message.contains("needs an explicit constructor")),
        "{messages:?}"
    );
}

#[test]
fn r1_constructor_non_field_parameter_never_panics_and_retains_error_name() {
    let source = r#"
#[class(Error)]
export struct PublicFault {}
impl PublicFault { fn constructor(message: string) { super(message) } }
"#;
    let output = run_projection_checked(
        source,
        "const error = new PublicFault('failed'); console.log(error.message, error.name, error instanceof Error);",
    );
    assert_eq!(output.trim(), "failed Error true");
}

fn strict_consumer(source: &str, prelude: &str, consumer: &str) -> std::process::Output {
    let diagnostics = errors(source);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let output = emit_typed(source);
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("consumer.ts");
    std::fs::write(&path, format!("{prelude}\n{output}\n{consumer}")).unwrap();
    let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules/typescript/bin/tsc");
    std::process::Command::new("bun")
        .arg(tsc)
        .args([
            "--noEmit",
            "--strict",
            "--skipLibCheck",
            "--target",
            "es2022",
            "--module",
            "esnext",
        ])
        .arg(path)
        .output()
        .unwrap()
}

#[test]
fn strict_consumers_keep_contextual_methods_and_real_private_class_brands() {
    let source = r#"
type Greeting = { greet: (string) -> string }
#[class]
#[satisfies(Greeting)]
export struct Greeter { prefix: string }
impl Greeter { export fn greet(self, name) { `${self.prefix}${name}` } }
#[class]
export struct Vault { private secret: string }
impl Vault {
    export fn create(secret: string): Vault { Vault { secret } }
    export fn reveal(self): string { self.secret }
}
"#;
    let checked = strict_consumer(
        source,
        "",
        r#"
const greeting: Greeting = new Greeter({ prefix: "Hello " });
const text: string = greeting.greet("Ada");
// @ts-expect-error contextual argument must remain string
greeting.greet(123);
const vault: Vault = Vault.create("secret");
const revealed: string = vault.reveal();
// @ts-expect-error private storage cannot be constructed externally
new Vault({ secret: "not authorized" });
// @ts-expect-error a record cannot forge the JavaScript private brand
const fake: Vault = { reveal: () => "fake" };
// @ts-expect-error private storage is not a public property
vault.secret;
"#,
    );
    assert!(
        checked.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
}

#[test]
fn strict_foreign_abstract_bases_require_runtime_method_implementations() {
    let prelude = "abstract class AbstractBase { constructor(readonly code: string) {} abstract read(): string; }";
    let complete = r#"
#[class(AbstractBase)]
export struct Concrete { code: string }
impl Concrete {
    fn constructor(self.code) { super(code) }
    export fn read(self): string { self.code }
}
"#;
    let checked = strict_consumer(
        complete,
        prelude,
        "const value: AbstractBase = new Concrete(\"ok\"); const result: string = value.read();",
    );
    assert!(
        checked.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
    let incomplete = r#"
#[class(AbstractBase)]
export struct Concrete { code: string }
impl Concrete { fn constructor(self.code) { super(code) } }
"#;
    let rejected = strict_consumer(incomplete, prelude, "new Concrete(\"no method\");");
    assert!(
        !rejected.status.success(),
        "a concrete subclass must implement its inherited abstract method"
    );
    assert!(
        String::from_utf8_lossy(&rejected.stdout).contains("read"),
        "{}",
        String::from_utf8_lossy(&rejected.stdout)
    );
}
