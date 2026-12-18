//! Executable artifacts are cached only in a private, OS-owned namespace.
//! Project-local generated files are never cache inputs.
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use floe_core::build::cache::{CacheStore, ModuleInterface};
use serde_json::{Value, json};

pub(super) struct Cache {
    path: PathBuf,
    context: String,
}

impl Cache {
    pub(super) fn new(root: &Path, file: &Path, source: &str, cases: &[Value]) -> Option<Self> {
        // Ambient types, aliases, packages and configuration have negative
        // resolution dependencies. Keep those graphs on the fresh path.
        if !closed_project(root) {
            return None;
        }
        let identity = CacheStore::project_fingerprint(root)?;
        let context = json!([identity, root, file, source, cases]).to_string();
        // One slot per source path: edits and filter changes replace the old
        // revision instead of growing an unbounded history of executable code.
        let slot = json!([root, file]).to_string();
        let name = format!("{:016x}.json", ModuleInterface::fingerprint(slot.as_bytes()));
        Some(Self { path: directory()?.join(name), context })
    }

    pub(super) fn load(&self) -> Option<BTreeMap<PathBuf, String>> {
        let bytes = read_private(&self.path)?;
        let record: Value = serde_json::from_slice(&bytes).ok()?;
        if record["context"].as_str()? != self.context {
            return None;
        }
        let payload = record["payload"].as_str()?;
        if record["fingerprint"].as_u64()? != ModuleInterface::fingerprint(payload.as_bytes()) {
            return None;
        }
        let files: BTreeMap<PathBuf, String> = serde_json::from_str(payload).ok()?;
        if files.keys().any(|path| {
            path.as_os_str().is_empty()
                || path.components().any(|part| {
                    !matches!(part, Component::Normal(name) if name != "node_modules")
                })
        }) || !files.contains_key(Path::new("manifest.json")) {
            return None;
        }
        Some(files)
    }

    pub(super) fn save(&self, files: &BTreeMap<PathBuf, String>) -> Option<()> {
        let payload = serde_json::to_string(files).ok()?;
        let record = json!({"context": self.context, "payload": payload,
            "fingerprint": ModuleInterface::fingerprint(payload.as_bytes())});
        let parent = self.path.parent()?;
        let mut temporary = tempfile::NamedTempFile::new_in(parent).ok()?;
        use std::io::Write;
        temporary.write_all(record.to_string().as_bytes()).ok()?;
        temporary.persist(&self.path).ok()?;
        Some(())
    }
}

#[cfg(target_os = "linux")]
fn directory() -> Option<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    let uid = std::fs::metadata("/proc/self").ok()?.uid();
    let path = PathBuf::from(format!("/tmp/floe-native-cache-{uid}"));
    match std::fs::DirBuilder::new().mode(0o700).create(&path) {
        Ok(()) => (),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => (),
        Err(_) => return None,
    }
    let metadata = std::fs::symlink_metadata(&path).ok()?;
    (metadata.is_dir() && metadata.uid() == uid && metadata.mode() & 0o777 == 0o700)
        .then_some(path)
}

#[cfg(not(target_os = "linux"))]
fn directory() -> Option<PathBuf> {
    None
}

#[cfg(target_os = "linux")]
fn read_private(path: &Path) -> Option<Vec<u8>> {
    use std::io::Read;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    // O_NOFOLLOW: do not follow a substituted artifact symlink. The parent
    // directory has already been checked and cannot be changed by other users.
    let mut file = std::fs::OpenOptions::new().read(true).custom_flags(0x20000).open(path).ok()?;
    let metadata = file.metadata().ok()?;
    let uid = std::fs::metadata("/proc/self").ok()?.uid();
    if !metadata.is_file() || metadata.uid() != uid || metadata.mode() & 0o077 != 0
        || metadata.nlink() != 1 || metadata.len() > 16 * 1024 * 1024
    {
        return None;
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

#[cfg(not(target_os = "linux"))]
fn read_private(_path: &Path) -> Option<Vec<u8>> {
    None
}

pub(super) fn closed_project(root: &Path) -> bool {
    root.ancestors().all(|directory| {
        ["node_modules", "tsconfig.json", "floe.config.fl"]
            .iter()
            .all(|name| !directory.join(name).exists())
    })
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    fn fixture(directory: &Path) -> Cache {
        Cache {
            path: directory.join("suite.json"),
            context: "source, compiler and selected cases".into(),
        }
    }

    #[test]
    fn corrupt_or_stale_artifacts_are_misses() {
        let directory = tempfile::tempdir().unwrap();
        let cache = fixture(directory.path());
        let files = BTreeMap::from([
            (PathBuf::from("manifest.json"), "{}".into()),
            (PathBuf::from("suite.ts"), "export const answer = 42;".into()),
        ]);
        cache.save(&files).unwrap();
        assert_eq!(cache.load(), Some(files));
        let mut stale = fixture(directory.path());
        stale.context.push_str("changed source");
        assert!(stale.load().is_none());
        let mut record: Value = serde_json::from_slice(&std::fs::read(&cache.path).unwrap()).unwrap();
        record["payload"] = json!("{\"manifest.json\":\"{}\",\"suite.ts\":\"throw 1\"}");
        std::fs::write(&cache.path, record.to_string()).unwrap();
        assert!(cache.load().is_none());
        std::fs::write(&cache.path, b"{truncated").unwrap();
        assert!(cache.load().is_none());
    }

    #[test]
    fn unsafe_paths_and_nonprivate_files_are_not_reused() {
        use std::os::unix::fs::PermissionsExt;
        let directory = tempfile::tempdir().unwrap();
        let cache = fixture(directory.path());
        for path in ["../escape.mjs", "/absolute.mjs", "node_modules/package/index.js"] {
            cache.save(&BTreeMap::from([
                (PathBuf::from("manifest.json"), "{}".into()),
                (PathBuf::from(path), "throw 1".into()),
            ])).unwrap();
            assert!(cache.load().is_none(), "{path}");
        }
        cache.save(&BTreeMap::from([(PathBuf::from("manifest.json"), "{}".into())])).unwrap();
        std::fs::set_permissions(&cache.path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(cache.load().is_none());
        let target = directory.path().join("target");
        std::fs::rename(&cache.path, &target).unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::os::unix::fs::symlink(&target, &cache.path).unwrap();
        assert!(cache.load().is_none());
    }
}
