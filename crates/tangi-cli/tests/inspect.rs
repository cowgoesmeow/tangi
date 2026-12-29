use serde_json::Value;
use std::process::{Command, Output};

fn inspect(root: &std::path::Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root)
        .args(["inspect", "--json"])
        .args(args)
        .output()
        .unwrap()
}

fn record(output: &Output) -> Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn checks_the_lexical_scope_without_running_the_project() {
    let root = tempfile::tempdir().unwrap();
    let source = "// λ\nfn double(n: number): number { n + n }\nfn title(s: string): string { s }\nconst amount: number = 23\nconst total = double(amount)\n";
    std::fs::write(root.path().join("main.tg"), source).unwrap();
    std::fs::write(root.path().join("package.json"),r#"{"scripts":{"prepare":"touch executed","preinstall":"touch executed","build":"touch executed"}}"#).unwrap();
    let at = source.find("23").unwrap().to_string();
    let args = ["main.tg", "--at", &at];
    let output = inspect(root.path(), &args);
    let info = record(&output);
    assert_eq!(output.stdout, inspect(root.path(), &args).stdout);
    assert_eq!(info["expression"]["expected"], "number");
    assert_eq!(info["expression"]["actual"], "number");
    let functions = info["expression"]["functions"].as_object().unwrap();
    assert!(functions.contains_key("double") && !functions.contains_key("title"));
    assert_eq!(
        info["declarations"][2]["uses"][0]["start"],
        source.rfind("amount").unwrap()
    );
    assert_eq!(
        record(&inspect(root.path(), &["--capabilities"]))["schema"],
        1
    );
    assert!(!root.path().join("executed").exists());
    assert!(!root.path().join(".tangi").exists());
    assert!(
        !inspect(root.path(), &["main.tg", "--at", "4"])
            .status
            .success()
    );
}

#[test]
fn repair_is_revision_bound_checked_and_idempotent() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("main.tg");
    let source = "// 雪\nexport fn value(): Option<number> { Some(1?) }\n";
    std::fs::write(&file, source).unwrap();
    let query = || record(&inspect(root.path(), &["main.tg"]));
    let preview = query();
    assert_eq!(preview["ok"], false);
    assert_eq!(preview["diagnostics"][0]["declaration"], "value");
    assert!(preview["diagnostics"][0]["cause"].is_string());
    assert_eq!(preview["edits"][0]["start"], source.find('?').unwrap());
    let apply = |record: &Value| {
        inspect(
            root.path(),
            &["main.tg", "--apply", record["revision"].as_str().unwrap()],
        )
    };
    let changed = source.replace('1', "2");
    std::fs::write(&file, &changed).unwrap();
    assert!(!apply(&preview).status.success());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), changed);
    let applied = record(&apply(&query()));
    assert_eq!(applied["applied"], true);
    assert_eq!(query()["ok"], true);
    assert_eq!(record(&apply(&applied))["applied"], false);
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        changed.replace('?', "")
    );
    let partial = format!("{source}const broken: string = 1\n");
    std::fs::write(&file, &partial).unwrap();
    assert!(!apply(&query()).status.success());
    assert_eq!(std::fs::read_to_string(file).unwrap(), partial);
}

#[cfg(unix)]
#[test]
fn inspection_refuses_symlinked_parents_and_out_of_scope_paths() {
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("main.tg"), "const count = 1\n").unwrap();
    std::os::unix::fs::symlink(outside.path(), root.path().join("linked")).unwrap();
    for arg in [
        "linked/main.tg",
        "../main.tg",
        outside.path().join("main.tg").to_str().unwrap(),
    ] {
        assert!(!inspect(root.path(), &[arg]).status.success());
    }
}
