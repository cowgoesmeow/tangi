#![cfg(feature = "native")]
use floe_core::build::PackageCompiler;
use std::{fs, process::Command};

#[test]
fn aliases_imports_and_reexports_preserve_defaults_keys_and_types() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let types = "export type Base = { required: Settable<string>, optional: Settable<string> = Unchanged }\nexport type Update<T> = { ...Base, payload: T, count: number = 7 }\nexport typealias Alias<T> = Update<T>";
    fs::write(root.join("types.fl"), types).unwrap();
    let middle =
        "import { Alias as Imported } from \"./types\"\nexport typealias Middle<T> = Imported<T>";
    fs::write(root.join("middle.fl"), middle).unwrap();
    let barrel = "export { Middle as Forwarded } from \"./middle\"";
    fs::write(root.join("barrel.fl"), barrel).unwrap();
    let source = r#"
import { Alias as Renamed } from "./types"
import { Update as RenamedRecord } from "./types"
import { Forwarded as ThroughBarrel } from "./barrel"
typealias Local<T> = Renamed<T>
typealias Fixed = Local<string>
type LocalBase = { required: Settable<string>, optional: Settable<string> = Unchanged }
type LocalRecord<T> = { ...LocalBase, payload: T, count: number = 7 }
typealias LocalOnly<T> = LocalRecord<T>
type Empty = {}
typealias EmptyAlias = Empty
export let empty = EmptyAlias {}
export let local = LocalOnly { required: Unchanged, optional: Unchanged, payload: "ok" }
type Pair<A, B> = { first: A, second: B }
typealias Swapped<A, B> = Pair<B, A>
typealias Concrete = Swapped<string, number>
export let pair = Concrete { first: 3, second: "ok" }
export let nominal() -> RenamedRecord<string> = { RenamedRecord { required: Unchanged, payload: "ok" } }
export let omitted = Fixed { required: Unchanged, payload: "ok" }
export let explicit = Renamed { required: Unchanged, optional: Unchanged, payload: "ok" }
export let forwarded = ThroughBarrel { required: Unchanged, payload: "ok", count: 9 }
export let read() -> string = { omitted.payload }
"#;
    let compiler = PackageCompiler::new(root.to_owned()).in_revision();
    for (name, text) in [
        ("types", types),
        ("middle", middle),
        ("barrel", barrel),
        ("main", source),
    ] {
        let result = compiler.compile_file(&root.join(format!("{name}.fl")), text.into());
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
    let bad = compiler.check_file(&root.join("bad.fl"), "import { Alias as Renamed } from \"./types\"\ntypealias Fixed = Renamed<number>\nlet bad = Fixed { required: Unchanged, payload: \"wrong\" }");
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
type Box<T> = { value: T }
typealias Numeric = Box<number>
typealias Count = Numeric
let direct = Numeric { value: 1 }
let chained = Count { value: 2 }
export let read() -> number = { direct.value + chained.value }
"#,
        )],
        "import { read } from './main.ts'; if (read() !== 3) throw Error('specialized fields');",
    );
}

#[test]
fn constructor_alias_cycles_remain_diagnostic() {
    let dir = tempfile::tempdir().unwrap();
    for source in [
        "typealias A = B\ntypealias B = A\nlet bad = A {}",
        "typealias A<T> = B<T>\ntypealias B<T> = A<T>\nlet bad = A {}",
    ] {
        let diagnostics = PackageCompiler::new(dir.path().to_owned())
            .in_revision()
            .check_file(&dir.path().join("cycle.fl"), source);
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
        fs::write(dir.path().join(format!("{name}.fl")), source).unwrap();
    }
    let compiler = PackageCompiler::new(dir.path().to_owned()).in_revision();
    for (name, source) in files {
        let compiled =
            compiler.compile_file(&dir.path().join(format!("{name}.fl")), (*source).into());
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
fn renamed_records_keep_each_producers_shape_defaults_and_exported_signatures() {
    let a = "export type Update<T> = { text: T, left: number = 11, optional: Settable<string> = Unchanged }";
    let b = "export type Update<T> = { count: T, right: number = 22, optional: Settable<string> = Unchanged }";
    let main = r#"
import { Update as First } from "./a"
import { Update as Second } from "./b"
type Update = { local: boolean }
typealias LocalFirst<T> = First<T>
export let first = LocalFirst { text: "ok", optional: Unchanged }
export let second = Second { count: 3 }
export let make(value: string) -> First<string> = { First { text: value } }
"#;
    let barrel = "export { Update as One } from \"./a\"\nexport { Update as Two } from \"./b\"";
    let consumer = "import { One as Left, Two as Right } from \"./barrel\"\nimport { make } from \"./main\"\nexport let left = Left { text: \"yes\" }\nexport let right = Right { count: 4 }\nexport let text() -> string = { make(\"from function\").text }";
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
        "import { Update as First } from \"./a\"\nimport { Update as Second } from \"./b\"\nlet bad = First { count: 1 }",
        "import { Update as First } from \"./a\"\nimport { Update as Second } from \"./b\"\nlet bad = Second { text: \"wrong\" }",
        "import { make } from \"./main\"\nlet wrong: number = make(\"ok\").text",
    ] {
        let diagnostics = compiler.check_file(&dir.path().join("bad.fl"), source);
        assert!(
            diagnostics
                .iter()
                .any(|d| d.severity == floe_core::diagnostic::Severity::Error),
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
                "export type A = { count: number = 1 }\nexport typealias Both = A & A",
            ),
            (
                "main",
                r#"import { A, Both } from "./types"
type B = { count: number = 1 }
typealias Local = A & B
export let local = Local {}
export let imported = Both {}"#,
            ),
        ],
        "import { local, imported } from './main.ts'; if (local.count !== 1 || imported.count !== 1) throw Error('intersection default');",
    );
    let errors = PackageCompiler::new(dir.path().to_owned()).in_revision().check_file(
        &dir.path().join("bad.fl"),
        "type A = { count: number = 1 }\ntype B = { count: number = 2 }\ntypealias Both = A & B\nlet bad = Both {}",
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
type A = { required: Settable<string>, optional: Settable<string> = Unchanged }
type B = { count: number = 8 }
typealias Both = A & B
typealias Again = Both
export let missing = Both { required: Unchanged }
export let explicit = Again { required: Unchanged, optional: Unchanged }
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
export type Item = { text: string }
export trait Display { let display(self) -> string }
impl Display for Item { let display(self) -> string = { self.text } }
export typealias Alias = Item
export let local = Alias { text: "local" }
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
                "import { Item as Renamed, Alias as Imported } from \"./definitions\"\nimport { Forwarded } from \"./barrel\"\ntype Item = { own: number }\ntypealias Local = Imported\nexport let own = Item { own: 3 }\nexport let direct = Renamed { text: \"direct\" }\nexport let aliased = Local { text: \"alias\" }\nexport let forwarded = Forwarded { text: \"forwarded\" }",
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
        source.push_str(&format!("typealias A{index}<T> = A{}<(T, T)>\n", index + 1));
    }
    source.push_str(
        "typealias A24<T> = { value: T }\ntypealias Root = A0<number>\nlet bad = Root {}",
    );
    let dir = tempfile::tempdir().unwrap();
    let diagnostics = PackageCompiler::new(dir.path().to_owned())
        .in_revision()
        .check_file(&dir.path().join("growth.fl"), &source);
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
typealias Scalar = number
type Payload = { text: string }
typealias Box<T> = { value: T }
export type Update<T> = {
    scalar: Scalar,
    payload: Payload,
    list: Array<Scalar>,
    box: Box<T>,
}
export typealias Alias<T> = Update<T>
export let payload() -> Payload = { Payload { text: "producer" } }
"#;
    let main = r#"
import { Update as Remote, Alias as Direct, payload } from "./producer"
import { Forwarded } from "./barrel"
import { Wrapped } from "./middle"
typealias Scalar = string
type Payload = { count: number }
typealias Box<T> = { wrong: T }
export let direct = Direct { scalar: 1, payload: payload(), list: [2], box: { value: "ok" } }
export let remote = Remote { scalar: 3, payload: payload(), list: [4], box: { value: true } }
export let forwarded = Forwarded { scalar: 5, payload: payload(), list: [6], box: { value: 7 } }
export let wrapped = Wrapped { scalar: 8, payload: payload(), list: [9], box: { value: 10 } }
export let read() -> string = { direct.payload.text }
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
                "import { Update } from \"./producer\"\ntypealias Scalar = string\ntype Payload = { different: boolean }\nexport typealias Wrapped = Update<number>",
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
            compiler.check_file(&dir.path().join("bad.fl"), &main.replacen(before, after, 1));
        assert!(
            diagnostics
                .iter()
                .any(|d| d.severity == floe_core::diagnostic::Severity::Error),
            "{diagnostics:?}"
        );
    }
}

#[test]
fn captured_aliases_cannot_cross_opaque_record_boundaries() {
    let secret = "opaque type Secret = { value: string }\nexport typealias Public = Secret\ntypealias Identity<T> = T\nexport typealias Generic = Identity<Secret>";
    let dir = compile_fixture(
        &[
            ("secret", secret),
            (
                "barrel",
                "export { Public as Forwarded, Generic as ViaGeneric } from \"./secret\"",
            ),
            (
                "main",
                "import { Public } from \"./secret\"\nimport { Forwarded } from \"./barrel\"\nexport let identity(value: Public) -> Public = { value }\nexport let forwarded(value: Forwarded) -> Forwarded = { value }",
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
        let diagnostics = compiler.check_file(&dir.path().join("bad.fl"), &format!(
            "import {{ {name} as Hidden }} from \"{source}\"\ntype Secret = {{ value: string }}\nlet forged = Hidden {{ value: \"forged\" }}"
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
            ("status", "export type Status = Ready(number) | Waiting"),
            ("barrel", "export { Status as State } from \"./status\""),
            (
                "main",
                r#"
import { Status as Direct } from "./status"
import { State as Forwarded } from "./barrel"
export let value: Direct = Ready(3)
export let forwarded: Forwarded = Ready(4)
export let read(value: Direct) -> number = { match value { Ready(number) -> number, Waiting -> 0 } }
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
            &dir.path().join("bad.fl"),
            "import { Status as Direct } from \"./status\"\nlet bad: Direct = Ready(\"wrong\")",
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
fn nested_opaque_inputs_keep_their_producer_identity() {
    let producer = r#"
opaque type Secret = { value: string }
opaque type Token = string
export typealias PublicSecret = Secret
export typealias PublicToken = Token
export type Envelope = { secret: Secret, token: Token }
export let token(value: string) -> Token = { value }
export let carry(secret: Secret, token: Token) -> Envelope = { Envelope { secret, token } }
"#;
    let main = r#"
import { Envelope as Remote, PublicSecret as Proof, PublicToken as Ticket, token, carry } from "./producer"
import { Forwarded } from "./barrel"
typealias Secret = number
typealias Token = number
typealias Envelope = number
export let rebuild(secret: Proof) -> Remote = { Remote { secret, token: token("issued") } }
export let forwarded(secret: Proof) -> Forwarded = { Forwarded { secret, token: token("forwarded") } }
export let typed(secret: Proof, ticket: Ticket) -> Remote = { Remote { secret, token: ticket } }
export let returned(secret: Proof) -> Remote = { carry(secret, token("carried")) }
"#;
    let dir = compile_fixture(
        &[
            ("producer", producer),
            (
                "other",
                "opaque type Token = string\nexport let issue() -> Token = { \"other\" }",
            ),
            (
                "barrel",
                "export { Envelope as Forwarded } from \"./producer\"",
            ),
            ("main", main),
        ],
        r#"
import { rebuild, forwarded, typed, returned } from './main.ts';
const secret = { value: 'authentic' } as Parameters<typeof rebuild>[0];
const ticket = 'ticket' as Parameters<typeof typed>[1];
for (const value of [rebuild(secret), forwarded(secret), typed(secret, ticket), returned(secret)]) {
  if (value.secret !== secret) throw Error('opaque input identity');
}
if (rebuild(secret).token !== 'issued' || forwarded(secret).token !== 'forwarded' || typed(secret, ticket).token !== 'ticket' || returned(secret).token !== 'carried') throw Error('opaque producer values');
"#,
    );
    let compiler = PackageCompiler::new(dir.path().to_owned()).in_revision();
    for source in [
        "import { Envelope as Remote, token } from \"./producer\"\ntypealias Secret = number\nlet bad = Remote { secret: 42, token: token(\"ok\") }",
        "import { Envelope as Remote, PublicSecret as Proof } from \"./producer\"\ntypealias Token = number\nexport let bad(secret: Proof) -> Remote = { Remote { secret, token: 42 } }",
        "import { Forwarded as Remote } from \"./barrel\"\nimport { PublicSecret as Proof } from \"./producer\"\nimport { issue } from \"./other\"\nexport let bad(secret: Proof) -> Remote = { Remote { secret, token: issue() } }",
    ] {
        let diagnostics = compiler.check_file(&dir.path().join("bad.fl"), source);
        assert!(
            diagnostics
                .iter()
                .any(|d| d.severity == floe_core::diagnostic::Severity::Error
                    && d.message.contains("expected")),
            "{diagnostics:?}"
        );
    }
}

#[test]
fn nested_union_and_recursive_inputs_keep_nominal_identity() {
    let producer = r#"
type State = Ready(number) | Waiting
type Node = { value: number, children: Array<Node> }
export typealias PublicNode = Node
export type Envelope = { state: State, node: Node }
export let state() -> State = { Ready(7) }
export let node() -> Node = { Node { value: 3, children: [] } }
export let take(node: Node) -> number = { node.value }
export let echo(value: Envelope) -> Envelope = { value }
"#;
    let main = r#"
import { Envelope as Remote, PublicNode as ImportedNode, state, node, take, echo } from "./producer"
import { Forwarded } from "./barrel"
type State = Other(number) | OtherEmpty
type Node = { value: number, children: Array<Node> }
type Envelope = { wrong: boolean }
export let actual = Remote { state: state(), node: node() }
export let forwarded = Forwarded { state: state(), node: node() }
export let rebuilt() -> number = { take(ImportedNode { value: 4, children: [] }) }
export let typed(value: ImportedNode) -> number = { take(value) }
export let roundtrip(value: Remote) -> Remote = { echo(value) }
export let deep() -> number = { actual.node.value }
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
            compiler.check_file(&dir.path().join("bad.fl"), &main.replacen(before, after, 1));
        assert!(
            diagnostics
                .iter()
                .any(|d| d.severity == floe_core::diagnostic::Severity::Error
                    && d.message.contains("expected")),
            "{diagnostics:?}"
        );
    }
}
