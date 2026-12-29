use std::fs;
use std::path::Path;
use std::process::Command;

fn run(data: &Path, app: &str, args: &[&str], success: bool) {
    let output = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .env("XDG_DATA_HOME", data)
        .env("NVIM_APPNAME", app)
        .env("PATH", "")
        .args(args)
        .output()
        .unwrap();
    assert_eq!(output.status.success(), success, "{args:?}: {output:?}");
}

#[test]
fn offline_install_is_versioned_and_preserves_local_changes() {
    let data = tempfile::tempdir().unwrap();
    let app = if cfg!(windows) { "test-data" } else { "test" };
    let package = data.path().join(app).join("site/pack/tangi/start/tangi");
    let plugin = package.join("plugin/tangi.lua");
    let invoke = |args: &[&str], success| run(data.path(), "test", args, success);
    let check = &["install-neovim", "--check"];
    let install = &["install-neovim"];
    let remove = &["uninstall-neovim"];
    invoke(check, false);
    assert!(!package.exists());
    invoke(install, true);
    invoke(check, true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let _loaded = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(package.join("parser/tangi.dll"))
            .unwrap();
        invoke(remove, false);
        invoke(check, true);
    }
    let original = fs::read(&plugin).unwrap();
    let manifest = package.join(".tangi-managed");
    for version in ["0.28.0", "0.30.0"] {
        let mut inventory: serde_json::Value =
            serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
        inventory[0] = version.into();
        fs::write(&manifest, inventory.to_string()).unwrap();
        invoke(check, false);
        invoke(install, true);
        invoke(check, true);
    }
    fs::write(&plugin, "local override").unwrap();
    invoke(check, false);
    invoke(install, false);
    invoke(remove, false);
    assert_eq!(fs::read(&plugin).unwrap(), b"local override");
    fs::write(&plugin, original).unwrap();
    let extra = package.join("mine.lua");
    fs::write(&extra, "custom").unwrap();
    invoke(remove, false);
    fs::remove_file(extra).unwrap();
    invoke(remove, true);
    assert!(!package.exists());
    invoke(remove, true);
}

#[test]
fn unmanaged_packages_and_parent_traversal_are_rejected() {
    let data = tempfile::tempdir().unwrap();
    run(data.path(), "../bad", &["install-neovim"], false);
    let app = if cfg!(windows) { "test-data" } else { "test" };
    let package = data.path().join(app).join("site/pack/tangi/start/tangi");
    fs::create_dir_all(&package).unwrap();
    fs::write(package.join("custom.lua"), "keep").unwrap();
    for command in ["install-neovim", "uninstall-neovim"] {
        run(data.path(), "test", &[command], false);
    }
    assert_eq!(fs::read(package.join("custom.lua")).unwrap(), b"keep");
}
