use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, ensure};
use tangi_core::build::ModuleInterface;

const ASSETS: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/neovim.rs"));
const MARKER: &str = ".tangi-managed";
const VERSION: &str = env!("CARGO_PKG_VERSION");

fn destination() -> Result<PathBuf> {
    let app = PathBuf::from(env::var_os("NVIM_APPNAME").unwrap_or_else(|| "nvim".into()));
    ensure!(
        !app.as_os_str().is_empty() && app.components().all(|c| matches!(c, Component::Normal(_))),
        "NVIM_APPNAME must be a relative name without parent directories"
    );
    let data = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute());
    #[cfg(windows)]
    let data = data.or_else(|| env::var_os("LOCALAPPDATA").map(PathBuf::from));
    #[cfg(not(windows))]
    let data = data.or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join(".local/share")));
    let mut root = data
        .filter(|p| p.is_absolute())
        .context("cannot locate Neovim data directory")?
        .join(app);
    #[cfg(windows)]
    root.as_mut_os_string().push("-data");
    root.push("site/pack/tangi/start/tangi");
    super::publish::inspect(&root)?;
    Ok(root)
}

type Inventory = BTreeMap<PathBuf, u64>;

fn inventory(dir: &Path, root: &Path, entries: &mut Inventory) -> Result<()> {
    for item in fs::read_dir(dir)? {
        let item = item?;
        let path = item.path();
        let name = path.strip_prefix(root)?;
        let kind = item.file_type()?;
        if kind.is_dir() {
            inventory(&path, root, entries)?;
        } else {
            ensure!(kind.is_file(), "unexpected entry: {}", path.display());
            if name != Path::new(MARKER) {
                entries.insert(name.into(), ModuleInterface::fingerprint(&fs::read(path)?));
            }
        }
    }
    Ok(())
}

// Validate the installed version's own inventory, not the incoming version's.
// This also protects user additions when an older CLI rolls back a newer plugin.
fn owned(root: &Path) -> Result<(String, Inventory)> {
    let marker = root.join(MARKER);
    super::publish::inspect(&marker)?;
    let (version, expected): (String, Inventory) = serde_json::from_slice(
        &fs::read(&marker)
            .with_context(|| format!("refusing unmanaged package {}", root.display()))?,
    )?;
    let mut found = Inventory::new();
    inventory(root, root, &mut found)?;
    ensure!(
        found == expected,
        "modified or untracked Neovim files in {}; move them aside before retrying",
        root.display()
    );
    Ok((version, found))
}

fn lock(parent: &Path) -> Result<fs::File> {
    let path = parent.join(".tangi-install.lock");
    super::publish::inspect(&path)?;
    let file = fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)?;
    file.try_lock()
        .context("another Neovim installation is in progress")?;
    Ok(file)
}

pub(super) fn install(check: bool) -> Result<()> {
    let root = destination()?;
    let parent = root.parent().context("missing package parent")?;
    let _lock = if check {
        ensure!(root.is_dir(), "Neovim package absent: {}", root.display());
        None
    } else {
        fs::create_dir_all(parent)?;
        Some(lock(parent)?)
    };
    let expected: Inventory = ASSETS
        .iter()
        .map(|(name, bytes)| (PathBuf::from(name), ModuleInterface::fingerprint(bytes)))
        .collect();
    let exists = root.try_exists()?;
    if exists {
        let (version, found) = owned(&root)?;
        if version == VERSION && found == expected {
            println!(
                "Tangi {VERSION} for Neovim is current at {}",
                root.display()
            );
            return Ok(());
        }
        ensure!(
            !check,
            "stale Neovim package at {}; run tangi install-neovim",
            root.display()
        );
    }
    // Stage outside start/ so a running editor never discovers a partial plugin.
    let stage = tempfile::tempdir_in(parent.parent().context("missing pack directory")?)?;
    let next = stage.path().join("next");
    let old = stage.path().join("old");
    for (name, bytes) in ASSETS {
        let path = next.join(name);
        fs::create_dir_all(path.parent().context("invalid asset name")?)?;
        fs::write(path, bytes)?;
    }
    fs::write(next.join(MARKER), serde_json::to_vec(&(VERSION, expected))?)?;
    if exists {
        fs::rename(&root, &old).context("close Neovim before upgrading a loaded parser")?;
    }
    if let Err(error) = fs::rename(&next, &root) {
        if exists && let Err(restore) = fs::rename(&old, &root) {
            let _ = stage.keep();
            anyhow::bail!("{error}; restore {} manually: {restore}", old.display());
        }
        return Err(error.into());
    }
    stage.close()?;
    println!(
        "Installed Tangi {VERSION} at {}. Restart Neovim and run :checkhealth tangi.",
        root.display()
    );
    Ok(())
}

pub(super) fn uninstall() -> Result<()> {
    let root = destination()?;
    if root.try_exists()? {
        let parent = root.parent().context("missing package parent")?;
        let _lock = lock(parent)?;
        owned(&root)?;
        let stage = tempfile::tempdir_in(parent.parent().context("missing pack directory")?)?;
        let old = stage.path().join("old");
        fs::rename(&root, &old).context("close Neovim before removing a loaded parser")?;
        // Windows holds mapped DLLs open. Attempt that file first, while
        // the complete package can still be put back without reconstruction.
        #[cfg(windows)]
        if let Err(error) = fs::remove_file(old.join("parser/tangi.dll")) {
            if let Err(restore) = fs::rename(&old, &root) {
                let _ = stage.keep();
                anyhow::bail!("{error}; restore {} manually: {restore}", old.display());
            }
            return Err(error).context("close Neovim before removing a loaded parser");
        }
        stage.close()?;
        println!("Removed {}. Restart Neovim.", root.display());
    }
    Ok(())
}
