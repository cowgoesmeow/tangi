//! Cache identities are the answers TSRS actually consumed, including failed lookups.
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::SystemTime;

use tsrs_vfs::{Entries, FS, FileInfo};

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

    pub(super) fn unchanged(&self) -> bool {
        let observations = self.observations.lock().unwrap();
        !observations.inconsistent
            // Metadata and failed lookups often identify a changed dependency.
            // Check them before allocating and hashing every consumed source.
            && observations.paths.iter().all(|(path, answers)| {
                answers
                    .iter()
                    .filter(|answer| !matches!(answer, Answer::Read(_)))
                    .all(|answer| *answer == answer.current(&*self.inner, path))
            })
            && observations.paths.iter().all(|(path, answers)| {
                answers
                    .iter()
                    .filter(|answer| matches!(answer, Answer::Read(_)))
                    .all(|answer| *answer == answer.current(&*self.inner, path))
            })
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
}
