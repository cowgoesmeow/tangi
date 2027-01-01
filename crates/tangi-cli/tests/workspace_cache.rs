use std::{fs, path::Path, process::Command, time::SystemTime};

fn build(root: &Path) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root)
        .args(["build", "src", "--emit", "js", "--out-dir", "dist"])
        .output()
        .unwrap();
    let diagnostics = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(output.status.success(), "{diagnostics}");
    diagnostics
}

#[test]
fn warm_js_cache_replays_public_return_warning_and_restores_declaration_map() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("package.json"), "{\"type\":\"module\"}").unwrap();
    fs::write(root.join("src/main.tg"), "export fn value() { 1 }\n").unwrap();
    assert!(build(root).contains("W012"));
    let stamp = fs::read_dir(root.join(".tangi/cache"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("standalone-")
        })
        .expect("eligible warning-only cache");
    fs::File::open(&stamp)
        .unwrap()
        .set_modified(SystemTime::UNIX_EPOCH)
        .unwrap();
    let runtime = root.join("dist/main.js");
    let runtime_bytes = fs::read(&runtime).unwrap();
    let runtime_time = fs::metadata(&runtime).unwrap().modified().unwrap();
    assert!(build(root).contains("W012"));
    assert_eq!(
        fs::metadata(&stamp).unwrap().modified().unwrap(),
        SystemTime::UNIX_EPOCH
    );
    assert_eq!(
        fs::metadata(&runtime).unwrap().modified().unwrap(),
        runtime_time
    );
    let map = root.join("dist/main.d.ts.map");
    let declaration_map = fs::read(&map).unwrap();
    fs::remove_file(&map).unwrap();
    assert!(build(root).contains("W012"));
    assert_eq!(fs::read(&map).unwrap(), declaration_map);
    assert_eq!(fs::read(&runtime).unwrap(), runtime_bytes);
    assert_eq!(
        fs::metadata(&runtime).unwrap().modified().unwrap(),
        runtime_time
    );
}
