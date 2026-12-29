//! Task 218: real CLI emission, strict TypeScript consumers and runtime field presence.
use std::{fs, path::Path, process::Command};

fn checked(command: &mut Command) {
    let output = command.output().expect("execute boundary audit");
    assert!(output.status.success(), "{command:?}\n{output:?}");
}

#[test]
fn nullable_fields_preserve_falsy_payloads_and_distinguish_omission_from_clear() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    for (name, source) in [
        ("package.json", "{\"type\":\"commonjs\"}"),
        ("wire.ts", include_str!("nullable_boundary/wire.ts")),
        ("main.tg", include_str!("nullable_boundary/main.tg")),
        ("driver.ts", include_str!("nullable_boundary/driver.ts")),
    ] {
        fs::write(root.join(name), source).unwrap();
    }
    let modules = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../node_modules");
    let path = std::env::var_os("PATH").unwrap();
    let paths = std::iter::once(modules.join(".bin")).chain(std::env::split_paths(&path));
    checked(
        Command::new(env!("CARGO_BIN_EXE_tangi"))
            .current_dir(root)
            .env("PATH", std::env::join_paths(paths).unwrap())
            .args(["build", "main.tg", "--out-dir", "."]),
    );
    let emitted = fs::read_to_string(root.join("main.ts")).unwrap();
    assert!(!emitted.contains("@ts-nocheck"), "{emitted}");
    checked(
        Command::new("node")
            .current_dir(root)
            .arg(modules.join("typescript/bin/tsc"))
            .args([
                "--strict",
                "--exactOptionalPropertyTypes",
                "--noEmitOnError",
                "--target",
                "es2022",
                "--module",
                "node16",
                "--outDir",
                "dist",
                "driver.ts",
            ]),
    );
    checked(Command::new("node").current_dir(root).arg("dist/driver.js"));
}
