use std::{
    fs,
    path::Path,
    process::{Command, Output},
};
fn tangi(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root)
        .args(args)
        .output()
        .unwrap()
}
fn ok(output: Output) {
    assert!(
        output.status.success(),
        "{}: {}{}",
        output.status,
        String::from_utf8(output.stdout).unwrap(),
        String::from_utf8(output.stderr).unwrap()
    );
}
fn package() -> tempfile::TempDir {
    init(tempfile::tempdir().unwrap())
}

fn init(dir: tempfile::TempDir) -> tempfile::TempDir {
    fs::create_dir(dir.path().join("src")).unwrap();
    fs::write(dir.path().join("package.json"), r#"{"name":"@acme/users","version":"1.0.0","type":"module","files":["generated"],"tangi":{"emit":"js","outDir":"generated"},"exports":{".":{"types":"./generated/index.d.ts","import":"./generated/index.js"}}}"#).unwrap();
    fs::write(dir.path().join("src/index.tg"), "export fn twice(n: number): number { n * 2 }\nexport enum State { Ready { user: string }, Pair(number, boolean), Empty, }\nexport fn state(): State { Ready(user: \"Ada\") }\nexport fn load(n: number): Result<number, string> { if n > 0 { Ok(n) } else { Err(\"bad\") } }\nexport fn nickname(): Option<string> { None }\n").unwrap();
    dir
}

#[test]
fn starter_globs_include_helpers_and_exclusions_never_mutate_config() {
    for files in [
        serde_json::json!([
            "generated/**/*.js",
            "generated/**/*.js.map",
            "generated/**/*.d.ts"
        ]),
        serde_json::json!(["generated/**/*.js"]),
        serde_json::json!(["generated/**/*", "!generated/tangi-helpers.js"]),
        serde_json::json!(["generated/**/*", 42]),
        serde_json::json!(["generated/{tangi-helpers}.*"]),
        serde_json::json!(["generated/@(tangi-helpers).js", "generated/**/*.d.ts"]),
    ] {
        let dir = package();
        let path = dir.path().join("package.json");
        let mut manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let valid = files.as_array().unwrap().len() == 3;
        manifest["files"] = files;
        let before = manifest.to_string();
        fs::write(&path, &before).unwrap();
        for args in [
            vec!["config", "helpers", "--dry-run"],
            vec!["config", "helpers"],
        ] {
            let output = tangi(dir.path(), &args);
            assert_eq!(output.status.success(), valid, "{output:?}");
            if !valid || args.contains(&"--dry-run") {
                assert_eq!(fs::read_to_string(&path).unwrap(), before);
            }
        }
    }
}

#[test]
fn generated_library_helpers_pass_packed_consumer_validation() {
    let dir = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
    ok(tangi(
        dir.path(),
        &["init", "library", "--template", "library"],
    ));
    let root = dir.path().join("library");
    let config = fs::read(root.join("tangi.jsonc")).unwrap();
    ok(tangi(&root, &["config", "helpers"]));
    ok(tangi(&root, &["build"]));
    ok(tangi(&root, &["doctor", "--package"]));
    assert_eq!(fs::read(root.join("tangi.jsonc")).unwrap(), config);
}
#[test]
fn generated_helpers_are_owned_cached_and_opt_in() {
    let dir = package();
    let root = dir.path();
    let before = fs::read(root.join("package.json")).unwrap();
    ok(tangi(root, &["config", "helpers", "--dry-run"]));
    assert_eq!(before, fs::read(root.join("package.json")).unwrap());
    ok(tangi(root, &["config", "helpers"]));
    ok(tangi(root, &["build"]));
    let path = root.join("generated/tangi-helpers.js");
    let modified = fs::metadata(&path).unwrap().modified().unwrap();
    ok(tangi(root, &["build"]));
    assert_eq!(modified, fs::metadata(&path).unwrap().modified().unwrap());
    fs::write(root.join("src/index.tg"), "export const broken = missing\n").unwrap();
    assert!(!tangi(root, &["build"]).status.success());
    assert!(path.exists());
    fs::write(
        root.join("src/index.tg"),
        "export fn twice(n: number): number { n * 2 }\n",
    )
    .unwrap();
    let text = fs::read_to_string(root.join("package.json"))
        .unwrap()
        .replace("\"emitHelpers\": true", "\"emitHelpers\": false");
    fs::write(root.join("package.json"), text).unwrap();
    ok(tangi(root, &["build"]));
    assert!(!path.exists());
    assert!(!root.join("generated/tangi-helpers.d.ts").exists());
}
#[test]
fn packed_package_resolves_from_isolated_strict_consumer() {
    // Let the producer find the workspace's locked TypeScript.
    let dir = init(tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap());
    let root = dir.path();
    let path = root.join("package.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    manifest["files"] = serde_json::json!([
        "generated/**/*.js",
        "generated/**/*.js.map",
        "generated/**/*.d.ts"
    ]);
    fs::write(path, manifest.to_string()).unwrap();
    ok(tangi(root, &["config", "helpers"]));
    ok(tangi(root, &["build"]));
    ok(tangi(root, &["doctor", "--package"]));
    let packed = Command::new("npm")
        .current_dir(root)
        .args(["pack", "--ignore-scripts", "--json"])
        .output()
        .unwrap();
    assert!(packed.status.success(), "{packed:?}");
    let info: serde_json::Value = serde_json::from_slice(&packed.stdout).unwrap();
    let tarball = root.join(info[0]["filename"].as_str().unwrap());
    for name in ["tangi-helpers.js", "tangi-helpers.d.ts"] {
        assert!(
            info[0]["files"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["path"] == format!("generated/{name}"))
        );
    }
    let consumer = tempfile::tempdir().unwrap();
    let cwd = consumer.path();
    let target = cwd.join("node_modules/@acme/users");
    fs::create_dir_all(&target).unwrap();
    ok(Command::new("tar")
        .args(["-xzf"])
        .arg(tarball)
        .args(["--strip-components=1", "-C"])
        .arg(&target)
        .output()
        .unwrap());
    fs::write(cwd.join("package.json"), r#"{"type":"module"}"#).unwrap();
    write_consumer(cwd);
    let tsc = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../node_modules/typescript/bin/tsc");
    ok(Command::new("node")
        .current_dir(cwd)
        .arg(tsc)
        .args([
            "--strict",
            "--exactOptionalPropertyTypes",
            "--noUncheckedIndexedAccess",
            "--target",
            "es2022",
            "--module",
            "nodenext",
            "--outDir",
            "out",
            "consumer.ts",
        ])
        .output()
        .unwrap());
    for runtime in ["node", "bun"] {
        ok(Command::new(runtime)
            .current_dir(cwd)
            .arg("out/consumer.js")
            .output()
            .unwrap());
    }
    fs::remove_file(target.join("generated/tangi-helpers.js")).unwrap();
    fs::remove_file(target.join("generated/tangi-helpers.d.ts")).unwrap();
    ok(Command::new("node")
        .current_dir(cwd)
        .args([
            "--input-type=module",
            "-e",
            "import {twice} from '@acme/users'; if (twice(3) !== 6) throw Error('root');",
        ])
        .output()
        .unwrap());
}
#[test]
fn setup_refuses_conflicts_and_build_preserves_unowned_files() {
    let dir = package();
    let root = dir.path();
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join("package.json")).unwrap()).unwrap();
    manifest["exports"]["./helpers"] = serde_json::json!("./mine.js");
    let before = serde_json::to_string(&manifest).unwrap();
    fs::write(root.join("package.json"), &before).unwrap();
    assert!(!tangi(root, &["config", "helpers"]).status.success());
    assert_eq!(
        before,
        fs::read_to_string(root.join("package.json")).unwrap()
    );
    manifest["exports"]
        .as_object_mut()
        .unwrap()
        .remove("./helpers");
    fs::write(
        root.join("package.json"),
        serde_json::to_string(&manifest).unwrap(),
    )
    .unwrap();
    ok(tangi(root, &["config", "helpers"]));
    fs::create_dir_all(root.join("generated")).unwrap();
    fs::write(root.join("generated/tangi-helpers.js"), "mine").unwrap();
    assert!(!tangi(root, &["build"]).status.success());
    assert_eq!(
        fs::read_to_string(root.join("generated/tangi-helpers.js")).unwrap(),
        "mine"
    );
    assert!(!root.join("generated/index.js").exists());
}

#[test]
fn helper_configuration_diagnostics_and_no_write_isolation() {
    let dir = package();
    let root = dir.path();
    ok(tangi(root, &["config", "helpers"]));
    let before = fs::read(root.join("package.json")).unwrap();
    ok(tangi(root, &["check"]));
    ok(tangi(root, &["build", "--module-json", "src/index.tg"]));
    assert!(!root.join("generated").exists());
    ok(tangi(root, &["build", "--emit", "ts"]));
    assert!(!root.join("generated/tangi-helpers.js").exists());
    assert_eq!(before, fs::read(root.join("package.json")).unwrap());
    let mut manifest: serde_json::Value = serde_json::from_slice(&before).unwrap();
    manifest["tangi"]["outDir"] = serde_json::json!("elsewhere");
    fs::write(
        root.join("package.json"),
        serde_json::to_string(&manifest).unwrap(),
    )
    .unwrap();
    let output = tangi(root, &["doctor"]);
    assert!(output.status.success(), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stdout).contains("missing or stale ./helpers"));
    manifest["tangi"]["emitHelpers"] = serde_json::json!(false);
    fs::write(
        root.join("package.json"),
        serde_json::to_string(&manifest).unwrap(),
    )
    .unwrap();
    let output = tangi(root, &["doctor"]);
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("stale ./helpers export after disabling")
    );
    manifest["tangi"]["emitHelpers"] = serde_json::json!("true");
    fs::write(
        root.join("package.json"),
        serde_json::to_string(&manifest).unwrap(),
    )
    .unwrap();
    assert!(!tangi(root, &["build"]).status.success());
}

#[test]
fn setup_preserves_conditions_and_refuses_legacy_export_shapes() {
    let dir = package();
    let root = dir.path();
    let before = fs::read_to_string(root.join("package.json"))
        .unwrap()
        .replace(
            "\"types\":\"./generated/index.d.ts\"",
            "\"tangi\":\"./src/index.tg\",\"types\":\"./generated/index.d.ts\"",
        );
    fs::write(root.join("package.json"), &before).unwrap();
    ok(tangi(root, &["config", "helpers"]));
    let after = fs::read_to_string(root.join("package.json")).unwrap();
    assert!(
        after.find("\"tangi\": \"./src").unwrap()
            < after.find("\"types\": \"./generated/index").unwrap()
    );
    for exports in [
        serde_json::Value::Null,
        serde_json::json!("./index.js"),
        serde_json::json!({"import":"./index.js"}),
    ] {
        let mut manifest: serde_json::Value = serde_json::from_str(&before).unwrap();
        if exports.is_null() {
            manifest.as_object_mut().unwrap().remove("exports");
        } else {
            manifest["exports"] = exports;
        }
        let text = serde_json::to_string(&manifest).unwrap();
        fs::write(root.join("package.json"), &text).unwrap();
        assert!(!tangi(root, &["config", "helpers"]).status.success());
        assert_eq!(text, fs::read_to_string(root.join("package.json")).unwrap());
    }
}

#[test]
fn source_named_like_helper_is_rejected_without_replacing_previous_output() {
    let dir = package();
    let root = dir.path();
    ok(tangi(root, &["config", "helpers"]));
    ok(tangi(root, &["build"]));
    let old = fs::read(root.join("generated/tangi-helpers.js")).unwrap();
    fs::write(
        root.join("src/tangi-helpers.tg"),
        "export const collision = 1\n",
    )
    .unwrap();
    let output = tangi(root, &["build"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("helper output collision"));
    assert_eq!(
        old,
        fs::read(root.join("generated/tangi-helpers.js")).unwrap()
    );
}

#[test]
fn setup_rejects_overlapping_export_patterns_including_blocked_targets() {
    for (pattern, target) in [
        ("./*", serde_json::json!("./lib/*.js")),
        ("./help*", serde_json::Value::Null),
        ("./*ers", serde_json::json!({"import":"./lib/*.js"})),
    ] {
        let dir = package();
        let path = dir.path().join("package.json");
        let mut manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        manifest["exports"][pattern] = target;
        let before = serde_json::to_string(&manifest).unwrap();
        fs::write(&path, &before).unwrap();
        for args in [
            vec!["config", "helpers", "--dry-run"],
            vec!["config", "helpers"],
        ] {
            let output = tangi(dir.path(), &args);
            assert!(!output.status.success());
            assert!(String::from_utf8_lossy(&output.stderr).contains("already covers ./helpers"));
            assert_eq!(before, fs::read_to_string(&path).unwrap());
        }
    }
    let dir = package();
    ok(tangi(dir.path(), &["config", "helpers"]));
    let path = dir.path().join("package.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    manifest["exports"]["./*"] = serde_json::Value::Null;
    fs::write(&path, serde_json::to_string(&manifest).unwrap()).unwrap();
    ok(tangi(dir.path(), &["config", "helpers"]));
}

#[test]
fn setup_rejects_url_sensitive_output_paths_without_writing() {
    for output_dir in ["dist#esm", "dist?esm", "dist%23esm"] {
        let dir = package();
        let path = dir.path().join("package.json");
        let mut manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        manifest["tangi"]["outDir"] = serde_json::json!(output_dir);
        let before = serde_json::to_string(&manifest).unwrap();
        fs::write(&path, &before).unwrap();
        let output = tangi(dir.path(), &["config", "helpers"]);
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("URL-sensitive"));
        assert_eq!(before, fs::read_to_string(&path).unwrap());
    }
}

#[test]
fn partial_build_cannot_replace_source_owned_helpers_from_another_scope() {
    for source_dir in ["src", "other"] {
        let dir = package();
        let root = dir.path();
        fs::create_dir_all(root.join(source_dir)).unwrap();
        let source = format!("{source_dir}/tangi-helpers.tg");
        fs::write(root.join(&source), "export const original = 7\n").unwrap();
        ok(tangi(root, &["build", &source]));
        let paths = [
            "tangi-helpers.js",
            "tangi-helpers.d.ts",
            "tangi-helpers.js.map",
            ".tangi-manifest.json",
        ];
        let before: Vec<_> = paths
            .iter()
            .map(|name| fs::read(root.join("generated").join(name)).unwrap())
            .collect();
        ok(tangi(root, &["config", "helpers"]));
        let output = tangi(root, &["build", "src/index.tg"]);
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("helper output collision"));
        for (name, bytes) in paths.iter().zip(before) {
            assert_eq!(bytes, fs::read(root.join("generated").join(name)).unwrap());
        }
        assert!(!root.join("generated/index.js").exists());
    }
}

#[test]
fn full_build_reclaims_obsolete_source_outputs_after_renaming() {
    let dir = package();
    let root = dir.path();
    fs::write(
        root.join("src/tangi-helpers.tg"),
        "export const original = 7\n",
    )
    .unwrap();
    ok(tangi(root, &["build"]));
    fs::rename(root.join("src/tangi-helpers.tg"), root.join("src/util.tg")).unwrap();
    ok(tangi(root, &["config", "helpers"]));
    ok(tangi(root, &["build"]));
    assert!(root.join("generated/tangi-helpers.js").exists());
    assert!(root.join("generated/tangi-helpers.d.ts").exists());
    assert!(!root.join("generated/tangi-helpers.js.map").exists());
    ok(Command::new("node")
        .current_dir(root)
        .args(["--input-type=module", "-e", "import {original} from './generated/util.js'; import {unwrapOr} from './generated/tangi-helpers.js'; if (unwrapOr(undefined, original) !== 7) throw Error('reclaimed outputs');"])
        .output()
        .unwrap());
    ok(tangi(root, &["build"]));
}

fn write_consumer(cwd: &Path) {
    fs::write(cwd.join("consumer.ts"), r#"
import { twice, state as getState, load, nickname, type State as GeneratedState } from '@acme/users';
import * as root from '@acme/users';
import { isOk, isErr, matchResult, isSome, isNone, matchOption, unwrapOr, toNullable, isTag, matchTag, assertNever, type Variant } from '@acme/users/helpers';
const result: {ok:true,value:number}|{ok:false,error:string} = Math.random() ? {ok:true,value:twice(2)} : {ok:false,error:'bad'};
const label: string = matchResult(result, {Ok: n => n.toFixed(), Err: e => e.toUpperCase()});
if (isOk(result)) result.value.toFixed();
if (isErr(result)) result.error.toUpperCase();
type State = {__tag:'Ready', user:string}|{__tag:'Pair',_0:number,_1:boolean}|{__tag:'Empty'};
const state: State = JSON.parse('{"__tag":"Ready","user":"Ada"}');
const text: string = matchTag(state, {Ready: r => r.user, Pair: p => String(p._0), Empty: () => ''});
if (isTag(state,'Ready')) state.user.toUpperCase();
const uncertainTag: State['__tag'] = JSON.parse('"Pair"');
if (!isTag(state, uncertainTag)) {
  // Both comparisons can be false at runtime: the value must remain a State.
  const stillState: State = state;
  const tag: string = stillState.__tag;
  // @ts-expect-error a union-valued tag must not exclude every variant
  const impossible: never = state;
  if (!tag) throw Error('union-valued tag');
}
if (!isTag(state, 'Ready')) {
  // @ts-expect-error a literal tag still narrows its false branch
  state.user;
}
const generated: string = matchResult(load(2), {Ok: n => n.toFixed(), Err: e => e.toUpperCase()});
function fromExternal(value: unknown): undefined | 'present' {
  if (isNone(value)) {
    const absent: undefined = value;
    // @ts-expect-error absence is reachable even when the input is unknown
    const impossible: never = value;
    return absent;
  }
  return 'present';
}
function presentExternal(value: unknown): {} | null | 'absent' {
  if (isSome(value)) {
    const present: {} | null = value;
    // @ts-expect-error a present unknown cannot be undefined
    const absent: undefined = value;
    return present;
  }
  return 'absent';
}
if (fromExternal(null) !== 'present' || fromExternal(undefined) !== undefined || fromExternal(0) !== 'present'
    || presentExternal(null) !== null || presentExternal(undefined) !== 'absent') {
  throw Error('unknown Option narrowing');
}
function optionalText(value: string | null | undefined): number {
  if (isNone(value)) {
    const absent: undefined = value;
    return -1;
  }
  const present: string | null = value;
  // @ts-expect-error null remains a present payload
  const text: string = value;
  return present === null ? 0 : present.length;
}
if (optionalText('ok') !== 2 || optionalText(null) !== 0 || optionalText(undefined) !== -1) throw Error('nullable narrowing');
const nullablePayload: string | null | undefined = JSON.parse('null');
const keptNull: string | null | number = unwrapOr(nullablePayload, 3);
// @ts-expect-error fallback does not remove a present null
const lostNull: string | number = unwrapOr(nullablePayload, 3);
const matchedNull: string | null = matchOption(nullablePayload, {
  Some: value => {
    const present: string | null = value;
    // @ts-expect-error Some payload cannot be undefined
    const absent: undefined = value;
    return present;
  },
  None: () => 'missing',
});
const normalizedUnknown: {} | null = toNullable(JSON.parse('null') as unknown);
if (keptNull !== null || matchedNull !== null || normalizedUnknown !== null) throw Error('null payload lost');
const nick: string = unwrapOr(nickname(), 'fallback');
const nullableNick: string | null = toNullable(nickname());
if (nullableNick !== null) throw Error('generated None must become null');
// @ts-expect-error a raw Option may still include undefined
const rawNick: string | null = nickname();
// @ts-expect-error converting absence must preserve the payload type
const wrongNick: number | null = toNullable(nickname());
const values = [false, 0, '', NaN, { name: 'Ada' }, null, undefined] as const;
const normalized = values.map(toNullable);
for (const [i, value] of values.entries()) {
  if (!Object.is(normalized[i], value === undefined ? null : value)) throw Error('nullable payload');
}
const generatedTag: string = matchTag(getState(), {Ready: r => r.user, Pair: p => String(p._0), Empty: () => ''});
if (generated !== '2' || nick !== 'fallback' || generatedTag !== 'Ada') throw Error('generated ABI');
const ready: Variant<GeneratedState, 'Ready'> = { __tag: 'Ready', user: 'Ada' };
const generatedInput: GeneratedState = ready;
const generatedOutput: State = getState();
function describe(value: GeneratedState): string {
  if (isTag(value, 'Ready')) return value.user;
  switch (value.__tag) {
    case 'Pair': return String(value._0);
    case 'Empty': return '';
    default: return assertNever(value);
  }
}
if (describe(generatedInput) !== 'Ada' || describe(generatedOutput) !== 'Ada') throw Error('variant ABI');
let exhaustiveError = false;
try {
  // @ts-expect-error a real unhandled variant is not never
  assertNever(ready);
} catch (error) {
  exhaustiveError = error instanceof Error && error.message.startsWith('Unexpected Tangi variant:');
}
if (!exhaustiveError) throw Error('exhaustive runtime guard');
if (false) {
  // @ts-expect-error Variant only accepts real generated tags
  const badTag: Variant<GeneratedState, 'Other'> = ready;
  // @ts-expect-error selected variants retain their payload type
  const badPayload: Variant<GeneratedState, 'Ready'> = { __tag: 'Ready', user: 42 };
  // @ts-expect-error an incomplete switch must not accept the remaining union
  assertNever(getState());
}
if (false) {
  // @ts-expect-error a real generated union requires all handlers
  matchTag(getState(), {Ready: r => r.user});
  // @ts-expect-error named variants do not expose positional payloads
  matchTag(getState(), {Ready: r => r._0, Pair: p => p._0, Empty: () => 0});
  // @ts-expect-error generated Result error is a string
  matchResult(load(2), {Ok: n => n, Err: e => e.missing});
}
// @ts-expect-error exhaustive handlers required
matchTag(state, {Ready: r => r.user});
// @ts-expect-error named variant has no positional field
matchTag(state, {Ready: r => r._0, Pair: p => p._0, Empty: () => 0});
for (const value of [false, 0, '', NaN, null]) {
  if (!isSome(value) || isNone(value) || !Object.is(unwrapOr(value, 'fallback'), value)) throw Error('present payload');
  if (!Object.is(matchOption(value, {Some: present => present, None: () => { throw Error('unselected'); }}), value)) throw Error('Some payload');
}
if (!isNone(undefined) || isSome(undefined) || unwrapOr(undefined, 3) !== 3) throw Error('absence');
if (matchOption(undefined, {Some: () => { throw Error('unselected'); }, None: () => 3}) !== 3) throw Error('None handler');
if (matchOption(0, {Some: n => n + 1, None: () => { throw Error('unselected'); }}) !== 1) throw Error('option');
if (matchResult({ok:true,value:2}, {Ok:n=>n, Err:()=>{throw Error('unselected');}}) !== 2) throw Error('result');
if ('toNullable' in root || 'matchTag' in root || 'assertNever' in root || 'isTag' in root) throw Error('root polluted');
if (text !== 'Ada' || !label) throw Error('consumer');
"#).unwrap();
}

#[test]
fn generated_helpers_preserve_public_unions_and_exact_optional_records() {
    let dir = init(tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap());
    let root = dir.path();
    fs::write(
        root.join("src/index.tg"),
        r#"
export enum Reply<T> { Ready(T), Missing, }
export type Patch = Partial<{ label: string }>
export fn echo(reply: Reply<string>): Reply<string> { reply }
export fn patch(value: Patch): Patch { value }
export fn ready<T>(value: T): Reply<T> { Ready(value) }
"#,
    )
    .unwrap();
    ok(tangi(root, &["config", "helpers"]));
    ok(tangi(root, &["build"]));
    fs::write(root.join("consumer.ts"), r#"
import { echo, patch, ready, type Reply, type Patch } from '@acme/users';
import { isTag, assertNever, type Variant } from '@acme/users/helpers';
const input: Reply<string> = { __tag: 'Ready', value: '' };
const output: Reply<string> = echo(input);
if (output !== input) throw Error('union identity changed');
const selected: Variant<Reply<string>, 'Ready'> = input;
if (selected.value !== '') throw Error('empty payload lost');
function describe(reply: Reply<string>): string {
  if (isTag(reply, 'Ready')) return reply.value;
  switch (reply.__tag) {
    case 'Missing': return 'missing';
    default: return assertNever(reply);
  }
}
if (describe(output) !== '' || describe({ __tag: 'Missing' }) !== 'missing' || describe(ready('ok')) !== 'ok') throw Error('variant lost');
const omitted: Patch = {};
const present: { label?: string } = patch({ label: '' });
if (Object.hasOwn(patch(omitted), 'label') || present.label !== '') throw Error('optional property lost');
if (false) {
  // @ts-expect-error omission does not permit an explicit undefined write
  const invalidPatch: Patch = { label: undefined };
  // @ts-expect-error payloads retain their generated type
  echo({ __tag: 'Ready', value: 42 });
  // @ts-expect-error tags are restricted to generated variants
  const invalidReply: Reply<string> = { __tag: 'Other' };
}
"#).unwrap();
    let tsc = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../node_modules/typescript/bin/tsc");
    ok(Command::new("node")
        .current_dir(root)
        .arg(tsc)
        .args([
            "--strict",
            "--exactOptionalPropertyTypes",
            "--noUncheckedIndexedAccess",
            "--target",
            "es2022",
            "--module",
            "nodenext",
            "--rootDir",
            ".",
            "--outDir",
            "out",
            "consumer.ts",
        ])
        .output()
        .unwrap());
    fs::remove_dir_all(root.join("src")).unwrap();
    for runtime in ["node", "bun"] {
        ok(Command::new(runtime)
            .current_dir(root)
            .arg("out/consumer.js")
            .output()
            .unwrap());
    }
}
