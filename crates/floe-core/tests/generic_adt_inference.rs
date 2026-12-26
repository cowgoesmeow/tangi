#![cfg(feature = "native")]

use floe_core::build::PackageCompiler;

#[test]
fn generic_adt_payloads_and_expected_results_agree() {
    let root = tempfile::tempdir().unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let source = r#"
export type Reply<T> = Ready(T) | Missing
export type Pair<T> = Both(T, T) | Empty
export type Nested<T> = NestedValue(Option<Reply<T>>) | NoNested
export fn ready(value: string): Reply<string> { Ready(value) }
export type Mapper<T> = MapReply((T) -> Reply<T>) | NoMapper
export fn callback(): Mapper<string> { MapReply((value) => Ready(value)) }
export fn generic<T>(value: T): Reply<T> { Ready(value) }
export fn named(): Reply<string> { Ready("named") }
export fn missing(): Reply<string> { Missing }
export fn nested(value: string): Nested<string> { NestedValue(Some(Ready(value))) }
export fn inferred() { Both("first", "second") }
export fn echo(value: Reply<string>): Reply<string> { value }
export fn absent(): Nested<string> { NestedValue(None) }
export fn unrelated(): Reply<string> {
    const n = Ready(42)
    Ready("ok")
}
export fn nestedMissing(): Nested<string> { NestedValue(Some(Missing)) }
export type Tree<T> = Leaf(T) | Branch(Tree<T>)
export fn tree(): Reply<Tree<string>> { Ready(Leaf("leaf")) }
export fn convert(value: Reply<number>): Reply<string> { Ready("converted") }
export fn argumentContext(): Reply<string> { convert(Ready(42)) }
export fn wrap<T>(value: T): Reply<T> { Ready(value) }
export fn wrapped(): Reply<string> { wrap("wrapped") }
"#;
    let output = compiler.compile_file(&root.path().join("positive.fl"), source.into());
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    std::fs::write(root.path().join("positive.ts"), output.code).unwrap();
    std::fs::write(root.path().join("driver.ts"), r#"
import { ready, missing, nested, inferred, callback, generic, echo, absent, unrelated, nestedMissing, tree, argumentContext, wrap, wrapped as wrappedReply, type Reply } from './positive.ts';
const result: Reply<string> = ready('hello');
if (result.__tag !== 'Ready' || result.value !== 'hello') throw Error('payload');
if (missing().__tag !== 'Missing') throw Error('missing');
const wrapped = nested('nested');
if (wrapped.__tag !== 'NestedValue' || wrapped.value?.__tag !== 'Ready' || wrapped.value.value !== 'nested') throw Error('nested');
const pair = inferred();
if (pair.__tag !== 'Both' || pair._0 !== 'first' || pair._1 !== 'second') throw Error('pair');
const mapper = callback();
if (mapper.__tag !== 'MapReply') throw Error('callback tag');
const mapped: Reply<string> = mapper.value('mapped');
if (mapped.__tag !== 'Ready' || mapped.value !== 'mapped') throw Error('callback');
const genericResult: Reply<number> = generic(42);
if (genericResult.__tag !== 'Ready' || genericResult.value !== 42) throw Error('generic');
if (echo(result) !== result) throw Error('identity');
const empty = absent();
if (empty.__tag !== 'NestedValue' || empty.value != null) throw Error('absence');
const local = unrelated();
if (local.__tag !== 'Ready' || local.value !== 'ok') throw Error('local context');
const nestedUnit = nestedMissing();
if (nestedUnit.__tag !== 'NestedValue' || nestedUnit.value?.__tag !== 'Missing') throw Error('nested unit');
const recursive = tree();
if (recursive.__tag !== 'Ready' || recursive.value.__tag !== 'Leaf' || recursive.value.value !== 'leaf') throw Error('tree');
const converted = argumentContext();
if (converted.__tag !== 'Ready' || converted.value !== 'converted') throw Error('argument context');
const inferredWrap: Reply<number> = wrap(42);
const stringWrap: Reply<string> = wrap('wrapped');
if (inferredWrap.__tag !== 'Ready' || inferredWrap.value !== 42 || wrappedReply().__tag !== 'Ready' || stringWrap.__tag !== 'Ready') throw Error('generalization');
"#).unwrap();
    check_strict_consumer(root.path());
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
fn generic_adt_rejects_conflicting_substitutions() {
    let root = tempfile::tempdir().unwrap();
    for (name, body) in [
        ("expected", "fn bad(): Reply<string> { Ready(42) }"),
        ("payload", "fn bad() { Both(42, \"wrong\") }"),
        ("nested", "fn bad(): Reply<string> { Ready(Some(42)) }"),
        ("variable_call", "fn bad(x: Reply<string>) { x(42) }"),
        ("return", "fn bad(x: Reply<number>): Reply<string> { x }"),
        (
            "assignment",
            "fn bad(x: Reply<number>) { const wrong: Reply<string> = x\nwrong }",
        ),
        (
            "argument",
            "fn consume(x: Reply<string>): Reply<string> { x }\nfn bad(x: Reply<number>) { consume(x) }",
        ),
        (
            "rigid_return",
            "fn bad<T>(x: Reply<T>): Reply<string> { x }",
        ),
        (
            "rigid_assignment",
            "fn bad<T>(x: Reply<T>) { const wrong: Reply<string> = x\nwrong }",
        ),
        (
            "inferred_return",
            "fn wrap(value) { Ready(value) }\nfn bad(): Reply<string> { wrap(42) }",
        ),
    ] {
        let source = format!(
            "type Reply<T> = Ready(T) | Missing\ntype Pair<T> = Both(T, T) | Empty\n{body}"
        );
        let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
        let output = compiler.compile_file(&root.path().join(format!("{name}.fl")), source);
        assert!(output.has_errors(), "{name} accepted inconsistent payloads");
    }
}

#[test]
fn generic_adt_preserves_inferred_parameter_relationship() {
    let root = tempfile::tempdir().unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let output = compiler.compile_file(
        &root.path().join("inferred.fl"),
        r#"
type Reply<T> = Ready(T) | Missing
fn wrap(value) { Ready(value) }
export fn stringReply(): Reply<string> { wrap("wrapped") }
export fn numberReply(): Reply<number> { wrap(42) }
"#
        .into(),
    );
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    std::fs::write(root.path().join("inferred.ts"), output.code).unwrap();
    std::fs::write(root.path().join("driver.ts"), r#"
import { stringReply, numberReply } from './inferred.ts';
const text = stringReply();
const number = numberReply();
if (text.__tag !== 'Ready' || text.value !== 'wrapped' || number.__tag !== 'Ready' || number.value !== 42) throw Error('inferred payload');
"#).unwrap();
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

fn check_strict_consumer(root: &std::path::Path) {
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
        .arg(root.join("driver.ts"))
        .output()
        .unwrap();
    assert!(
        checked.status.success(),
        "{}{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
}

#[test]
fn recursive_and_opaque_generic_constructors_preserve_arguments() {
    let root = tempfile::tempdir().unwrap();
    let source = r#"
export type Tree<T> = Leaf(T) | Branch(Tree<T>)
export type Reply<T> = Ready(T) | Missing
export opaque type Secret<T> = SecretValue(T) | NoSecret
export fn branch(): Tree<string> { Branch(Branch(Leaf("leaf"))) }
export fn nested(): Reply<Tree<string>> { Ready(Branch(Leaf("nested"))) }
export fn secret(): Secret<string> { SecretValue("secret") }
export fn emptySecret(): Secret<string> { NoSecret }
export fn nestedSecret(): Reply<Secret<string>> { Ready(SecretValue("nested secret")) }
export fn echoSecret(value: Secret<string>): Secret<string> { value }
export fn leafValue(value: Tree<string>): string {
    match value { Leaf(text) -> text, Branch(child) -> leafValue(child) }
}
export fn nestedOption(): Tree<Option<string>> { Branch(Leaf(Some("option"))) }
export fn optionValue(value: Tree<Option<string>>): string {
    match value {
        Branch(Leaf(Some(text))) -> text,
        _ -> "missing",
    }
}
"#;
    std::fs::write(root.path().join("producer.fl"), source).unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let output = compiler.compile_file(&root.path().join("producer.fl"), source.into());
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    std::fs::write(root.path().join("producer.ts"), output.code).unwrap();
    std::fs::write(root.path().join("driver.ts"), r#"
import { branch, nested, secret, emptySecret, nestedSecret, echoSecret, leafValue, nestedOption, optionValue, type Tree, type Secret } from './producer.ts';
const tree: Tree<string> = branch();
if (leafValue(tree) !== 'leaf') throw Error('recursive payload');
const result = nested();
if (result.__tag !== 'Ready' || leafValue(result.value) !== 'nested') throw Error('nested branch');
const opaque: Secret<string> = secret();
if (echoSecret(opaque) !== opaque) throw Error('opaque identity');
if (emptySecret().__tag !== 'NoSecret' || nestedSecret().__tag !== 'Ready') throw Error('opaque constructor');
if (optionValue(nestedOption()) !== 'option') throw Error('nested builtin layout');
"#).unwrap();
    check_strict_consumer(root.path());
    let run = std::process::Command::new("bun").arg(root.path().join("driver.ts")).output().unwrap();
    assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
}

#[test]
fn recursive_and_opaque_generic_boundaries_reject_changed_arguments() {
    let root = tempfile::tempdir().unwrap();
    for (name, body) in [
        ("recursive_child", "fn bad(child: Tree<number>): Tree<string> { Branch(child) }"),
        ("recursive_nested", "fn bad(child: Tree<number>): Reply<Tree<string>> { Ready(Branch(child)) }"),
        ("recursive_return", "fn bad(child: Tree<number>): Tree<string> { child }"),
        ("recursive_assignment", "fn bad(child: Tree<number>) { const wrong: Tree<string> = child\nwrong }"),
        ("recursive_argument", "fn consume(child: Tree<string>): Tree<string> { child }\nfn bad(child: Tree<number>) { consume(child) }"),
        ("opaque_payload", "fn bad(): Secret<string> { SecretValue(42) }"),
        ("opaque_return", "fn bad(value: Secret<number>): Secret<string> { value }"),
        ("opaque_assignment", "fn bad(value: Secret<number>) { const wrong: Secret<string> = value\nwrong }"),
        ("opaque_argument", "fn consume(value: Secret<string>): Secret<string> { value }\nfn bad(value: Secret<number>) { consume(value) }"),
    ] {
        let source = format!("type Tree<T> = Leaf(T) | Branch(Tree<T>)\ntype Reply<T> = Ready(T) | Missing\nopaque type Secret<T> = SecretValue(T) | NoSecret\n{body}");
        let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
        let output = compiler.compile_file(&root.path().join(format!("{name}.fl")), source);
        assert!(output.has_errors(), "{name} accepted changed arguments");
    }
}

#[test]
fn opaque_generic_union_cannot_be_opened_in_another_module() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("secret.fl"), r#"
export opaque type Secret<T> = SecretValue(T) | NoSecret
export fn secret(): Secret<string> { SecretValue("secret") }
"#).unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let good = compiler.check_file(&root.path().join("good.fl"),
        "import { Secret, secret } from \"./secret\"\nexport fn identity(): Secret<string> { secret() }");
    assert!(good.is_empty(), "{good:?}");
    for (name, body) in [
        ("construct", "fn bad(): Secret<string> { SecretValue(\"forged\") }"),
        ("destructure", "fn bad(): string { match secret() { SecretValue(value) -> value, NoSecret -> \"empty\" } }"),
    ] {
        let source = format!("import {{ Secret, secret }} from \"./secret\"\n{body}");
        let diagnostics = compiler.check_file(&root.path().join(format!("{name}.fl")), &source);
        assert!(diagnostics.iter().any(|diag| diag.severity == floe_core::diagnostic::Severity::Error),
            "{name} exposed an opaque union: {diagnostics:?}");
    }
}

#[test]
fn generic_adt_substitution_covers_payload_containers() {
    let root = tempfile::tempdir().unwrap();
    let containers = [
        ("Promise", "Promise<T>", "Promise<string>", "Promise.resolve('promise')"),
        ("Array", "Array<T>", "Array<string>", "['array']"),
        ("Option", "Option<T>", "string | null | undefined", "'option'"),
        ("Result", "Result<T, string>", "{ ok: true; value: string }", "{ ok: true, value: 'result' }"),
        ("Settable", "Settable<T>", "string | null | undefined", "'settable'"),
        ("Map", "Map<string, T>", "Map<string, string>", "new Map([['key', 'map']])"),
        ("Set", "Set<T>", "Set<string>", "new Set(['set'])"),
        ("Tuple", "(T, T)", "[string, string]", "['first', 'second']"),
        ("Callback", "(T) -> T", "(value: string) => string", "(value: string) => value"),
        ("Record", "Box<T>", "payload.Box<string>", "{ value: 'record' }"),
        ("Alias", "BoxAlias<T>", "payload.Box<string>", "{ value: 'alias' }"),
        ("Nested", "Promise<Option<Box<T>>>", "Promise<payload.Box<string> | null | undefined>", "Promise.resolve({ value: 'nested' })"),
    ];
    let declarations = "export type Box<T> = { value: T }\nexport typealias BoxAlias<T> = Box<T>\n";
    let mut source = declarations.to_string();
    let mut driver = "import * as payload from './containers.ts';\n".to_string();
    for (name, container, typescript, value) in containers {
        let concrete = container.replace('T', "string");
        source.push_str(&format!(
            "export type Container{name}<T> = Payload{name}({container}) | Empty{name}\n\
             export fn make{name}(value: {concrete}): Container{name}<string> {{ Payload{name}(value) }}\n\
             export fn read{name}(value: {concrete}): Container{name}<string> {{ match make{name}(value) {{ Payload{name}(item) -> make{name}(item), Empty{name} -> make{name}(value) }} }}\n"
        ));
        driver.push_str(&format!(
            "{{ const value: {typescript} = {value}; const result = payload.make{name}(value); \
             const projected = payload.read{name}(value); \
             if (result.__tag !== 'Payload{name}' || result.value !== value || projected.__tag !== 'Payload{name}' || projected.value !== value) throw Error('{name} payload identity'); }}\n"
        ));
        let bad = format!("{declarations}type Container<T> = Payload({container}) | Empty\nfn bad(value: {concrete}): Container<number> {{ Payload(value) }}");
        let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
        let output = compiler.compile_file(&root.path().join(format!("bad_{name}.fl")), bad);
        assert!(output.has_errors(), "{name} accepted an incompatible substitution");
    }
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let output = compiler.compile_file(&root.path().join("containers.fl"), source);
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    std::fs::write(root.path().join("containers.ts"), output.code).unwrap();
    std::fs::write(root.path().join("driver.ts"), driver).unwrap();
    check_strict_consumer(root.path());
    let run = std::process::Command::new("bun").arg(root.path().join("driver.ts")).output().unwrap();
    assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
}

#[test]
fn projected_generic_record_and_alias_payloads_keep_structural_types() {
    let root = tempfile::tempdir().unwrap();
    let source = r#"
export type Box<T> = { value: T }
typealias BoxAlias<T> = Box<T>
typealias OptionalBox<T> = Option<BoxAlias<T>>
export type Envelope<T> = Packed(Box<T>) | Empty
export type AliasedEnvelope<T> = AliasPacked(OptionalBox<T>) | AliasEmpty
fn consume(value: Box<string>): string { value.value }
export fn read(value: Envelope<string>): string {
    match value { Packed(box) -> consume(box), Empty -> "empty" }
}
export fn aliasRead(value: AliasedEnvelope<string>): string {
    match value { AliasPacked(Some(box)) -> consume(box), _ -> "empty" }
}
export fn envelope(): Envelope<string> { Packed(Box { value: "record" }) }
export fn aliasEnvelope(): AliasedEnvelope<string> { AliasPacked(Some(Box { value: "alias" })) }
"#;
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let output = compiler.compile_file(&root.path().join("structural.fl"), source.into());
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    std::fs::write(root.path().join("structural.ts"), output.code).unwrap();
    std::fs::write(root.path().join("driver.ts"), r#"
import { read, aliasRead, envelope, aliasEnvelope } from './structural.ts';
if (read(envelope()) !== 'record' || aliasRead(aliasEnvelope()) !== 'alias') throw Error('projected structural payload');
"#).unwrap();
    check_strict_consumer(root.path());
    let run = std::process::Command::new("bun").arg(root.path().join("driver.ts")).output().unwrap();
    assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
    for (name, signature) in [
        ("record", "fn read(value: Envelope<string>)"),
        ("alias", "fn aliasRead(value: AliasedEnvelope<string>)"),
    ] {
        let bad = source.replace(signature, &signature.replace("string", "number"));
        let output = compiler.compile_file(&root.path().join(format!("bad_{name}.fl")), bad);
        assert!(output.has_errors(), "{name} projection erased its type argument");
    }
}
