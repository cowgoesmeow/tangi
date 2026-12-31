#![cfg(feature = "native")]

use tangi_core::build::PackageCompiler;

#[test]
fn generic_adt_payloads_and_expected_results_agree() {
    let root = tempfile::tempdir().unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let source = r#"
export enum Reply<T> { Ready(T), Missing, }
export enum Pair<T> { Both(T, T), Empty, }
export enum Nested<T> { NestedValue(Option<Reply<T>>), NoNested, }
export fn ready(value: string): Reply<string> { Ready(value) }
export enum Mapper<T> { MapReply((T) -> Reply<T>), NoMapper, }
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
export enum Tree<T> { Leaf(T), Branch(Tree<T>), }
export fn tree(): Reply<Tree<string>> { Ready(Leaf("leaf")) }
export fn convert(value: Reply<number>): Reply<string> { Ready("converted") }
export fn argumentContext(): Reply<string> { convert(Ready(42)) }
export fn wrap<T>(value: T): Reply<T> { Ready(value) }
export fn wrapped(): Reply<string> { wrap("wrapped") }
"#;
    let output = compiler.compile_file(&root.path().join("positive.tg"), source.into());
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
if (empty.__tag !== 'NestedValue' || empty.value !== undefined) throw Error('absence');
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
            "enum Reply<T> {{ Ready(T), Missing, }}\nenum Pair<T> {{ Both(T, T), Empty, }}\n{body}"
        );
        let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
        let output = compiler.compile_file(&root.path().join(format!("{name}.tg")), source);
        assert!(output.has_errors(), "{name} accepted inconsistent payloads");
    }
}

#[test]
fn generic_adt_preserves_inferred_parameter_relationship() {
    let root = tempfile::tempdir().unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let output = compiler.compile_file(
        &root.path().join("inferred.tg"),
        r#"
enum Reply<T> { Ready(T), Missing, }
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
export enum Tree<T> { Leaf(T), Branch(Tree<T>), }
export enum Reply<T> { Ready(T), Missing, }
#[opaque] export enum Secret<T> { SecretValue(T), NoSecret, }
export fn branch(): Tree<string> { Branch(Branch(Leaf("leaf"))) }
export fn nested(): Reply<Tree<string>> { Ready(Branch(Leaf("nested"))) }
export fn secret(): Secret<string> { SecretValue("secret") }
export fn emptySecret(): Secret<string> { NoSecret }
export fn isEmpty(value: Secret<string>): boolean {
    match value { NoSecret -> true, SecretValue(_) -> false }
}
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
    std::fs::write(root.path().join("producer.tg"), source).unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let output = compiler.compile_file(&root.path().join("producer.tg"), source.into());
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    std::fs::write(root.path().join("producer.ts"), output.code).unwrap();
    std::fs::write(root.path().join("driver.ts"), r#"
import { branch, nested, secret, emptySecret, nestedSecret, echoSecret, leafValue, nestedOption, optionValue, type Tree, type Secret } from './producer.ts';
import { isEmpty } from './producer.ts';
const tree: Tree<string> = branch();
if (leafValue(tree) !== 'leaf') throw Error('recursive payload');
const result = nested();
if (result.__tag !== 'Ready' || leafValue(result.value) !== 'nested') throw Error('nested branch');
const opaque: Secret<string> = secret();
if (echoSecret(opaque) !== opaque) throw Error('opaque identity');
if (!isEmpty(emptySecret()) || isEmpty(opaque) || nestedSecret().__tag !== 'Ready') throw Error('opaque constructor');
if (optionValue(nestedOption()) !== 'option') throw Error('nested builtin layout');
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
fn recursive_and_opaque_generic_boundaries_reject_changed_arguments() {
    let root = tempfile::tempdir().unwrap();
    for (name, body) in [
        (
            "recursive_child",
            "fn bad(child: Tree<number>): Tree<string> { Branch(child) }",
        ),
        (
            "recursive_nested",
            "fn bad(child: Tree<number>): Reply<Tree<string>> { Ready(Branch(child)) }",
        ),
        (
            "recursive_return",
            "fn bad(child: Tree<number>): Tree<string> { child }",
        ),
        (
            "recursive_assignment",
            "fn bad(child: Tree<number>) { const wrong: Tree<string> = child\nwrong }",
        ),
        (
            "recursive_argument",
            "fn consume(child: Tree<string>): Tree<string> { child }\nfn bad(child: Tree<number>) { consume(child) }",
        ),
        (
            "opaque_payload",
            "fn bad(): Secret<string> { SecretValue(42) }",
        ),
        (
            "opaque_return",
            "fn bad(value: Secret<number>): Secret<string> { value }",
        ),
        (
            "opaque_assignment",
            "fn bad(value: Secret<number>) { const wrong: Secret<string> = value\nwrong }",
        ),
        (
            "opaque_argument",
            "fn consume(value: Secret<string>): Secret<string> { value }\nfn bad(value: Secret<number>) { consume(value) }",
        ),
    ] {
        let source = format!(
            "enum Tree<T> {{ Leaf(T), Branch(Tree<T>), }}\nenum Reply<T> {{ Ready(T), Missing, }}\n#[opaque] enum Secret<T> {{ SecretValue(T), NoSecret, }}\n{body}"
        );
        let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
        let output = compiler.compile_file(&root.path().join(format!("{name}.tg")), source);
        assert!(output.has_errors(), "{name} accepted changed arguments");
    }
}

#[test]
fn opaque_generic_union_cannot_be_opened_in_another_module() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join("secret.tg"),
        r#"
#[opaque] export enum Secret<T> { SecretValue(T), NoSecret, }
export fn secret(): Secret<string> { SecretValue("secret") }
"#,
    )
    .unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let good = compiler.check_file(&root.path().join("good.tg"),
        "import { Secret, secret } from \"./secret\"\nexport fn identity(): Secret<string> { secret() }");
    assert!(good.is_empty(), "{good:?}");
    for (name, body) in [
        (
            "construct",
            "fn bad(): Secret<string> { SecretValue(\"forged\") }",
        ),
        (
            "destructure",
            "fn bad(): string { match secret() { SecretValue(value) -> value, NoSecret -> \"empty\" } }",
        ),
    ] {
        let source = format!("import {{ Secret, secret }} from \"./secret\"\n{body}");
        let diagnostics = compiler.check_file(&root.path().join(format!("{name}.tg")), &source);
        assert!(
            diagnostics
                .iter()
                .any(|diag| diag.severity == tangi_core::diagnostic::Severity::Error),
            "{name} exposed an opaque union: {diagnostics:?}"
        );
    }
}

#[test]
fn generic_adt_substitution_covers_payload_containers() {
    let root = tempfile::tempdir().unwrap();
    let containers = [
        (
            "Promise",
            "Promise<T>",
            "Promise<string>",
            "Promise.resolve('promise')",
        ),
        ("Array", "Array<T>", "Array<string>", "['array']"),
        ("Option", "Option<T>", "string | undefined", "'option'"),
        (
            "Result",
            "Result<T, string>",
            "{ ok: true; value: string }",
            "{ ok: true, value: 'result' }",
        ),
        (
            "Settable",
            "Settable<T>",
            "string | null | undefined",
            "'settable'",
        ),
        (
            "Map",
            "Map<string, T>",
            "Map<string, string>",
            "new Map([['key', 'map']])",
        ),
        ("Set", "Set<T>", "Set<string>", "new Set(['set'])"),
        ("Tuple", "(T, T)", "[string, string]", "['first', 'second']"),
        (
            "Callback",
            "(T) -> T",
            "(value: string) => string",
            "(value: string) => value",
        ),
        (
            "Record",
            "Box<T>",
            "payload.Box<string>",
            "{ value: 'record' }",
        ),
        (
            "Alias",
            "BoxAlias<T>",
            "payload.Box<string>",
            "{ value: 'alias' }",
        ),
        (
            "Nested",
            "Promise<Option<Box<T>>>",
            "Promise<payload.Box<string> | undefined>",
            "Promise.resolve({ value: 'nested' })",
        ),
    ];
    let declarations = "export struct Box<T> { value: T }\nexport type BoxAlias<T> = Box<T>\n";
    let mut source = declarations.to_string();
    let mut driver = "import * as payload from './containers.ts';\n".to_string();
    for (name, container, typescript, value) in containers {
        let concrete = container.replace('T', "string");
        source.push_str(&format!(
            "export enum Container{name}<T> {{ Payload{name}({container}), Empty{name}, }}\n\
             export fn make{name}(value: {concrete}): Container{name}<string> {{ Payload{name}(value) }}\n\
             export fn read{name}(value: {concrete}): Container{name}<string> {{ match make{name}(value) {{ Payload{name}(item) -> make{name}(item), Empty{name} -> make{name}(value) }} }}\n"
        ));
        driver.push_str(&format!(
            "{{ const value: {typescript} = {value}; const result = payload.make{name}(value); \
             const projected = payload.read{name}(value); \
             if (result.__tag !== 'Payload{name}' || result.value !== value || projected.__tag !== 'Payload{name}' || projected.value !== value) throw Error('{name} payload identity'); }}\n"
        ));
        let bad = format!(
            "{declarations}enum Container<T> {{ Payload({container}), Empty, }}\nfn bad(value: {concrete}): Container<number> {{ Payload(value) }}"
        );
        let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
        let output = compiler.compile_file(&root.path().join(format!("bad_{name}.tg")), bad);
        assert!(
            output.has_errors(),
            "{name} accepted an incompatible substitution"
        );
    }
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let output = compiler.compile_file(&root.path().join("containers.tg"), source);
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    std::fs::write(root.path().join("containers.ts"), output.code).unwrap();
    std::fs::write(root.path().join("driver.ts"), driver).unwrap();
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
fn projected_generic_record_and_alias_payloads_keep_structural_types() {
    let root = tempfile::tempdir().unwrap();
    let source = r#"
export struct Box<T> { value: T }
type BoxAlias<T> = Box<T>
type OptionalBox<T> = Option<BoxAlias<T>>
export enum Envelope<T> { Packed(Box<T>), Empty, }
export enum AliasedEnvelope<T> { AliasPacked(OptionalBox<T>), AliasEmpty, }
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
    let output = compiler.compile_file(&root.path().join("structural.tg"), source.into());
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    std::fs::write(root.path().join("structural.ts"), output.code).unwrap();
    std::fs::write(root.path().join("driver.ts"), r#"
import { read, aliasRead, envelope, aliasEnvelope } from './structural.ts';
if (read(envelope()) !== 'record' || aliasRead(aliasEnvelope()) !== 'alias') throw Error('projected structural payload');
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
    for (name, signature) in [
        ("record", "fn read(value: Envelope<string>)"),
        ("alias", "fn aliasRead(value: AliasedEnvelope<string>)"),
    ] {
        let bad = source.replace(signature, &signature.replace("string", "number"));
        let output = compiler.compile_file(&root.path().join(format!("bad_{name}.tg")), bad);
        assert!(
            output.has_errors(),
            "{name} projection erased its type argument"
        );
    }
}

#[test]
fn result_context_follows_named_slots_and_result_positions() {
    let root = tempfile::tempdir().unwrap();
    let source = r#"
export enum Reply<T> { Ready(T), Missing, }
export enum Color { Red, Blue, }
export enum Pair<T> { Both(T, T), Neither, }
struct Holder { ignored: Reply<number>, selected: Reply<string> }
fn accept(value: Result<number, string>): Result<number, string> { value }
fn reordered(note: string, value: Result<number, string>): Result<number, string> { value }
fn piped(seed: number, value: Result<number, string>): Result<number, string> { value }
fn callback(action: () -> Result<number, string>): Result<number, string> { action() }
fn numberToReply(value: Reply<number>): Reply<string> { Ready("pipe") }
fn defaulted(value: Reply<number> = Ready(42)): Reply<string> { Ready("default") }
export const result: Result<number, string> = accept(value: Ok(1))
export const reorderedResult: Result<number, string> = reordered(value: Ok(2), note: "named")
export const pipedResult: Result<number, string> = 7 |> piped(value: Ok(3))
export const callbackResult: Result<number, string> = callback(action: () => Ok(4))
export fn convert(): Reply<string> {
    match Ready(42) { Ready(_) -> Ready("yes"), Missing -> Missing }
}
export fn guarded(): Reply<string> {
    match Ready(42) {
        Ready(_) when isReady(Ready(true)) -> Ready("guard"),
        _ -> Missing,
    }
}
export fn conditional(): Reply<string> {
    if isReady(Ready(true)) { Ready("condition") } else { Missing }
}
fn isReady(value: Reply<boolean>): boolean {
    match value { Ready(flag) -> flag, Missing -> false }
}
export fn statement(): Reply<string> { Ready(42)
    Ready("statement") }
export fn pipeline(): Reply<string> { Ready(42) |> numberToReply }
export fn member(): Reply<string> { ({ ignored: Ready(42), selected: Ready("member") }).selected }
export fn indexed(): Reply<string> { (Ready(42), Ready("index"))[1] }
export fn recordMember(): Reply<string> { Holder { ignored: Ready(42), selected: Ready("record") }.selected }
export fn callTarget(): Reply<string> { ({ action: (value: Reply<number>) => Ready("call") }).action(Ready(42)) }
export fn defaults(): Reply<string> { defaulted() }
export fn color(): Reply<Color> { Ready(Red) }
export fn colors(): Pair<Color> { Both(Red, Blue) }
export fn colorArray(): Reply<Array<Color>> { Ready([Red, Blue]) }
"#;
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let output = compiler.compile_file(&root.path().join("context.tg"), source.into());
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    std::fs::write(root.path().join("context.ts"), output.code).unwrap();
    std::fs::write(root.path().join("driver.ts"), r#"
import * as context from './context.ts';
for (const [result, expected] of [[context.result, 1], [context.reorderedResult, 2], [context.pipedResult, 3], [context.callbackResult, 4]] as const) {
    if (!result.ok || result.value !== expected) throw Error('named Result context');
}
for (const [call, expected] of [
    [context.convert, 'yes'], [context.guarded, 'guard'], [context.conditional, 'condition'],
    [context.statement, 'statement'], [context.pipeline, 'pipe'], [context.member, 'member'],
    [context.indexed, 'index'], [context.recordMember, 'record'], [context.callTarget, 'call'], [context.defaults, 'default'],
] as const) {
    const result: context.Reply<string> = call();
    if (result.__tag !== 'Ready' || result.value !== expected) throw Error('non-result context');
}
const color: context.Reply<context.Color> = context.color();
if (color.__tag !== 'Ready' || color.value.__tag !== 'Red') throw Error('nominal payload');
const pair = context.colors();
if (pair.__tag !== 'Both' || pair._0.__tag !== 'Red' || pair._1.__tag !== 'Blue') throw Error('nominal pair');
const colors = context.colorArray();
if (colors.__tag !== 'Ready' || colors.value[0].__tag !== 'Red' || colors.value[1].__tag !== 'Blue') throw Error('nested nominal payload');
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
fn contextual_inference_still_rejects_wrong_result_payloads() {
    let root = tempfile::tempdir().unwrap();
    for (name, body) in [
        (
            "named",
            "fn accept(value: Result<number, string>): Result<number, string> { value }\nfn bad(): Result<number, string> { accept(value: Ok(\"wrong\")) }",
        ),
        (
            "match_arm",
            "fn bad(): Reply<string> { match Ready(42) { Ready(_) -> Ready(7), Missing -> Missing } }",
        ),
        (
            "if_arm",
            "fn bad(): Reply<string> { if true { Ready(7) } else { Missing } }",
        ),
        ("nominal", "fn bad(): Reply<Color> { Ready(Yellow) }"),
        (
            "nominal_pair",
            "fn bad(): Pair<Color> { Both(Red, Yellow) }",
        ),
    ] {
        let source = format!(
            "enum Reply<T> {{ Ready(T), Missing, }}\nenum Pair<T> {{ Both(T, T), Neither, }}\nenum Color {{ Red, Blue, }}\nenum Shade {{ Yellow, Green, }}\n{body}"
        );
        let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
        let output = compiler.compile_file(&root.path().join(format!("{name}.tg")), source);
        assert!(
            output.has_errors(),
            "{name} accepted an incompatible result"
        );
    }
}

#[test]
fn constructor_statements_and_tuple_projection_evaluate_payloads_once() {
    let root = tempfile::tempdir().unwrap();
    let source = r#"
export enum Reply<T> { Ready(T), Missing, }
struct Holder { value: number }
export fn run(): (Reply<string>, number, Reply<string>, number) {
    let count = 0
    const tick = () => { count = count + 1
        count }
    Ready(tick())
    Missing
    Holder { value: tick() }
    ({ value: tick() })
    const before = count
    const projected: Reply<string> = (Ready(tick()), Ready("tuple"))[1]
    (Ready("statement"), before, projected, count)
}
"#;
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let output = compiler.compile_file(&root.path().join("statements.tg"), source.into());
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    std::fs::write(root.path().join("statements.ts"), output.code).unwrap();
    std::fs::write(root.path().join("driver.ts"), r#"
import { run, type Reply } from './statements.ts';
const [statement, before, projected, after] = run();
const checked: Reply<string> = projected;
if (statement.__tag !== 'Ready' || statement.value !== 'statement' || before !== 3) throw Error('statement evaluation');
if (checked.__tag !== 'Ready' || checked.value !== 'tuple' || after !== 4) throw Error('tuple evaluation');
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
fn piped_constructors_use_the_destination_parameter_context() {
    let root = tempfile::tempdir().unwrap();
    let source = r#"
export enum Reply<T> { Ready(T), Missing, }
fn accept(value: Result<number, string>, note: string): Result<number, string> { value }
fn last(note: string, value: Result<number, string>): Result<number, string> { value }
fn twice(first: Result<number, string>, second: Result<number, string>): Result<number, string> { first }
fn untypedFirst(first: unknown, second: Result<number, string>): string { "unknown" }
fn render(value: Result<number, string>, note: string): string { note }
fn convert(value: Reply<number>, note: string): Reply<string> { Ready(note) }
fn optional(value: Option<Reply<number>>): Reply<string> { Ready("optional") }
fn identity<T>(value: T): T { value }
fn bare(value: Result<number, string>): Result<number, string> { value }
export const result: Result<number, string> = Ok(1) |> accept("note")
export const firstHole: Result<number, string> = Ok(2) |> accept(_, "note")
export const lastHole: Result<number, string> = Ok(3) |> last("note", _)
export const namedHole: Result<number, string> = Ok(4) |> last(value: _, note: "note")
export const repeated: Result<number, string> = Ok(5) |> twice(_, _)
export const generic: Result<number, string> = Ok(6) |> identity
export const bareResult: Result<number, string> = Ok(7) |> bare
export fn changedResult(): string { Ok(8) |> render("rendered") }
export fn changedAdt(): Reply<string> { Ready(42) |> convert("converted") }
export fn genericChain(): string { Ok(9) |> identity |> render("chain") }
export fn repeatedUnknown(): string { Ok(10) |> untypedFirst(_, _) }
export fn builtin(): boolean { Ok(11) |> Result.isOk }
export fn optionalInput(): Reply<string> { Some(Missing) |> optional }
"#;
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let output = compiler.compile_file(&root.path().join("pipe.tg"), source.into());
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    std::fs::write(root.path().join("pipe.ts"), output.code).unwrap();
    std::fs::write(root.path().join("driver.ts"), r#"
import * as pipe from './pipe.ts';
for (const [result, expected] of [
    [pipe.result, 1], [pipe.firstHole, 2], [pipe.lastHole, 3], [pipe.namedHole, 4],
    [pipe.repeated, 5], [pipe.generic, 6], [pipe.bareResult, 7],
] as const) {
    if (!result.ok || result.value !== expected) throw Error('piped Result payload');
}
if (pipe.changedResult() !== 'rendered' || pipe.genericChain() !== 'chain' || pipe.repeatedUnknown() !== 'unknown' || !pipe.builtin()) throw Error('stage result context');
const converted: pipe.Reply<string> = pipe.changedAdt();
if (converted.__tag !== 'Ready' || converted.value !== 'converted') throw Error('different ADT result');
const optional = pipe.optionalInput();
if (optional.__tag !== 'Ready' || optional.value !== 'optional') throw Error('nested constructor context');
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
fn piped_constructor_context_rejects_incompatible_slots() {
    let root = tempfile::tempdir().unwrap();
    for (name, body) in [
        (
            "implicit",
            "fn stage(value: Result<number, string>, note: string): string { note }\nfn bad(): string { Ok(\"wrong\") |> stage(\"note\") }",
        ),
        (
            "placeholder",
            "fn stage(note: string, value: Result<number, string>): string { note }\nfn bad(): string { Ok(\"wrong\") |> stage(\"note\", _) }",
        ),
        (
            "named",
            "fn stage(note: string, value: Result<number, string>): string { note }\nfn bad(): string { Ok(\"wrong\") |> stage(value: _, note: \"note\") }",
        ),
        (
            "repeated",
            "fn stage(first: Result<number, string>, second: Result<number, boolean>): boolean { true }\nfn bad(): boolean { Ok(1) |> stage(_, _) }",
        ),
        (
            "adt",
            "fn stage(value: Reply<number>): Reply<string> { Ready(\"stage\") }\nfn bad(): Reply<string> { Ready(\"wrong\") |> stage }",
        ),
        (
            "optional",
            "fn stage(value: Option<Reply<number>>): string { \"stage\" }\nfn bad(): string { Some(Ready(\"wrong\")) |> stage }",
        ),
    ] {
        let source = format!("enum Reply<T> {{ Ready(T), Missing, }}\n{body}");
        let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
        let output = compiler.compile_file(&root.path().join(format!("{name}.tg")), source);
        assert!(
            output.has_errors(),
            "{name} accepted an incompatible piped input"
        );
    }
}

#[test]
fn piped_local_member_constructors_use_the_member_signature() {
    let root = tempfile::tempdir().unwrap();
    let source = r#"
export enum Reply<T> { Ready(T), Missing, }
struct Operations { accept: (Result<number, string>, string) -> Result<number, string> }
fn accept(value: Result<number, string>, note: string): Result<number, string> { value }
fn render(value: Result<number, string>, note: string): Reply<string> { Ready(note) }
const ops = { accept: accept, render: render }
const nested = { service: { ops: ops } }
export const result: Result<number, string> = Ok(1) |> ops.accept("note")
export const nestedResult: Result<number, string> = Ok(2) |> nested.service.ops.accept("note")
export const placeholder: Result<number, string> = Ok(3) |> nested.service.ops.accept(_, "note")
export const grouped: Result<number, string> = Ok(4) |> (ops.accept)("note")
export fn changedResult(): Reply<string> { Ok(5) |> ops.render("rendered") }
export fn declared(): Result<number, string> {
    const declared: Operations = Operations { accept: accept }
    Ok(6) |> declared.accept("declared")
}
export fn local(): Result<number, string> {
    const localOps = { accept: accept }
    Ok(7) |> localOps.accept("local")
}
export const groupedFn: Result<number, string> = Ok(12) |> (accept)("note")
export const selectedFn: Result<number, string> = Ok(13) |> (if true { accept } else { accept })("note")
export const inline: Result<number, string> = Ok(9) |> ({ accept: accept }).accept("note")
export const selected: Result<number, string> = Ok(10) |> (if true { ops } else { ops }).accept("note")
export const indexed: Result<number, string> = Ok(11) |> (ops, nested)[0].accept("note")
export fn computed(): Result<number, string> {
    let calls = 0
    const factory = () => { calls = calls + 1
        ops }
    const value = Ok(8) |> factory().accept("computed")
    if calls == 1 { value } else { Err("receiver evaluated more than once") }
}
"#;
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let output = compiler.compile_file(&root.path().join("members.tg"), source.into());
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    std::fs::write(root.path().join("members.ts"), output.code).unwrap();
    std::fs::write(root.path().join("driver.ts"), r#"
import * as members from './members.ts';
for (const [result, expected] of [
    [members.result, 1], [members.nestedResult, 2], [members.placeholder, 3],
    [members.grouped, 4], [members.declared(), 6], [members.local(), 7],
    [members.computed(), 8],
    [members.inline, 9], [members.selected, 10], [members.indexed, 11],
    [members.groupedFn, 12], [members.selectedFn, 13],
] as const) {
    if (!result.ok || result.value !== expected) throw Error('member pipe input');
}
const changed: members.Reply<string> = members.changedResult();
if (changed.__tag !== 'Ready' || changed.value !== 'rendered') throw Error('member result isolation');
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
    for (name, expression) in [
        ("member", "Ok(\"wrong\") |> ops.accept(\"note\")"),
        (
            "nested",
            "Ok(\"wrong\") |> nested.service.ops.accept(_, \"note\")",
        ),
        ("different_result", "Ok(\"wrong\") |> ops.render(\"note\")"),
        (
            "inline",
            "Ok(\"wrong\") |> ({ accept: accept }).accept(\"note\")",
        ),
    ] {
        let bad = format!("{source}\nfn bad() {{ {expression} }}");
        let output = compiler.compile_file(&root.path().join(format!("bad_{name}.tg")), bad);
        assert!(
            output.has_errors(),
            "{name} accepted an incompatible member input"
        );
    }
}

#[test]
fn computed_pipe_callee_diagnostics_are_reported_once() {
    let root = tempfile::tempdir().unwrap();
    let source = r#"
fn accept(value: Result<number, string>, note: string): Result<number, string> { value }
fn broken(): Result<number, string> {
    Ok(1) |> ({ accept: accept, other: absentReceiverName }).accept("note")
}
"#;
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let output = compiler.compile_file(&root.path().join("broken.tg"), source.into());
    assert_eq!(
        output
            .diagnostics
            .iter()
            .filter(|diagnostic| {
                diagnostic.severity == tangi_core::diagnostic::Severity::Error
                    && diagnostic.message.contains("absentReceiverName")
            })
            .count(),
        1,
        "{:?}",
        output.diagnostics,
    );
}
