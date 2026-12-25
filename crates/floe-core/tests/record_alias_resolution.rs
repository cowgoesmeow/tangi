#![cfg(feature = "native")]
use floe_core::build::PackageCompiler;
use std::{fs, process::Command};

#[test]
fn aliases_imports_and_reexports_preserve_defaults_keys_and_types() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let types = "export type Base = { required: Settable<string>, optional: Settable<string> = Unchanged }\nexport type Update<T> = { ...Base, payload: T, count: number = 7 }\nexport typealias Alias<T> = Update<T>";
    fs::write(root.join("types.fl"), types).unwrap();
    let middle = "import { Alias as Imported } from \"./types\"\nexport typealias Middle<T> = Imported<T>";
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
    for (name, text) in [("types", types), ("middle", middle), ("barrel", barrel), ("main", source)] {
        let result = compiler.compile_file(&root.join(format!("{name}.fl")), text.into());
        assert!(!result.has_errors(), "{name}: {:?}", result.diagnostics);
        fs::write(root.join(format!("{name}.ts")), result.code).unwrap();
    }
    let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../node_modules/typescript/bin/tsc");
    let checked = Command::new("bun").arg(tsc).args(["--strict", "--noEmit", "--skipLibCheck", "--target", "ES2022", "--module", "ESNext", "--moduleResolution", "bundler"]).arg(root.join("main.ts")).output().unwrap();
    assert!(checked.status.success(), "{}{}", String::from_utf8_lossy(&checked.stdout), String::from_utf8_lossy(&checked.stderr));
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
    let ran = Command::new("bun").arg(root.join("driver.ts")).output().unwrap();
    assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stderr));
    let bad = compiler.check_file(&root.join("bad.fl"), "import { Alias as Renamed } from \"./types\"\ntypealias Fixed = Renamed<number>\nlet bad = Fixed { required: Unchanged, payload: \"wrong\" }");
    assert!(bad.iter().any(|d| d.message.contains("number") && d.message.contains("string")), "{bad:?}");
}

#[test]
fn constructor_alias_cycles_remain_diagnostic() {
    let dir = tempfile::tempdir().unwrap();
    for source in ["typealias A = B\ntypealias B = A\nlet bad = A {}", "typealias A<T> = B<T>\ntypealias B<T> = A<T>\nlet bad = A {}"] {
        let diagnostics = PackageCompiler::new(dir.path().to_owned()).in_revision().check_file(&dir.path().join("cycle.fl"), source);
        assert!(diagnostics.iter().any(|d| d.message.contains("recursive type alias")), "{diagnostics:?}");
    }
}
