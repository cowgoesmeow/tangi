#![cfg(feature = "native")]

use tangi_core::build::PackageCompiler;

#[test]
fn native_catalogs_preserve_literals_and_plain_object_evidence() {
    let source = r#"
struct PathDefinition { name: string, path: string }
#[satisfies(ReadonlyArray<PathDefinition>)]
export const paths = readonly [
    { name: "home", path: "/" },
    { name: "settings", path: "/settings" },
]
export type CatalogStation = Type.Element<typeof paths>
export fn stationAt(index: number): Option<CatalogStation> {
    const candidates: ReadonlyArray<CatalogStation> = paths
    candidates[index]
}
export fn keys(): ["name", "path"] { Type.keys<PathDefinition>() }
export fn plain(value: unknown): boolean { Object.isPlainObject(value) }
export fn array(value: unknown): boolean { Array.isArray(value) }
export fn arrayEvidence(value: unknown): boolean { value is Array<unknown> }
export fn own(value: unknown, key: string): boolean { Object.hasOwn(value, key) }
export fn get(value: unknown, key: string): unknown { Reflect.get(value, key) }
export fn ownKeys(value: unknown) { Reflect.ownKeys(value) }
export fn empty(): {} { {} }
export fn map(): Map<string, number> { Map.empty<string, number>() }
export fn set(): Set<string> { Set.empty<string>() }
export fn sliced(input: Array<number>, start: number, end: number): Array<number> {
    const sorted = Array.sort(input)
    sorted.slice(start, end)
}
export fn copies(input: ReadonlyArray<number>): Array<Array<number>> {
    [input.slice(), input.slice(-2), input.slice(-2, -1)]
}
export fn sparseCopy(input: Array<number>): Array<number> { input.slice() }
export fn slicedText(): string {
    const text = "abcd"
    text.slice(-3, -1)
}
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
import { paths, stationAt, keys, plain, array, arrayEvidence, own, get, ownKeys, empty, map, set, sliced, copies, sparseCopy, slicedText } from './producer.ts';
const home: 'home' = paths[0].name;
const ordered: ['name', 'path'] = keys();
if (home !== 'home' || ordered.join(',') !== 'name,path') throw Error('catalog drift');
class Instance {}
for (const value of [{}, Object.create(null)]) if (!plain(value)) throw Error('plain object rejected');
for (const value of [null, undefined, [], new Instance(), new Date(), 'text', 1]) if (plain(value)) throw Error('non-plain object accepted');
// R1 control: ordinary JS sparse arrays remain arrays; only codecs reject holes.
if (!array(new Array(2)) || array({0: 'x', length: 1})) throw Error('array evidence');
if (Object.keys(empty()).length || !(map() instanceof Map) || !(set() instanceof Set)) throw Error('native data');
if (!arrayEvidence(new Array(2)) || arrayEvidence({})) throw Error('runtime array identity');
const inherited = Object.create({ inherited: 7 });
inherited.own = 3;
const symbol = Symbol('symbol');
inherited[symbol] = 9;
if (own(inherited, 'inherited') || !own(inherited, 'own') || get(inherited, 'inherited') !== 7) throw Error('property semantics');
if (!ownKeys(inherited).includes(symbol) || ownKeys(inherited).includes('inherited')) throw Error('own key semantics');
if (JSON.stringify(sliced([4,1,3,2], -3, -1)) !== '[2,3]') throw Error('sorted slice bounds');
const original = Object.freeze([1,2,3]);
const copied = copies(original);
if (JSON.stringify(copied) !== '[[1,2,3],[2,3],[2]]' || copied[0] === original) throw Error('readonly slice copies');
copied[0].push(4);
const sparse = new Array(3);
sparse[1] = 7;
const sparseResult = sparseCopy(sparse);
if (sparseResult.length !== 3 || Object.hasOwn(sparseResult, 0) || !Object.hasOwn(sparseResult, 1)) throw Error('slice must preserve holes');
if (slicedText() !== 'bc') throw Error('string slice bounds');
if (stationAt(1) !== paths[1] || stationAt(2) !== undefined) throw Error('named readonly tuple view lost identity or absence');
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
fn reflected_imports_capture_private_producer_values_without_consumer_name_capture() {
    let root = tempfile::tempdir().unwrap();
    let producer_source = r#"
const catalog = readonly [
    { key: "home", label: "Home" },
    { key: "settings", label: "Settings" },
]
type Entry = Type.Element<typeof catalog>
const projectedCatalogKeys = catalog.map((entry) => entry.key)
export type Key = Entry["key"]
export type MappedKey = Type.Element<typeof projectedCatalogKeys>
"#;
    let producer_path = root.path().join("producer.tg");
    std::fs::write(&producer_path, producer_source).unwrap();
    let producer = PackageCompiler::new(root.path().to_owned())
        .in_revision()
        .compile_file(&producer_path, producer_source.into());
    assert!(!producer.has_errors(), "{:?}", producer.diagnostics);
    std::fs::write(
        root.path().join("bridge.tg"),
        "export { Key as RenamedKey, MappedKey } from \"./producer.tg\"\n",
    )
    .unwrap();
    let source = r#"
import { RenamedKey, MappedKey } from "./bridge.tg"
const catalog = readonly [{ key: "consumer-only" }]
const projectedCatalogKeys = readonly ["consumer-only"]
export fn key(value: RenamedKey): "home" | "settings" { value }
export fn mapped(value: MappedKey): "home" | "settings" { value }
"#;
    let path = root.path().join("consumer.tg");
    std::fs::write(&path, source).unwrap();
    let output = PackageCompiler::new(root.path().to_owned())
        .in_revision()
        .compile_file(&path, source.into());
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    let invalid = "import { RenamedKey } from \"./bridge.tg\"\nexport fn invalid(): RenamedKey { \"consumer-only\" }\n";
    let invalid_path = root.path().join("invalid.tg");
    std::fs::write(&invalid_path, invalid).unwrap();
    let output = PackageCompiler::new(root.path().to_owned())
        .in_revision()
        .compile_file(&invalid_path, invalid.into());
    assert!(output.has_errors(), "accepted a consumer-only catalog key");
}
