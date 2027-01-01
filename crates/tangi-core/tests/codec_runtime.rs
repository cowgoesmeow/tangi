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
import { mutationCodec, plainCodec, historyCodec, selectedCodec, selectedHistory } from './producer.ts';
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
const childBefore = {name:'before',secret:'private'};
const childAfter = {name:'after',secret:'private'};
const childHistory = {child:{tag:'updated',before:childBefore,after:childAfter}};
const nestedHistory = await selectedChanges.decode(childHistory);
if (!nestedHistory.ok) throw Error('nested history must use whole stored child');
same(selectedChanges.encode(nestedHistory.value),childHistory);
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
