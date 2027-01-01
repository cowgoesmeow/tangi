use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use oxc_sourcemap::SourceMap;

use super::{fixture, modules, success};

fn build_js(root: &Path) -> Output {
    let path = std::env::var_os("PATH").expect("PATH");
    let paths = std::iter::once(modules().join(".bin")).chain(std::env::split_paths(&path));
    Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root)
        .env_remove("TANGI_INLINE_SOURCES")
        .env("PATH", std::env::join_paths(paths).expect("tool path"))
        .args(["build", "src", "--emit", "js", "--out-dir", "dist"])
        .args(["--dependencies", "emit"])
        .output()
        .expect("build prebuilt ESM")
}

#[test]
fn commonjs_requests_cannot_escape_and_reenter_the_output_root() {
    for request in ["../src/dep.cjs", "./nested/../../src/dep.cjs"] {
        let loader = format!("exports.compute = () => require('{request}').value;\n");
        let dir = fixture(&[
            ("package.json", r#"{"type":"module"}"#),
            (
                "src/main.tg",
                "import { compute } from \"./loader.cjs\"\nexport fn answer(): number { compute() }\n",
            ),
            ("src/loader.cjs", &loader),
            (
                "src/loader.d.cts",
                "export declare function compute(): number;\n",
            ),
            ("src/dep.cjs", "exports.value = 42;\n"),
            (
                "src/nested/marker.txt",
                "ensure the traversal directory exists",
            ),
        ]);
        let result = build_js(dir.path());
        assert!(!result.status.success(), "{request}: {result:?}");
        assert!(
            String::from_utf8_lossy(&result.stderr).contains("escapes --root-dir"),
            "{request}: {result:?}"
        );
        assert!(!dir.path().join("dist/main.js").exists());
        success(
            Command::new(env!("CARGO_BIN_EXE_tangi"))
                .current_dir(dir.path())
                .args([
                    "build",
                    "src",
                    "--root-dir",
                    ".",
                    "--emit",
                    "js",
                    "--dependencies",
                    "emit",
                    "--out-dir",
                    "dist",
                ])
                .output()
                .unwrap(),
        );
        fs::remove_dir_all(dir.path().join("src")).unwrap();
        for runtime in ["node", "bun"] {
            let run = Command::new(runtime)
                .current_dir(dir.path())
                .args([
                    "--input-type=module",
                    "-e",
                    "import { answer } from './dist/src/main.js'; console.log(answer());",
                ])
                .output()
                .unwrap();
            assert!(run.status.success(), "{runtime}: {run:?}");
            assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "42");
        }
    }
}

#[test]
fn commonjs_static_member_and_template_requests_deploy_source_free() {
    let dir = fixture(&[
        ("package.json", r#"{"type":"module"}"#),
        (
            "src/main.tg",
            "import { compute } from \"./nested/loader.cjs\"\nexport fn answer(): number { compute() }\n",
        ),
        (
            "src/nested/loader.cjs",
            "const a = require(`../template.cjs`).value;\nconst b = module.require('../member.cjs').value;\nconst c = module.require(`../combined.cjs`).value;\nconst d = module['require']('../computed.cjs').value;\nexports.compute = () => a + b + c + d;\n",
        ),
        (
            "src/nested/loader.d.cts",
            "export declare function compute(): number;\n",
        ),
        ("src/template.cjs", "exports.value = 10;\n"),
        (
            "src/member.cjs",
            "exports.value = 20;\n//# sourceMappingURL=data:application/json;base64,eyJ2ZXJzaW9uIjozLCJzb3VyY2VzIjpbInByaXZhdGUudHMiXSwic291cmNlc0NvbnRlbnQiOlsic2Vuc2l0aXZlIG9yaWdpbmFsIl0sIm5hbWVzIjpbXSwibWFwcGluZ3MiOiJBQUFBIn0=\n",
        ),
        ("src/combined.cjs", "exports.value = 30;\n"),
        ("src/computed.cjs", "exports.value = 40;\n"),
    ]);
    let root = dir.path();
    let impact = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root)
        .args(["impact", "src/member.cjs", "--json"])
        .output()
        .unwrap();
    assert!(
        impact.status.success(),
        "{}",
        String::from_utf8_lossy(&impact.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&impact.stdout).unwrap();
    assert_eq!(
        report["affectedBuildInputs"],
        serde_json::json!(["src/main.tg"])
    );
    assert!(
        report["dependencies"]
            .as_array()
            .unwrap()
            .iter()
            .any(|edge| edge["file"] == "src/nested/loader.cjs"
                && edge["inputs"]
                    .as_array()
                    .unwrap()
                    .contains(&serde_json::json!("src/member.cjs")))
    );
    success(build_js(root));
    assert!(
        !fs::read_to_string(root.join("dist/member.cjs"))
            .unwrap()
            .contains("sourceMappingURL")
    );
    fs::remove_dir_all(root.join("src")).unwrap();
    for runtime in ["node", "bun"] {
        let run = Command::new(runtime)
            .current_dir(root)
            .args([
                "--input-type=module",
                "-e",
                "import { answer } from './dist/main.js'; console.log(answer());",
            ])
            .output()
            .unwrap();
        assert!(run.status.success(), "{runtime}: {run:?}");
        assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "100");
    }
}

#[test]
fn commonjs_companion_type_edges_need_only_declaration_files() {
    let dir = fixture(&[
        ("package.json", r#"{"type":"module"}"#),
        (
            "src/main.tg",
            "import { compute } from \"./loader.cjs\"\nexport fn answer(): number { compute({ value: 42 }) }\n",
        ),
        (
            "src/loader.cjs",
            "exports.compute = options => options.value;\n",
        ),
        (
            "src/loader.d.cts",
            "import type { Options } from './options.cjs';\nexport type { Options } from './options.cjs';\nexport declare function compute(options: Options): number;\n",
        ),
        (
            "src/options.d.cts",
            "import type { Value } from './nested/value.cjs';\nexport interface Options { value: Value }\n",
        ),
        ("src/nested/value.d.cts", "export type Value = number;\n"),
    ]);
    let root = dir.path();
    let impact = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root)
        .args(["impact", "src/nested/value.d.cts", "--json"])
        .output()
        .unwrap();
    assert!(
        impact.status.success(),
        "{}",
        String::from_utf8_lossy(&impact.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&impact.stdout).unwrap();
    assert_eq!(
        report["affectedBuildInputs"],
        serde_json::json!(["src/main.tg"])
    );
    success(build_js(root));
    for path in ["loader.d.cts", "options.d.cts", "nested/value.d.cts"] {
        assert_eq!(
            fs::read(root.join("src").join(path)).unwrap(),
            fs::read(root.join("dist").join(path)).unwrap()
        );
    }
    assert!(!root.join("dist/options.cjs").exists());
    assert!(!root.join("dist/nested/value.cjs").exists());
    fs::remove_dir_all(root.join("src")).unwrap();
    fs::write(root.join("consumer.mts"), "import { compute, type Options } from './dist/loader.cjs';\nconst options: Options = { value: 42 };\ncompute(options);\n").unwrap();
    success(
        Command::new("node")
            .current_dir(root)
            .arg(modules().join("typescript/bin/tsc"))
            .args([
                "--strict",
                "--noEmit",
                "--module",
                "nodenext",
                "consumer.mts",
            ])
            .output()
            .unwrap(),
    );
    for runtime in ["node", "bun"] {
        let run = Command::new(runtime)
            .current_dir(root)
            .args([
                "--input-type=module",
                "-e",
                "import { answer } from './dist/main.js'; console.log(answer());",
            ])
            .output()
            .unwrap();
        assert!(run.status.success(), "{runtime}: {run:?}");
        assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "42");
    }
}

#[test]
fn commonjs_deferred_requires_are_not_protected_by_the_exporting_try() {
    for loader in [
        "try { exports.load = () => require('./missing.cjs'); } catch {}",
        "try { exports.load = function () { return require('./missing.cjs'); }; } catch {}",
        "try { exports.load = function (value = require('./missing.cjs')) { return value; }; } catch {}",
        "try { exports.load = (value = require('./missing.cjs')) => value; } catch {}",
        "try { exports.Loader = class { dependency = require('./missing.cjs'); }; } catch {}",
        "try { exports.Loader = class { accessor dependency = require('./missing.cjs'); }; } catch {}",
    ] {
        let dir = fixture(&[
            ("package.json", r#"{"type":"module"}"#),
            (
                "src/main.tg",
                "import { load } from \"./loader.cjs\"\nexport fn answer(): number { load() }\n",
            ),
            ("src/loader.cjs", loader),
            (
                "src/loader.d.cts",
                "export declare function load(): number;\n",
            ),
        ]);
        let result = build_js(dir.path());
        assert!(!result.status.success(), "{loader}: {result:?}");
        assert!(
            String::from_utf8_lossy(&result.stderr)
                .contains("unresolved relative module ./missing.cjs"),
            "{loader}: {result:?}"
        );
    }
}

#[test]
fn commonjs_class_definition_loads_keep_their_enclosing_catch() {
    for loader in [
        "try { exports.Loader = class { static dependency = require('./missing.cjs'); }; } catch {}",
        "try { exports.Loader = class { [require('./missing.cjs')] = 1; }; } catch {}",
        "try { exports.Loader = class { static accessor dependency = require('./missing.cjs'); }; } catch {}",
        "try { exports.Loader = class { accessor [require('./missing.cjs')] = 1; }; } catch {}",
    ] {
        let dir = fixture(&[
            ("package.json", r#"{"type":"module"}"#),
            (
                "src/main.tg",
                "import { load } from \"./loader.cjs\"\nexport fn answer(): number { load() }\n",
            ),
            ("src/loader.cjs", loader),
            (
                "src/loader.d.cts",
                "export declare function load(): number;\n",
            ),
        ]);
        success(build_js(dir.path()));
    }
}

#[test]
fn commonjs_helper_named_loader_does_not_collide_with_generated_helpers() {
    let dir = fixture(&[
        (
            "package.json",
            r#"{"type":"module","tangi":{"emitHelpers":true}}"#,
        ),
        (
            "src/main.tg",
            "import { compute } from \"./tangi-helpers.cjs\"\nexport fn answer(): number { compute() }\n",
        ),
        ("src/tangi-helpers.cjs", "exports.compute = () => 42;\n"),
        (
            "src/tangi-helpers.d.cts",
            "export declare function compute(): number;\n",
        ),
    ]);
    let root = dir.path();
    success(build_js(root));
    assert!(root.join("dist/tangi-helpers.js").is_file());
    assert_eq!(
        fs::read_to_string(root.join("dist/tangi-helpers.cjs")).unwrap(),
        "exports.compute = () => 42;\n"
    );
    for runtime in ["node", "bun"] {
        let run = Command::new(runtime)
            .current_dir(root)
            .args([
                "--input-type=module",
                "-e",
                "import { answer } from './dist/main.js'; console.log(answer());",
            ])
            .output()
            .unwrap();
        assert!(run.status.success(), "{runtime}: {run:?}");
        assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "42");
    }
}

#[cfg(unix)]
#[test]
fn commonjs_symlinked_loader_alias_is_rejected_instead_of_emitting_a_broken_path() {
    let dir = fixture(&[
        ("package.json", r#"{"type":"module"}"#),
        (
            "src/main.tg",
            "import { compute } from \"./alias.cjs\"\nexport fn answer(): number { compute() }\n",
        ),
        ("src/actual.cjs", "exports.compute = () => 42;\n"),
        (
            "src/alias.d.cts",
            "export declare function compute(): number;\n",
        ),
        (
            "src/actual.d.cts",
            "export declare function compute(): number;\n",
        ),
    ]);
    std::os::unix::fs::symlink("actual.cjs", dir.path().join("src/alias.cjs")).unwrap();
    let result = build_js(dir.path());
    assert!(!result.status.success(), "{result:?}");
    assert!(
        String::from_utf8_lossy(&result.stderr)
            .contains("symlinked CommonJS module aliases are unsupported"),
        "{result:?}"
    );
    assert!(!dir.path().join("dist/main.js").exists());
}

#[test]
fn commonjs_loaders_keep_runtime_paths_and_typed_companions() {
    let dir = fixture(&[
        ("package.json", r#"{"type":"module"}"#),
        (
            "src/app/main.tg",
            "import { twice } from \"../native/index.cjs\"\nexport fn answer(): number { twice(21) }\n",
        ),
        (
            "src/native/index.cjs",
            "try { require('./probe.wasi.cjs'); } catch {}\nconst { factor } = require('./nested/factor.cjs');\nexports.twice = n => n * factor;\nif (false) require(process.env.NATIVE_BINDING);\n",
        ),
        (
            "src/native/index.d.cts",
            "export declare function twice(n: number): number;\n",
        ),
        ("src/native/nested/factor.cjs", "exports.factor = 2;\n"),
        (
            "src/native/nested/factor.d.cts",
            "export declare const factor: number;\n",
        ),
        (
            "src/native/nested/factor.tg",
            "export const tangiFactor = 5\n",
        ),
        (
            "src/native/binding.node",
            "native assets must not be discovered",
        ),
        (
            "src/native/unrequested.cjs",
            "throw new Error('must not discover me');\n",
        ),
    ]);
    let root = dir.path();
    success(build_js(root));
    for path in [
        "native/index.cjs",
        "native/index.d.cts",
        "native/nested/factor.cjs",
        "native/nested/factor.d.cts",
    ] {
        assert_eq!(
            fs::read(root.join("src").join(path)).unwrap(),
            fs::read(root.join("dist").join(path)).unwrap()
        );
    }
    assert!(!root.join("dist/native/unrequested.cjs").exists());
    assert!(!root.join("dist/native/binding.node").exists());
    assert!(root.join("dist/native/nested/factor.js").is_file());
    assert!(!root.join("dist/native/index.js").exists());
    for runtime in ["node", "bun"] {
        let run = Command::new(runtime)
            .current_dir(root)
            .args([
                "--input-type=module",
                "-e",
                "import { answer } from './dist/app/main.js'; console.log(answer());",
            ])
            .output()
            .unwrap();
        assert!(run.status.success(), "{runtime}: {run:?}");
        assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "42");
    }
    fs::write(
        root.join("src/native/nested/factor.cjs"),
        "exports.factor = 3;\n",
    )
    .unwrap();
    success(build_js(root));
    let run = Command::new("node")
        .current_dir(root)
        .args([
            "--input-type=module",
            "-e",
            "import { answer } from './dist/app/main.js'; console.log(answer());",
        ])
        .output()
        .unwrap();
    assert!(run.status.success(), "{run:?}");
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "63");
}

#[test]
fn commonjs_deployment_rejects_loaders_outside_root_and_output_collisions() {
    let dir = fixture(&[
        ("package.json", r#"{"type":"module"}"#),
        (
            "src/app/main.tg",
            "import { value } from \"../native/index.cjs\"\nexport fn answer(): number { value() }\n",
        ),
        ("src/native/index.cjs", "exports.value = () => 42;\n"),
        (
            "src/native/index.d.cts",
            "export declare function value(): number;\n",
        ),
    ]);
    let root = dir.path();
    let outside = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root)
        .args([
            "build",
            "src/app/main.tg",
            "--emit",
            "js",
            "--dependencies",
            "emit",
            "--out-dir",
            "dist",
            "--root-dir",
            "src/app",
        ])
        .output()
        .unwrap();
    assert!(!outside.status.success(), "{outside:?}");
    assert!(
        String::from_utf8_lossy(&outside.stderr).contains("--root-dir"),
        "{outside:?}"
    );
    fs::create_dir_all(root.join("dist/native")).unwrap();
    fs::write(root.join("dist/native/index.cjs"), "user-owned loader").unwrap();
    let collision = build_js(root);
    assert!(!collision.status.success(), "{collision:?}");
    assert_eq!(
        fs::read_to_string(root.join("dist/native/index.cjs")).unwrap(),
        "user-owned loader"
    );
}

#[test]
fn timeout_and_retry_survive_js_module_rewriting() {
    let root = fixture(&[
        ("package.json", r#"{"type":"module"}"#),
        (
            "src/price.tg",
            r#"
export fn price(read: (AbortSignal) -> Promise<number>): Promise<number> {
    Promise.timeout((signal: AbortSignal) => Promise.retryWithSignal(read, 2, signal), 1000)
}
"#,
        ),
    ]);
    success(build_js(root.path()));
    let run = Command::new("node")
        .current_dir(root.path())
        .args([
            "--input-type=module",
            "-e",
            r#"
import { price } from './dist/price.js';
let calls = 0;
console.log(await price(async signal => {
    signal.throwIfAborted();
    if (++calls === 1) throw Error('offline');
    return 125;
}), calls);
"#,
        ])
        .output()
        .unwrap();
    assert!(run.status.success(), "{run:?}");
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "125 2");
}

#[test]
fn array_count_generics_survive_js_module_rewriting() {
    let root = fixture(&[
        ("package.json", r#"{"type":"module"}"#),
        (
            "src/count.tg",
            r#"
export fn positives(xs: Array<number>) { xs |> Array.count((x) => x > 0) }
export const matching = Array.count(_, _)
"#,
        ),
    ]);
    let build = build_js(root.path());
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let run = Command::new("node")
        .current_dir(root.path())
        .args([
            "--input-type=module",
            "-e",
            r#"
import { positives, matching } from './dist/count.js';
console.log(positives([-1, 0, 3]), matching(['a', '', 'b'], s => s.length > 0));
"#,
        ])
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&run.stdout).trim(),
        "1 2",
        "{run:?}"
    );
}

fn project() -> tempfile::TempDir {
    fixture(&[
        ("package.json", r#"{"type":"module"}"#),
        (
            "src/nested/main.tg",
            "import { inc } from \"../math\"\nimport { twice } from \"../foreign/scale\"\nexport fn compute(n: number): number { twice(inc(n)) }\n",
        ),
        (
            "src/math.tg",
            "export fn inc(n: number): number { n + 1 }\n",
        ),
        (
            "src/foreign/scale.ts",
            "import { factor } from './values.js';\nexport function twice(n: number): number { return n * factor; }\n",
        ),
        (
            "src/foreign/values.ts",
            "export const factor: number = 2;\n",
        ),
    ])
}

fn files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn visit(root: &Path, dir: &Path, result: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for entry in fs::read_dir(dir).expect("read output directory") {
            let path = entry.expect("output entry").path();
            if path.is_dir() {
                visit(root, &path, result);
            } else {
                result.insert(
                    path.strip_prefix(root).unwrap().to_path_buf(),
                    fs::read(path).expect("read output"),
                );
            }
        }
    }
    let mut result = BTreeMap::new();
    visit(root, root, &mut result);
    result
}

#[test]
fn prebuilt_esm_is_a_strict_typescript_and_source_free_node_and_bun_library() {
    let dir = project();
    let root = dir.path();
    fs::write(root.join("src/offer.tg"), include_str!("offer.tg")).unwrap();
    success(build_js(root));
    let outputs = files(&root.join("dist"));
    for module in ["nested/main", "math", "foreign/scale", "foreign/values"] {
        for extension in ["js", "js.map", "d.ts"] {
            let name = PathBuf::from(format!("{module}.{extension}"));
            assert!(outputs.contains_key(&name), "missing {}", name.display());
        }
        let js = fs::read_to_string(root.join(format!("dist/{module}.js"))).unwrap();
        let dts = fs::read_to_string(root.join(format!("dist/{module}.d.ts"))).unwrap();
        assert!(!js.contains("@ts-nocheck") && !dts.contains("@ts-nocheck"));
        assert!(js.contains("sourceMappingURL="), "{module}: {js}");
        let map = SourceMap::from_json_string(
            &fs::read_to_string(root.join(format!("dist/{module}.js.map"))).unwrap(),
        )
        .expect("valid JavaScript source map");
        assert!(map.get_tokens().next().is_some(), "empty map for {module}");
        assert!(
            map.get_source(0).is_some(),
            "missing source path for {module}"
        );
        assert!(
            map.get_source_content(0).is_none(),
            "embedded source for {module}"
        );
    }
    assert!(outputs.keys().all(|path| {
        let name = path.to_string_lossy();
        !name.ends_with(".tg") && (!name.ends_with(".ts") || name.ends_with(".d.ts"))
    }));
    let main = fs::read_to_string(root.join("dist/nested/main.js")).unwrap();
    assert!(main.contains("../math.js"), "{main}");
    assert!(main.contains("../foreign/scale.js"), "{main}");
    let foreign = fs::read_to_string(root.join("dist/foreign/scale.js")).unwrap();
    assert!(foreign.contains("./values.js"), "{foreign}");

    // Only the published artifacts remain when the independent consumer checks
    // and executes them: neither Tangi nor local TypeScript source is available.
    fs::remove_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("driver.ts"),
        r#"import { compute } from './dist/nested/main.js';
import { firstPrice } from './dist/offer.js';
const result: number = compute(20);
// @ts-expect-error declarations must reject an invalid argument
compute('wrong');
// @ts-expect-error declarations must preserve the return type
const invalid: string = compute(1);
const unavailable = { available: false, price: 4 };
const missing = { available: true, price: null };
const negative = { available: true, price: -1 };
const free = { available: true, price: 0 };
const paid = { available: true, price: 9 };
const price: number | undefined = firstPrice([unavailable, missing, negative, free, paid]);
if (price !== 0 || firstPrice([paid, free]) !== 9) throw Error('wrong offer selected');
if (firstPrice([]) !== undefined || firstPrice([negative, missing, unavailable]) !== undefined)
  throw Error('expected no matching offer');
// @ts-expect-error an offer must carry a numeric or absent price
firstPrice([{ available: true, price: '9' }]);
console.log(result);
"#,
    )
    .unwrap();
    fs::write(
        root.join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true,"target":"ES2022","module":"NodeNext","moduleResolution":"NodeNext","noEmitOnError":true},"files":["driver.ts"]}"#,
    )
    .unwrap();
    success(
        Command::new("node")
            .current_dir(root)
            .arg(modules().join("typescript/bin/tsc"))
            .args(["--project", "tsconfig.json"])
            .output()
            .expect("run strict official TypeScript consumer"),
    );
    fs::remove_file(root.join("driver.ts")).unwrap();
    fs::remove_file(root.join("tsconfig.json")).unwrap();
    for runtime in ["node", "bun"] {
        let stdout = success(
            Command::new(runtime)
                .current_dir(root)
                .arg("driver.js")
                .output()
                .expect("execute source-free consumer"),
        );
        assert_eq!(stdout.trim(), "42", "{runtime}");
    }
}

#[test]
fn js_directory_build_is_deterministic_prunes_deleted_modules_and_publishes_atomically() {
    let dir = project();
    let root = dir.path();
    fs::write(
        root.join("src/nested/obsolete.tg"),
        "export fn old(n: number): number { n }\n",
    )
    .unwrap();
    success(build_js(root));
    let first = files(&root.join("dist"));
    success(build_js(root));
    assert_eq!(files(&root.join("dist")), first, "rerun changed artifacts");

    fs::remove_file(root.join("src/nested/obsolete.tg")).unwrap();
    success(build_js(root));
    let published = files(&root.join("dist"));
    for extension in ["js", "js.map", "d.ts"] {
        let path = PathBuf::from(format!("nested/obsolete.{extension}"));
        assert!(first.contains_key(&path));
        assert!(!published.contains_key(&path), "stale {}", path.display());
    }

    // A changed valid module must not be published before another module fails.
    fs::write(
        root.join("src/math.tg"),
        "export fn inc(n: number): number { n + 100 }\n",
    )
    .unwrap();
    fs::write(
        root.join("src/nested/invalid.tg"),
        "export fn invalid(): number { \"not a number\" }\n",
    )
    .unwrap();
    let failed = build_js(root);
    assert_eq!(failed.status.code(), Some(1), "{failed:?}");
    assert!(
        !failed.stderr.is_empty(),
        "missing build failure diagnostic"
    );
    assert_eq!(
        files(&root.join("dist")),
        published,
        "failed batch modified the previously published output tree"
    );
}

#[test]
fn failed_foreign_typecheck_cannot_publish_a_partial_package() {
    let dir = project();
    let root = dir.path();
    fs::write(
        root.join("src/foreign/values.ts"),
        "export const factor: number = 'wrong';",
    )
    .unwrap();
    let result = build_js(root);
    assert!(!result.status.success(), "{result:?}");
    assert!(
        String::from_utf8_lossy(&result.stderr).contains("2322"),
        "{result:?}"
    );
    assert!(!root.join("dist").exists());
}

#[test]
fn strict_bundler_consumer_checks_the_mixed_source_and_inferred_declaration() {
    let dir = project();
    let root = dir.path();
    fs::write(root.join("src/inferred.tg"), "export const answer = 42\n").unwrap();
    success(
        Command::new(env!("CARGO_BIN_EXE_tangi"))
            .current_dir(root)
            .args(["build", "src", "--emit", "ts"])
            .output()
            .unwrap(),
    );
    fs::write(
        root.join("driver.ts"),
        r#"import { compute } from './src/nested/main';
import { answer } from './.tangi/src/inferred.d.tg';
const n: number = compute(answer);
// @ts-expect-error a public constant must not degrade to any
const bad: string = answer;
"#,
    )
    .unwrap();
    fs::write(root.join("tsconfig.json"), r#"{"compilerOptions":{"strict":true,"target":"ES2022","module":"ESNext","moduleResolution":"bundler","rootDirs":[".",".tangi"],"noEmit":true},"files":["driver.ts"]}"#).unwrap();
    success(
        Command::new("node")
            .current_dir(root)
            .arg(modules().join("typescript/bin/tsc"))
            .args(["--project", "tsconfig.json"])
            .output()
            .unwrap(),
    );
}

#[test]
fn deployed_oxc_stack_points_to_the_tangi_expression() {
    let dir = fixture(&[
        ("package.json", r#"{"type":"module"}"#),
        (
            "src/crash.tg",
            "// λ and 𐐀\nexport fn crash(): number {\n    unreachable\n}\n",
        ),
    ]);
    let root = dir.path();
    success(
        Command::new(env!("CARGO_BIN_EXE_tangi"))
            .current_dir(root)
            .args(["build", "src", "--backend", "oxc", "--emit", "js"])
            .output()
            .unwrap(),
    );
    let run = Command::new("node")
        .current_dir(root)
        .args([
            "--enable-source-maps",
            "--input-type=module",
            "-e",
            "import { crash } from './.tangi/crash.js'; crash()",
        ])
        .output()
        .unwrap();
    let trace = String::from_utf8_lossy(&run.stderr);
    assert!(
        !run.status.success() && trace.contains("crash.tg:3:5"),
        "{trace}"
    );
}

#[test]
fn transitive_foreign_dependency_cannot_escape_the_js_output_root() {
    let dir = project();
    let root = dir.path();
    success(build_js(root));
    let published = files(&root.join("dist"));
    fs::create_dir(root.join("shared")).unwrap();
    fs::write(
        root.join("shared/factor.ts"),
        "export const factor: number = 3;\n",
    )
    .unwrap();
    fs::write(
        root.join("src/foreign/values.ts"),
        "export { factor } from '../../shared/factor.js';\n",
    )
    .unwrap();
    let failed = build_js(root);
    assert!(!failed.status.success(), "{failed:?}");
    assert_eq!(files(&root.join("dist")), published);
    success(
        Command::new(env!("CARGO_BIN_EXE_tangi"))
            .current_dir(root)
            .args([
                "build",
                "src",
                "--emit",
                "js",
                "--dependencies",
                "emit",
                "--root-dir",
                ".",
                "--out-dir",
                "wide",
            ])
            .output()
            .unwrap(),
    );
    assert!(root.join("wide/src/nested/main.js").is_file());
    assert!(root.join("wide/shared/factor.js").is_file());
    assert!(root.join("wide/shared/factor.d.ts").is_file());
}

#[test]
fn nested_deployed_stack_maps_tangi_expression_after_utf16_text() {
    let source = "export fn crash(): number { /* 𐐀 */ unreachable }\n";
    let column = source[..source.find("unreachable").unwrap()]
        .encode_utf16()
        .count()
        + 1;
    for backend in ["default", "oxc"] {
        let dir = fixture(&[
            ("package.json", r#"{"type":"module"}"#),
            ("src/nested/crash.tg", source),
            (
                "src/main.tg",
                "import { crash } from \"./nested/crash\"\nexport fn call(): number { crash() }\n",
            ),
        ]);
        let root = dir.path();
        let mut build = Command::new(env!("CARGO_BIN_EXE_tangi"));
        build
            .current_dir(root)
            .args(["build", "src", "--emit", "js", "--out-dir", "dist"]);
        if backend == "oxc" {
            build.args(["--backend", "oxc"]);
        }
        success(build.output().unwrap());
        fs::remove_dir_all(root.join("src")).unwrap();
        let output = Command::new("node")
            .current_dir(root)
            .args([
                "--enable-source-maps",
                "--input-type=module",
                "-e",
                "import { call } from './dist/main.js'; call()",
            ])
            .output()
            .unwrap();
        let trace = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && trace.contains(&format!("crash.tg:1:{column}")),
            "{backend}: {trace}"
        );
    }
}

#[test]
fn migrated_optional_label_preserves_undefined_only_typescript_boundary() {
    let dir = fixture(&[
        ("package.json", r#"{"type":"module"}"#),
        (
            "src/labels.tg",
            r#"export fn label(kind: string): Option<string> {
    match kind {
        "owner" -> Some("Owner"),
        "empty" -> Some(""),
        _ -> None,
    }
}
export fn inverse(kind: string): string {
    match kind {
        "owner" -> "member",
        "member" -> "owner",
        _ -> kind,
    }
}
export struct Edit { label: Settable<string> = Unchanged }
export fn edit(next: Settable<string>): Edit { Edit { label: next } }
export fn revise(old: Edit, next: Settable<string>): Edit { Edit { ...old, label: next } }
"#,
        ),
        (
            "adapter.ts",
            r#"import { label, inverse, edit } from './dist/labels.js';
export function update(input: { label?: string | null }) {
  return edit(input.label);
}
export class Link {
  constructor(public kind: string) {}
  label(): string | undefined { return label(this.kind) ?? undefined; }
  get inverseType(): string { return inverse(this.kind); }
}
"#,
        ),
    ]);
    let root = dir.path();
    success(build_js(root));
    fs::write(
        root.join("driver.ts"),
        r#"import { Link, update } from './adapter.js';
import { revise } from './dist/labels.js';
const before = update({label: 'Owner'});
if (revise(before, undefined).label !== 'Owner' || revise(before, null).label !== null) throw Error('bad update');
const unchanged = update({});
if (Object.hasOwn(unchanged, 'label')) throw Error('omitted label was written');
for (const label of [null, '', 'Member']) {
  const patch = update({label});
  if (!Object.hasOwn(patch, 'label') || patch.label !== label) throw Error('lost edit');
}
// @ts-expect-error exact optional properties disallow an explicit undefined
update({label: undefined});
// @ts-expect-error the generated declaration must reject unrelated payloads
const invalid: number = unchanged.label;
const cases: [string, string | undefined, string][] = [
  ['owner', 'Owner', 'member'],
  ['member', undefined, 'owner'],
  ['empty', '', 'empty'],
  ['custom', undefined, 'custom'],
];
for (const [kind, expected, reversed] of cases) {
  const link = new Link(kind);
  const label: string | undefined = link.label();
  if (label !== expected || link.inverseType !== reversed) throw Error(kind);
}
console.log('labels preserved');
"#,
    )
    .unwrap();
    fs::write(
        root.join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true,"exactOptionalPropertyTypes":true,"types":[],"target":"ES2022","module":"NodeNext","moduleResolution":"NodeNext","noEmitOnError":true},"files":["driver.ts"]}"#,
    )
    .unwrap();
    success(
        Command::new("node")
            .current_dir(root)
            .arg(modules().join("typescript/bin/tsc"))
            .args(["--project", "tsconfig.json"])
            .output()
            .unwrap(),
    );
    fs::remove_dir_all(root.join("src")).unwrap();
    for runtime in ["node", "bun"] {
        let stdout = success(
            Command::new(runtime)
                .current_dir(root)
                .arg("driver.js")
                .output()
                .unwrap(),
        );
        assert_eq!(stdout.trim(), "labels preserved", "{runtime}");
    }
}
