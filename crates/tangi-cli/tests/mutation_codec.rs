use std::{fs, process::Command};

#[test]
fn mutation_and_history_codecs_preserve_sparse_intent_and_validate_nested_values() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    fs::create_dir(dir.join("src")).unwrap();
    fs::write(
        dir.join("src/main.tg"),
        r#"
#[validate((value: string) => value.length > 0, message: "Empty name", code: "name")]
export brand Name = string
export struct Profile { name: Name }
#[derive(Patch)]
export struct User { name: string, note: Option<string>, nullable: string | null, profile: Profile }
export const Tagged = Codec.derive<Mutation<User>>()
export const Plain = Codec.derive<Mutation<User>>({ format: "plain" })
export const History = Codec.derive<Changes<User>>()
"#,
    )
    .unwrap();
    let built = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(dir)
        .args(["build", "src"])
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}{}",
        String::from_utf8_lossy(&built.stdout),
        String::from_utf8_lossy(&built.stderr)
    );
    fs::write(dir.join("test.ts"), r#"
import { Tagged, Plain, History } from './.tangi/src/main';
const assert = (value: unknown, label: string) => { if (!value) throw Error(label); };
const decode = (codec: any, value: unknown): any => {
  const result = codec.decode(value);
  if (!result.ok) throw Error(JSON.stringify(result.error));
  return result.value;
};
const bad = (codec: any, value: unknown, path: (string | number)[]) => {
  const result = codec.decode(value);
  assert(!result.ok, 'accepted invalid input');
  assert(JSON.stringify(result.error.issues[0].path) === JSON.stringify(path), 'incorrect path: ' + JSON.stringify(result));
};
const has = (value: object, key: string) => Object.prototype.hasOwnProperty.call(value, key);
const clear = decode(Tagged, {note:{tag:'clear'}, nullable:{tag:'set',value:null}});
assert(has(clear, 'note') && clear.note === undefined && !has(clear, 'name') && clear.nullable === null, 'sparse tagged intent');
assert(JSON.stringify(Tagged.encode(clear)) === '{"note":{"tag":"clear"},"nullable":{"tag":"set","value":null}}', 'tagged round trip');
const plain = decode(Plain, {note:null, nullable:null});
assert(has(plain, 'note') && plain.note === undefined && plain.nullable === null && !has(plain, 'name'), 'plain null distinction');
assert(JSON.stringify(Plain.encode(plain)) === '{"note":null,"nullable":null}', 'plain round trip');
const profile = {name:'Ada'};
const nested = decode(Tagged, {profile:{tag:'set',value:profile}});
assert(nested.profile === profile, 'canonical nested reference was replaced');
assert(JSON.stringify(Tagged.encode({profile:{name:''}} as any)) === '{"profile":{"tag":"set","value":{"name":""}}}', 'encoding revalidated a brand');
bad(Tagged, {profile:{tag:'set',value:{name:''}}}, ['profile','value','name']);
bad(Tagged, {profile:{tag:'set',value:{name:9}}}, ['profile','value','name']);
bad(Tagged, {profile:{tag:'set',value:{name:'Ada',extra:1}}}, ['profile','value','extra']);
bad(Tagged, {extra:{tag:'clear'}}, ['extra']);
bad(Tagged, {name:{tag:'clear'}}, ['name']);
bad(Tagged, {note:undefined}, ['note']);
bad(Tagged, {note:{tag:'set',value:undefined}}, ['note','value']);
bad(Tagged, {note:{tag:'clear',value:'x'}}, ['note','value']);
bad(Plain, {name:null}, ['name']);
bad(Plain, {note:undefined}, ['note']);
assert(Object.keys(decode(Tagged, Object.create({note:{tag:'clear'}}))).length === 0, 'inherited intent decoded');
for (const wire of [
  {note:{tag:'added',value:'new'}},
  {note:{tag:'removed',value:'old'}},
  {note:{tag:'updated',before:'old',after:'new'}},
  {nullable:{tag:'updated',before:null,after:'new'}},
]) {
  const pair = decode(History, wire);
  assert(JSON.stringify(History.encode(pair)) === JSON.stringify(wire), 'history round trip');
}
const added = decode(History, {note:{tag:'added',value:'new'}});
assert(has(added.note, 'before') && added.note.before === undefined && added.note.after === 'new', 'history missing before');
const removed = decode(History, {note:{tag:'removed',value:'old'}});
assert(has(removed.note, 'after') && removed.note.after === undefined && removed.note.before === 'old', 'history missing after');
bad(History, {name:{tag:'removed',value:'old'}}, ['name']);
bad(History, {note:{tag:'updated',before:'old'}}, ['note','after']);
bad(History, {note:{tag:'updated',before:'old',after:4}}, ['note','after']);
bad(History, {note:{tag:'added',value:'new',before:'old'}}, ['note','before']);
"#).unwrap();
    let tested = Command::new("bun")
        .current_dir(dir)
        .arg("test.ts")
        .output()
        .unwrap();
    assert!(
        tested.status.success(),
        "{}{}",
        String::from_utf8_lossy(&tested.stdout),
        String::from_utf8_lossy(&tested.stderr)
    );
}

#[test]
fn plain_mutation_codec_rejects_ambiguous_optional_nullable_field() {
    let root = tempfile::tempdir().unwrap();
    fs::write(
        root.path().join("main.tg"),
        r#"
#[derive(Patch)]
struct User { note: Option<string | null> }
const Wire = Codec.derive<Mutation<User>>({ format: "plain" })
"#,
    )
    .unwrap();
    let checked = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root.path())
        .args(["check", "main.tg"])
        .output()
        .unwrap();
    assert!(!checked.status.success());
    let diagnostics = format!(
        "{}{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
    assert!(
        diagnostics.contains("note") && diagnostics.contains("ambiguous"),
        "{diagnostics}"
    );
}
