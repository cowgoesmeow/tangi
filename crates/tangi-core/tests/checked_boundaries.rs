#![cfg(feature = "native")]

use tangi_core::build::PackageCompiler;

#[test]
fn native_tuples_and_iterator_receivers_survive_direct_foreign_calls() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    std::fs::write(
        dir.join("sdk.ts"),
        r#"
export const rows: Array<[string, string]> = [["name", "Ada"]];
export type Feed<T> = AsyncIterator<T>;
export async function consume<T>(feed: Feed<T>): Promise<boolean> {
    return (await feed.next()).done !== true;
}
"#,
    )
    .unwrap();
    let compiler = PackageCompiler::new(dir.to_owned()).in_revision();
    let lookup = compiler.compile_file(
        &dir.join("labels.tg"),
        r#"
import { rows } from "./sdk"
export const labels: Map<string, string> = Map.fromArray(rows)
"#
        .into(),
    );
    assert!(!lookup.has_errors(), "{:?}", lookup.diagnostics);
    let consumer = compiler.compile_file(
        &dir.join("main.tg"),
        r#"
import { Feed, consume } from "./sdk"
export async fn advance(feed: Feed<string>): boolean { consume(feed) |> Promise.await }
"#
        .into(),
    );
    assert!(!consumer.has_errors(), "{:?}", consumer.diagnostics);
    std::fs::write(dir.join("main.ts"), consumer.code).unwrap();
    let output = std::process::Command::new("bun")
        .current_dir(dir)
        .args([
            "-e",
            r#"
import { advance } from './main.ts';
async function* cursor() { yield 'first'; }
const feed = cursor();
if (!await advance(feed) || await advance(feed)) throw Error('lost iterator state');
"#,
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

const ROSTER: &str = r#"
export type Team = "mobility" | "attack" | "defense"
export struct Mobile { speed: number }
export struct Flat { strength: number }
export fn createRoster(team: "mobility"): Mobile;
export fn createRoster(team: "attack" | "defense"): Flat;
export fn createRoster(team: Team) {
    match team {
        "mobility" -> Mobile { speed: 3 },
        "attack" | "defense" -> Flat { strength: 8 },
    }
}
"#;

#[test]
fn literal_calls_preserve_their_own_result_and_dynamic_calls_keep_the_union() {
    let root = tempfile::tempdir().unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let source = format!(
        "{ROSTER}\n{}",
        r#"
export fn capacity(items: Array<Flat>, count: true): number;
export fn capacity(items: Array<Flat>, count: false): Option<Flat>;
export fn capacity(items: Array<Flat>, count: boolean) {
    match count { true -> items.length, false -> Array.head(items) }
}
export fn speed(): number { createRoster("mobility").speed }
export fn strength(): number { createRoster("attack").strength }
export fn dynamic(team: Team): Mobile | Flat { createRoster(team) }
"#
    );
    let output = compiler.compile_file(&root.path().join("roster.tg"), source);
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    std::fs::write(root.path().join("roster.tg"), ROSTER).unwrap();
    let imported = compiler.compile_file(
        &root.path().join("other.tg"),
        r#"
import { createRoster as roster } from "./roster.tg"
export fn readSpeed(): number { roster("mobility").speed }
"#
        .into(),
    );
    assert!(!imported.has_errors(), "{:?}", imported.diagnostics);
    std::fs::write(root.path().join("roster.ts"), output.code).unwrap();
    std::fs::write(root.path().join("consumer.ts"), r#"
import { createRoster, dynamic, speed, strength, type Flat, type Mobile, type Team } from './roster';
import { capacity } from './roster';
const first: Flat | undefined = capacity([], false);
if (first !== undefined || capacity([], true) !== 0) throw Error('wrong empty result');
const m: Mobile = createRoster('mobility');
const f: Flat = createRoster('defense');
// @ts-expect-error a mobility roster does not have strength
const wrong: Flat = createRoster('mobility');
function general(team: Team): Mobile | Flat { return createRoster(team); }
if (speed() !== 3 || strength() !== 8 || f.strength !== 8 || m.speed !== 3 || !('speed' in dynamic('mobility')) || !('strength' in general('attack'))) throw Error('wrong dispatch');
"#).unwrap();
    let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules/typescript/bin/tsc");
    for (bin, args) in [
        (
            "node",
            vec![
                tsc.to_str().unwrap(),
                "--ignoreConfig",
                "--noEmit",
                "--strict",
                "--target",
                "es2022",
                "--module",
                "esnext",
                "--moduleResolution",
                "bundler",
                "consumer.ts",
            ],
        ),
        ("bun", vec!["consumer.ts"]),
    ] {
        let result = std::process::Command::new(bin)
            .args(args)
            .current_dir(root.path())
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
    }
}

#[test]
fn imported_contracts_check_every_overload_not_just_the_return_union() {
    let root = tempfile::tempdir().unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    std::fs::write(
        root.path().join("contracts.ts"),
        r#"
export interface Factory {
  (team: 'mobility'): { speed: number };
  (team: 'attack' | 'defense'): { strength: number };
}
"#,
    )
    .unwrap();
    let source = format!(
        "import {{ Factory }} from \"./contracts\"\n{}",
        ROSTER.replace(
            "export fn createRoster(team: Team)",
            "#[satisfies(Factory)]\nexport fn createRoster(team: Team)"
        )
    );
    let valid = compiler.compile_file(&root.path().join("roster.tg"), source.clone());
    assert!(!valid.has_errors(), "{:?}", valid.diagnostics);
    let wrong = source.replace("Mobile { speed: 3 }", "Flat { strength: 8 }");
    let invalid = compiler.compile_file(&root.path().join("roster.tg"), wrong);
    assert!(
        invalid.has_errors(),
        "accepted an invalid mobility overload"
    );
}

#[test]
fn dispatch_rejects_ambiguous_or_incomplete_contracts_and_wrong_callers() {
    let root = tempfile::tempdir().unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    for (i, source) in [
        "#[overload]\nexport const mode = true".to_owned(),
        ROSTER.replace(" | \"defense\" ->", " ->"),
        ROSTER.replace("        \"attack\" |", "        \"mobility\" |"),
        ROSTER.replace("export fn createRoster(team: \"mobility\"): Mobile;", "export fn createRoster(team: \"mobility\"): Mobile;\nexport fn createRoster(team: \"mobility\"): Flat;"),
        format!("{ROSTER}\nexport fn wrong(): Flat {{ createRoster(\"mobility\") }}"),
    ]
    .into_iter()
    .enumerate()
    {
        let output = compiler.compile_file(&root.path().join(format!("bad{i}.tg")), source);
        assert!(output.has_errors(), "accepted invalid overload case {i}");
    }
}

#[test]
fn secrets_survive_explicit_reveal_but_not_json_or_inspection() {
    let root = tempfile::tempdir().unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let output = compiler.compile_file(
        &root.path().join("token.tg"),
        r#"
#[derive(Patch)]
export struct Login { token: Secret<string> }
export fn rotate(login: Login, edit: Mutation<Login>) { login.patchWithChanges(edit) }
export fn hide(raw: string): Secret<string> { Secret.wrap(raw) }
export fn authorize(token: Secret<string>): string { Secret.reveal(token) }
"#
        .into(),
    );
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    std::fs::write(root.path().join("token.ts"), output.code).unwrap();
    std::fs::write(root.path().join("check.mjs"), r#"
import { hide, authorize, rotate } from './token.ts';
import { inspect } from 'node:util';
const token = hide('not-for-logs');
const replacement = hide('also-private');
const history = rotate({token}, {token: replacement});
if (history.changes.token.before !== token || history.changes.token.after !== replacement) throw Error('lost history');
if (/not-for-logs|also-private/.test(JSON.stringify(history))) throw Error('unwrapped history');
if (authorize(token) !== 'not-for-logs') throw Error('lost payload');
if (JSON.stringify({ nested: [token] }) !== '{"nested":["[REDACTED]"]}') throw Error('wrong JSON');
for (const view of [String(token), inspect(token), globalThis.Bun?.inspect(token) ?? inspect(token)]) {
  if (!view.includes('[REDACTED]') || view.includes('not-for-logs')) throw Error('unsafe inspection');
}
"#).unwrap();
    for bin in ["bun", "node"] {
        let result = std::process::Command::new(bin)
            .arg("check.mjs")
            .current_dir(root.path())
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{bin}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
}
