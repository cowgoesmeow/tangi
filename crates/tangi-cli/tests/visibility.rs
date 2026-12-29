use std::fs;
use std::process::{Command, Output};

use serde_json::Value;

const RULE: &str = include_str!("../../../examples/visibility/visibility.tg");

fn run(root: &std::path::Path, args: &[&str], success: bool) -> Output {
    let output = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    assert_eq!(
        output.status.success(),
        success,
        "{args:?}\n{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

#[test]
#[ignore = "requires Z3, Node and Bun"]
fn visibility_preserves_omission_and_applies_explicit_false() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let path = root.join("privacy.tg");
    fs::write(&path, RULE).unwrap();
    run(root, &["fmt", "privacy.tg"], true);
    run(root, &["fmt", "--check", "privacy.tg"], true);
    run(root, &["check", "privacy.tg"], true);
    run(root, &["build", "privacy.tg"], true);
    for host in ["bun", "node"] {
        run(
            root,
            &["test", "privacy.tg", "--host", host, "--seed", "73"],
            true,
        );
    }
    let report = run(root, &["verify", "privacy.tg", "--json"], true);
    let report: Value = serde_json::from_slice(&report.stdout).unwrap();
    let results = report["results"].as_array().unwrap();
    for name in [
        "choose",
        "updateVisibility",
        "updating settings twice is idempotent",
    ] {
        assert!(
            results
                .iter()
                .any(|entry| entry["name"] == name && entry["outcome"]["status"] == "proved"),
            "{report}"
        );
    }
    let emitted = fs::read_to_string(root.join(".tangi/privacy.ts")).unwrap();
    assert!(!emitted.contains("__tangi_register") && !emitted.contains("$pGenerate"));
    let script = r#"
import { updateVisibility } from './.tangi/privacy.ts';
import assert from 'node:assert/strict';
const keys = ['showEmail', 'showPhone', 'showLocation'];
const records = values => values.flatMap(showEmail => values.flatMap(showPhone => values.map(showLocation => ({ showEmail, showPhone, showLocation }))));
for (const current of records([false, true])) for (const patch of records([undefined, false, true])) {
    const expected = Object.fromEntries(keys.map(k => [k, patch[k] ?? current[k]]));
    const actual = updateVisibility(Object.freeze(current), Object.freeze(patch));
    assert.deepEqual(actual, expected);
    assert.deepEqual(updateVisibility(actual, patch), expected);
}"#;
    assert!(
        Command::new("bun")
            .current_dir(root)
            .args(["-e", script])
            .status()
            .unwrap()
            .success()
    );

    fs::write(root.join("trusted.tg"), RULE).unwrap();
    let broken = RULE.replace(
        "choose(patch.showEmail, current.showEmail)",
        "choose(patch.showEmail, false)",
    );
    fs::write(&path, broken).unwrap();
    let proof = run(
        root,
        &["prove", "privacy.tg", "updateVisibility", "--json"],
        false,
    );
    let proof: Value = serde_json::from_slice(&proof.stdout).unwrap();
    let outcome = &proof["outcome"];
    assert_eq!(outcome["status"], "counterexample", "{proof}");
    assert_eq!(outcome["inputs"]["current"]["showEmail"], true, "{proof}");
    assert_eq!(outcome["result"]["showEmail"], false, "{proof}");
    let failure = run(root, &["test", "privacy.tg", "--seed", "73"], false);
    let log = format!(
        "{}{}",
        String::from_utf8_lossy(&failure.stdout),
        String::from_utf8_lossy(&failure.stderr)
    );
    assert!(log.contains("ensures") && log.contains("minimal="), "{log}");

    fs::write(
        &path,
        RULE.replace("result.showEmail == current.showEmail", "true"),
    )
    .unwrap();
    let changed = run(
        root,
        &[
            "prove",
            "privacy.tg",
            "updateVisibility",
            "--against",
            "trusted.tg",
            "--json",
        ],
        false,
    );
    let changed: Value = serde_json::from_slice(&changed.stdout).unwrap();
    assert_eq!(
        changed["outcome"]["status"], "specification_changed",
        "{changed}"
    );
}
