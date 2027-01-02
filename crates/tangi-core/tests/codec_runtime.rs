#![cfg(feature = "native")]

use tangi_core::build::PackageCompiler;

#[test]
fn boundary_codecs_roundtrip_validate_and_preserve_presence() {
    let source = r#"
fn positive(n: number): boolean { n > 0 }
#[validate(positive, message: "positive", code: "positive")]
brand Positive = number
brand Outer = Positive
struct Detail { scores: Array<Outer>, note: Option<string> }
#[derive(Patch)]
export struct User { name: string, nickname: Option<string>, nullable: string | null, detail: Detail }
export fn mutationCodec() { Codec.derive<Mutation<User>>() }
export fn plainCodec() { Codec.derive<Mutation<User>>(format: "plain") }
export fn historyCodec() { Codec.derive<Changes<User>>() }
#[derive(Patch)]
#[patch(only: [name, nickname])]
struct Child { name: string, nickname: Option<string>, secret: string }
#[derive(Patch)]
#[patch(only: [child], nested: [child])]
struct Parent { child: Child, ignored: string }
export fn selectedCodec() { Codec.derive<Mutation<Parent>>() }
export fn selectedHistory() { Codec.derive<Changes<Parent>>() }
export fn replay(parent: Parent, changes: Changes<Parent>) { parent.patch(Changes.forward(changes)) }
"#;
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("producer.tg");
    std::fs::write(&path, source).unwrap();
    let output = PackageCompiler::new(root.path().to_owned())
        .in_revision()
        .compile_file(&path, source.into());
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    std::fs::write(root.path().join("producer.ts"), &output.code).unwrap();
    std::fs::write(root.path().join("run.ts"), r#"
import { mutationCodec, plainCodec, historyCodec, selectedCodec, selectedHistory, replay } from './producer.ts';
const codec = mutationCodec();
const same = (left: unknown, right: unknown) => { if (JSON.stringify(left) !== JSON.stringify(right)) throw Error(JSON.stringify([left, right])); };
const wire = {name:{tag:'set',value:'Ada'},nickname:{tag:'clear'},nullable:{tag:'set',value:null},detail:{tag:'set',value:{scores:[1,2],note:{tag:'some',value:'ok'}}}};
const decoded = await codec.decode(wire);
if (!decoded.ok) throw Error(JSON.stringify(decoded));
if (!Object.hasOwn(decoded.value,'nickname') || decoded.value.nickname !== undefined || decoded.value.nullable !== null) throw Error('presence/null');
same(codec.encode(decoded.value),wire);
const inherited = await codec.decode(Object.create({name:{tag:'set',value:'ignored'}}));
if (!inherited.ok || Object.keys(inherited.value).length) throw Error('inherited mutation');
for (const input of [null, [], {extra:{tag:'set',value:1}}, {name:{tag:'clear'}}, {nickname:{tag:'clear',value:'extra'}}, {name:{tag:'set'}}, {name:undefined}, {name:{tag:'set',value:3}}, {detail:{tag:'set',value:{scores:[Infinity]}}}]) {
  const invalid = await codec.decode(input);
  if (invalid.ok || !invalid.error.issues.length) throw Error('accepted invalid shape '+JSON.stringify(input));
}
const invalid = await codec.decode({detail:{tag:'set',value:{scores:[-1]}}});
if (invalid.ok) throw Error('nested brand not validated');
same(invalid.error.issues[0].path,['detail','value','scores',0]);
if (invalid.error.issues[0].code !== 'positive') throw Error('validation code');
// R1 control: an explicit undefined slot is present; a hole is not, even
// when an inherited numeric property supplies a superficially valid value.
const sparse = new Array(1);
const inheritedSparse = new Array(1);
Object.setPrototypeOf(inheritedSparse, Object.assign(Object.create(Array.prototype), {0: 1}));
for (const scores of [sparse, inheritedSparse]) {
  const rejected = await codec.decode({detail:{tag:'set',value:{scores}}});
  if (rejected.ok) throw Error('accepted sparse array');
  same(rejected.error.issues[0].path,['detail','value','scores',0]);
  if (rejected.error.issues[0].code !== 'sparse_array') throw Error('missing density diagnostic');
  let encoded = false;
  try { codec.encode({detail:{scores}} as any); encoded = true; } catch (error) {
    if (!(error instanceof TypeError)) throw error;
  }
  if (encoded) throw Error('encoded sparse array');
}
const dense = await codec.decode({detail:{tag:'set',value:{scores:[1]}}});
if (!dense.ok || dense.value.detail.scores[0] !== 1) throw Error('dense array rejected');
const plain = plainCodec();
const simple = await plain.decode({nickname:null,nullable:null});
if (!simple.ok || !Object.hasOwn(simple.value,'nickname') || simple.value.nickname !== undefined || simple.value.nullable !== null || Object.hasOwn(simple.value,'name')) throw Error('plain semantics');
same(plain.encode(simple.value),{nickname:null,nullable:null});
const history = historyCodec();
const changes = {name:{tag:'updated',before:'old',after:'new'},nickname:{tag:'removed',value:'nick'},nullable:{tag:'updated',before:'yes',after:null}};
const recorded = await history.decode(changes);
if (!recorded.ok || !Object.hasOwn(recorded.value.nickname,'after') || recorded.value.nickname.after !== undefined) throw Error('history presence');
same(history.encode(recorded.value),changes);
for (const input of [{name:{tag:'added',value:'bad'}},{nickname:{tag:'updated',before:'x'}},{nullable:{tag:'removed',value:null}},{nickname:{tag:'removed',value:'x',extra:1}}]) {
  if ((await history.decode(input)).ok) throw Error('invalid history');
}
const added = await history.decode({nickname:{tag:'added',value:'new'}});
if (!added.ok || added.value.nickname.before !== undefined || !Object.hasOwn(added.value.nickname,'before')) throw Error('added presence');
same(history.encode(added.value),{nickname:{tag:'added',value:'new'}});
const selected = selectedCodec();
const nestedWire = {child:{tag:'set',value:{nickname:{tag:'clear'}}}};
const nested = await selected.decode(nestedWire);
if (!nested.ok || Object.hasOwn(nested.value.child,'name') || !Object.hasOwn(nested.value.child,'nickname')) throw Error('nested sparse mutation');
same(selected.encode(nested.value),nestedWire);
for (const input of [{ignored:{tag:'set',value:'x'}},{child:{tag:'set',value:{secret:{tag:'set',value:'x'}}}}]) {
  if ((await selected.decode(input)).ok) throw Error('patch selection ignored');
}
const selectedChanges = selectedHistory();
const childBefore = {name:'before',nickname:'old',secret:'private'};
const childAfter = {name:'after',secret:'private'};
const beforeWire = {...childBefore,nickname:{tag:'some',value:'old'}};
const childHistory = {child:{tag:'updated',before:beforeWire,after:childAfter}};
const nestedHistory = await selectedChanges.decode(childHistory);
if (!nestedHistory.ok) throw Error('nested history must use whole stored child');
same(selectedChanges.encode(nestedHistory.value),childHistory);
const applied = replay({child:childBefore,ignored:'keep'}, nestedHistory.value);
if (Object.hasOwn(applied.child, 'nickname') || applied.child.name !== 'after' || applied.child.secret !== 'private') throw Error('decoded history dropped clear');
"#).unwrap();
    let run = std::process::Command::new("bun")
        .arg("run.ts")
        .current_dir(root.path())
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}\n{}{}",
        output.code,
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
}

#[test]
fn ambiguous_plain_and_invalid_codec_targets_are_rejected() {
    let root = tempfile::tempdir().unwrap();
    for (name, body) in [
        (
            "ambiguous",
            "Codec.derive<Mutation<User>>(format: \"plain\")",
        ),
        ("history", "Codec.derive<Changes<User>>(format: \"plain\")"),
        ("target", "Codec.derive<User>()"),
        (
            "format",
            "Codec.derive<Mutation<User>>(format: \"unknown\")",
        ),
    ] {
        let source = format!(
            "#[derive(Patch)]\nstruct User {{ value: Option<string | null> }}\nexport fn codec() {{ {body} }}"
        );
        let output = PackageCompiler::new(root.path().to_owned())
            .in_revision()
            .compile_file(&root.path().join(format!("{name}.tg")), source);
        assert!(output.has_errors(), "{name}: expected codec diagnostic");
    }
}

#[test]
fn codec_union_arrays_and_tuples_survive_json_roundtrip() {
    let source = r#"
#[derive(Patch)]
struct Envelope {
  array: Array<string> | Array<Option<number>>,
  tuple: [string] | [Option<number>, boolean],
  tupleSame: (string, boolean) | (Option<number>, boolean),
  nullable: Array<string> | Array<Option<number | null>>
}
export fn codec() { Codec.derive<Mutation<Envelope>>() }
"#;
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("producer.tg");
    let output = PackageCompiler::new(root.path().to_owned())
        .in_revision()
        .compile_file(&path, source.into());
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    std::fs::write(root.path().join("producer.ts"), output.code).unwrap();
    std::fs::write(root.path().join("run.ts"), r#"
import { codec } from './producer.ts';
const c = codec();
for (const value of [
  {array: ['text'], tuple: ['text'], tupleSame: ['text', true], nullable: ['text']},
  {array: [undefined, 2], tuple: [undefined, true], tupleSame: [undefined, false], nullable: [undefined, null, 2]},
  {array: [1, undefined], tuple: [3, false], tupleSame: [3, true], nullable: [null, undefined]},
]) {
  const wire = JSON.parse(JSON.stringify(c.encode(value as any)));
  const decoded = await c.decode(wire);
  if (!decoded.ok) throw Error(JSON.stringify(decoded));
  for (const key of ['array', 'tuple', 'tupleSame', 'nullable'] as const) {
    const actual = (decoded.value as any)[key];
    const expected = value[key];
    if (actual.length !== expected.length || expected.some((item, index) => actual[index] !== item)) throw Error('union roundtrip '+key);
  }
}
"#).unwrap();
    let run = std::process::Command::new("bun")
        .arg("run.ts")
        .current_dir(root.path())
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
}
