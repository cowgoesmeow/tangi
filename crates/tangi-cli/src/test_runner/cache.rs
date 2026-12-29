//! Executable artifacts are cached only in a private, OS-owned namespace.
//! Project-local generated files are never cache inputs.
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use serde_json::{Value, json};
use tangi_core::build::cache::{CacheStore, ModuleInterface};
use tangi_core::parser::ast::{ItemKind, Program};

const MAX_RECORD_BYTES: usize = 16 * 1024 * 1024;

fn checksum(context: &str, payload: &str) -> u64 {
    let hashes = [
        ModuleInterface::fingerprint(context.as_bytes()).to_le_bytes(),
        ModuleInterface::fingerprint(payload.as_bytes()).to_le_bytes(),
    ];
    ModuleInterface::fingerprint(hashes.as_flattened())
}

pub(super) fn closed_program(program: &Program) -> bool {
    !program
        .items
        .iter()
        .any(|item| matches!(item.kind, ItemKind::Import(_) | ItemKind::ReExport(_)))
}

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
        let context =
            serde_json::to_string(&("mapped-stacks", identity, root, file, source, cases)).ok()?;
        // One slot per source path: edits and filter changes replace the old
        // revision instead of growing an unbounded history of executable code.
        let slot = serde_json::to_vec(&(root, file)).ok()?;
        let name = format!("{:016x}.json", ModuleInterface::fingerprint(&slot));
        Some(Self {
            path: directory()?.join(name),
            context,
        })
    }

    pub(super) fn load(&self) -> Option<BTreeMap<PathBuf, String>> {
        let bytes = read_private(&self.path)?;
        let record: Value = serde_json::from_slice(&bytes).ok()?;
        if record["context"].as_str()? != self.context {
            return None;
        }
        let payload = record["payload"].as_str()?;
        if record["fingerprint"].as_u64()? != checksum(&self.context, payload) {
            return None;
        }
        let files: BTreeMap<PathBuf, String> = serde_json::from_str(payload).ok()?;
        if files.keys().any(|path| {
            path.as_os_str().is_empty()
                || path
                    .components()
                    .any(|part| !matches!(part, Component::Normal(name) if name != "node_modules"))
        }) || !files.contains_key(Path::new("manifest.json"))
        {
            return None;
        }
        Some(files)
    }

    pub(super) fn save(&self, files: &BTreeMap<PathBuf, String>) -> Option<()> {
        let payload = serde_json::to_string(files).ok()?;
        if payload.len().checked_add(self.context.len())? > MAX_RECORD_BYTES {
            return None;
        }
        let record = json!({"context": self.context, "payload": payload,
            "fingerprint": checksum(&self.context, &payload)})
        .to_string();
        if record.len() > MAX_RECORD_BYTES {
            return None;
        }
        let parent = self.path.parent()?;
        let mut temporary = tempfile::NamedTempFile::new_in(parent).ok()?;
        use std::io::Write;
        temporary.write_all(record.as_bytes()).ok()?;
        temporary.persist(&self.path).ok()?;
        Some(())
    }
}

#[cfg(target_os = "linux")]
fn directory() -> Option<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    let uid = std::fs::metadata("/proc/self").ok()?.uid();
    let path = PathBuf::from(format!("/tmp/tangi-native-cache-{uid}"));
    match std::fs::DirBuilder::new().mode(0o700).create(&path) {
        Ok(()) => (),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => (),
        Err(_) => return None,
    }
    let metadata = std::fs::symlink_metadata(&path).ok()?;
    (metadata.is_dir() && metadata.uid() == uid && metadata.mode() & 0o777 == 0o700).then_some(path)
}

#[cfg(not(target_os = "linux"))]
fn directory() -> Option<PathBuf> {
    None
}

#[cfg(target_os = "linux")]
fn read_private(path: &Path) -> Option<Vec<u8>> {
    use std::io::Read;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    // O_NOFOLLOW rejects substituted symlinks; O_NONBLOCK prevents a FIFO
    // from blocking before descriptor metadata can reject nonregular files.
    // The checked private parent cannot be changed by other users.
    const O_NOFOLLOW: i32 = 0x20000;
    const O_NONBLOCK: i32 = 0x800;
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(O_NOFOLLOW | O_NONBLOCK)
        .open(path)
        .ok()?;
    let metadata = file.metadata().ok()?;
    let uid = std::fs::metadata("/proc/self").ok()?.uid();
    if !metadata.is_file()
        || metadata.uid() != uid
        || metadata.mode() & 0o077 != 0
        || metadata.nlink() != 1
        || metadata.len() > MAX_RECORD_BYTES as u64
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
        ["node_modules", "tsconfig.json", "tangi.config.tg"]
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
            (
                PathBuf::from("suite.ts"),
                "export const answer = 42;".into(),
            ),
        ]);
        cache.save(&files).unwrap();
        assert_eq!(cache.load(), Some(files));
        let mut stale = fixture(directory.path());
        stale.context.push_str("changed source");
        assert!(stale.load().is_none());
        let mut record: Value =
            serde_json::from_slice(&std::fs::read(&cache.path).unwrap()).unwrap();
        record["payload"] = json!("{\"manifest.json\":\"{}\",\"suite.ts\":\"throw 1\"}");
        std::fs::write(&cache.path, record.to_string()).unwrap();
        assert!(cache.load().is_none());
        cache
            .save(&BTreeMap::from([(
                PathBuf::from("manifest.json"),
                "{}".into(),
            )]))
            .unwrap();
        let mut record: Value =
            serde_json::from_slice(&std::fs::read(&cache.path).unwrap()).unwrap();
        let mut changed = fixture(directory.path());
        changed.context.push_str("edited source");
        record["context"] = json!(changed.context);
        std::fs::write(&cache.path, record.to_string()).unwrap();
        assert!(changed.load().is_none());
        std::fs::write(&cache.path, b"{truncated").unwrap();
        assert!(cache.load().is_none());
    }

    #[test]
    fn unsafe_paths_and_nonprivate_files_are_not_reused() {
        use std::os::unix::fs::PermissionsExt;
        let directory = tempfile::tempdir().unwrap();
        let cache = fixture(directory.path());
        for path in [
            "../escape.mjs",
            "/absolute.mjs",
            "node_modules/package/index.js",
        ] {
            cache
                .save(&BTreeMap::from([
                    (PathBuf::from("manifest.json"), "{}".into()),
                    (PathBuf::from(path), "throw 1".into()),
                ]))
                .unwrap();
            assert!(cache.load().is_none(), "{path}");
        }
        cache
            .save(&BTreeMap::from([(
                PathBuf::from("manifest.json"),
                "{}".into(),
            )]))
            .unwrap();
        std::fs::set_permissions(&cache.path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(cache.load().is_none());
        let target = directory.path().join("target");
        std::fs::rename(&cache.path, &target).unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::os::unix::fs::symlink(&target, &cache.path).unwrap();
        assert!(cache.load().is_none());
    }

    #[test]
    fn oversized_artifacts_do_not_replace_a_reusable_record() {
        let directory = tempfile::tempdir().unwrap();
        let cache = fixture(directory.path());
        let mut files = BTreeMap::from([(PathBuf::from("manifest.json"), "{}".into())]);
        cache.save(&files).unwrap();
        let saved = std::fs::read(&cache.path).unwrap();
        files.insert(PathBuf::from("suite.ts"), "x".repeat(MAX_RECORD_BYTES));
        assert!(cache.save(&files).is_none());
        assert_eq!(std::fs::read(&cache.path).unwrap(), saved);
        // JSON escaping can exceed the limit even when raw strings do not.
        files.insert(PathBuf::from("suite.ts"), "\"".repeat(MAX_RECORD_BYTES / 3));
        assert!(cache.save(&files).is_none());
        assert_eq!(std::fs::read(&cache.path).unwrap(), saved);
    }

    #[test]
    fn fifo_cache_slot_is_a_nonblocking_miss() {
        use std::sync::mpsc;
        use std::time::Duration;
        let directory = tempfile::tempdir().unwrap();
        let cache = fixture(directory.path());
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&cache.path)
                .status()
                .unwrap()
                .success()
        );
        let path = cache.path.clone();
        let (sender, receiver) = mpsc::channel();
        let reader = std::thread::spawn(move || {
            sender.send(cache.load()).unwrap();
        });
        let result = receiver.recv_timeout(Duration::from_secs(2));
        if result.is_err() {
            // Unblock a regressed blocking reader before failing the test.
            let _writer = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        }
        reader.join().unwrap();
        assert!(result.unwrap().is_none());
    }

    #[test]
    fn non_utf8_cache_identity_is_a_miss() {
        use std::os::unix::ffi::OsStringExt;
        let directory = tempfile::tempdir().unwrap();
        let name = std::ffi::OsString::from_vec(b"suite-\xff.tg".to_vec());
        let file = directory.path().join(name);
        assert!(
            Cache::new(
                directory.path(),
                &file,
                "test \"valid\" { assert true }",
                &[]
            )
            .is_none()
        );
    }
}
