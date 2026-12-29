//! The broad pattern must not reopen an excluded path, even when its files exist.
#![cfg(unix)]

#[path = "fixtures/packed_monorepo/harness.rs"]
pub mod harness;

use std::{fs, os::unix::fs::symlink, path::Path, process::Command};

use harness::{install, ok, pack, package, run, tangi, tsc};

const SOURCE: &str = r#"import trusted { price } from "widgets/price"
import trusted { discount } from "widgets/private/public"
export fn total(n: number) { price(n) - discount(n) }
"#;

fn exercise(root: &Path) {
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"type":"module","name":"shop","dependencies":{"widgets":"1.0.0"},
        "exports":{".":{"types":"./dist/index.d.ts","import":"./dist/index.js"}},
        "tangi":{"emit":"js","outDir":"dist"}}"#,
    )
    .unwrap();
    fs::write(root.join("src/index.tg"), SOURCE).unwrap();
    ok(tangi(root, &["build"]));
    let map: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join("dist/index.js.map")).unwrap()).unwrap();
    assert_eq!(map["sources"][0], "../src/index.tg");
    assert!(
        map["sourcesContent"].is_null()
            || map["sourcesContent"]
                .as_array()
                .is_some_and(|entries| entries.iter().all(serde_json::Value::is_null))
    );
    assert!(!map["mappings"].as_str().unwrap().is_empty());

    fs::write(
        root.join("consumer.ts"),
        r#"import { total } from "shop";
import { price } from "widgets/price";
import { discount } from "widgets/private/public";
// @ts-expect-error The more specific null export hides an existing file.
type Hidden = typeof import("widgets/private/secret");
if (false) {
  // @ts-expect-error The Tangi declaration keeps the numeric argument.
  total("5");
  // @ts-expect-error The emitted result is numeric, not any.
  const text: string = total(5);
}
const result: number = total(5);
if (result !== 9 || result !== price(5) - discount(5)) throw Error("wrong export");
"#,
    )
    .unwrap();
    tsc(root, "consumer.ts", false);
    run(root);
    ok(Command::new("bun")
        .current_dir(root)
        .arg("dist/consumer.js")
        .output()
        .unwrap());
    fs::write(
        root.join("blocked.tg"),
        SOURCE.replace("widgets/price", "widgets/private/secret"),
    )
    .unwrap();
    let rejected = tangi(root, &["check", "blocked.tg", "--diagnostics-json"]);
    assert_eq!(rejected.status.code(), Some(1));
    let diagnostics = String::from_utf8_lossy(&rejected.stderr);
    assert!(
        diagnostics.lines().any(|line| {
            (line.contains("E059") || line.contains("TS2307"))
                && line.contains("widgets/private/secret")
        }),
        "{rejected:?}"
    );
    ok(Command::new("node")
        .current_dir(root)
        .args([
            "--input-type=module",
            "-e",
            r#"import assert from 'node:assert/strict';
await assert.rejects(import('widgets/private/secret'), {code: 'ERR_PACKAGE_PATH_NOT_EXPORTED'});"#,
        ])
        .output()
        .unwrap());
}

#[test]
fn exact_exception_beats_private_pattern_which_beats_public_glob() {
    let workspace = tempfile::tempdir().unwrap();
    let sdk = workspace.path().join("widgets");
    package(&sdk, "widgets", false);
    fs::write(
        sdk.join("package.json"),
        r#"{"name":"widgets","type":"module","version":"1.0.0","files":["dist"],"exports":{
          "./*":{"types":"./dist/*.d.ts","import":"./dist/*.js"},
          "./private/*":null,"./private/public":"./dist/index.js"}}"#,
    )
    .unwrap();
    fs::create_dir_all(sdk.join("src/private")).unwrap();
    fs::write(
        sdk.join("src/index.ts"),
        "export const discount = (n: number) => n / 5;\nexport * from './price.js';\nexport * as hidden from './private/secret.js';",
    )
    .unwrap();
    for path in ["price", "private/secret"] {
        fs::write(
            sdk.join(format!("src/{path}.ts")),
            "export const price = (n: number) => n * 2;",
        )
        .unwrap();
    }
    tsc(&sdk, "src/index.ts", true);
    let linked = workspace.path().join("linked");
    fs::create_dir_all(linked.join("node_modules")).unwrap();
    symlink(&sdk, linked.join("node_modules/widgets")).unwrap();
    exercise(&linked);

    let clean = tempfile::tempdir().unwrap();
    install(&pack(&sdk), clean.path(), "widgets");
    workspace.close().unwrap();
    exercise(clean.path());
}
