use std::process::Command;

#[test]
fn measurements_follow_actual_work_without_polluting_artifacts() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("main.tg");
    std::fs::write(&file, "export const n = 1\ntest \"one\" { assert n == 1 }").unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_tangi"))
            .current_dir(root.path())
            .args(args)
            .output()
            .unwrap()
    };
    let profile = |args: &[&str], success| {
        let out = run(args);
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.success(), success, "{err}");
        let json = err
            .lines()
            .find_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .unwrap_or_else(|| panic!("{err}"));
        assert_eq!(json["command"], args[0]);
        assert_eq!(json["success"], success);
        assert!(json["total_ms"].as_f64().unwrap() > 0.0);
        (out.stdout, json["phases_ms"].clone())
    };
    let (_, check) = profile(&["check", "--timings=json", "main.tg"], true);
    for phase in ["parse", "resolve", "check"] {
        assert!(check[phase].as_f64().unwrap() > 0.0);
    }
    // Check validates generated bodies in memory, without writing artifacts.
    assert!(check["codegen"].as_f64().unwrap() > 0.0);
    let (body, build) = profile(
        &["build", "main.tg", "--emit-stdout", "--timings=json"],
        true,
    );
    assert_eq!(body, run(&["build", "main.tg", "--emit-stdout"]).stdout);
    for phase in ["codegen", "emit"] {
        assert!(build[phase].as_f64().unwrap() > 0.0);
    }
    let (_, test) = profile(&["test", "main.tg", "--timings=json"], true);
    assert!(test["host"].as_f64().unwrap() > 0.0);
    let human = run(&["check", "--timings", "main.tg"]);
    assert!(String::from_utf8_lossy(&human.stderr).contains("Timings: check"));
    std::fs::write(file, "let n = ").unwrap();
    let (_, invalid) = profile(&["build", "main.tg", "--timings=json"], false);
    assert!(invalid["parse"].as_f64().unwrap() > 0.0);
    assert_eq!(invalid["emit"], 0.0);

    std::fs::write(root.path().join("main.tg"), "test \"host\" { assert true }").unwrap();
    let config = root.path().join("tangi.jsonc");
    std::fs::write(&config, r#"{"environments":{"a":{"runtime":"node","include":["main.tg"]},"b":{"runtime":"bun","include":["main.tg"]}}}"#).unwrap();
    let (_, ambiguous) = profile(&["check", "main.tg", "--timings=json"], false);
    assert!(ambiguous["check"].as_f64().unwrap() > 0.0);
    std::fs::write(config, r#"{"runtime":"worker"}"#).unwrap();
    std::fs::write(
        root.path().join("host.mjs"),
        "process.stderr.write('unterminated'); process.exitCode = 1;",
    )
    .unwrap();
    let (_, rejected) = profile(
        &[
            "test",
            "main.tg",
            "--browser-harness",
            "host.mjs",
            "--timings=json",
        ],
        false,
    );
    assert!(rejected["host"].as_f64().unwrap() > 0.0);
}

fn build_profile(root: &std::path::Path) -> serde_json::Value {
    let output = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root)
        .args([
            "build",
            "src",
            "--emit",
            "js",
            "--out-dir",
            "dist",
            "--timings=json",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stderr)
        .lines()
        .find_map(|line| serde_json::from_str(line).ok())
        .unwrap()
}

#[test]
fn cache_attribution_distinguishes_standalone_hits_from_configured_builds() {
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("package.json"), r#"{"type":"module"}"#).unwrap();
    let source = "export fn value(): number { 1 }\n";
    fs::write(root.join("src/main.tg"), source).unwrap();
    let first = build_profile(root);
    assert_eq!(first["counters"]["standalone_hits"], 0);
    assert!(first["phases_ms"]["native_full_emit"].as_f64().unwrap() > 0.0);
    assert_eq!(first["counters"]["written_files"], 4);
    assert_eq!(
        first["paths"]["ownership_checked"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    let hit = build_profile(root);
    assert_eq!(hit["counters"]["standalone_hits"], 1);
    assert_eq!(hit["counters"]["source_bytes_hashed"], source.len());
    assert_eq!(hit["counters"]["written_files"], 0);
    assert_eq!(
        hit["paths"]["ownership_checked"].as_array().unwrap().len(),
        4
    );
    assert!(hit["paths"].get("checked").is_none());
    assert!(hit["paths"].get("emitted").is_none());
    assert!(hit["phases_ms"]["cache_inventory"].as_f64().unwrap() > 0.0);
    fs::write(root.join("tangi.jsonc"), r#"{"runtime":"es"}"#).unwrap();
    let configured = build_profile(root);
    assert_eq!(configured["counters"]["standalone_context_rejected"], 1);
    assert_eq!(configured["counters"]["standalone_hits"], 0);
    assert_eq!(configured["paths"]["checked"].as_array().unwrap().len(), 1);
    assert_eq!(configured["paths"]["emitted"].as_array().unwrap().len(), 1);
    let covered: f64 = configured["main_thread_ms"]
        .as_object()
        .unwrap()
        .values()
        .map(|ms| ms.as_f64().unwrap())
        .sum();
    let accounted = covered + configured["unattributed_ms"].as_f64().unwrap();
    assert!((accounted - configured["total_ms"].as_f64().unwrap()).abs() < 0.000001);
}

#[test]
fn preserving_host_imports_checks_the_graph_but_emits_only_tangi_roots() {
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("package.json"), r#"{"type":"module"}"#).unwrap();
    fs::write(root.join("src/host.ts"), "export const n = 1;").unwrap();
    fs::write(
        root.join("src/main.tg"),
        "import { n } from \"./host\"\nexport fn value(): number { n }\n",
    )
    .unwrap();
    let profile = build_profile(root);
    for phase in [
        "native_diagnostics",
        "native_declarations",
        "native_javascript",
    ] {
        assert!(profile["phases_ms"][phase].as_f64().unwrap() > 0.0);
    }
    assert_eq!(profile["counters"]["written_files"], 4);
    assert!(!root.join("dist/host.js").exists());
    assert!(!root.join("dist/host.d.ts").exists());
}

fn output_snapshot(
    root: &std::path::Path,
    names: &[&str],
) -> Vec<(Vec<u8>, std::time::SystemTime)> {
    names
        .iter()
        .map(|name| {
            let path = root.join(name);
            (
                std::fs::read(&path).unwrap(),
                std::fs::metadata(path).unwrap().modified().unwrap(),
            )
        })
        .collect()
}

#[test]
fn unchanged_builds_and_warm_checks_preserve_contents_and_modification_times() {
    use std::fs;
    for mode in ["ts", "js"] {
        for configured in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            fs::create_dir(root.join("src")).unwrap();
            fs::write(root.join("package.json"), r#"{"type":"module"}"#).unwrap();
            fs::write(
                root.join("src/main.tg"),
                "export fn value(): number { 1 }\n",
            )
            .unwrap();
            if configured {
                fs::write(root.join("tangi.jsonc"), r#"{"runtime":"es"}"#).unwrap();
            }
            let build = || {
                let output = Command::new(env!("CARGO_BIN_EXE_tangi"))
                    .current_dir(root)
                    .args(["build", "src", "--emit", mode, "--out-dir", "dist"])
                    .output()
                    .unwrap();
                assert!(
                    output.status.success(),
                    "{}",
                    String::from_utf8_lossy(&output.stderr)
                );
            };
            build();
            let names: &[&str] = if mode == "js" {
                &[
                    "main.js",
                    "main.d.ts",
                    "main.js.map",
                    ".tangi-manifest.json",
                ]
            } else {
                &["src/main.ts", "src/main.d.tg.ts", ".tangi-manifest.json"]
            };
            let before = output_snapshot(&root.join("dist"), names);
            build();
            assert_eq!(
                before,
                output_snapshot(&root.join("dist"), names),
                "{mode}, configured={configured}"
            );
            for _ in 0..2 {
                let checked = Command::new(env!("CARGO_BIN_EXE_tangi"))
                    .current_dir(root)
                    .args(["check", "src"])
                    .output()
                    .unwrap();
                assert!(
                    checked.status.success(),
                    "{}",
                    String::from_utf8_lossy(&checked.stderr)
                );
                assert_eq!(before, output_snapshot(&root.join("dist"), names));
            }
        }
    }
}

#[test]
fn private_body_and_public_signature_edits_report_distinct_work_sets() {
    use std::{collections::BTreeSet, fs, path::PathBuf};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("package.json"), r#"{"type":"module"}"#).unwrap();
    let dependency = root.join("src/dependency.tg");
    let consumer = root.join("src/consumer.tg");
    fs::write(&dependency, "export fn value(): number { 1 }\n").unwrap();
    fs::write(
        &consumer,
        "import { value } from \"./dependency\"\nexport fn run(): number { value() }\n",
    )
    .unwrap();
    build_profile(root);
    let consumer_files = [
        "consumer.js",
        "consumer.d.ts",
        "consumer.js.map",
        "consumer.d.ts.map",
    ];
    let before = output_snapshot(&root.join("dist"), &consumer_files);
    let paths = |profile: &serde_json::Value, work| -> BTreeSet<PathBuf> {
        profile["paths"][work]
            .as_array()
            .into_iter()
            .flatten()
            .map(|path| PathBuf::from(path.as_str().unwrap()))
            .collect()
    };
    fs::write(&dependency, "export fn value(): number { 2 }\n").unwrap();
    let body = build_profile(root);
    assert_eq!(
        paths(&body, "read"),
        BTreeSet::from([dependency.clone(), consumer.clone()])
    );
    assert_eq!(
        paths(&body, "checked"),
        BTreeSet::from([dependency.clone()])
    );
    assert_eq!(
        paths(&body, "emitted"),
        BTreeSet::from([dependency.clone()])
    );
    assert_eq!(before, output_snapshot(&root.join("dist"), &consumer_files));
    fs::write(&dependency, "export fn value(): string { \"new\" }\n").unwrap();
    fs::write(
        &consumer,
        "import { value } from \"./dependency\"\nexport fn run(): string { value() }\n",
    )
    .unwrap();
    let signature = build_profile(root);
    let both = BTreeSet::from([dependency, consumer]);
    assert_eq!(paths(&signature, "read"), both);
    assert_eq!(paths(&signature, "checked"), both);
    assert_eq!(paths(&signature, "emitted"), both);
    assert_eq!(signature["counters"]["standalone_signature_rejected"], 1);
    assert!(
        fs::read_to_string(root.join("dist/consumer.d.ts"))
            .unwrap()
            .contains("string")
    );
    let run = Command::new("node")
        .current_dir(root)
        .args([
            "--input-type=module",
            "-e",
            "import { run } from './dist/consumer.js'; console.log(run());",
        ])
        .output()
        .unwrap();
    assert!(run.status.success(), "{run:?}");
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "new");
}
