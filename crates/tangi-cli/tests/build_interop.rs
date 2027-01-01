//! Real CLI -> strict official TypeScript -> Node. Run `bun install --frozen-lockfile`
//! once before testing. The temporary project never invokes a package manager.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

#[path = "build_interop/abi.rs"]
mod abi;
#[path = "build_interop/consumer.rs"]
mod consumer;
#[path = "build_interop/correctness.rs"]
mod correctness;
#[path = "build_interop/effects.rs"]
mod effects;
#[path = "build_interop/foreign.rs"]
mod foreign;
#[path = "build_interop/inference.rs"]
mod inference;
#[path = "build_interop/overloads.rs"]
mod overloads;
#[path = "build_interop/oxc.rs"]
mod oxc;
#[path = "build_interop/returns.rs"]
mod returns;
#[path = "build_interop/scoped_consumers.rs"]
mod scoped_consumers;
#[path = "build_interop/semantics.rs"]
mod semantics;
#[path = "build_interop/values.rs"]
mod values;

fn modules() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../node_modules")
}

fn build(root: &Path) -> Output {
    build_file(root, "main.tg")
}

fn build_file(root: &Path, file: &str) -> Output {
    let bin = modules().join(".bin");
    let path = std::env::var_os("PATH").expect("PATH");
    let paths = std::iter::once(bin).chain(std::env::split_paths(&path));
    Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root)
        .env("PATH", std::env::join_paths(paths).expect("tool path"))
        .args(["build", file, "--out-dir", "."])
        .output()
        .expect("run tangi build")
}

fn success(output: Output) -> String {
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).expect("UTF-8 stdout")
}

fn mixed_project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("temporary project");
    let root = dir.path();
    let package = root.join("node_modules/dequal");
    fs::create_dir_all(package.join("dist")).expect("create package directory");
    for file in [
        "package.json",
        "index.d.ts",
        "dist/index.js",
        "dist/index.mjs",
    ] {
        fs::copy(modules().join("dequal").join(file), package.join(file))
            .expect("install locked dequal with bun install --frozen-lockfile before testing");
    }
    fs::write(
        root.join("package.json"),
        r#"{"type":"commonjs","dependencies":{"dequal":"2.0.3"}}"#,
    )
    .expect("write manifest");
    fs::write(
        root.join("counter.ts"),
        "export const calls: number[] = [];\n\
         export function record(n: number): number { calls.push(n); return n + 1; }\n",
    )
    .expect("write local dependency");
    dir
}

const IMPORTS: &str = "import { record } from \"./counter\"\n\
                       import { dequal } from \"dequal\"\n";

#[test]
fn mixed_imports_preserve_values_and_evaluation_order() {
    let dir = mixed_project();
    let root = dir.path();
    let source = format!(
        "{IMPORTS}export fn same(a: number, b: number): boolean {{\n    dequal(record(a), record(b))\n}}\n"
    );
    fs::write(root.join("main.tg"), source).expect("write Tangi source");
    compile(root, "main.tg");
    let stdout = run_checked(
        root,
        "import { same } from './main';\n\
         import { calls } from './counter';\n\
         const results: boolean[] = [same(3, 5), same(7, 7)];\n\
         console.log(JSON.stringify([results, calls]));\n",
    );
    assert_eq!(stdout.trim(), "[[false,true],[3,5,7,7]]");
}

fn compile(root: &Path, file: &str) {
    success(build_file(root, file));
    let emitted = fs::read_to_string(root.join(file).with_extension("ts")).expect("emitted body");
    assert!(!emitted.contains("@ts-nocheck"), "{emitted}");
}

fn typecheck(root: &Path, entry: &str) -> Output {
    Command::new("node")
        .current_dir(root)
        .arg(modules().join("typescript/bin/tsc"))
        .args([
            "--strict",
            "--noEmitOnError",
            "--target",
            "es2022",
            "--module",
            "node16",
            "--outDir",
            "dist",
            entry,
        ])
        .output()
        .expect("run official TypeScript")
}

fn run_checked(root: &Path, driver: &str) -> String {
    fs::write(root.join("driver.ts"), driver).expect("write runtime driver");
    success(typecheck(root, "driver.ts"));
    success(
        Command::new("node")
            .current_dir(root)
            .arg("dist/driver.js")
            .output()
            .expect("execute checked program"),
    )
}

#[test]
fn imported_factory_uses_the_producers_payload_type() {
    let dir = mixed_project();
    let root = dir.path();
    fs::write(
        root.join("events.tg"),
        "export struct Payload { value: number }\nexport enum Event { Received(Payload) }\nexport impl Event { fn label(self): string { \"received\" } }",
    )
    .unwrap();
    fs::write(root.join("index.tg"), r#"export { Event } from "./events""#).unwrap();
    fs::write(
        root.join("config.tg"),
        r#"import { Event } from "./events"
fn describe<T>(value: T): string { "event" }
struct Base { label: string = describe(Event.Received) }
export struct Config { ...Base }"#,
    )
    .unwrap();
    fs::write(
        root.join("main.tg"),
        r#"import { Event } from "./index"
import { Config } from "./config"
export fn label(): string { Config {}.label }
export fn eventLabel(event: Event): string { event.label() }
export fn makeEvent() {
    const make = Event.Received
    make
}"#,
    )
    .unwrap();
    compile(root, "events.tg");
    compile(root, "index.tg");
    compile(root, "config.tg");
    compile(root, "main.tg");
    let output = run_checked(
        root,
        r#"import { makeEvent, eventLabel } from './main';
if (eventLabel(makeEvent()({ value: 42 })) !== 'received') throw Error('lost enum method');
import { label } from './main';
if (label() !== 'event') throw Error('exported default lost its factory');
console.log(makeEvent()({ value: 42 }).value.value);
if (false) {
// @ts-expect-error a factory cannot lose its payload contract
makeEvent()({value: 'wrong'});
}"#,
    );
    assert_eq!(output.trim(), "42");
}
#[test]
fn checker_distinguishes_local_number_from_package_boolean() {
    let dir = mixed_project();
    let root = dir.path();
    let source =
        format!("{IMPORTS}export fn wrong(): boolean {{\n    record(1) == dequal(1, 2)\n}}\n");
    fs::write(root.join("main.tg"), source).expect("write Tangi source");
    let output = build(root);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(stderr.contains("E008"), "{stderr}");
    assert!(
        stderr.contains("cannot compare `number` with `boolean`"),
        "{stderr}"
    );
    assert!(!root.join("main.ts").exists());
    assert!(!root.join("main.d.tg.ts").exists());
}

// 01d: these characterize defects, not supported semantics. A changed signature
// (including a fix) requires replacing the corresponding known failure.
fn fixture(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("temporary project");
    let root = dir.path();
    fs::write(root.join("package.json"), r#"{"type":"commonjs"}"#).expect("manifest");
    for (name, source) in files {
        let path = root.join(name);
        fs::create_dir_all(path.parent().expect("parent")).expect("fixture directory");
        fs::write(path, source).expect("fixture file");
    }
    dir
}

fn module_request(project: &Path, file: &str, flags: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(project)
        .args(["build", "--module-json", file])
        .args(flags)
        .output()
        .unwrap()
}

#[test]
fn portable_library_retains_es_checks_on_each_bundler_host() {
    let project = fixture(&[
        ("tangi.jsonc", r#"{"runtime":"es"}"#),
        ("index.tg", "export const x = 1\n"),
        ("host.tg", "export fn title(): string { document.title }\n"),
    ]);
    for platform in ["client", "ssr", "bun"] {
        let flags = ["--platform", platform];
        success(module_request(project.path(), "index.tg", &flags));
        let bad = module_request(project.path(), "host.tg", &flags);
        assert!(!bad.status.success() && String::from_utf8_lossy(&bad.stderr).contains("document"));
    }
}

#[test]
fn bundler_disambiguates_targets_without_bypassing_other_checks() {
    let project = fixture(&[
        (
            "tangi.jsonc",
            r#"{"environments":{"web":"browser","server":"es","edge":"worker"}}"#,
        ),
        ("shared.tg", "export const x = 1\n"),
        ("only.web.tg", "export const x = 1\n"),
        (
            "unsafe.tg",
            "export fn title(): string { document.title }\n",
        ),
    ]);
    let request = |file, flags: &[&str]| module_request(project.path(), file, flags);
    let ambiguous = request("shared.tg", &["--platform", "ssr"]);
    assert!(!ambiguous.status.success());
    assert!(String::from_utf8_lossy(&ambiguous.stderr).contains("ambiguous runtime"));
    let selected = success(request(
        "shared.tg",
        &["--platform", "ssr", "--environment", "server"],
    ));
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&selected).unwrap()["environment"],
        "server"
    );
    for (file, flags) in [
        ("only.web.tg", &["--platform", "ssr"][..]),
        (
            "shared.tg",
            &["--platform", "client", "--environment", "server"],
        ),
        ("unsafe.tg", &["--platform", "client"]),
    ] {
        let output = request(file, flags);
        assert!(
            !output.status.success() && output.stdout.is_empty(),
            "{output:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn client_and_ssr_resolve_the_same_specifier_to_different_files() {
    let project = fixture(&[
        (
            "tangi.jsonc",
            r#"{"environments":{"web":"browser","server":"es"}}"#,
        ),
        ("shared.tg", "import \"linked\"\nexport const x = 1\n"),
        (
            "linked/package.json",
            r#"{"exports":{".":{"browser":"./browser.ts","default":"./server.ts"}}}"#,
        ),
        ("linked/browser.ts", "export const side = 'browser';"),
        ("linked/server.ts", "export const side = 'server';"),
    ]);
    let root = project.path();
    fs::create_dir(root.join("node_modules")).unwrap();
    std::os::unix::fs::symlink(root.join("linked"), root.join("node_modules/linked")).unwrap();
    for (platform, expected) in [("client", "browser.ts"), ("ssr", "server.ts")] {
        let output = success(module_request(root, "shared.tg", &["--platform", platform]));
        let result: serde_json::Value = serde_json::from_str(&output).unwrap();
        assert_eq!(
            result["resolutions"]["linked"],
            root.join("linked").join(expected).to_str().unwrap()
        );
    }
}

#[test]
fn bundler_reports_opaque_edges_without_corrupting_module_json() {
    let project = fixture(&[
        ("tangi.jsonc", r#"{"runtime":"browser"}"#),
        ("main.tg", "import \"./bridge.ts\"\nexport const x = 1\n"),
        ("bridge.ts", "const path = './plugin.js'; import(path);"),
    ]);
    let result = module_request(project.path(), "main.tg", &["--platform", "client"]);
    assert!(
        String::from_utf8_lossy(&result.stderr).contains("computed dynamic"),
        "{result:?}"
    );
    let module: serde_json::Value = serde_json::from_str(&success(result)).unwrap();
    assert!(module["code"].as_str().unwrap().contains("./bridge.ts"));
}

#[test]
fn bundler_checks_against_hoisted_package_signatures() {
    let project = mixed_project();
    let app = project.path().join("app");
    fs::create_dir(&app).unwrap();
    fs::write(app.join("package.json"), "{}").unwrap();
    let request = |ty: &str| {
        fs::write(
            app.join("main.tg"),
            format!(
                "import {{ dequal }} from \"dequal\"\nexport fn same(): {ty} {{ dequal(1, 1) }}\n"
            ),
        )
        .unwrap();
        Command::new(env!("CARGO_BIN_EXE_tangi"))
            .current_dir(&app)
            .args(["build", "--module-json", "main.tg"])
            .output()
            .unwrap()
    };
    success(request("boolean"));
    let bad = request("number");
    assert!(!bad.status.success() && bad.stdout.is_empty());
}

#[test]
fn bundler_runtime_resolves_only_the_alias_import_not_matching_data() {
    let project = fixture(&[
        (
            "tsconfig.json",
            r##"{"compilerOptions":{"paths":{"#math":["./src/math.tg"]}}}"##,
        ),
        (
            "src/math.tg",
            "export fn inc(n: number): number { n + 1 }\n",
        ),
        (
            "main.tg",
            r##"import { inc } from "#math"
export fn label(): string { "#math" }
export fn answer(): number { inc(41) }
"##,
        ),
    ]);
    let root = project.path();
    let target = root.join("src/math.tg");
    for link in [false, true] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_tangi"));
        command
            .current_dir(root)
            .args(["build", "--module-json", "main.tg"]);
        if link {
            command.arg("--resolve-imports");
        }
        let module: serde_json::Value =
            serde_json::from_str(&success(command.output().unwrap())).unwrap();
        let code = module["code"].as_str().unwrap();
        if link {
            assert!(code.contains(target.to_str().unwrap()), "{code}");
            assert_eq!(code.matches("#math").count(), 1, "{code}");
        } else {
            assert_eq!(module["resolutions"]["#math"], serde_json::json!(target));
            assert!(!code.contains(target.to_str().unwrap()));
        }
    }
}

#[test]
fn bundler_module_tracks_transitive_edits_without_publishing() {
    let project = fixture(&[
        ("src/leaf.tg", "export fn value(): number { 41 }\n"),
        (
            "src/math.tg",
            "import { value } from \"./leaf\"\nexport fn inc(): number { value() + 1 }\n",
        ),
        (
            "src/main.tg",
            "import { inc } from \"./math\"\nexport fn result(): number { inc() }\n",
        ),
    ]);
    let root = project.path();
    let request = |name: &str| {
        Command::new(env!("CARGO_BIN_EXE_tangi"))
            .current_dir(root)
            .args(["build", "--module-json", name])
            .output()
            .expect("module request")
    };
    let module: serde_json::Value = serde_json::from_str(&success(request("src/main.tg"))).unwrap();
    let dependencies = module["dependencies"].as_array().unwrap();
    for input in [
        "package.json",
        "src/leaf.tg",
        "src/math.tg",
        "tangi.jsonc",
        "src/tangi.jsonc",
        "tangi.config.tg",
        "src/tangi.config.tg",
    ] {
        assert!(
            dependencies.contains(&serde_json::json!(root.join(input))),
            "missing {input}"
        );
    }
    assert!(
        module["code"]
            .as_str()
            .unwrap()
            .contains("sourceMappingURL=")
    );
    fs::write(
        root.join("src/math.tg"),
        "export fn inc(): string { \"no\" }\n",
    )
    .unwrap();
    let failed = request("src/main.tg");
    assert!(!failed.status.success() && failed.stdout.is_empty());
    assert!(!root.join(".tangi").exists());
}

fn rejected(root: &Path, file: &str, codes: &[&str]) -> String {
    let output = build_file(root, file);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let stderr = String::from_utf8(output.stderr).expect("diagnostics");
    let actual: Vec<_> = stderr
        .lines()
        // Ariadne may wrap the diagnostic heading in ANSI color sequences.
        .filter_map(|line| Some(line.split_once("] Error:")?.0.rsplit_once('[')?.1))
        .collect();
    assert_eq!(actual, codes, "{stderr}");
    for ext in ["ts", "tsx", "d.tg.ts"] {
        assert!(
            !root.join(file).with_extension(ext).exists(),
            "{file}: leaked {ext}"
        );
    }
    stderr
}

const RECORDER: &str = "export const calls: number[] = [];\n\
    export function record(n: number): number { calls.push(n); return n; }\n";

#[test]
fn guarded_match_evaluates_its_subject_once() {
    let dir = fixture(&[
        ("counter.ts", RECORDER),
        (
            "main.tg",
            r#"import { record } from "./counter"
enum Choice { Hit(number), Miss(number), }
fn subject(): Choice { Hit(record(4)) }
export fn pick(): number {
    match subject() {
        Hit(n) when n < 0 -> 0,
        Hit(n) when n > 0 -> n + 1,
        _ -> -1,
    }
}
"#,
        ),
    ]);
    compile(dir.path(), "main.tg");
    let result = run_checked(
        dir.path(),
        "import { pick } from './main';
        import { calls } from './counter';
        console.log(JSON.stringify([pick(), calls]));",
    );
    assert_eq!(result.trim(), "[5,[4]]");
}

#[test]
fn match_guards_keep_bindings_scoped_and_subject_effects_once() {
    let dir = fixture(&[
        ("counter.ts", RECORDER),
        (
            "main.tg",
            r#"import { record } from "./counter"
enum Choice { Hit(number), Miss(number), }
export fn scoped(): number {
    const n = 20
    match Hit(record(4)) {
        Hit(n) when record(n) < 0 -> 0,
        _ when record(n) > 0 -> n,
        _ -> -1,
    }
}
export fn wildcard(): number {
    match record(7) { _ -> 9 }
}
export fn ranges(): number {
    match record(3) { 1..5 -> 8, _ -> 0 }
}
export fn shadow(n: number): number {
    match n { n -> n + 1 }
}
"#,
        ),
    ]);
    compile(dir.path(), "main.tg");
    let result = run_checked(
        dir.path(),
        "import { scoped, wildcard, ranges, shadow } from './main';
        import { calls } from './counter';
        console.log(JSON.stringify([[scoped(), wildcard(), ranges(), shadow(10)], calls]));",
    );
    assert_eq!(result.trim(), "[[20,9,8,11],[4,4,20,7,3]]");
}

#[test]
fn match_guards_preserve_async_subject_guard_and_fallthrough() {
    let dir = fixture(&[
        (
            "counter.ts",
            "export const calls: number[] = [];\n\
             export async function later(n: number): Promise<number> { calls.push(n); return n; }\n",
        ),
        (
            "main.tg",
            r#"import { later } from "./counter"
export async fn pick(): number {
    const n = 20
    match (later(4) |> await) {
        n when (later(n) |> await) < 0 -> 0,
        _ -> later(n) |> await,
    }
}
"#,
        ),
    ]);
    compile(dir.path(), "main.tg");
    let result = run_checked(
        dir.path(),
        "import { pick } from './main';
        import { calls } from './counter';
        pick().then(value => console.log(JSON.stringify([value, calls])));",
    );
    assert_eq!(result.trim(), "[20,[4,4,20]]");
}

#[test]
fn same_named_variants_keep_their_payloads_across_modules() {
    let dir = fixture(&[
        (
            "left.tg",
            "export enum Left { Item(number, number), Missing, }\n\
                     export fn left(): Left { Item(3, 5) }\n",
        ),
        (
            "right.tg",
            "export enum Right { Item(string), Other, }\n\
                      export fn right(): Right { Item(\"hi\") }\n",
        ),
        (
            "main.tg",
            "import { left } from \"./left\"\n\
                     import { right } from \"./right\"\n\
                     export fn both() { (left(), right()) }\n\
                     export fn builtin(): Result<number, string> { Ok(11) }\n",
        ),
    ]);
    for file in ["left.tg", "right.tg", "main.tg"] {
        compile(dir.path(), file);
    }
    let result = run_checked(
        dir.path(),
        "import { both, builtin } from './main';
        const [left, right] = both();
        const result = builtin();
        console.log(JSON.stringify([
          left.__tag, '_0' in left && left._0, '_1' in left && left._1,
          right.__tag, 'value' in right && right.value, result.ok, result.ok && result.value
        ]));",
    );
    assert_eq!(result.trim(), r#"["Item",3,5,"Item","hi",true,11]"#);
}

#[test]
fn user_ok_constructor_keeps_its_union_layout() {
    let dir = fixture(&[(
        "main.tg",
        "export enum Left { Ok(number, number), Missing, }\n\
                                    export fn left(): Left { Ok(3, 5) }\n",
    )]);
    compile(dir.path(), "main.tg");
    let result = run_checked(
        dir.path(),
        "import { left } from './main'; console.log(JSON.stringify(left()));",
    );
    assert_eq!(result.trim(), r#"{"__tag":"Ok","_0":3,"_1":5}"#);
}

#[test]
fn user_option_and_result_names_keep_unit_and_payload_layouts() {
    let dir = fixture(&[(
        "main.tg",
        r#"
export enum Choice { Some(number), None, Ok, Err(string), }
export type ChoiceAlias = Choice
export fn some(): ChoiceAlias { Some(7) }
export fn none(): Choice { None }
export fn ok(): Choice { Ok }
export fn err(): Choice { Err("bad") }
"#,
    )]);
    compile(dir.path(), "main.tg");
    let result = run_checked(
        dir.path(),
        "import { some, none, ok, err } from './main'; console.log(JSON.stringify([some(), none(), ok(), err()]));",
    );
    assert_eq!(
        result.trim(),
        r#"[{"__tag":"Some","value":7},{"__tag":"None"},{"__tag":"Ok"},{"__tag":"Err","value":"bad"}]"#
    );
}

fn expect_ts_errors(output: &Output, code: &str, count: usize) {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let codes: Vec<_> = stdout
        .lines()
        .filter_map(|line| {
            line.split_once("error ")?
                .1
                .split_once(':')
                .map(|(code, _)| code)
        })
        .collect();
    assert_eq!(codes, vec![code; count], "{output:?}");
}

#[test]
fn explicit_result_try_converts_values_throws_and_rejections() {
    let dir = fixture(&[
        ("counter.ts", RECORDER),
        (
            "node_modules/risky/package.json",
            r#"{"name":"risky","version":"1.0.0","main":"index.js","types":"index.d.ts"}"#,
        ),
        (
            "node_modules/risky/index.d.ts",
            "export function sync(n: number): number;\n\
            export function later(n: number): Promise<number>;\n",
        ),
        (
            "node_modules/risky/index.js",
            "exports.sync = n => { if (n < 0) throw new Error('sync'); return n+1; };\n\
            exports.later = async n => { if (n < 0) throw new Error('async'); return n+1; };\n",
        ),
        (
            "main.tg",
            r#"import { sync, later } from "risky"
import { record } from "./counter"
export fn call(n: number): Result<number, Error> { Result.try(() => sync(record(n)), mapErr: Error.fromUnknown) }
export async fn delay(n: number): Result<number, Error> { Result.try(() => later(record(n)), mapErr: Error.fromUnknown).await }
"#,
        ),
        (
            "trusted.tg",
            r#"import { sync } from "risky"
import { record } from "./counter"
export fn direct(n: number): number { sync(record(n)) }
"#,
        ),
    ]);
    let root = dir.path();
    compile(root, "trusted.tg");
    let control = run_checked(root, "import { direct } from './trusted';
        import { calls } from './counter';
        try { direct(-3); } catch (e) { if (e instanceof Error) console.log(e.message, calls.join()); }");
    assert_eq!(control.trim(), "sync -3");
    compile(root, "main.tg");
    let output = typecheck(root, "main.ts");
    assert!(output.status.success(), "{output:?}");
    let result = success(
        Command::new("node")
            .current_dir(root)
            .args([
                "-e",
                r#"
        const {call, delay} = require('./dist/main');
        const {calls} = require('./dist/counter');
        const describe = v => v.ok ? ['ok', v.value] : ['err', v.error.message];
        const values = [describe(call(1)), describe(call(-1))];
        delay(-2).then(v => values.push(describe(v)))
          .then(() => console.log(JSON.stringify([values, calls])));
    "#,
            ])
            .output()
            .expect("run wrapper probe"),
    );
    assert_eq!(
        result.trim(),
        r#"[[["ok",2],["err","sync"],["err","async"]],[1,-1,-2]]"#
    );
}

#[test]
fn namespace_member_is_callable() {
    let dir = fixture(&[
        (
            "math.ts",
            "export namespace MathBox { export function double(n: number): number { return n * 2; } }\n",
        ),
        (
            "main.tg",
            "import { MathBox } from \"./math\"\n\
                     export fn run(n: number): number { MathBox.double(n) }\n",
        ),
    ]);
    let root = dir.path();
    // Establish the binding, type and result independently of Tangi.
    let control = run_checked(
        root,
        "import { MathBox } from './math';
        const answer: number = MathBox.double(4);
        console.log(answer);",
    );
    assert_eq!(control.trim(), "8");
    compile(root, "main.tg");
    let output = run_checked(
        root,
        "import { run } from './main'; const answer: number = run(4); console.log(answer);",
    );
    assert_eq!(output, control);
}

#[test]
fn array_take_rejects_a_string_count_at_the_argument() {
    let source = "export fn take(): Array<number> { [1, 2, 3] |> Array.take(2) }\n";
    let invalid = source.replace("take(2)", "take(\"two\")");
    let dir = fixture(&[("main.tg", source), ("bad.tg", &invalid)]);
    let root = dir.path();
    compile(root, "main.tg");
    let control = run_checked(
        root,
        "import { take } from './main'; console.log(JSON.stringify(take()));",
    );
    assert_eq!(control.trim(), "[1,2]");
    let program = tangi_core::parser::Parser::new(&invalid)
        .parse_program()
        .expect("valid syntax");
    let diagnostics = tangi_core::checker::Checker::new().check(&program);
    let start = invalid.find("\"two\"").expect("invalid argument");
    rejected(root, "bad.tg", &["E001"]);
    assert!(diagnostics.iter().any(|d| d.code.as_deref() == Some("E001")
        && d.span.start == start
        && d.span.end == start + 5));
}

#[test]
fn recursive_alias_is_a_bounded_build_error() {
    let dir = fixture(&[(
        "main.tg",
        "type Tree = Array<Tree>\n\
                                    export fn identity(x: Tree): Tree { x }\n",
    )]);
    // Bound the child so a regression cannot hang the test runner.
    let output = Command::new("node")
        .current_dir(dir.path())
        .args([
            "-e",
            r#"
        const {spawnSync} = require('node:child_process');
        const result = spawnSync(process.argv[1], ['build', 'main.tg'], {
            timeout: 5000, killSignal: 'SIGKILL', encoding: 'utf8'
        });
        if (result.error) throw result.error;
        console.log(result.status, result.signal);
        console.log(result.stderr);
    "#,
            env!("CARGO_BIN_EXE_tangi"),
        ])
        .output()
        .expect("run bounded alias probe");
    let result = success(output);
    assert!(
        result.starts_with("1 null\n")
            && result.contains("E001")
            && result.contains("recursive type alias"),
        "{result}"
    );
    assert!(!dir.path().join(".tangi").exists());
}

#[test]
fn tangi_barrel_consumers_keep_public_inherent_methods() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("package.json"), r#"{"type":"commonjs"}"#).unwrap();
    fs::write(
        root.join("owner.tg"),
        r#"#[opaque] export enum Secret<T> { SecretValue(T), NoSecret }
export struct User { name: string }
impl User {
    export fn label(self): string { self.name }
    fn implementation(self): string { self.name }
}
"#,
    )
    .unwrap();
    fs::write(
        root.join("barrel.tg"),
        r#"export { User, Secret } from "./owner""#,
    )
    .unwrap();
    fs::write(
        root.join("index.tg"),
        r#"export { User, Secret } from "./barrel""#,
    )
    .unwrap();
    fs::write(
        root.join("main.tg"),
        r#"import { User } from "./index"
export fn label(): string {
    const user = User { name: "Ada" }
    user.label()
}
export fn qualified(): string { User.label(User { name: "Grace" }) }
export fn shadow(User: string, user: User): string { user.label() }
"#,
    )
    .unwrap();
    for file in ["owner.tg", "barrel.tg", "index.tg", "main.tg"] {
        compile(root, file);
    }
    let stdout = run_checked(
        root,
        r#"import { label, qualified, shadow } from './main';
         import * as barrel from './index';
         import * as owner from './owner';
         if ('Secret' in barrel || 'Secret' in owner) throw Error('opaque constructor leaked');
         if (false) {
           // @ts-expect-error opaque enums expose no factory
           barrel.Secret.SecretValue('forged');
         }
         console.log(JSON.stringify([label(), qualified(), shadow('local', {name:'Lin'}), Object.keys(barrel.User)]));"#,
    );
    assert_eq!(stdout.trim(), r#"["Ada","Grace","Lin",["label"]]"#);
}
