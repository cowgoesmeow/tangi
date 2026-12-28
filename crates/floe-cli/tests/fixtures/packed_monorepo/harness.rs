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

pub fn floe(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_floe"))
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

pub fn package(root: &Path, name: &str, floe_package: bool) {
    fs::create_dir_all(root.join("src")).unwrap();
    let mut manifest = serde_json::json!({
        "name": name, "version": "1.0.0", "type": "module", "files": ["dist"],
        "exports": {".": {"types": "./dist/index.d.ts", "import": "./dist/index.js"}}
    });
    if floe_package {
        manifest["floe"] = serde_json::json!({"emit": "js", "outDir": "dist"});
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
            !path.ends_with(".fl") && (!path.ends_with(".ts") || path.ends_with(".d.ts")),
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
