#![cfg(feature = "native")]
use std::{fs, process::Command};
use tangi_core::build::PackageCompiler;

#[test]
fn aliases_imports_and_reexports_preserve_defaults_keys_and_types() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let types = "export struct Base { required: Settable<string>, optional: Settable<string> = Unchanged }\nexport struct Update<T> { ...Base, payload: T, count: number = 7 }\nexport type Alias<T> = Update<T>";
    fs::write(root.join("types.tg"), types).unwrap();
    let middle =
        "import { Alias as Imported } from \"./types\"\nexport type Middle<T> = Imported<T>";
    fs::write(root.join("middle.tg"), middle).unwrap();
    let barrel = "export { Middle as Forwarded } from \"./middle\"";
    fs::write(root.join("barrel.tg"), barrel).unwrap();
    let source = r#"
import { Alias as Renamed } from "./types"
import { Update as RenamedRecord } from "./types"
import { Forwarded as ThroughBarrel } from "./barrel"
type Local<T> = Renamed<T>
type Fixed = Local<string>
struct LocalBase { required: Settable<string>, optional: Settable<string> = Unchanged }
struct LocalRecord<T> { ...LocalBase, payload: T, count: number = 7 }
type LocalOnly<T> = LocalRecord<T>
struct Empty {}
type EmptyAlias = Empty
export const empty = EmptyAlias {}
export const local = LocalOnly { required: Unchanged, optional: Unchanged, payload: "ok" }
struct Pair<A, B> { first: A, second: B }
type Swapped<A, B> = Pair<B, A>
type Concrete = Swapped<string, number>
export const pair = Concrete { first: 3, second: "ok" }
export fn nominal(): RenamedRecord<string> { RenamedRecord { required: Unchanged, payload: "ok" } }
export const omitted = Fixed { required: Unchanged, payload: "ok" }
export const explicit = Renamed { required: Unchanged, optional: Unchanged, payload: "ok" }
export const forwarded = ThroughBarrel { required: Unchanged, payload: "ok", count: 9 }
export fn read(): string { omitted.payload }
"#;
    let compiler = PackageCompiler::new(root.to_owned()).in_revision();
    for (name, text) in [
        ("types", types),
        ("middle", middle),
        ("barrel", barrel),
        ("main", source),
    ] {
        let result = compiler.compile_file(&root.join(format!("{name}.tg")), text.into());
        assert!(!result.has_errors(), "{name}: {:?}", result.diagnostics);
        fs::write(root.join(format!("{name}.ts")), result.code).unwrap();
    }
    let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules/typescript/bin/tsc");
    let checked = Command::new("bun")
        .arg(tsc)
        .args([
            "--strict",
            "--exactOptionalPropertyTypes",
            "--noEmit",
            "--skipLibCheck",
            "--target",
            "ES2022",
            "--module",
            "ESNext",
            "--moduleResolution",
            "bundler",
        ])
        .arg(root.join("main.ts"))
        .output()
        .unwrap();
    assert!(
        checked.status.success(),
        "{}{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
    fs::write(root.join("driver.ts"), r#"import { omitted, explicit, forwarded, local, empty, pair, nominal, read } from './main.ts';
for (const value of [omitted, explicit, forwarded, local]) {
  if (!Object.hasOwn(value, 'required') || value.required !== undefined) throw Error('required key');
  if (Object.hasOwn(value, 'optional')) throw Error('defaulted Unchanged key');
  if (value.payload !== 'ok') throw Error('payload');
}
if (Object.keys(empty).length !== 0 || local.count !== 7) throw Error('local and empty aliases');
if (pair.first !== 3 || pair.second !== 'ok' || nominal().count !== 7) throw Error('generic aliases');
if (omitted.count !== 7 || explicit.count !== 7 || forwarded.count !== 9 || read() !== 'ok') throw Error('defaults');
"#).unwrap();
    let ran = Command::new("bun")
        .arg(root.join("driver.ts"))
        .output()
        .unwrap();
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    let bad = compiler.check_file(&root.join("bad.tg"), "import { Alias as Renamed } from \"./types\"\ntype Fixed = Renamed<number>\nconst bad = Fixed { required: Unchanged, payload: \"wrong\" }");
    assert!(
        bad.iter()
            .any(|d| d.message.contains("number") && d.message.contains("string")),
        "{bad:?}"
    );
}

#[test]
fn fixed_generic_constructor_preserves_member_specialization() {
    compile_fixture(
        &[(
            "main",
            r#"
struct Box<T> { value: T }
type Numeric = Box<number>
type Count = Numeric
const direct = Numeric { value: 1 }
const chained = Count { value: 2 }
export fn read(): number { direct.value + chained.value }
"#,
        )],
        "import { read } from './main.ts'; if (read() !== 3) throw Error('specialized fields');",
    );
}

#[test]
fn constructor_alias_cycles_remain_diagnostic() {
    let dir = tempfile::tempdir().unwrap();
    for source in [
        "type A = B\ntype B = A\nconst bad = A {}",
        "type A<T> = B<T>\ntype B<T> = A<T>\nconst bad = A {}",
    ] {
        let diagnostics = PackageCompiler::new(dir.path().to_owned())
            .in_revision()
            .check_file(&dir.path().join("cycle.tg"), source);
        assert!(
            diagnostics
                .iter()
                .any(|d| d.message.contains("recursive type alias")),
            "{diagnostics:?}"
        );
    }
}

fn compile_fixture(files: &[(&str, &str)], driver: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (name, source) in files {
        fs::write(dir.path().join(format!("{name}.tg")), source).unwrap();
    }
    let compiler = PackageCompiler::new(dir.path().to_owned()).in_revision();
    for (name, source) in files {
        let compiled =
            compiler.compile_file(&dir.path().join(format!("{name}.tg")), (*source).into());
        assert!(!compiled.has_errors(), "{name}: {:?}", compiled.diagnostics);
        fs::write(dir.path().join(format!("{name}.ts")), compiled.code).unwrap();
    }
    fs::write(dir.path().join("driver.ts"), driver).unwrap();
    let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules/typescript/bin/tsc");
    let checked = Command::new("bun")
        .arg(tsc)
        .args([
            "--strict",
            "--exactOptionalPropertyTypes",
            "--noEmit",
            "--skipLibCheck",
            "--target",
            "ES2022",
            "--module",
            "ESNext",
            "--moduleResolution",
            "bundler",
            "--allowImportingTsExtensions",
        ])
        .arg(dir.path().join("driver.ts"))
        .output()
        .unwrap();
    assert!(
        checked.status.success(),
        "{}{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
    let ran = Command::new("bun")
        .arg(dir.path().join("driver.ts"))
        .output()
        .unwrap();
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    dir
}

#[test]
fn aliases_export_callable_inputs_and_keep_earlier_field_defaults_across_imports() {
    compile_fixture(
        &[
            (
                "types",
                "export struct Entry<T> { value: T, base: number = 3, next: number = self.base + 1 }\nexport type Alias<T> = Entry<T>",
            ),
            (
                "middle",
                "import { Alias as Imported } from \"./types\"\nexport type Forward<T> = Imported<T>",
            ),
            (
                "main",
                "import { Forward as Renamed } from \"./middle\"\nexport fn make(input: Renamed.Input<string>): Renamed<string> { Renamed { ...input } }",
            ),
        ],
        r#"import { Alias } from './types.ts';
import { Forward } from './middle.ts';
import { make } from './main.ts';
const input: Alias.Input<string> = { value: 'ok', base: 0 };
const forwarded: Forward.Input<string> = input;
const direct = Alias(input);
const through = Forward(forwarded);
const tangi = make(forwarded);
if ([direct, through, tangi].some(value => value.next !== 1 || value.base !== 0 || value.value !== 'ok')) throw Error('alias defaults and inputs');
"#,
    );
}

#[test]
fn renamed_records_keep_each_producers_shape_defaults_and_exported_signatures() {
    let a = "export struct Update<T> { text: T, left: number = 11, optional: Settable<string> = Unchanged }";
    let b = "export struct Update<T> { count: T, right: number = 22, optional: Settable<string> = Unchanged }";
    let main = r#"
import { Update as First } from "./a"
import { Update as Second } from "./b"
struct Update { local: boolean }
type LocalFirst<T> = First<T>
export const first = LocalFirst { text: "ok", optional: Unchanged }
export const second = Second { count: 3 }
export fn make(value: string): First<string> { First { text: value } }
"#;
    let barrel = "export { Update as One } from \"./a\"\nexport { Update as Two } from \"./b\"";
    let consumer = "import { One as Left, Two as Right } from \"./barrel\"\nimport { make } from \"./main\"\nexport const left = Left { text: \"yes\" }\nexport const right = Right { count: 4 }\nexport fn text(): string { make(\"from function\").text }";
    let dir = compile_fixture(
        &[
            ("a", a),
            ("b", b),
            ("main", main),
            ("barrel", barrel),
            ("consumer", consumer),
        ],
        r#"
import { first, second } from './main.ts';
import { left, right, text } from './consumer.ts';
const typedFirst: string = first.text;
const typedSecond: number = second.count;
if (typedFirst !== 'ok' || typedSecond !== 3 || first.left !== 11 || second.right !== 22) throw Error('producer contracts');
if (left.text !== 'yes' || left.left !== 11 || right.count !== 4 || right.right !== 22 || text() !== 'from function') throw Error('barrel contracts');
for (const value of [first, second, left, right]) if (Object.hasOwn(value, 'optional')) throw Error('optional own key');
"#,
    );
    let compiler = PackageCompiler::new(dir.path().to_owned()).in_revision();
    for source in [
        "import { Update as First } from \"./a\"\nimport { Update as Second } from \"./b\"\nconst bad = First { count: 1 }",
        "import { Update as First } from \"./a\"\nimport { Update as Second } from \"./b\"\nconst bad = Second { text: \"wrong\" }",
        "import { make } from \"./main\"\nconst wrong: number = make(\"ok\").text",
    ] {
        let diagnostics = compiler.check_file(&dir.path().join("bad.tg"), source);
        assert!(
            diagnostics
                .iter()
                .any(|d| d.severity == tangi_core::diagnostic::Severity::Error),
            "{diagnostics:?}"
        );
    }
}

#[test]
fn repeated_intersection_defaults_emit_once_and_conflicts_are_rejected() {
    let dir = compile_fixture(
        &[
            (
                "types",
                "export struct A { count: number = 1 }\nexport type Both = A & A",
            ),
            (
                "main",
                r#"import { A, Both } from "./types"
struct B { count: number = 1 }
type Local = A & B
export const local = Local {}
export const imported = Both {}"#,
            ),
        ],
        "import { local, imported } from './main.ts'; if (local.count !== 1 || imported.count !== 1) throw Error('intersection default');",
    );
    let errors = PackageCompiler::new(dir.path().to_owned()).in_revision().check_file(
        &dir.path().join("bad.tg"),
        "struct A { count: number = 1 }\nstruct B { count: number = 2 }\ntype Both = A & B\nconst bad = Both {}",
    );
    assert!(
        errors
            .iter()
            .any(|d| d.message.contains("conflicting defaults for field `count`")),
        "{errors:?}"
    );
}

#[test]
fn intersections_omit_defaulted_unchanged_but_keep_required_keys() {
    compile_fixture(
        &[(
            "main",
            r#"
struct A { required: Settable<string>, optional: Settable<string> = Unchanged }
struct B { count: number = 8 }
type Both = A & B
type Again = Both
export const missing = Both { required: Unchanged }
export const explicit = Again { required: Unchanged, optional: Unchanged }
"#,
        )],
        r#"
import { missing, explicit } from './main.ts';
for (const value of [missing, explicit]) {
  if (!Object.hasOwn(value, 'required') || value.required !== undefined) throw Error('required key');
  if (Object.hasOwn(value, 'optional')) throw Error('optional key');
  if (value.count !== 8) throw Error('inherited default');
}
"#,
    );
}

#[test]
fn record_aliases_keep_trait_factories_locally_and_across_imports() {
    let definitions = r#"
export struct Item { text: string }
export trait Display { fn display(self): string }
impl Display for Item { fn display(self): string { self.text } }
export type Alias = Item
export const local = Alias { text: "local" }
"#;
    compile_fixture(
        &[
            ("definitions", definitions),
            (
                "barrel",
                "export { Alias as Forwarded } from \"./definitions\"",
            ),
            (
                "main",
                "import { Item as Renamed, Alias as Imported } from \"./definitions\"\nimport { Forwarded } from \"./barrel\"\nstruct Item { own: number }\ntype Local = Imported\nexport const own = Item { own: 3 }\nexport const direct = Renamed { text: \"direct\" }\nexport const aliased = Local { text: \"alias\" }\nexport const forwarded = Forwarded { text: \"forwarded\" }",
            ),
        ],
        r#"
import { local } from './definitions.ts';
import { direct, aliased, forwarded, own } from './main.ts';
if (local.display() !== 'local' || direct.display() !== 'direct' || aliased.display() !== 'alias' || forwarded.display() !== 'forwarded') throw Error('missing bound methods');
if (own.own !== 3 || Object.hasOwn(own, 'display')) throw Error('local type inherited remote factory');
"#,
    );
}

#[test]
fn branching_constructor_alias_substitution_has_a_structural_budget() {
    let mut source = String::new();
    for index in 0..24 {
        source.push_str(&format!("type A{index}<T> = A{}<(T, T)>\n", index + 1));
    }
    source.push_str("type A24<T> = { value: T }\ntype Root = A0<number>\nconst bad = Root {}");
    let dir = tempfile::tempdir().unwrap();
    let diagnostics = PackageCompiler::new(dir.path().to_owned())
        .in_revision()
        .check_file(&dir.path().join("growth.tg"), &source);
    assert!(
        diagnostics
            .iter()
            .any(|d| d.message.contains("structural complexity budget")),
        "{diagnostics:?}"
    );
}

#[test]
fn nested_field_types_stay_in_the_producer_scope() {
    let producer = r#"
type Scalar = number
struct Payload { text: string }
type Box<T> = { value: T }
export struct Update<T> {
    scalar: Scalar,
    payload: Payload,
    list: Array<Scalar>,
    box: Box<T>,
}
export type Alias<T> = Update<T>
export fn payload(): Payload { Payload { text: "producer" } }
"#;
    let main = r#"
import { Update as Remote, Alias as Direct, payload } from "./producer"
import { Forwarded } from "./barrel"
import { Wrapped } from "./middle"
type Scalar = string
struct Payload { count: number }
type Box<T> = { wrong: T }
export const direct = Direct { scalar: 1, payload: payload(), list: [2], box: { value: "ok" } }
export const remote = Remote { scalar: 3, payload: payload(), list: [4], box: { value: true } }
export const forwarded = Forwarded { scalar: 5, payload: payload(), list: [6], box: { value: 7 } }
export const wrapped = Wrapped { scalar: 8, payload: payload(), list: [9], box: { value: 10 } }
export fn read(): string { direct.payload.text }
"#;
    let dir = compile_fixture(
        &[
            ("producer", producer),
            (
                "barrel",
                "export { Alias as Forwarded } from \"./producer\"",
            ),
            (
                "middle",
                "import { Update } from \"./producer\"\ntype Scalar = string\nstruct Payload { different: boolean }\nexport type Wrapped = Update<number>",
            ),
            ("main", main),
        ],
        r#"
import { direct, remote, forwarded, wrapped, read } from './main.ts';
if (wrapped.scalar !== 8 || wrapped.payload.text !== 'producer') throw Error('intermediate type shadow');
const scalar: number = direct.scalar;
const payload: string = remote.payload.text;
const boxed: number = forwarded.box.value;
if (scalar !== 1 || payload !== 'producer' || boxed !== 7 || read() !== 'producer') throw Error('nested producer types');
if (direct.list[0] !== 2 || remote.box.value !== true) throw Error('nested generic types');
"#,
    );
    let compiler = PackageCompiler::new(dir.path().to_owned()).in_revision();
    for (before, after) in [
        ("scalar: 1", "scalar: \"wrong\""),
        ("payload: payload()", "payload: Payload { count: 1 }"),
        ("list: [2]", "list: [\"wrong\"]"),
        ("box: { value: \"ok\" }", "box: { wrong: \"wrong\" }"),
    ] {
        let diagnostics =
            compiler.check_file(&dir.path().join("bad.tg"), &main.replacen(before, after, 1));
        assert!(
            diagnostics
                .iter()
                .any(|d| d.severity == tangi_core::diagnostic::Severity::Error),
            "{diagnostics:?}"
        );
    }
}

#[test]
fn captured_aliases_cannot_cross_opaque_record_boundaries() {
    let secret = "#[opaque] struct Secret { value: string }\nexport type Public = Secret\ntype Identity<T> = T\nexport type Generic = Identity<Secret>";
    let dir = compile_fixture(
        &[
            ("secret", secret),
            (
                "barrel",
                "export { Public as Forwarded, Generic as ViaGeneric } from \"./secret\"",
            ),
            (
                "main",
                "import { Public } from \"./secret\"\nimport { Forwarded } from \"./barrel\"\nexport fn identity(value: Public): Public { value }\nexport fn forwarded(value: Forwarded): Forwarded { value }",
            ),
        ],
        r#"
import { identity, forwarded } from './main.ts';
if (typeof identity !== 'function' || typeof forwarded !== 'function') throw Error('opaque aliases are usable as types');
"#,
    );
    let compiler = PackageCompiler::new(dir.path().to_owned()).in_revision();
    for (source, name) in [
        ("./secret", "Public"),
        ("./secret", "Generic"),
        ("./barrel", "Forwarded"),
        ("./barrel", "ViaGeneric"),
    ] {
        let diagnostics = compiler.check_file(&dir.path().join("bad.tg"), &format!(
            "import {{ {name} as Hidden }} from \"{source}\"\nstruct Secret {{ value: string }}\nconst forged = Hidden {{ value: \"forged\" }}"
        ));
        assert!(
            diagnostics
                .iter()
                .any(|d| d.message.contains("cannot construct opaque")),
            "{name}: {diagnostics:?}"
        );
    }
}

#[test]
fn renamed_unions_keep_one_nominal_variant_owner() {
    let dir = compile_fixture(
        &[
            ("status", "export enum Status { Ready(number), Waiting, }"),
            ("barrel", "export { Status as State } from \"./status\""),
            (
                "main",
                r#"
import { Status as Direct } from "./status"
import { State as Forwarded } from "./barrel"
export const value: Direct = Ready(3)
export const forwarded: Forwarded = Ready(4)
export fn read(value: Direct): number { match value { Ready(number) -> number, Waiting -> 0 } }
"#,
            ),
        ],
        r#"
import { value, forwarded, read } from './main.ts';
if (read(value) !== 3 || read(forwarded) !== 4) throw Error('union alias identity');
"#,
    );
    let diagnostics = PackageCompiler::new(dir.path().to_owned())
        .in_revision()
        .check_file(
            &dir.path().join("bad.tg"),
            "import { Status as Direct } from \"./status\"\nconst bad: Direct = Ready(\"wrong\")",
        );
    assert!(
        diagnostics
            .iter()
            .any(|d| d.message.contains("number") && d.message.contains("string")),
        "{diagnostics:?}"
    );
    assert!(
        !diagnostics.iter().any(|d| d.message.contains("ambiguous")),
        "{diagnostics:?}"
    );
}

#[test]
fn import_and_renamed_reexport_keep_one_symbol_and_native_intersection_members() {
    compile_fixture(
        &[
            (
                "model",
                r#"
export enum Schedule { Ready(number), Waiting, }
export type Boss<T> = { id: T, completed: boolean }
export type Progress<T> = Boss<T> & { missingUserIds: Array<string> }
"#,
            ),
            (
                "forwarder",
                "export { Schedule as PublicSchedule, Progress } from \"./model\"",
            ),
            (
                "barrel",
                r#"
import { Schedule as PublicSchedule } from "./model"
export { PublicSchedule, Progress } from "./forwarder"
export fn count(value: PublicSchedule): number {
    match value { Ready(count) -> count, Waiting -> 0 }
}
"#,
            ),
            (
                "consumer",
                r#"
import { Schedule as Direct } from "./model"
import { PublicSchedule as Forwarded, Progress, count } from "./barrel"
export fn forward(value: Direct): Forwarded { value }
export fn id(value: Progress<string>): string { value.id }
export fn completed(value: Progress<string>): boolean { value.completed }
export fn missing(value: Progress<string>): Array<string> { value.missingUserIds }
export fn read(value: Forwarded): number { count(value) }
export const scheduled: Direct = Ready(3)
"#,
            ),
        ],
        r#"
import { forward, id, completed, missing, read, scheduled } from './consumer.ts';
const progress = { id: 'one', completed: true, missingUserIds: ['two'] };
if (id(progress) !== 'one' || !completed(progress) || missing(progress)[0] !== 'two')
    throw Error('generic intersection lost members');
if (read(forward(scheduled)) !== 3) throw Error('reexport identity');
// @ts-expect-error generic identity must not erase the id requirement
id({ ...progress, id: 3 });
"#,
    );
}

#[test]
fn nested_opaque_inputs_keep_their_producer_identity() {
    let producer = r#"
#[opaque] struct Secret { value: string }
#[opaque] brand Token = string
export type PublicSecret = Secret
export type PublicToken = Token
export struct Envelope { secret: Secret, token: Token }
export fn token(value: string): Token { Token(value) }
export fn carry(secret: Secret, token: Token): Envelope { Envelope { secret, token } }
"#;
    let main = r#"
import { Envelope as Remote, PublicSecret as Proof, PublicToken as Ticket, token, carry } from "./producer"
import { Forwarded } from "./barrel"
type Secret = number
type Token = number
type Envelope = number
export fn rebuild(secret: Proof): Remote { Remote { secret, token: token("issued") } }
export fn forwarded(secret: Proof): Forwarded { Forwarded { secret, token: token("forwarded") } }
export fn typed(secret: Proof, ticket: Ticket): Remote { Remote { secret, token: ticket } }
export fn returned(secret: Proof): Remote { carry(secret, token("carried")) }
"#;
    let dir = compile_fixture(
        &[
            ("producer", producer),
            (
                "other",
                "#[opaque] brand Token = string\nexport fn issue(): Token { Token(\"other\") }",
            ),
            (
                "barrel",
                "export { Envelope as Forwarded } from \"./producer\"",
            ),
            ("main", main),
        ],
        r#"
import { rebuild, forwarded, typed, returned } from './main.ts';
import { token } from './producer.ts';
const secret = { value: 'authentic' } as Parameters<typeof rebuild>[0];
const ticket: Parameters<typeof typed>[1] = token('ticket');
for (const value of [rebuild(secret), forwarded(secret), typed(secret, ticket), returned(secret)]) {
  if (value.secret !== secret) throw Error('opaque input identity');
}
if (rebuild(secret).token !== token('issued') || forwarded(secret).token !== token('forwarded') || typed(secret, ticket).token !== ticket || returned(secret).token !== token('carried')) throw Error('opaque producer values');
"#,
    );
    let compiler = PackageCompiler::new(dir.path().to_owned()).in_revision();
    for source in [
        "import { Envelope as Remote, token } from \"./producer\"\ntype Secret = number\nconst bad = Remote { secret: 42, token: token(\"ok\") }",
        "import { Envelope as Remote, PublicSecret as Proof } from \"./producer\"\ntype Token = number\nexport fn bad(secret: Proof): Remote { Remote { secret, token: 42 } }",
        "import { Forwarded as Remote } from \"./barrel\"\nimport { PublicSecret as Proof } from \"./producer\"\nimport { issue } from \"./other\"\nexport fn bad(secret: Proof): Remote { Remote { secret, token: issue() } }",
    ] {
        let diagnostics = compiler.check_file(&dir.path().join("bad.tg"), source);
        assert!(
            diagnostics
                .iter()
                .any(|d| d.severity == tangi_core::diagnostic::Severity::Error
                    && d.message.contains("expected")),
            "{diagnostics:?}"
        );
    }
}

#[test]
fn nested_union_and_recursive_inputs_keep_nominal_identity() {
    let producer = r#"
enum State { Ready(number), Waiting, }
struct Node { value: number, children: Array<Node> }
export type PublicNode = Node
export struct Envelope { state: State, node: Node }
export fn state(): State { Ready(7) }
export fn node(): Node { Node { value: 3, children: [] } }
export fn take(node: Node): number { node.value }
export fn echo(value: Envelope): Envelope { value }
"#;
    let main = r#"
import { Envelope as Remote, PublicNode as ImportedNode, state, node, take, echo } from "./producer"
import { Forwarded } from "./barrel"
enum State { Other(number), OtherEmpty, }
struct Node { value: number, children: Array<Node> }
struct Envelope { wrong: boolean }
export const actual = Remote { state: state(), node: node() }
export const forwarded = Forwarded { state: state(), node: node() }
export fn rebuilt(): number { take(ImportedNode { value: 4, children: [] }) }
export fn typed(value: ImportedNode): number { take(value) }
export fn roundtrip(value: Remote): Remote { echo(value) }
export fn deep(): number { actual.node.value }
"#;
    let dir = compile_fixture(
        &[
            ("producer", producer),
            (
                "barrel",
                "export { Envelope as Forwarded } from \"./producer\"",
            ),
            ("main", main),
        ],
        r#"
import { actual, forwarded, rebuilt, typed, roundtrip, deep } from './main.ts';
if (actual.state.__tag !== 'Ready' || actual.state.value !== 7 || actual.node.value !== 3 || rebuilt() !== 4 || typed(actual.node) !== 3 || deep() !== 3) throw Error('nominal producer values');
if (roundtrip(actual) !== actual || forwarded.node.value !== 3) throw Error('forwarded nominal inputs');
"#,
    );
    let compiler = PackageCompiler::new(dir.path().to_owned()).in_revision();
    for (before, after) in [
        ("state: state()", "state: Other(7)"),
        ("node: node()", "node: Node { value: 3, children: [] }"),
    ] {
        let diagnostics =
            compiler.check_file(&dir.path().join("bad.tg"), &main.replacen(before, after, 1));
        assert!(
            diagnostics
                .iter()
                .any(|d| d.severity == tangi_core::diagnostic::Severity::Error
                    && d.message.contains("expected")),
            "{diagnostics:?}"
        );
    }
}

#[test]
fn private_literal_unions_and_composite_aliases_keep_producer_meaning() {
    let dir = compile_fixture(
        &[
            (
                "producer",
                r#"
type State = "open" | "closed"
type Action = { tag: "text", text: string } | { tag: "count", count: number }
export type Snapshot = { state: State, id: string }
export type Command = Action & { trace: string }
export fn snapshot(): Snapshot { { state: "open", id: "one" } }
"#,
            ),
            (
                "barrel",
                r#"
export { Snapshot as ForwardedSnapshot, Command as ForwardedCommand, snapshot } from "./producer"
"#,
            ),
            (
                "main",
                r#"
import { ForwardedSnapshot, ForwardedCommand, snapshot } from "./barrel"
type State = number
type Action = number
export fn open(value: ForwardedSnapshot): boolean { value.state == "open" }
export fn trace(value: ForwardedCommand): string { value.trace }
export const value = snapshot()
"#,
            ),
        ],
        r#"
import { value, open, trace } from './main.ts';
if (!open(value) || trace({ tag: 'text', text: 'hello', trace: 'id' }) !== 'id')
    throw Error('producer alias meaning changed');
if (trace({ tag: 'count', count: 3, trace: 'number' }) !== 'number')
    throw Error('intersection lost a union alternative');
// @ts-expect-error a forwarded intersection retains each branch's field requirements
trace({ tag: 'text', text: 3, trace: 'id' });
// @ts-expect-error common intersection fields are required
trace({ tag: 'count', count: 1 });
"#,
    );
    let diagnostics = PackageCompiler::new(dir.path().to_owned()).in_revision().check_file(
        &dir.path().join("invalid.tg"),
        "import { ForwardedSnapshot } from \"./barrel\"\nexport const invalid: ForwardedSnapshot = { state: \"unknown\", id: \"one\" }",
    );
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| { diagnostic.severity == tangi_core::diagnostic::Severity::Error }),
        "{diagnostics:?}"
    );
}

#[test]
fn omitted_generic_record_members_are_replaced_without_losing_native_identity() {
    compile_fixture(
        &[
            (
                "model",
                r#"
type Window = "early" | "late"
type Entry<T> = { id: string, value: T }
type Group<T> = {
    id: string,
    window: Window,
    entries: Array<Entry<T>>,
    byId: Record<string, Entry<T>>,
}
type TextGroup = Group<string>
type CompleteEntry = Entry<string> & { complete: boolean }
export type CompleteGroup = Omit<TextGroup, "entries" | "byId"> & {
    entries: Array<CompleteEntry>,
    byId: Record<string, CompleteEntry>,
    completeCount: number,
}
type PendingEntry = Entry<string> & { pendingIds: Array<string> }
export type PendingGroup = Omit<TextGroup, "entries" | "byId"> & {
    entries: Array<PendingEntry>,
    byId: Record<string, PendingEntry>,
    pendingIds: Array<string>,
}
export type Snapshot = { groups: Array<CompleteGroup>, pending: Array<PendingGroup> }
export fn snapshot(): Snapshot {
    {
        groups: [{
            id: "group", window: "early", completeCount: 1,
            entries: [{ id: "entry", value: "text", complete: true }],
            byId: { entry: { id: "entry", value: "text", complete: true } },
        }],
        pending: [{
            id: "group", window: "late", pendingIds: ["user"],
            entries: [{ id: "entry", value: "text", pendingIds: ["user"] }],
            byId: { entry: { id: "entry", value: "text", pendingIds: ["user"] } },
        }],
    }
}
"#,
            ),
            (
                "barrel",
                "export { CompleteGroup, PendingGroup, Snapshot, snapshot } from \"./model\"",
            ),
            (
                "main",
                r#"
import { CompleteGroup, PendingGroup, snapshot } from "./barrel"
type TextGroup = number
type Window = number
export fn ids(): Array<string> {
    Array.map(snapshot().groups, .id)
}
export fn total(): number {
    Array.reduce(snapshot().groups, (total, group) => total + group.completeCount + group.entries.length, 0)
}
export fn pending(window: string, id: string): Array<PendingGroup> {
    const byWindow = Array.filter(snapshot().pending, .window == window)
    Array.filter(byWindow, .id == id)
}
export fn first(group: CompleteGroup): string {
    match group.entries[0] { Some(entry) -> entry.value, None -> "" }
}
"#,
            ),
        ],
        r#"
import { ids, total, pending, first } from './main.ts';
if (ids()[0] !== 'group' || total() !== 2 || pending('late', 'group').length !== 1)
    throw Error('native utility intersection lost readable members');
if (first({ id: 'group', window: 'early', completeCount: 0,
    entries: [{ id: 'entry', value: 'text', complete: false }], byId: {} }) !== 'text')
    throw Error('generic member replacement lost its specialization');
// @ts-expect-error replacement fields retain their specialized element contract
first({ id: 'group', window: 'early', completeCount: 0, entries: [{ id: 'entry', value: 3, complete: false }], byId: {} });
"#,
    );
}

#[test]
fn nested_async_factory_contracts_share_imported_snapshot_alias_identity() {
    compile_fixture(
        &[
            (
                "model",
                r#"
type Category = "first" | "second" | "third" | "fourth"
type Entry = {
    id: string, category: Category, at: Date, changed: Date,
    title: string, description: string, weight: number, rank: number,
}
type Complete = Entry & { complete: boolean, finished: Date | null }
type GroupBase = { id: string, category: Category, title: string, rank: number, at: Date }
type GroupWithEntries = GroupBase & {
    entryIds: Array<string>, entries: Array<Entry>,
    byCategory: Record<Category, Array<Entry>>,
}
type Group = Omit<GroupWithEntries, "entries" | "byCategory"> & {
    entries: Array<Complete>, byCategory: Record<Category, Array<Complete>>,
    completeIds: Array<string>, pendingIds: Array<string>, completeCount: number,
}
type Section = { category: Category, groupIds: Array<string>, groups: Array<Group>, count: number }
export type Snapshot = {
    id: string, label: Option<string | null>, sections: Array<Section>,
    groups: Array<Group>, byId: Record<string, Group>,
    completeIds: Array<string>, pendingIds: Array<string>, ratio: number,
}
"#,
            ),
            (
                "provider",
                r#"
import { Snapshot } from "./model"
export fn build(): Snapshot {
    { id: "one", label: None, sections: [], groups: [], byId: {}, completeIds: [], pendingIds: [], ratio: 0 }
}
"#,
            ),
            (
                "main",
                r#"
import { Snapshot } from "./model"
import { build } from "./provider"
type Loaded = { present: boolean, snapshot: Snapshot }
export type Api = { get: () -> Promise<Snapshot | null>, required: () -> Promise<Snapshot> }
export fn create(): Api {
    async fn load(): Loaded { { present: true, snapshot: build() } }
    async fn get(): Snapshot | null {
        const loaded = load() |> await
        if loaded.present { loaded.snapshot } else { null }
    }
    async fn required(): Snapshot {
        const loaded = load() |> await
        loaded.snapshot
    }
    { get, required }
}
"#,
            ),
        ],
        r#"
import { create } from './main.ts';
const api = create();
if ((await api.get())?.id !== 'one' || (await api.required()).id !== 'one')
    throw Error('nested async alias identity changed');
"#,
    );
}

#[test]
fn constrained_generic_alias_options_preserve_present_values_and_null() {
    compile_fixture(
        &[(
            "main",
            r#"
type PathPatch<P> = {
    primaryPathCode: Option<P | null>,
    secondaryPathCode: Option<P | null>,
}
export fn setForMember<P: string>(
    upsert: (PathPatch<P>) -> Promise<P>,
    value: P,
) {
    const patch: PathPatch<P> = {
        primaryPathCode: Some(value),
        secondaryPathCode: Some(null),
    }
    upsert(patch)
}
"#,
        )],
        r#"
import { setForMember } from './main.ts';
const result = await setForMember(async patch => {
    if (patch.primaryPathCode !== 'selected' || patch.secondaryPathCode !== null)
        throw Error('generic alias collapsed a present payload or null to absence');
    return patch.primaryPathCode;
}, 'selected');
if (result !== 'selected') throw Error('generic alias lost its constrained return');
"#,
    );
}
