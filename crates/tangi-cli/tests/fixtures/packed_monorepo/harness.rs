use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

pub fn ok(output: Output) {
    assert!(
        output.status.success(),
        "{}\n{}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

pub fn tangi(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root)
        .args(args)
        .output()
        .unwrap()
}

pub fn tsc(root: &Path, entry: &str, declarations: bool) {
    let compiler =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../node_modules/typescript/bin/tsc");
    let mut command = Command::new("node");
    command.current_dir(root).arg(compiler).args([
        "--strict",
        "--exactOptionalPropertyTypes",
        "--noUncheckedIndexedAccess",
        "--target",
        "es2022",
        "--module",
        "nodenext",
        "--outDir",
        "dist",
    ]);
    if declarations {
        command.arg("--declaration");
    } else {
        // NodeNext needs an explicit project root for package self-references.
        command.args(["--rootDir", "."]);
    }
    ok(command.arg(entry).output().unwrap());
}

pub fn package(root: &Path, name: &str, tangi_package: bool) {
    fs::create_dir_all(root.join("src")).unwrap();
    let mut manifest = serde_json::json!({
        "name": name, "version": "1.0.0", "type": "module", "files": ["dist"],
        "exports": {".": {"types": "./dist/index.d.ts", "import": "./dist/index.js"}}
    });
    if tangi_package {
        manifest["tangi"] = serde_json::json!({"emit": "js", "outDir": "dist"});
        manifest["dependencies"] = serde_json::json!({"@qualification/sdk": "1.0.0"});
    }
    fs::write(root.join("package.json"), manifest.to_string()).unwrap();
}

pub fn pack(root: &Path) -> PathBuf {
    let output = Command::new("npm")
        .current_dir(root)
        .args(["pack", "--ignore-scripts", "--json", "--offline"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let result: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let files = result[0]["files"].as_array().unwrap();
    for file in files {
        let path = file["path"].as_str().unwrap();
        assert!(
            path == "package.json" || path.starts_with("dist/"),
            "unexpected packed source: {path}"
        );
        assert!(
            !path.ends_with(".tg") && (!path.ends_with(".ts") || path.ends_with(".d.ts")),
            "packed source: {path}"
        );
    }
    for extension in ["js", "d.ts"] {
        assert!(
            files
                .iter()
                .any(|file| file["path"] == format!("dist/index.{extension}"))
        );
    }
    root.join(result[0]["filename"].as_str().unwrap())
}

pub fn install(tarball: &Path, root: &Path, name: &str) {
    let target = root.join("node_modules").join(name);
    fs::create_dir_all(&target).unwrap();
    ok(Command::new("tar")
        .args(["-xzf"])
        .arg(tarball)
        .args(["--strip-components=1", "-C"])
        .arg(target)
        .output()
        .unwrap());
}

pub fn run(root: &Path) {
    ok(Command::new("node")
        .current_dir(root)
        .arg("dist/consumer.js")
        .output()
        .unwrap());
}

/// Compile and consume actual npm archives, with neither producer sources nor
/// workspace symlinks available to TypeScript or Node.
pub fn verify_packed_domain(sdk_source: &str, domain_source: &str, consumer_source: &str) {
    verify_packed_domain_files(sdk_source, &[("index.tg", domain_source)], consumer_source);
}

pub fn verify_packed_domain_files(
    sdk_source: &str,
    domain_sources: &[(&str, &str)],
    consumer_source: &str,
) {
    let workspace = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
    let sdk = workspace.path().join("sdk");
    let domain = workspace.path().join("domain");
    package(&sdk, "@qualification/sdk", false);
    package(&domain, "@app/domain", true);
    fs::write(sdk.join("src/index.ts"), sdk_source).unwrap();
    tsc(&sdk, "src/index.ts", true);
    let sdk_archive = pack(&sdk);
    install(&sdk_archive, &domain, "@qualification/sdk");
    for (name, source) in domain_sources {
        fs::write(domain.join("src").join(name), source).unwrap();
    }
    ok(tangi(&domain, &["build"]));
    ok(tangi(&domain, &["doctor", "--package"]));
    let domain_archive = pack(&domain);
    let consumer = tempfile::tempdir().unwrap();
    install(&sdk_archive, consumer.path(), "@qualification/sdk");
    install(&domain_archive, consumer.path(), "@app/domain");
    fs::write(
        consumer.path().join("package.json"),
        r#"{"name":"packed-domain-consumer","type":"module","dependencies":{"@qualification/sdk":"1.0.0","@app/domain":"1.0.0"}}"#,
    )
    .unwrap();
    fs::write(consumer.path().join("consumer.ts"), consumer_source).unwrap();
    workspace.close().unwrap();
    tsc(consumer.path(), "consumer.ts", false);
    run(consumer.path());
}
