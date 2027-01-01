use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Deserializer, Serialize};
#[cfg(test)]
use serde_json::json;

const MANIFEST: &str = ".tangi-manifest.json";

#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    scope: PathBuf,
    // Reconstruct source-relative names for partial builds even after a layout change.
    #[serde(default)]
    prefix: PathBuf,
    fingerprint: String,
    #[serde(
        default,
        deserialize_with = "helper_marker",
        skip_serializing_if = "std::ops::Not::not"
    )]
    helper: bool,
}

fn helper_marker<'de, D: Deserializer<'de>>(input: D) -> Result<bool, D::Error> {
    match bool::deserialize(input)? {
        true => Ok(true),
        false => Err(serde::de::Error::custom(
            "invalid manifest helper ownership",
        )),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u32,
    #[serde(deserialize_with = "manifest_files")]
    files: BTreeMap<PathBuf, Entry>,
}

fn manifest_files<'de, D: Deserializer<'de>>(
    input: D,
) -> Result<BTreeMap<PathBuf, Entry>, D::Error> {
    struct Files;
    impl<'de> serde::de::Visitor<'de> for Files {
        type Value = BTreeMap<PathBuf, Entry>;

        fn expecting(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            out.write_str("a map of unique output paths to ownership records")
        }

        fn visit_map<A: serde::de::MapAccess<'de>>(
            self,
            mut map: A,
        ) -> Result<Self::Value, A::Error> {
            use serde::de::Error;
            let mut files = BTreeMap::new();
            while let Some(path) = map.next_key::<PathBuf>()? {
                let entry = map.next_value_seed(Object::<Entry>(std::marker::PhantomData))?;
                if files.insert(path, entry).is_some() {
                    return Err(A::Error::custom("duplicate output path in Tangi manifest"));
                }
            }
            Ok(files)
        }
    }
    input.deserialize_map(Files)
}

// Serde's derived struct decoder also accepts positional arrays. Ownership
// records must be objects with explicit field names, even on JSON input.
struct Object<T>(std::marker::PhantomData<T>);

impl<'de, T: Deserialize<'de>> serde::de::DeserializeSeed<'de> for Object<T> {
    type Value = T;
    fn deserialize<D: Deserializer<'de>>(self, input: D) -> Result<T, D::Error> {
        input.deserialize_map(self)
    }
}
impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for Object<T> {
    type Value = T;
    fn expecting(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str("a named object")
    }
    fn visit_map<A: serde::de::MapAccess<'de>>(self, map: A) -> Result<T, A::Error> {
        T::deserialize(serde::de::value::MapAccessDeserializer::new(map))
    }
}

fn relative(path: &Path, empty: bool) -> Result<()> {
    if (!empty && path.as_os_str().is_empty())
        || path
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
        || path.to_str().is_none()
    {
        bail!("invalid relative output path: {}", path.display());
    }
    if path
        .to_str()
        .is_some_and(|s| s.split('/').any(|part| part == "." || part == ".."))
    {
        bail!("output path must be normalized: {}", path.display());
    }
    if path
        .components()
        .next()
        .is_some_and(|c| c.as_os_str() == MANIFEST || c.as_os_str() == ".tangi-output.lock.swp")
        || path.components().any(|c| {
            c.as_os_str()
                .to_string_lossy()
                .starts_with(".tangi-publish-")
        })
    {
        bail!("reserved output path: {}", path.display());
    }
    Ok(())
}

// Check every component, not only the leaf: a symlinked parent also escapes root.
pub(super) fn inspect(path: &Path) -> Result<()> {
    inspect_with(path, None)
}

// One read-only validation phase may share existing directory checks. Never
// retain this across filesystem mutations; missing paths are never remembered.
#[derive(Default)]
pub(super) struct Inspection {
    directories: BTreeSet<PathBuf>,
    parent: Option<PathBuf>,
}

impl Inspection {
    pub fn inspect(&mut self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent()
            && self.parent.as_deref() != Some(parent)
        {
            inspect_with(parent, Some(&mut self.directories))?;
            // Only reuse a parent known to exist, not an absent path that can
            // subsequently be replaced by a link.
            self.parent = self.directories.contains(parent).then(|| parent.to_owned());
        }
        inspect_component(path)?;
        Ok(())
    }
}

fn inspect_with(path: &Path, mut directories: Option<&mut BTreeSet<PathBuf>>) -> Result<()> {
    let mut prefix = PathBuf::new();
    for component in path.components() {
        prefix.push(component.as_os_str());
        // A Windows drive prefix is not a directory until we append its root.
        if matches!(component, Component::Prefix(_)) {
            continue;
        }
        if prefix != path
            && directories
                .as_ref()
                .is_some_and(|checked| checked.contains(&prefix))
        {
            continue;
        }
        if inspect_component(&prefix)?
            && let Some(checked) = directories.as_mut()
        {
            checked.insert(prefix.clone());
        }
    }
    Ok(())
}

fn inspect_component(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            bail!("refusing symlink output: {}", path.display());
        }
        Ok(metadata) => Ok(metadata.is_dir()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

fn fingerprint(bytes: &[u8]) -> String {
    tangi_core::timings::PUBLICATION_BYTES.add(bytes.len());
    // Fixed FNV-1a, independent of process hash seeds and map iteration order.
    let hash = bytes.iter().fold(0xcbf29ce484222325u64, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3)
    });
    format!("{}:{hash:016x}", bytes.len())
}

fn read_manifest(root: &Path) -> Result<BTreeMap<PathBuf, Entry>> {
    let result = load_manifest(root)?;
    validate_owned_outputs(root, &result)?;
    Ok(result)
}

fn load_manifest(root: &Path) -> Result<BTreeMap<PathBuf, Entry>> {
    let path = root.join(MANIFEST);
    inspect(&path)?;
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(error) => return Err(error.into()),
    };
    parse_manifest(&bytes)
}

fn parse_manifest(bytes: &[u8]) -> Result<BTreeMap<PathBuf, Entry>> {
    use serde::de::DeserializeSeed;
    let mut input = serde_json::Deserializer::from_slice(bytes);
    let manifest = Object::<Manifest>(std::marker::PhantomData)
        .deserialize(&mut input)
        .context("invalid Tangi output manifest")?;
    input.end()?;
    if manifest.version != 1 {
        bail!("unsupported Tangi output manifest");
    }
    for (path, entry) in &manifest.files {
        relative(path, false)?;
        relative(&entry.prefix, true)?;
        relative(&entry.scope, true)?;
        let fingerprint = &entry.fingerprint;
        let valid_fingerprint = fingerprint.split_once(':').is_some_and(|(length, hash)| {
            length.parse::<usize>().is_ok()
                && hash.len() == 16
                && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
        });
        if !valid_fingerprint {
            bail!("invalid manifest fingerprint");
        }
    }
    Ok(manifest.files)
}

// Read-only checks can overlap while the publisher holds the directory lock.
// Mutation still rechecks the full path and current bytes at each destination.
fn validate_owned_outputs(root: &Path, entries: &BTreeMap<PathBuf, Entry>) -> Result<()> {
    let _ownership = tangi_core::timings::OWNERSHIP.start();
    fn validate<'a>(
        root: &Path,
        batch: impl Iterator<Item = (&'a PathBuf, &'a Entry)>,
    ) -> Result<()> {
        let _ownership = tangi_core::timings::OWNERSHIP.start();
        let mut inspection = Inspection::default();
        for (path, entry) in batch {
            let target = root.join(path);
            tangi_core::timings::record_path("ownership_checked", &target);
            inspection.inspect(&target)?;
            match fs::read(&target) {
                Ok(bytes) if entry.fingerprint != fingerprint(&bytes) => {
                    bail!("owned output was modified: {}", target.display())
                }
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
        Ok(())
    }
    let mut remaining = entries.iter();
    if entries.len() < 256 {
        return validate(root, remaining);
    }
    let size = entries.len().div_ceil(4);
    std::thread::scope(|scope| {
        let workers = [(); 3].map(|_| {
            let batch = remaining.clone().take(size);
            remaining.nth(size - 1);
            let work = batch.clone();
            std::thread::Builder::new()
                .spawn_scoped(scope, move || validate(root, work))
                .map_err(|_| batch)
        });
        let last = validate(root, remaining);
        for worker in workers {
            match worker {
                Ok(handle) => handle
                    .join()
                    .map_err(|_| anyhow::anyhow!("output validation worker panicked"))??,
                Err(batch) => validate(root, batch)?,
            }
        }
        last
    })
}

pub(super) fn generated_paths(root: &Path) -> Result<impl Iterator<Item = PathBuf> + '_> {
    validate_output_root(root)?;
    let entries = if root.try_exists()? {
        let _lock = publication_lock(root)?;
        recover(root)?;
        read_manifest(root)?
    } else {
        BTreeMap::new()
    };
    Ok(entries.into_keys().map(|path| root.join(path)))
}

fn in_scope(path: &Path, owner: &Path, scope: &Path) -> bool {
    if owner == scope || owner.starts_with(scope) {
        return true;
    }
    // A file build can supersede outputs previously produced by its directory.
    if matches!(
        scope.extension().and_then(|s| s.to_str()),
        Some("tg" | "ts" | "tsx")
    ) {
        let stem = scope.with_extension("");
        return ["ts", "tsx", "d.tg.ts", "js", "js.map", "d.ts"]
            .iter()
            .any(|extension| {
                let mut output = stem.as_os_str().to_os_string();
                output.push(".");
                output.push(extension);
                path == Path::new(&output)
            });
    }
    path.starts_with(scope)
}

fn emits_helpers(artifacts: &BTreeMap<PathBuf, String>) -> bool {
    // Deployment source modules include a source-map trailer; only the compiler's
    // complete embedded pair identifies helper emission. Persist that distinction
    // so a later partial build cannot take over another source scope's outputs.
    artifacts
        .get(Path::new(crate::helpers::NAMES[0]))
        .is_some_and(|code| code == include_str!("helpers.js"))
        && artifacts
            .get(Path::new(crate::helpers::NAMES[1]))
            .is_some_and(|code| code == include_str!("helpers.d.ts"))
}

fn matches_scope(
    root: &Path,
    old: &BTreeMap<PathBuf, Entry>,
    artifacts: &BTreeMap<PathBuf, String>,
    scope: &Path,
    prefix: &Path,
) -> bool {
    let _ownership = tangi_core::timings::OWNERSHIP.start();
    let helpers = emits_helpers(artifacts);
    old.len() == artifacts.len()
        && old
            .iter()
            .zip(artifacts.iter())
            .all(|((owned, entry), (path, code))| {
                if tangi_core::timings::enabled() {
                    tangi_core::timings::record_path("ownership_checked", &root.join(path));
                }
                owned.as_os_str() == path.as_os_str()
                    && entry.scope == scope
                    && entry.prefix == prefix
                    && entry.helper
                        == (helpers
                            && crate::helpers::NAMES
                                .iter()
                                .any(|name| path == Path::new(name)))
                    && entry.fingerprint == fingerprint(code.as_bytes())
            })
}

pub(super) enum CachedScope {
    Current,
    Republish(BTreeMap<PathBuf, String>),
}

// A read-only hit requires the entire manifest. Any mismatch falls back to
// the normal publisher, including its fresh checks before each mutation.
pub(super) fn cached_scope(
    root: &Path,
    scope: &Path,
    prefix: &Path,
    load_verified: impl FnOnce() -> Option<BTreeMap<PathBuf, String>>,
) -> Result<Option<CachedScope>> {
    let _publication = tangi_core::timings::PUBLICATION.start();
    relative(scope, true)?;
    relative(prefix, true)?;
    validate_output_root(root)?;
    let _lock = publication_lock(root)?;
    recover(root)?;
    let old = load_manifest(root)?;
    Ok(load_verified().map(|files| {
        if matches_scope(root, &old, &files, scope, prefix) {
            CachedScope::Current
        } else {
            CachedScope::Republish(files)
        }
    }))
}

fn prepare_manifest<'a>(
    root: &Path,
    scope: &Path,
    old: &'a BTreeMap<PathBuf, Entry>,
    artifacts: &BTreeMap<PathBuf, String>,
    skipped: &[PathBuf],
    prefix: &Path,
) -> Result<std::borrow::Cow<'a, BTreeMap<PathBuf, Entry>>> {
    let _ownership = tangi_core::timings::OWNERSHIP.start();
    // Even matching manifest entries can be missing on disk.
    if matches_scope(root, old, artifacts, scope, prefix)
        && artifacts.keys().all(|path| root.join(path).exists())
    {
        return Ok(std::borrow::Cow::Borrowed(old));
    }
    let helpers = emits_helpers(artifacts);
    // An earlier explicit build may own a whole tree, including packages
    // that the current implicit build deliberately did not visit.
    let mut next: BTreeMap<_, _> = old
        .iter()
        .filter(|(path, entry)| {
            let original;
            let path = if entry.prefix.as_os_str().is_empty() {
                *path
            } else {
                original = entry.prefix.join(path);
                &original
            };
            !in_scope(path, &entry.scope, scope)
                || skipped
                    .iter()
                    .any(|dir| path.starts_with(dir) || entry.scope.starts_with(dir))
        })
        .map(|(path, entry)| (path.clone(), entry.clone()))
        .collect();
    for path in artifacts.keys() {
        relative(path, false)?;
        // The manifest already validated owned paths. New outputs need their
        // own full inspection before we can treat a destination as vacant.
        if !old.contains_key(path) {
            let target = root.join(path);
            inspect(&target)?;
            tangi_core::timings::record_path("ownership_checked", &target);
            if target.try_exists()? {
                bail!(
                    "output would overwrite a non-owned file: {}",
                    path.display()
                );
            }
        }
        if helpers
            && crate::helpers::NAMES
                .iter()
                .any(|name| path == Path::new(name))
            && next.get(path).is_some_and(|entry| !entry.helper)
        {
            bail!(
                "helper output collision with source-owned output: {}",
                path.display()
            );
        }
        if path
            .ancestors()
            .skip(1)
            .any(|parent| artifacts.contains_key(parent))
        {
            bail!("conflicting output paths: {}", path.display());
        }
    }
    for (path, content) in artifacts {
        next.insert(
            path.clone(),
            Entry {
                scope: scope.to_path_buf(),
                prefix: prefix.to_owned(),
                fingerprint: fingerprint(content.as_bytes()),
                helper: helpers
                    && crate::helpers::NAMES
                        .iter()
                        .any(|name| path == Path::new(name)),
            },
        );
    }
    Ok(std::borrow::Cow::Owned(next))
}

fn encode_manifest(next: &BTreeMap<PathBuf, Entry>) -> Result<Vec<u8>> {
    #[derive(Serialize)]
    struct Output<'a> {
        version: u32,
        files: &'a BTreeMap<PathBuf, Entry>,
    }
    Ok(serde_json::to_vec_pretty(&Output {
        version: 1,
        files: next,
    })?)
}

/// Publish a complete build scope without taking ownership of pre-existing files.
/// All validation and staging precedes the first replacement. Backups remain on
/// the same filesystem until the manifest commit succeeds.
pub(super) fn publish(
    root: &Path,
    scope: &Path,
    artifacts: &BTreeMap<PathBuf, String>,
) -> Result<()> {
    publish_excluding(root, scope, artifacts, &[], Path::new(""))
}

fn validate_output_root(root: &Path) -> Result<()> {
    if !root.is_absolute() {
        bail!("output root must be absolute");
    }
    if root
        .components()
        .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        bail!("output root must be normalized");
    }
    inspect(root)
}

struct Recovery {
    previous: Option<String>,
    committed: String,
    files: Vec<(PathBuf, Option<String>, Option<String>)>,
}

impl Recovery {
    fn prepare(
        root: &Path,
        old: &BTreeMap<PathBuf, Entry>,
        committed: String,
        affected: &[PathBuf],
        next: &BTreeMap<PathBuf, Entry>,
    ) -> Result<Self> {
        Ok(Self {
            previous: match fs::read_to_string(root.join(MANIFEST)) {
                Ok(text) => Some(text),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                Err(error) => return Err(error.into()),
            },
            committed,
            files: affected
                .iter()
                .map(|path| {
                    (
                        path.clone(),
                        old.get(path)
                            .filter(|_| root.join(path).exists())
                            .map(|entry| entry.fingerprint.clone()),
                        next.get(path).map(|entry| entry.fingerprint.clone()),
                    )
                })
                .collect(),
        })
    }

    fn encode(&self) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(&(
            &self.previous,
            &self.committed,
            &self.files,
        ))?)
    }

    fn decode(bytes: &[u8]) -> Result<Self> {
        let (previous, committed, files) = serde_json::from_slice(bytes)?;
        let recovery = Self {
            previous,
            committed,
            files,
        };
        recovery.validate()?;
        Ok(recovery)
    }

    fn stale_count(&self) -> usize {
        self.files.partition_point(|(_, _, after)| after.is_none())
    }

    fn validate(&self) -> Result<()> {
        let old = self
            .previous
            .as_ref()
            .map(|text| parse_manifest(text.as_bytes()))
            .transpose()?
            .unwrap_or_default();
        let next = parse_manifest(self.committed.as_bytes())?;
        let mut paths = BTreeSet::new();
        let mut emitting = false;
        for (path, before, after) in &self.files {
            relative(path, false)?;
            if after.is_some() {
                emitting = true;
            } else if emitting {
                bail!("recovery stale paths must precede emitted paths");
            }
            if !paths.insert(path)
                || (!old.contains_key(path) && !next.contains_key(path))
                || before.as_ref().is_some_and(|digest| {
                    old.get(path)
                        .is_none_or(|entry| &entry.fingerprint != digest)
                })
                || after.as_ref() != next.get(path).map(|entry| &entry.fingerprint)
            {
                bail!("invalid recovery ownership transition: {}", path.display());
            }
        }
        if old
            .iter()
            .any(|(path, entry)| next.get(path) != Some(entry) && !paths.contains(path))
            || next
                .iter()
                .any(|(path, entry)| old.get(path) != Some(entry) && !paths.contains(path))
        {
            bail!("incomplete recovery ownership transitions");
        }
        Ok(())
    }

    fn stage(&self, staging: &Path) -> Result<()> {
        let temporary = staging.join("recovery.tmp");
        fs::write(&temporary, self.encode()?)?;
        fs::rename(temporary, staging.join("recovery.json"))?;
        Ok(())
    }
}

fn publication_lock(root: &Path) -> Result<fs::File> {
    #[cfg(unix)]
    let lock = fs::File::open(root)?;
    #[cfg(not(unix))]
    let lock = {
        // The standard editor-swap suffix keeps this persistent lock out of
        // npm/Bun package archives. Never unlink a live lock's pathname.
        let path = root.join(".tangi-output.lock.swp");
        inspect(&path)?;
        let file = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&path)?;
        inspect(&path)?;
        file
    };
    lock.lock()?;
    Ok(lock)
}

fn recover_file(
    root: &Path,
    staging: &Path,
    index: usize,
    stale: usize,
    file: &(PathBuf, Option<String>, Option<String>),
    restore: bool,
) -> Result<()> {
    let (path, before, after) = file;
    let target = root.join(path);
    let saved = staging.join("backup").join(index.to_string());
    inspect(&target)?;
    inspect(&saved)?;
    let backup = match fs::read(&saved) {
        Ok(bytes) => {
            if Some(fingerprint(&bytes)) != *before {
                bail!("invalid publication backup: {}", saved.display());
            }
            true
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => return Err(error.into()),
    };
    let current = match fs::read(&target) {
        Ok(bytes) => Some(fingerprint(&bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    if current.is_some() && current != *before && current != *after {
        bail!("interrupted output was modified: {}", target.display());
    }
    if before.is_some() && !backup && current != *before {
        bail!("missing publication backup: {}", saved.display());
    }
    if before.is_none() && current.is_some() {
        let fresh_index = index
            .checked_sub(stale)
            .context("invalid recovery artifact index")?;
        let fresh = staging.join("fresh").join(fresh_index.to_string());
        inspect(&fresh)?;
        if fresh.try_exists()? {
            bail!(
                "output was created before publication installed it: {}",
                target.display()
            );
        }
    }
    if restore {
        if backup {
            fs::rename(saved, target)?;
        } else if before.is_none() && current.is_some() {
            fs::remove_file(target)?;
        }
    }
    Ok(())
}

fn cleanup_recovery(staging: &Path, recovery: &Recovery, remove: bool) -> Result<()> {
    let mut journal = None;
    let mut files = Vec::new();
    let mut directories = Vec::new();
    let stale = recovery.stale_count();
    for item in fs::read_dir(staging)? {
        let item = item?;
        let path = item.path();
        inspect(&path)?;
        let name = item.file_name();
        if name == "recovery.json" && item.file_type()?.is_file() {
            let digest = fingerprint(&fs::read(&path)?);
            journal = Some((path, digest));
        } else if (name == "fresh" || name == "backup") && item.file_type()?.is_dir() {
            for child in fs::read_dir(&path)? {
                let child = child?;
                let child_path = child.path();
                inspect(&child_path)?;
                let child_name = child.file_name();
                let text = child_name.to_string_lossy();
                let index = text
                    .parse::<usize>()
                    .ok()
                    .filter(|index| index.to_string() == text);
                let expected = if name == "backup" {
                    index
                        .and_then(|index| recovery.files.get(index))
                        .and_then(|(_, before, _)| before.as_ref())
                        .cloned()
                } else if text == "manifest" {
                    Some(fingerprint(recovery.committed.as_bytes()))
                } else {
                    index
                        .and_then(|index| index.checked_add(stale))
                        .and_then(|index| recovery.files.get(index))
                        .and_then(|(_, _, after)| after.as_ref())
                        .cloned()
                };
                let digest = fingerprint(&fs::read(&child_path)?);
                if !child.file_type()?.is_file() || expected.as_ref() != Some(&digest) {
                    bail!(
                        "unexpected recovery staging entry: {}",
                        child_path.display()
                    );
                }
                files.push((child_path, digest));
            }
            directories.push(path);
        } else {
            bail!("unexpected recovery staging entry: {}", path.display());
        }
    }
    if !remove {
        return Ok(());
    }
    let journal = journal.context("missing recovery journal")?;
    let remove_checked = |(path, expected): (PathBuf, String)| -> Result<()> {
        inspect(&path)?;
        if fingerprint(&fs::read(&path)?) != expected {
            bail!("recovery staging entry was modified: {}", path.display());
        }
        fs::remove_file(path)?;
        Ok(())
    };
    for file in files {
        remove_checked(file)?;
    }
    for path in directories {
        fs::remove_dir(path)?;
    }
    // Recovery discovers transactions by journal, even during cleanup.
    remove_checked(journal)?;
    fs::remove_dir(staging)?;
    Ok(())
}

// A process can die between any two renames. Retained transactions are rolled
// back before reading ownership; the manifest rename is the commit point.
fn recover(root: &Path) -> Result<()> {
    for item in fs::read_dir(root)? {
        let item = item?;
        if !item
            .file_name()
            .to_string_lossy()
            .starts_with(".tangi-publish-")
        {
            continue;
        }
        let staging = item.path();
        inspect(&staging)?;
        let journal = staging.join("recovery.json");
        inspect(&journal)?;
        let bytes = match fs::read(&journal) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error.into()),
        };
        let recovery = Recovery::decode(&bytes)?;
        cleanup_recovery(&staging, &recovery, false)?;
        let manifest = root.join(MANIFEST);
        inspect(&manifest)?;
        let current = match fs::read_to_string(&manifest) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        if current.as_ref() != Some(&recovery.committed) {
            if current != recovery.previous {
                bail!(
                    "interrupted publication has a conflicting manifest: {}",
                    staging.display()
                );
            }
            // Validate all paths first, then recheck bytes at each mutation.
            let stale = recovery.stale_count();
            for (index, file) in recovery.files.iter().enumerate() {
                recover_file(root, &staging, index, stale, file, false)?;
            }
            for (index, file) in recovery.files.iter().enumerate().rev() {
                recover_file(root, &staging, index, stale, file, true)?;
            }
            // The old ownership manifest remains the recovery commit record.
        }
        cleanup_recovery(&staging, &recovery, true)?;
    }
    Ok(())
}

pub(super) fn publish_excluding(
    root: &Path,
    scope: &Path,
    artifacts: &BTreeMap<PathBuf, String>,
    skipped: &[PathBuf],
    prefix: &Path,
) -> Result<()> {
    publish_excluding_with(root, scope, artifacts, skipped, prefix, false, |_| ())
}

pub(super) fn publish_excluding_tracked(
    root: &Path,
    scope: &Path,
    artifacts: &BTreeMap<PathBuf, String>,
    skipped: &[PathBuf],
    prefix: &Path,
    generated: &mut std::collections::BTreeSet<PathBuf>,
) -> Result<()> {
    publish_excluding_with(root, scope, artifacts, skipped, prefix, false, |next| {
        generated.extend(next.keys().map(|path| root.join(path)));
    })
}

pub(super) fn publish_declarations(
    root: &Path,
    scope: &Path,
    artifacts: &BTreeMap<PathBuf, String>,
    skipped: &[PathBuf],
    prefix: &Path,
    generated: Option<&mut BTreeSet<PathBuf>>,
) -> Result<()> {
    publish_excluding_with(root, scope, artifacts, skipped, prefix, true, |next| {
        if let Some(generated) = generated {
            generated.extend(next.keys().map(|path| root.join(path)));
        }
    })
}

fn publish_excluding_with<T>(
    root: &Path,
    scope: &Path,
    artifacts: &BTreeMap<PathBuf, String>,
    skipped: &[PathBuf],
    prefix: &Path,
    preserve_runtime: bool,
    committed: impl FnOnce(&BTreeMap<PathBuf, Entry>) -> T,
) -> Result<T> {
    let _publication = tangi_core::timings::PUBLICATION.start();
    relative(scope, true)?;
    relative(prefix, true)?;
    validate_output_root(root)?;
    fs::create_dir_all(root)?;
    let _lock = publication_lock(root)?;
    recover(root)?;
    let old = read_manifest(root)?;
    let mut next = prepare_manifest(root, scope, &old, artifacts, skipped, prefix)?;
    if preserve_runtime {
        for (path, entry) in &old {
            let name = path.to_string_lossy();
            if !name.ends_with(".d.ts") && !name.ends_with(".d.ts.map") {
                next.to_mut()
                    .entry(path.clone())
                    .or_insert_with(|| entry.clone());
            }
        }
    }
    if matches!(next, std::borrow::Cow::Owned(_)) {
        publish_prepared(root, &old, &next, artifacts)?;
    }
    Ok(committed(&next))
}

// Cached read-only inspections do not establish ownership for a mutation.
// Check the current destination through fresh ancestors and current bytes.
fn validate_destination(target: &Path, owned: Option<&Entry>) -> Result<()> {
    inspect(target)?;
    validate_contents(target, owned)
}

fn validate_contents(target: &Path, owned: Option<&Entry>) -> Result<()> {
    let _ownership = tangi_core::timings::OWNERSHIP.start();
    tangi_core::timings::record_path("ownership_checked", target);
    // Never open a foreign destination: it might be a large file or a FIFO.
    let Some(entry) = owned else {
        if target.try_exists()? {
            bail!(
                "output would overwrite a non-owned file: {}",
                target.display()
            );
        }
        return Ok(());
    };
    match fs::read(target) {
        Ok(bytes) if entry.fingerprint == fingerprint(&bytes) => Ok(()),
        Ok(_) => bail!("owned output was modified: {}", target.display()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

fn create_output_parents(target: &Path, directories: &mut Vec<PathBuf>) -> Result<()> {
    let mut missing = Vec::new();
    let mut parent = target.parent().context("output has no parent")?;
    while !parent.exists() {
        missing.push(parent.to_path_buf());
        parent = parent.parent().context("missing output root")?;
    }
    for directory in missing.into_iter().rev() {
        inspect(&directory)?;
        fs::create_dir(&directory)?;
        directories.push(directory);
    }
    Ok(())
}

fn validate_affected(
    root: &Path,
    old: &BTreeMap<PathBuf, Entry>,
    affected: &[PathBuf],
) -> Result<()> {
    // Validate the entire affected set before taking backups: a stale manifest
    // must not cause rollback to restore files that were never ours to mutate.
    // Stale and newly emitted names are disjoint by construction.
    let mut inspection = Inspection::default();
    for path in affected {
        let target = root.join(path);
        inspection.inspect(&target)?;
        validate_contents(&target, old.get(path))?;
    }
    Ok(())
}

fn publish_prepared(
    root: &Path,
    old: &BTreeMap<PathBuf, Entry>,
    next: &BTreeMap<PathBuf, Entry>,
    artifacts: &BTreeMap<PathBuf, String>,
) -> Result<()> {
    // Stage only changed or missing bodies. Borrow the watch cache throughout
    // publication so its complete output set survives both success and failure.
    let changed: Vec<_> = artifacts
        .iter()
        .filter(|(path, _)| old.get(*path) != next.get(*path) || !root.join(path).exists())
        .collect();
    if changed.is_empty() && old == next {
        return Ok(());
    }
    // Read-only inspection may share parent checks, but no such cached result
    // authorizes a mutation. Recheck full paths at every mutation boundary.
    validate_output_root(root)?;
    let staging = tempfile::Builder::new()
        .prefix(".tangi-publish-")
        .tempdir_in(root)?;
    let fresh = staging.path().join("fresh");
    let backup = staging.path().join("backup");
    fs::create_dir(&fresh)?;
    let writes = tangi_core::timings::WRITES.start();
    fs::create_dir(&backup)?;
    for (index, (_, content)) in changed.iter().enumerate() {
        fs::write(fresh.join(index.to_string()), content)?;
        tangi_core::timings::WRITTEN_FILES.add(1);
        tangi_core::timings::WRITTEN_BYTES.add(content.len());
    }
    let manifest = String::from_utf8(encode_manifest(next)?)?;
    fs::write(fresh.join("manifest"), &manifest)?;
    drop(writes);
    let affected: Vec<_> = old
        .keys()
        .filter(|path| !next.contains_key(*path))
        .chain(changed.iter().map(|(path, _)| *path))
        .cloned()
        .collect();
    validate_affected(root, old, &affected)?;
    let recovery = Recovery::prepare(root, old, manifest, &affected, next)?;
    recovery.stage(staging.path())?;
    // Disable automatic deletion only once the recovery record is complete.
    let staging = staging.keep();
    let mut backups = Vec::new();
    let mut installed = Vec::new();
    let mut directories = Vec::new();
    let transaction = (|| -> Result<()> {
        // A new name cannot have a backup. Recheck it before installation below.
        for (index, path) in affected.iter().enumerate() {
            if !old.contains_key(path) {
                continue;
            }
            let target = root.join(path);
            inspect(&target)?;
            if target.exists() {
                let saved = backup.join(index.to_string());
                // Keep the previous file visible until its atomic replacement.
                inspect(&saved)?;
                fs::hard_link(&target, &saved)?;
                backups.push((target, saved));
            }
        }
        for (index, (path, _)) in changed.into_iter().enumerate() {
            let target = root.join(path);
            create_output_parents(&target, &mut directories)?;

            validate_destination(&target, old.get(path))?;
            let staged = fresh.join(index.to_string());
            // The destination check just walked root and all its ancestors.
            // Check the remaining components of the source of this rename.
            inspect_component(&staging)?;
            inspect_component(&fresh)?;
            inspect_component(&staged)?;
            fs::rename(staged, &target)?;
            installed.push(target);
        }
        for path in old.keys().filter(|path| !next.contains_key(*path)) {
            let target = root.join(path);
            validate_destination(&target, old.get(path))?;
            if target.exists() {
                fs::remove_file(target)?;
            }
        }
        inspect(&fresh.join("manifest"))?;
        inspect(&root.join(MANIFEST))?;
        fs::rename(fresh.join("manifest"), root.join(MANIFEST))?;
        Ok(())
    })();
    if let Err(error) = transaction {
        let rollback = (|| -> Result<()> {
            for path in installed.iter().rev() {
                inspect(path)?;
                fs::remove_file(path)?;
            }
            for path in directories.iter().rev() {
                inspect(path)?;
                fs::remove_dir(path)?;
            }
            for (target, saved) in backups.iter().rev() {
                inspect(target)?;
                inspect(saved)?;
                fs::rename(saved, target)?;
            }
            Ok(())
        })();
        if let Err(rollback) = rollback {
            bail!(
                "publish failed: {error}; rollback failed: {rollback}; backups retained at {}",
                staging.display()
            );
        }
        cleanup_recovery(&staging, &recovery, true)?;
        return Err(error).context("publishing outputs (previous outputs restored)");
    }
    cleanup_recovery(&staging, &recovery, true)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outputs(files: &[(&str, &str)]) -> BTreeMap<PathBuf, String> {
        files
            .iter()
            .map(|(path, text)| (PathBuf::from(path), (*text).to_owned()))
            .collect()
    }

    fn manifest_text(files: &[(&str, &str)]) -> Result<String> {
        let entries = files
            .iter()
            .map(|(path, code)| {
                (
                    PathBuf::from(path),
                    Entry {
                        scope: PathBuf::new(),
                        prefix: PathBuf::new(),
                        fingerprint: fingerprint(code.as_bytes()),
                        helper: false,
                    },
                )
            })
            .collect();
        Ok(String::from_utf8(encode_manifest(&entries)?)?)
    }
    #[test]
    fn interrupted_publication_restores_last_good_and_allows_rename() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        publish(
            root,
            Path::new(""),
            &outputs(&[("a.js", "old"), ("gone.js", "gone")]),
        )?;
        let previous = fs::read_to_string(root.join(MANIFEST))?;
        let staging = root.join(".tangi-publish-interrupted");
        fs::create_dir_all(staging.join("backup"))?;
        fs::hard_link(root.join("gone.js"), staging.join("backup/0"))?;
        fs::hard_link(root.join("a.js"), staging.join("backup/1"))?;
        fs::remove_file(root.join("a.js"))?;
        fs::write(root.join("a.js"), "new")?;
        fs::remove_file(root.join("gone.js"))?;
        fs::write(root.join("added.js"), "added")?;
        let recovery = Recovery {
            previous: Some(previous.clone()),
            committed: manifest_text(&[("a.js", "new"), ("added.js", "added")])?,
            files: vec![
                ("gone.js".into(), Some(fingerprint(b"gone")), None),
                (
                    "a.js".into(),
                    Some(fingerprint(b"old")),
                    Some(fingerprint(b"new")),
                ),
                ("added.js".into(), None, Some(fingerprint(b"added"))),
            ],
        };
        fs::write(staging.join("recovery.json"), recovery.encode()?)?;
        fs::write(root.join("added.js"), "manual")?;
        assert!(recover(root).is_err());
        assert_eq!(fs::read(root.join("added.js"))?, b"manual");
        assert_eq!(fs::read(root.join("a.js"))?, b"new");
        fs::write(root.join("added.js"), "added")?;
        recover(root)?;
        assert!(!staging.exists());
        assert_eq!(fs::read(root.join("a.js"))?, b"old");
        assert_eq!(fs::read(root.join("gone.js"))?, b"gone");
        assert!(!root.join("added.js").exists());
        assert_eq!(fs::read_to_string(root.join(MANIFEST))?, previous);
        publish(
            root,
            Path::new(""),
            &outputs(&[("renamed.js", "recovered")]),
        )?;
        assert!(!root.join("a.js").exists());
        assert!(!root.join("gone.js").exists());
        assert_eq!(fs::read(root.join("renamed.js"))?, b"recovered");
        Ok(())
    }

    #[test]
    fn recovery_handles_pre_backup_interruptions_and_committed_cleanup() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        publish(root, Path::new(""), &outputs(&[("a.js", "old")]))?;
        let previous = fs::read_to_string(root.join(MANIFEST))?;
        for committed in [false, true] {
            let staging = root.join(".tangi-publish-interrupted");
            fs::create_dir_all(staging.join("backup"))?;
            let recovery = Recovery {
                previous: Some(previous.clone()),
                committed: if committed {
                    previous.clone()
                } else {
                    manifest_text(&[("a.js", "new")])?
                },
                files: vec![(
                    "a.js".into(),
                    Some(fingerprint(b"old")),
                    Some(fingerprint(if committed { b"old" } else { b"new" })),
                )],
            };
            fs::write(staging.join("recovery.json"), recovery.encode()?)?;
            let paths: Vec<_> = generated_paths(root)?.collect();
            assert_eq!(paths, vec![root.join("a.js")]);
            assert_eq!(fs::read(root.join("a.js"))?, b"old");
            assert!(!staging.exists());
        }
        Ok(())
    }

    #[test]
    fn incomplete_journal_write_never_blocks_a_new_publisher() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        let staging = root.join(".tangi-publish-incomplete");
        fs::create_dir(&staging)?;
        fs::write(staging.join("recovery.tmp"), b"[\"truncated")?;
        publish(root, Path::new(""), &outputs(&[("a.js", "good")]))?;
        assert_eq!(fs::read(root.join("a.js"))?, b"good");
        assert_eq!(fs::read(staging.join("recovery.tmp"))?, b"[\"truncated");
        Ok(())
    }

    #[test]
    fn recovery_rejects_unowned_paths_and_unexpected_staging_data() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        let lock = ".tangi-output.lock.swp";
        fs::write(root.join(lock), "reserved")?;
        assert!(publish(root, Path::new(""), &outputs(&[(lock, "generated")])).is_err());
        assert_eq!(fs::read(root.join(lock))?, b"reserved");
        let forged = Recovery {
            previous: None,
            committed: manifest_text(&[(lock, "reserved")])?,
            files: vec![(lock.into(), None, Some(fingerprint(b"reserved")))],
        };
        assert!(Recovery::decode(&forged.encode()?).is_err());
        publish(root, Path::new(""), &outputs(&[("a.js", "old")]))?;
        let previous = fs::read_to_string(root.join(MANIFEST))?;
        let staging = root.join(".tangi-publish-unrelated");
        fs::create_dir_all(staging.join("backup"))?;
        fs::write(root.join("manual.js"), "manual")?;
        let mut recovery = Recovery {
            previous: Some(previous.clone()),
            committed: previous,
            files: vec![("manual.js".into(), None, Some(fingerprint(b"manual")))],
        };
        recovery.stage(&staging)?;
        assert!(recover(root).is_err());
        assert_eq!(fs::read(root.join("manual.js"))?, b"manual");
        recovery.files.clear();
        recovery.stage(&staging)?;
        fs::write(staging.join("notes"), "user data")?;
        assert!(recover(root).is_err());
        assert_eq!(fs::read(staging.join("notes"))?, b"user data");
        fs::remove_file(staging.join("notes"))?;
        fs::write(staging.join("backup/0"), "unrelated")?;
        assert!(recover(root).is_err());
        assert_eq!(fs::read(staging.join("backup/0"))?, b"unrelated");
        Ok(())
    }

    #[test]
    fn recovery_mutations_recheck_late_target_and_backup_edits() -> Result<()> {
        for edit_backup in [false, true] {
            let directory = tempfile::tempdir()?;
            let root = directory.path();
            let staging = root.join(".tangi-publish-late-edit");
            fs::create_dir_all(staging.join("backup"))?;
            fs::write(root.join("a.js"), "new")?;
            fs::write(staging.join("backup/0"), "old")?;
            let file = (
                PathBuf::from("a.js"),
                Some(fingerprint(b"old")),
                Some(fingerprint(b"new")),
            );
            recover_file(root, &staging, 0, 0, &file, false)?;
            let edited = if edit_backup {
                staging.join("backup/0")
            } else {
                root.join("a.js")
            };
            fs::write(&edited, "manual")?;
            assert!(recover_file(root, &staging, 0, 0, &file, true).is_err());
            assert_eq!(fs::read(edited)?, b"manual");
            if edit_backup {
                assert_eq!(fs::read(root.join("a.js"))?, b"new");
            }
        }
        Ok(())
    }

    #[test]
    fn recovery_preserves_matching_uninstalled_outputs_with_stale_offset() -> Result<()> {
        for stale in [false, true] {
            for installed in [false, true] {
                let directory = tempfile::tempdir()?;
                let root = directory.path();
                if stale {
                    publish(root, Path::new(""), &outputs(&[("gone.js", "old")]))?;
                }
                let staging = root.join(".tangi-publish-before-install");
                fs::create_dir_all(staging.join("fresh"))?;
                fs::create_dir(staging.join("backup"))?;
                fs::write(staging.join("fresh/0"), "new")?;
                let mut files = Vec::new();
                if stale {
                    files.push(("gone.js".into(), Some(fingerprint(b"old")), None));
                }
                files.push(("a.js".into(), None, Some(fingerprint(b"new"))));
                let recovery = Recovery {
                    previous: if stale {
                        Some(fs::read_to_string(root.join(MANIFEST))?)
                    } else {
                        None
                    },
                    committed: manifest_text(&[("a.js", "new")])?,
                    files,
                };
                recovery.stage(&staging)?;
                if installed {
                    fs::rename(staging.join("fresh/0"), root.join("a.js"))?;
                } else {
                    // An independent writer created identical bytes before the
                    // staged artifact ever moved into the destination.
                    fs::write(root.join("a.js"), "new")?;
                    assert!(recover(root).is_err());
                    assert_eq!(fs::read(root.join("a.js"))?, b"new");
                    assert_eq!(fs::read(staging.join("fresh/0"))?, b"new");
                    fs::remove_file(root.join("a.js"))?;
                }
                recover(root)?;
                assert!(!root.join("a.js").exists());
                assert!(!staging.exists());
                if stale {
                    assert_eq!(fs::read(root.join("gone.js"))?, b"old");
                }
            }
        }
        Ok(())
    }

    #[test]
    fn concurrent_publishers_preserve_disjoint_scopes() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        std::thread::scope(|threads| {
            let workers: Vec<_> = (0..4)
                .map(|index| {
                    threads.spawn(move || {
                        let scope = format!("scope{index}");
                        for generation in 0..3 {
                            publish(
                                root,
                                Path::new(&scope),
                                &outputs(&[(&format!("{scope}/a.js"), &generation.to_string())]),
                            )?;
                        }
                        Ok::<_, anyhow::Error>(())
                    })
                })
                .collect();
            for worker in workers {
                worker.join().unwrap()?;
            }
            Ok::<_, anyhow::Error>(())
        })?;
        assert_eq!(read_manifest(root)?.len(), 4);
        for index in 0..4 {
            assert_eq!(
                fs::read_to_string(root.join(format!("scope{index}/a.js")))?,
                "2"
            );
        }
        Ok(())
    }

    #[test]
    fn repeated_nested_publication_checks_content_and_repairs_missing_output() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        let scope = Path::new("src");
        let artifacts: BTreeMap<_, _> = (0..257)
            .map(|index| {
                (
                    PathBuf::from(format!("src/nested/m{index}.ts")),
                    "before".into(),
                )
            })
            .collect();
        publish(root, scope, &artifacts)?;
        publish(root, scope, &artifacts)?;
        let missing = root.join("src/nested/m0.ts");
        fs::remove_file(&missing)?;
        publish(root, scope, &artifacts)?;
        assert_eq!(fs::read_to_string(&missing)?, "before");
        let mut edited = artifacts.clone();
        edited.insert(PathBuf::from("src/nested/m0.ts"), "after!".into());
        publish(root, scope, &edited)?;
        assert_eq!(fs::read_to_string(&missing)?, "after!");
        let last = root.join("src/nested/m99.ts");
        fs::write(&last, "manual")?;
        let error = publish(root, scope, &edited).unwrap_err();
        assert!(error.to_string().contains("owned output was modified"));
        assert_eq!(fs::read_to_string(&last)?, "manual");
        fs::write(last, "before")?;
        fs::write(&missing, "manual")?;
        let error = publish(root, scope, &edited).unwrap_err();
        assert!(error.to_string().contains("owned output was modified"));
        assert_eq!(fs::read_to_string(&missing)?, "manual");
        assert_eq!(fs::read_to_string(root.join("src/nested/m1.ts"))?, "before");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn publish_keeps_unchanged_files_and_restores_missing_outputs() -> Result<()> {
        use std::os::unix::fs::MetadataExt;
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        let scope = Path::new("src");
        let publish_pair = |body| {
            publish(
                root,
                scope,
                &outputs(&[("src/a.js", body), ("src/a.d.ts", "type")]),
            )
        };
        publish_pair("before")?;
        publish(
            root,
            Path::new("other"),
            &outputs(&[("other/b.js", "peer")]),
        )?;
        let manifest = fs::File::open(root.join(MANIFEST))?;
        publish_pair("before")?;
        assert_eq!(
            manifest.metadata()?.ino(),
            fs::metadata(root.join(MANIFEST))?.ino()
        );
        let declaration = root.join("src/a.d.ts");
        let original = fs::File::open(&declaration)?;
        publish_pair("after")?;
        assert_eq!(
            fs::metadata(&declaration)?.ino(),
            original.metadata()?.ino()
        );
        assert_eq!(fs::read_to_string(root.join("src/a.js"))?, "after");
        fs::remove_file(&declaration)?;
        publish_pair("after")?;
        assert_eq!(fs::read_to_string(declaration)?, "type");
        Ok(())
    }

    #[test]
    fn overlapping_scopes_prune_without_removing_unrelated_outputs() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        fs::write(root.join("cache"), "keep")?;
        publish(
            root,
            Path::new("src"),
            &outputs(&[
                ("src/a.ts", "a"),
                ("src/a.d.tg.ts", "decl"),
                ("src/b.ts", "b"),
            ]),
        )?;
        publish(root, Path::new("other"), &outputs(&[("other/c.js", "c")]))?;
        publish(
            root,
            Path::new("src/a.tg"),
            &outputs(&[("src/a.js", "new")]),
        )?;
        assert!(!root.join("src/a.ts").exists());
        assert!(!root.join("src/a.d.tg.ts").exists());
        assert_eq!(fs::read_to_string(root.join("src/b.ts"))?, "b");
        publish(root, Path::new("src"), &BTreeMap::new())?;
        assert!(!root.join("src/a.js").exists());
        assert!(!root.join("src/b.ts").exists());
        assert_eq!(fs::read_to_string(root.join("other/c.js"))?, "c");
        assert_eq!(fs::read_to_string(root.join("cache"))?, "keep");
        Ok(())
    }

    #[test]
    fn switching_layout_prunes_by_source_and_preserves_skipped_packages() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        let src = Path::new("src");
        publish(root, src, &outputs(&[("src/main.js", "old")]))?;
        super::publish_excluding(
            root,
            src,
            &outputs(&[("main.js", "new"), ("nested/lib.js", "peer")]),
            &[],
            src,
        )?;
        assert!(!root.join("src/main.js").exists());
        super::publish_excluding(
            root,
            src,
            &BTreeMap::new(),
            &[PathBuf::from("src/nested")],
            src,
        )?;
        assert!(!root.join("main.js").exists());
        assert_eq!(fs::read_to_string(root.join("nested/lib.js"))?, "peer");
        Ok(())
    }

    #[test]
    fn rejects_non_owned_modified_and_unsafe_outputs_before_pruning() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        publish(root, Path::new(""), &outputs(&[("a.js", "old")]))?;
        fs::write(root.join("manual.js"), "manual")?;
        for path in [
            "manual.js",
            "../escape.js",
            ".tangi-manifest.json",
            "/absolute.js",
        ] {
            assert!(publish(root, Path::new(""), &outputs(&[(path, "new")])).is_err());
            assert_eq!(fs::read_to_string(root.join("a.js"))?, "old");
        }
        fs::write(root.join("a.js"), "user edit")?;
        assert!(publish(root, Path::new(""), &BTreeMap::new()).is_err());
        assert_eq!(fs::read_to_string(root.join("a.js"))?, "user edit");
        Ok(())
    }

    #[test]
    fn late_install_failure_restores_old_files_and_manifest() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        publish(root, Path::new(""), &outputs(&[("a.js", "old")]))?;
        let before = fs::read(root.join(MANIFEST))?;
        fs::write(root.join("z-blocker"), "keep")?;
        assert!(
            publish(
                root,
                Path::new(""),
                &outputs(&[("a.js", "new"), ("z-blocker/child.js", "fail")])
            )
            .is_err()
        );
        assert_eq!(fs::read_to_string(root.join("a.js"))?, "old");
        assert_eq!(fs::read(root.join(MANIFEST))?, before);
        assert_eq!(fs::read_to_string(root.join("z-blocker"))?, "keep");
        Ok(())
    }

    #[test]
    fn malformed_manifest_cannot_claim_outside_files() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        fs::write(
            root.join(MANIFEST),
            r#"{"version":1,"files":{"../victim":{"scope":"","fingerprint":"0:0"}}}"#,
        )?;
        assert!(publish(root, Path::new(""), &BTreeMap::new()).is_err());
        Ok(())
    }

    #[test]
    fn malformed_ownership_records_cannot_authorize_overwrites() {
        for record in [
            r#"["","","0:0000000000000000",true]"#,
            r#"{"scope":"","fingerprint":"0:0000000000000000","helper":false}"#,
        ] {
            let input = format!(r#"{{"version":1,"files":{{"out.js":{record}}}}}"#);
            assert!(parse_manifest(input.as_bytes()).is_err());
        }
        assert!(parse_manifest(br#"[1,{}]"#).is_err());
    }

    #[test]
    fn aliased_manifest_entries_cannot_hide_modified_outputs() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        fs::create_dir(root.join("src"))?;
        fs::write(root.join("src/out.ts"), "manual")?;
        let manifest = json!({"version": 1, "files": {
            "src//out.ts": {"scope": "", "fingerprint": fingerprint(b"before")},
            "src/out.ts": {"scope": "", "fingerprint": fingerprint(b"manual")}
        }});
        fs::write(root.join(MANIFEST), manifest.to_string())?;
        assert!(publish(root, Path::new(""), &BTreeMap::new()).is_err());
        assert_eq!(fs::read_to_string(root.join("src/out.ts"))?, "manual");
        Ok(())
    }

    #[test]
    fn dotted_file_names_and_empty_cwd_builds_prune_deterministically() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        publish(
            root,
            Path::new("src"),
            &outputs(&[("src/a.b.ts", "old"), ("src/a.ts", "keep")]),
        )?;
        publish(
            root,
            Path::new("src/a.b.tg"),
            &outputs(&[("src/a.b.js", "new")]),
        )?;
        assert!(!root.join("src/a.b.ts").exists());
        assert_eq!(fs::read_to_string(root.join("src/a.ts"))?, "keep");
        let before = fs::read(root.join(MANIFEST))?;
        publish(
            root,
            Path::new("src/a.b.tg"),
            &outputs(&[("src/a.b.js", "new")]),
        )?;
        assert_eq!(fs::read(root.join(MANIFEST))?, before);
        assert!(
            publish(
                root,
                Path::new(""),
                &outputs(&[("x", "file"), ("x/y.js", "child")])
            )
            .is_err()
        );
        assert_eq!(fs::read(root.join(MANIFEST))?, before);
        publish(root, Path::new(""), &BTreeMap::new())?;
        assert!(!root.join("src/a.ts").exists());
        assert!(!root.join("src/a.b.js").exists());
        Ok(())
    }
    #[cfg(unix)]
    #[test]
    fn inspection_rechecks_leaves_and_does_not_cache_missing_parents() -> Result<()> {
        use std::os::unix::fs::symlink;
        let directory = tempfile::tempdir()?;
        let outside = tempfile::tempdir()?;
        let mut inspection = Inspection::default();
        let missing = directory.path().join("missing");
        inspection.inspect(&missing.join("first.js"))?;
        symlink(outside.path(), &missing)?;
        assert!(inspection.inspect(&missing.join("second.js")).is_err());
        let leaf = directory.path().join("leaf.js");
        fs::write(&leaf, "owned")?;
        inspection.inspect(&leaf)?;
        fs::remove_file(&leaf)?;
        symlink(outside.path().join("victim.js"), &leaf)?;
        assert!(inspection.inspect(&leaf).is_err());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn stale_pruning_rechecks_parents_after_read_only_validation() -> Result<()> {
        use std::os::unix::fs::symlink;
        let directory = tempfile::tempdir()?;
        let outside = tempfile::tempdir()?;
        let root = directory.path();
        let original = outputs(&[("nested/a.js", "a"), ("nested/b.js", "b")]);
        publish(root, Path::new(""), &original)?;
        let old = read_manifest(root)?;
        let manifest = fs::read(root.join(MANIFEST))?;
        let artifacts = BTreeMap::new();
        let next = prepare_manifest(root, Path::new(""), &old, &artifacts, &[], Path::new(""))?;
        // Matching copies can satisfy content checks through the swapped
        // parent; they must never authorize pruning outside the output tree.
        fs::write(outside.path().join("a.js"), "a")?;
        fs::write(outside.path().join("b.js"), "b")?;
        fs::rename(root.join("nested"), root.join("original"))?;
        symlink(outside.path(), root.join("nested"))?;
        assert!(publish_prepared(root, &old, &next, &artifacts).is_err());
        assert_eq!(fs::read_to_string(outside.path().join("a.js"))?, "a");
        assert_eq!(fs::read_to_string(outside.path().join("b.js"))?, "b");
        assert_eq!(fs::read_to_string(root.join("original/a.js"))?, "a");
        assert_eq!(fs::read_to_string(root.join("original/b.js"))?, "b");
        assert_eq!(fs::read(root.join(MANIFEST))?, manifest);
        Ok(())
    }

    #[test]
    fn restored_parent_cannot_authorize_modified_outputs_for_mutation() -> Result<()> {
        for replace in [false, true] {
            let directory = tempfile::tempdir()?;
            let root = directory.path();
            let original = outputs(&[("nested/a.js", "before"), ("nested/b.js", "before")]);
            publish(root, Path::new(""), &original)?;
            let manifest = fs::read(root.join(MANIFEST))?;
            // Model a read-only phase seeing matching copies while the original
            // directory is temporarily redirected. The original is restored
            // before mutation, so fresh path inspection alone cannot detect it.
            fs::rename(root.join("nested"), root.join("original"))?;
            fs::write(root.join("original/b.js"), "manual")?;
            fs::create_dir(root.join("nested"))?;
            fs::write(root.join("nested/a.js"), "before")?;
            fs::write(root.join("nested/b.js"), "before")?;
            let old = read_manifest(root)?;
            let artifacts = if replace {
                outputs(&[("nested/a.js", "after!"), ("nested/b.js", "after!")])
            } else {
                BTreeMap::new()
            };
            let next = prepare_manifest(root, Path::new(""), &old, &artifacts, &[], Path::new(""))?;
            fs::remove_dir_all(root.join("nested"))?;
            fs::rename(root.join("original"), root.join("nested"))?;
            let error = publish_prepared(root, &old, &next, &artifacts).unwrap_err();
            assert!(
                error.to_string().contains("owned output was modified"),
                "{error:#}"
            );
            assert_eq!(fs::read_to_string(root.join("nested/a.js"))?, "before");
            assert_eq!(fs::read_to_string(root.join("nested/b.js"))?, "manual");
            assert_eq!(fs::read(root.join(MANIFEST))?, manifest);
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn refuses_symlinked_parents_and_manifest() -> Result<()> {
        use std::os::unix::fs::symlink;
        let directory = tempfile::tempdir()?;
        let outside = tempfile::tempdir()?;
        symlink(outside.path(), directory.path().join("linked"))?;
        assert!(
            publish(
                directory.path(),
                Path::new(""),
                &outputs(&[("linked/a.js", "bad")])
            )
            .is_err()
        );
        symlink(
            outside.path().join("manifest"),
            directory.path().join(MANIFEST),
        )?;
        assert!(publish(directory.path(), Path::new(""), &BTreeMap::new()).is_err());
        assert!(!outside.path().join("a.js").exists());
        Ok(())
    }
}

#[cfg(test)]
#[path = "publish_handoff_tests.rs"]
mod handoff_tests;
