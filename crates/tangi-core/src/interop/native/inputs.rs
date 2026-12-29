//! Cache identities are the answers TSRS actually consumed, including failed lookups.
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::SystemTime;

use tsrs_vfs::{Entries, FS, FileInfo};

pub(super) fn source_file(path: &std::path::Path) -> bool {
    matches!(
        path.extension().and_then(|ext| ext.to_str()),
        Some("ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs")
    )
}

#[derive(Debug, PartialEq, Eq)]
enum Answer {
    File(bool),
    Read(Option<u64>),
    Directory(bool),
    Entries(Entries),
    Stat(Option<FileInfo>),
    Realpath(String),
}

impl Answer {
    fn current(&self, fs: &dyn FS, path: &str) -> Self {
        match self {
            Self::File(_) => Self::File(fs.file_exists(path)),
            Self::Read(_) => Self::Read(fingerprint(fs.read_file(path).as_deref())),
            Self::Directory(_) => Self::Directory(fs.directory_exists(path)),
            Self::Entries(_) => Self::Entries(entries(fs.get_accessible_entries(path))),
            Self::Stat(_) => Self::Stat(fs.stat(path)),
            Self::Realpath(_) => Self::Realpath(fs.realpath(path)),
        }
    }
}

#[derive(Default)]
struct Observations {
    paths: HashMap<String, Vec<Answer>>,
    inconsistent: bool,
}

pub(super) struct Inputs {
    inner: Box<dyn FS>,
    observations: Mutex<Observations>,
}

impl Inputs {
    pub(super) fn new(inner: impl FS + 'static) -> Self {
        Self {
            inner: Box::new(inner),
            observations: Mutex::default(),
        }
    }

    #[cfg(test)]
    pub(super) fn unchanged(&self) -> bool {
        self.source_updates(&mut serde_json::Map::new()) == Some(false)
    }

    /// Content-only source edits can be layered onto a snapshot. All discovery
    /// answers and configuration inputs must still agree with its base VFS.
    /// Update only changed overlays, without copying retained source strings on
    /// every query. A failed validation leaves the previous overlays untouched.
    pub(super) fn source_updates(
        &self,
        previous: &mut serde_json::Map<String, serde_json::Value>,
    ) -> Option<bool> {
        let observations = self.observations.lock().unwrap();
        if observations.inconsistent {
            return None;
        }
        let mut updates = Vec::new();
        for (path, answers) in &observations.paths {
            for answer in answers {
                match answer {
                    Answer::Read(old) => {
                        let text = self.inner.read_file(path);
                        if fingerprint(text.as_deref()) == *old && !previous.contains_key(path) {
                            continue;
                        }
                        // Configuration/manifest edits and missing files require
                        // a fresh VFS, not a source overlay hiding discovery changes.
                        if !source_file(std::path::Path::new(path)) {
                            return None;
                        }
                        let text = text?;
                        if previous.get(path).and_then(serde_json::Value::as_str)
                            != Some(text.as_str())
                        {
                            updates.push((path.clone(), serde_json::Value::String(text)));
                        }
                    }
                    _ if *answer != answer.current(&*self.inner, path) => return None,
                    _ => {}
                }
            }
        }
        let changed = !updates.is_empty();
        previous.extend(updates);
        Some(changed)
    }

    fn record(&self, path: &str, answer: Answer) {
        let mut observations = self.observations.lock().unwrap();
        if let Some(answers) = observations.paths.get_mut(path) {
            if let Some(previous) = answers.iter().find(|previous| {
                std::mem::discriminant(*previous) == std::mem::discriminant(&answer)
            }) {
                // Never overwrite the identity of bytes already consumed by a snapshot.
                if previous != &answer {
                    observations.inconsistent = true;
                }
            } else {
                answers.push(answer);
            }
        } else {
            observations.paths.insert(path.to_owned(), vec![answer]);
        }
    }
}

fn fingerprint(text: Option<&str>) -> Option<u64> {
    text.map(|text| crate::build::ModuleInterface::fingerprint(text.as_bytes()))
}

fn entries(mut entries: Entries) -> Entries {
    entries.files.sort_unstable();
    entries.directories.sort_unstable();
    entries
}

impl FS for Inputs {
    fn use_case_sensitive_file_names(&self) -> bool {
        self.inner.use_case_sensitive_file_names()
    }

    fn file_exists(&self, path: &str) -> bool {
        let result = self.inner.file_exists(path);
        self.record(path, Answer::File(result));
        result
    }

    fn read_file(&self, path: &str) -> Option<String> {
        let result = self.inner.read_file(path);
        self.record(path, Answer::Read(fingerprint(result.as_deref())));
        result
    }

    fn directory_exists(&self, path: &str) -> bool {
        let result = self.inner.directory_exists(path);
        self.record(path, Answer::Directory(result));
        result
    }

    fn get_accessible_entries(&self, path: &str) -> Entries {
        let result = self.inner.get_accessible_entries(path);
        self.record(path, Answer::Entries(entries(result.clone())));
        result
    }

    fn stat(&self, path: &str) -> Option<FileInfo> {
        let result = self.inner.stat(path);
        self.record(path, Answer::Stat(result.clone()));
        result
    }

    fn realpath(&self, path: &str) -> String {
        let result = self.inner.realpath(path);
        self.record(path, Answer::Realpath(result.clone()));
        result
    }

    fn write_file(&self, path: &str, data: &str) -> Result<(), String> {
        self.inner.write_file(path, data)
    }

    fn append_file(&self, path: &str, data: &str) -> Result<(), String> {
        self.inner.append_file(path, data)
    }

    fn remove(&self, path: &str) -> Result<(), String> {
        self.inner.remove(path)
    }

    fn chtimes(
        &self,
        path: &str,
        accessed: SystemTime,
        modified: SystemTime,
    ) -> Result<(), String> {
        self.inner.chtimes(path, accessed, modified)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprints_consumed_bytes_even_when_disk_changes_before_validation() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("probe.d.ts");
        std::fs::write(&file, "declare const value: number;").unwrap();
        let inputs = Inputs::new(tsrs_vfs::osvfs::fs());
        assert_eq!(
            inputs.read_file(file.to_str().unwrap()).unwrap(),
            "declare const value: number;"
        );
        std::fs::write(&file, "declare const value: string;").unwrap();
        assert!(!inputs.unchanged());
        // A later read must not bless the successor bytes for the old snapshot.
        inputs.read_file(file.to_str().unwrap());
        assert!(!inputs.unchanged());
    }

    #[test]
    fn source_overlays_track_edits_reversions_and_missing_files() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("probe.d.ts");
        let path = file.to_str().unwrap();
        let original = "declare const value: number;";
        let edited = "declare const value: string;";
        std::fs::write(&file, original).unwrap();
        let inputs = Inputs::new(tsrs_vfs::osvfs::fs());
        inputs.read_file(path);
        let mut overlays = serde_json::Map::new();
        assert_eq!(inputs.source_updates(&mut overlays), Some(false));
        std::fs::write(&file, edited).unwrap();
        assert_eq!(inputs.source_updates(&mut overlays), Some(true));
        assert_eq!(overlays[path], edited);
        // Repeated editor queries must retain the existing allocation, not
        // reconstruct every edited dependency's source in a successor map.
        let allocation = overlays[path].as_str().unwrap().as_ptr();
        assert_eq!(inputs.source_updates(&mut overlays), Some(false));
        assert_eq!(overlays[path].as_str().unwrap().as_ptr(), allocation);
        std::fs::write(&file, original).unwrap();
        assert_eq!(inputs.source_updates(&mut overlays), Some(true));
        assert_eq!(overlays[path], original);
        std::fs::remove_file(&file).unwrap();
        assert_eq!(inputs.source_updates(&mut overlays), None);
        assert_eq!(overlays[path], original);
    }

    #[test]
    fn failed_discovery_validation_does_not_publish_partial_overlays() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("probe.d.ts");
        let manifest = dir.path().join("package.json");
        std::fs::write(&source, "declare const value: number;").unwrap();
        std::fs::write(&manifest, "{}").unwrap();
        let inputs = Inputs::new(tsrs_vfs::osvfs::fs());
        inputs.read_file(source.to_str().unwrap());
        inputs.read_file(manifest.to_str().unwrap());
        std::fs::write(&source, "declare const value: string;").unwrap();
        std::fs::write(&manifest, "{\"types\":\"other.d.ts\"}").unwrap();
        let mut overlays = serde_json::Map::new();
        assert_eq!(inputs.source_updates(&mut overlays), None);
        assert!(overlays.is_empty());
    }
}
