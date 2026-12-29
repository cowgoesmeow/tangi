use std::{fs, path::Path, process::Command};

use serde_json::Value;

fn query(root: &Path, args: &[&str]) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root)
        .args(args)
        .arg("--json")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn offline_reference_prioritizes_signatures_and_pages_language_examples() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("package.json"), "invalid, must not read").unwrap();
    let lookup = |q, offset| query(root, &["docs", q, "--limit", "1", "--offset", offset]);
    let first = lookup("promise.retry", "0");
    let text = first["results"][0]["text"].as_str().unwrap();
    assert!(
        text.starts_with("Promise.retry(")
            && text.contains("AbortSignal")
            && text.contains("Promise<"),
        "{text}"
    );
    assert_eq!(first["next"], 1);
    assert!(
        lookup("promise.retry", "1")["results"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Promise.retry(read, 2)")
    );
    assert_ne!(lookup("promise.retry", "1")["results"], first["results"]);
    assert!(
        lookup("Result and Option", "0")["results"][0]["text"]
            .as_str()
            .unwrap()
            .contains("fn divide")
    );
    assert_eq!(
        lookup("no-such-identifier", "0")["results"],
        serde_json::json!([])
    );
}

#[test]
fn scoped_diagnostics_do_not_grant_repair_authority_or_hide_file_failure() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut source = String::from("const price = 3\nexport const invalid: string = 42\n");
    for i in 0..30 {
        source.push_str(&format!("export const total{i} = price + {i}\n"));
    }
    fs::write(root.join("main.tg"), source).unwrap();
    let record = query(root, &["inspect", "main.tg", "--symbol", "price"]);
    assert_eq!(record["ok"], false);
    assert_eq!(record["useCount"], 30);
    assert_eq!(record["uses"].as_array().unwrap().len(), 16);
    assert_eq!(record["diagnostics"], serde_json::json!([]));
    assert!(record.get("revision").is_none() && record.get("edits").is_none());
    let bad = query(root, &["inspect", "main.tg", "--symbol", "invalid"]);
    assert_eq!(bad["diagnostics"][0]["declaration"], "invalid");
}

#[test]
fn switching_source_disclosure_invalidates_build_cache_in_both_directions() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("src")).unwrap();
    let source = "// private source marker\nexport fn double(n: number): number { n + n }\n";
    fs::write(root.join("src/main.tg"), source).unwrap();
    for setting in ["0", "1", "1", "0", "1", "true"] {
        let output = Command::new(env!("CARGO_BIN_EXE_tangi"))
            .current_dir(root)
            .env("TANGI_INLINE_SOURCES", setting)
            .args(["build", "src", "--out-dir", "dist", "--emit", "js"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let raw = fs::read_to_string(root.join("dist/main.js.map")).unwrap();
        let map: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(
            raw.contains("private source marker"),
            setting == "1",
            "{raw}"
        );
        assert_eq!(map["sources"][0], "../src/main.tg");
        assert!(!map["mappings"].as_str().unwrap().is_empty());
    }
}
