//! On-disk cache of per-module analyse results.
//!
//! Each compiled module gets a companion `.cache` file under
//! `.floe/cache/`. The cache records the source fingerprint and every
//! dependency's fingerprint, plus whether the analyse pass reported
//! errors. On the next `floe check` run, `CacheStore::is_fresh` compares
//! fingerprints and lets the caller skip re-analysing modules that
//! haven't changed.
//!
//! The on-disk format is `bincode`. Corrupted files are treated as a
//! miss: reading falls back to `None`, callers re-analyse, and the fresh
//! result overwrites the bad bytes on the next write.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use xxhash_rust::xxh3::xxh3_64;

use crate::resolve::ResolvedImports;

/// The frozen, serializable form of a module's analyse output. Carries
/// fingerprints (for invalidation), the `had_errors` flag (so we never
/// serve a failing module from cache), and the module's public
/// interface — type / function / const / for-block / trait declarations
/// — so downstream modules can type-check against cached imports
/// instead of re-parsing and re-resolving them.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModuleInterface {
    /// Content fingerprint of the source file this interface was built
    /// from.
    pub source_hash: u64,
    /// Every `.fl` dependency's path → content fingerprint at the time
    /// this module was analysed. Downstream invalidation reads this to
    /// notice when a dep has changed.
    pub dependency_hashes: HashMap<PathBuf, u64>,
    /// True when the analyse pass emitted at least one `Severity::Error`
    /// diagnostic. Freshness checks refuse to serve cached results for
    /// failing modules so the user sees the diagnostics every time.
    pub had_errors: bool,
    /// The module's public surface — every declaration a downstream
    /// module could import. Indexed by import-source string (e.g. the
    /// `./types` in `import { Foo } from "./types"`).
    pub resolved_imports: HashMap<String, ResolvedImports>,
}

impl ModuleInterface {
    /// Compute the xxh3 fingerprint of the given bytes.
    pub fn fingerprint(bytes: &[u8]) -> u64 {
        crate::timings::SOURCE_BYTES.add(bytes.len());
        xxh3_64(bytes)
    }

    fn payload_fingerprint(bytes: &[u8]) -> u64 {
        crate::timings::CACHE_PAYLOAD_BYTES.add(bytes.len());
        xxh3_64(bytes)
    }
}

// Check receipts consume dependency pairs once. Building a hash table only to
// iterate it immediately adds allocation and hashing to every warm module.
struct FreshDependencies(bool);

impl<'de> Deserialize<'de> for FreshDependencies {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = FreshDependencies;

            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("dependency fingerprints")
            }

            fn visit_map<M: serde::de::MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
                let mut fresh = true;
                while let Some((path, expected)) = map.next_entry::<&'de str, u64>()? {
                    if fresh {
                        fresh = std::fs::read(Path::new(path))
                            .is_ok_and(|bytes| {
                                crate::timings::record_read(Path::new(path));
                                ModuleInterface::fingerprint(&bytes) == expected
                            });
                    }
                }
                Ok(FreshDependencies(fresh))
            }
        }
        deserializer.deserialize_map(Visitor)
    }
}

/// Read / write cache files rooted at `cache_dir`. One instance per
/// build (`PackageCompiler` holds one) so the directory is created
/// lazily and paths share a stable prefix.
pub struct CacheStore {
    cache_dir: PathBuf,
    context: OnceLock<Option<u64>>,
    project_root: Option<PathBuf>,
}

impl CacheStore {
    pub fn new(cache_dir: PathBuf) -> Self {
        Self {
            cache_dir,
            context: OnceLock::from(Some(0)),
            project_root: None,
        }
    }

    /// Bind the cache lazily to the compiler and project inputs. Missing
    /// receipts and builds that never use the cache need no executable scan.
    pub(super) fn for_project(cache_dir: PathBuf, root: &Path) -> Self {
        Self {
            cache_dir,
            context: OnceLock::new(),
            project_root: Some(root.to_path_buf()),
        }
    }

    fn context(&self) -> Option<u64> {
        *self
            .context
            .get_or_init(|| Self::project_fingerprint(self.project_root.as_deref()?))
    }

    /// Identity of the running compiler, including local builds with the same version.
    pub fn compiler_fingerprint() -> Option<u64> {
        use std::sync::LazyLock;

        static COMPILER: LazyLock<Option<u64>> =
            LazyLock::new(|| CacheStore::file_fingerprint(&std::env::current_exe().ok()?).ok());
        *COMPILER
    }

    /// Hash every byte with bounded memory. Large executables use eight fixed
    /// content partitions, so independent hash work can overlap without mapping
    /// the executable or trusting its timestamps. Partitioning never depends on
    /// the host's CPU count: the same bytes must always have the same identity.
    fn file_fingerprint(path: &Path) -> std::io::Result<u64> {
        let _identity = crate::timings::COMPILER_ID.start();
        let file = std::fs::File::open(path)?;
        let len = file.metadata()?.len();
        if len < 16 * 1024 * 1024 {
            return Self::reader_fingerprint(file);
        }
        let file = std::sync::Mutex::new(file);
        let parts = std::thread::scope(|scope| -> std::io::Result<_> {
            let workers = [1, 2, 3, 4, 5, 6, 7].map(|part| {
                let file = &file;
                std::thread::Builder::new()
                    .spawn_scoped(scope, move || Self::partition_fingerprint(file, len, part))
                    .map_err(|_| part)
            });
            let first = Self::partition_fingerprint(&file, len, 0);
            // A process limit can prevent spawning. Read those partitions here;
            // still join all workers and fail closed on any read error or panic.
            let [second, third, fourth, fifth, sixth, seventh, eighth] =
                workers.map(|worker| match worker {
                    Ok(handle) => handle.join().map_err(|_| {
                        std::io::Error::other("executable fingerprint worker panicked")
                    })?,
                    Err(part) => Self::partition_fingerprint(&file, len, part),
                });
            Ok([
                first?, second?, third?, fourth?, fifth?, sixth?, seventh?, eighth?,
            ])
        })?;
        // A short partition is an error, and growth must not be silently omitted.
        // Metadata only bounds the work; it never substitutes for content reads.
        if file
            .into_inner()
            .map_err(|_| std::io::Error::other("executable fingerprint reader poisoned"))?
            .metadata()?
            .len()
            != len
        {
            return Err(std::io::Error::other(
                "executable changed while fingerprinting",
            ));
        }
        let mut hash = xxhash_rust::xxh3::Xxh3Default::new();
        hash.update(&len.to_le_bytes());
        for part in parts {
            hash.update(&part.to_le_bytes());
        }
        Ok(hash.digest())
    }

    fn reader_fingerprint(mut reader: impl std::io::Read) -> std::io::Result<u64> {
        let mut hash = xxhash_rust::xxh3::Xxh3Default::new();
        let mut buf = [0; 65536];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => return Ok(hash.digest()),
                Ok(size) => {
                    hash.update(&buf[..size]);
                    crate::timings::COMPILER_BYTES.add(size);
                }
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
    }

    fn partition_fingerprint(
        file: &std::sync::Mutex<std::fs::File>,
        len: u64,
        part: u64,
    ) -> std::io::Result<u64> {
        #[cfg(not(unix))]
        use std::io::{Read, Seek, SeekFrom};
        #[cfg(unix)]
        use std::os::unix::fs::FileExt;

        #[cfg(unix)]
        let reader = file
            .lock()
            .map_err(|_| std::io::Error::other("executable fingerprint reader poisoned"))?
            .try_clone()?;

        let start = (len / 8) * part;
        let end = if part == 7 { len } else { start + len / 8 };
        let mut offset = start;
        let mut hash = xxhash_rust::xxh3::Xxh3Default::new();
        // Eight workers read and hash concurrently. Keep their combined scratch
        // space at 512 KiB without depending on caller or worker stack sizes.
        let mut buf = vec![0; 64 * 1024];
        while offset < end {
            let size = (end - offset).min(buf.len() as u64) as usize;
            #[cfg(unix)]
            reader.read_exact_at(&mut buf[..size], offset)?;
            #[cfg(not(unix))]
            {
                // Cloned file handles share a cursor. Seek and read under one
                // lock, then release it before the expensive hashing work.
                let mut file = file
                    .lock()
                    .map_err(|_| std::io::Error::other("executable fingerprint reader poisoned"))?;
                file.seek(SeekFrom::Start(offset))?;
                file.read_exact(&mut buf[..size])?;
            }
            hash.update(&buf[..size]);
            crate::timings::COMPILER_BYTES.add(size);
            offset += size as u64;
        }
        Ok(hash.digest())
    }

    /// Content identity shared by the interface and emission caches.
    pub fn project_fingerprint(root: &Path) -> Option<u64> {
        let _cache = crate::timings::CACHE.start();
        use std::hash::{Hash, Hasher};
        use xxhash_rust::xxh3::Xxh3;

        let compiler = Self::compiler_fingerprint()?;
        let mut hash = Xxh3::with_seed(compiler);
        root.hash(&mut hash);
        for dir in root.ancestors() {
            for name in ["tsconfig.json", "package.json", "bun.lock", "bun.lockb"] {
                let path = dir.join(name);
                match std::fs::read(&path) {
                    Ok(bytes) => {
                        path.hash(&mut hash);
                        bytes.hash(&mut hash);
                        crate::timings::record_read(&path);
                        crate::timings::CONTEXT_BYTES.add(bytes.len());
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                    Err(_) => return None,
                }
            }
        }
        Some(hash.finish())
    }

    /// Cache path for a source file. Mirrors the source-relative layout
    /// so nothing collides across directories.
    fn cache_path(&self, relative_source: &Path) -> PathBuf {
        let mut out = self.cache_dir.clone();
        out.push(relative_source);
        out.set_extension("v6.cache");
        out
    }

    /// Try to read a previously-written interface. Returns `None` for a
    /// missing or corrupt file — corruption is recoverable because the
    /// next write overwrites it.
    pub fn read(&self, relative_source: &Path) -> Option<ModuleInterface> {
        let bytes = self.read_data(relative_source)?;
        let data = &bytes[16..];
        let (interface, consumed) =
            bincode::serde::decode_from_slice(data, bincode::config::standard()).ok()?;
        (consumed == data.len()).then_some(interface)
    }

    fn read_data(&self, relative_source: &Path) -> Option<Vec<u8>> {
        let bytes = std::fs::read(self.cache_path(relative_source)).ok()?;
        let (header, data) = bytes.split_at_checked(16)?;
        if header[..8] != self.context()?.to_le_bytes()
            || header[8..] != ModuleInterface::payload_fingerprint(data).to_le_bytes()
        {
            return None;
        }
        Some(bytes)
    }

    /// A check only needs source fingerprints, not allocated export trees.
    /// Validate the complete payload before decoding its fixed field prefix.
    pub(super) fn check(&self, relative_source: &Path, source: &str) -> bool {
        let Some(bytes) = self.read_data(relative_source) else {
            return false;
        };
        // Bincode encodes structs in field order. Keep this prefix in sync
        // with ModuleInterface; the full-interface round-trip test covers it.
        // Stream borrowed dependency pairs instead of allocating and hashing a
        // temporary map. Every byte remains covered by the payload checksum.
        let Ok((source_hash, consumed)) =
            bincode::serde::decode_from_slice::<u64, _>(
                &bytes[16..],
                bincode::config::standard(),
            )
        else {
            return false;
        };
        if source_hash != ModuleInterface::fingerprint(source.as_bytes()) {
            return false;
        }
        let Ok(((dependencies, had_errors), _)) =
            bincode::serde::borrow_decode_from_slice::<(FreshDependencies, bool), _>(
                &bytes[16 + consumed..],
                bincode::config::standard(),
            )
        else {
            return false;
        };
        !had_errors && dependencies.0
    }

    /// Write an interface, creating parent directories as needed.
    pub fn write(
        &self,
        relative_source: &Path,
        interface: &ModuleInterface,
    ) -> std::io::Result<()> {
        let path = self.cache_path(relative_source);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let context = self
            .context()
            .ok_or_else(|| std::io::Error::other("cannot fingerprint cache context"))?;
        let mut bytes = Vec::new();
        bytes.extend(context.to_le_bytes());
        bytes.extend([0; 8]);
        bincode::serde::encode_into_std_write(interface, &mut bytes, bincode::config::standard())
            .map_err(|e| std::io::Error::other(format!("bincode encode: {e}")))?;
        let checksum = ModuleInterface::payload_fingerprint(&bytes[16..]);
        bytes[8..16].copy_from_slice(&checksum.to_le_bytes());
        std::fs::write(&path, bytes)
    }

    /// Check whether the cached interface still matches the current
    /// source text and every dependency on disk. A `true` answer means
    /// the caller may skip re-analysing this module; a `false` answer
    /// means something changed (or the cache is stale) and re-analyse
    /// is required.
    pub fn is_fresh(
        interface: &ModuleInterface,
        current_source: &str,
        dependency_sources: &HashMap<PathBuf, String>,
    ) -> bool {
        if interface.had_errors {
            // Don't serve a failing module from cache — the user needs
            // to see the diagnostics every time.
            return false;
        }
        if ModuleInterface::fingerprint(current_source.as_bytes()) != interface.source_hash {
            return false;
        }
        for (path, hash) in &interface.dependency_hashes {
            match dependency_sources.get(path) {
                Some(dep_source) => {
                    if ModuleInterface::fingerprint(dep_source.as_bytes()) != *hash {
                        return false;
                    }
                }
                // Dependency vanished from disk — treat as changed.
                None => return false,
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn iface(source: &str, dep_hashes: HashMap<PathBuf, u64>, had_errors: bool) -> ModuleInterface {
        ModuleInterface {
            source_hash: ModuleInterface::fingerprint(source.as_bytes()),
            dependency_hashes: dep_hashes,
            had_errors,
            resolved_imports: HashMap::new(),
        }
    }

    #[test]
    fn cache_round_trips_a_clean_interface() {
        let tmp = TempDir::new().unwrap();
        let store = CacheStore::new(tmp.path().to_path_buf());
        let src = "const x = 42";
        let i = iface(src, HashMap::new(), false);
        store.write(Path::new("x.fl"), &i).unwrap();
        let read = store.read(Path::new("x.fl")).unwrap();
        assert_eq!(read.source_hash, i.source_hash);
        assert!(!read.had_errors);
    }

    #[test]
    fn is_fresh_matches_unchanged_source() {
        let src = "const x = 42";
        let i = iface(src, HashMap::new(), false);
        assert!(CacheStore::is_fresh(&i, src, &HashMap::new()));
    }

    #[test]
    fn is_fresh_rejects_changed_source() {
        let i = iface("const x = 42", HashMap::new(), false);
        assert!(!CacheStore::is_fresh(&i, "const x = 43", &HashMap::new()));
    }

    #[test]
    fn is_fresh_rejects_changed_dependency() {
        let dep_path = PathBuf::from("dep.fl");
        let dep_source = "struct A {}";
        let mut dep_hashes = HashMap::new();
        dep_hashes.insert(
            dep_path.clone(),
            ModuleInterface::fingerprint(dep_source.as_bytes()),
        );
        let i = iface("const x = 42", dep_hashes, false);
        let mut current_deps = HashMap::new();
        // Dep now has different content.
        current_deps.insert(dep_path, "struct A { b: number }".to_string());
        assert!(!CacheStore::is_fresh(&i, "const x = 42", &current_deps));
    }

    #[test]
    fn is_fresh_rejects_vanished_dependency() {
        let mut dep_hashes = HashMap::new();
        dep_hashes.insert(PathBuf::from("dep.fl"), 42);
        let i = iface("const x = 42", dep_hashes, false);
        assert!(!CacheStore::is_fresh(&i, "const x = 42", &HashMap::new()));
    }

    #[test]
    fn is_fresh_refuses_to_serve_failing_module() {
        let i = iface("const x = 42", HashMap::new(), /* had_errors */ true);
        assert!(!CacheStore::is_fresh(&i, "const x = 42", &HashMap::new()));
    }

    #[test]
    fn corrupt_cache_file_reads_as_none() {
        let tmp = TempDir::new().unwrap();
        let store = CacheStore::new(tmp.path().to_path_buf());
        let cache_path = store.cache_path(Path::new("bad.fl"));
        std::fs::create_dir_all(cache_path.parent().unwrap()).unwrap();
        std::fs::write(&cache_path, b"garbage bytes not bincode").unwrap();
        assert!(store.read(Path::new("bad.fl")).is_none());
    }

    #[test]
    fn missing_cache_file_reads_as_none() {
        let tmp = TempDir::new().unwrap();
        let store = CacheStore::new(tmp.path().to_path_buf());
        assert!(store.read(Path::new("nope.fl")).is_none());
    }

    #[test]
    fn round_trips_full_resolved_imports_interface() {
        use crate::parser::Parser;
        use crate::resolve::{self, TsconfigPaths};

        // Write a tiny `.fl` module with types + fns + consts, parse and
        // resolve it, then bincode round-trip the resulting interface.
        let tmp = TempDir::new().unwrap();
        let src_path = tmp.path().join("lib.fl");
        std::fs::write(
            &src_path,
            "export struct Foo { name: string }\nexport fn greet(f: Foo): string { f.name }\nexport const MAX: number = 10\n",
        )
        .unwrap();
        let importer_path = tmp.path().join("app.fl");
        std::fs::write(&importer_path, r#"import { Foo, greet, MAX } from "./lib""#).unwrap();
        let src = std::fs::read_to_string(&importer_path).unwrap();
        let program = Parser::new(&src).parse_program().unwrap();
        let resolved =
            resolve::resolve_imports(&importer_path, &program, &TsconfigPaths::default());

        let store = CacheStore::new(tmp.path().join("cache"));
        let interface = ModuleInterface {
            source_hash: ModuleInterface::fingerprint(src.as_bytes()),
            dependency_hashes: HashMap::new(),
            had_errors: false,
            resolved_imports: resolved.clone(),
        };
        store.write(Path::new("app.fl"), &interface).unwrap();
        assert!(store.check(Path::new("app.fl"), &src));
        let read = store.read(Path::new("app.fl")).unwrap();

        // The deserialized imports should contain the same entries we
        // resolved pre-serialization.
        assert_eq!(
            read.resolved_imports.keys().collect::<Vec<_>>(),
            resolved.keys().collect::<Vec<_>>()
        );
        let lib = read.resolved_imports.get("./lib").unwrap();
        assert_eq!(lib.type_decls.len(), 1);
        assert_eq!(lib.type_decls[0].name, "Foo");
        assert_eq!(lib.function_decls.len(), 1);
        assert_eq!(lib.function_decls[0].name, "greet");
        assert!(lib.const_names.iter().any(|n| n == "MAX"));
    }

    #[test]
    fn check_receipt_validates_source_dependencies_and_complete_payload() {
        let tmp = TempDir::new().unwrap();
        let store = CacheStore::new(tmp.path().join("cache"));
        let source = "const answer = 42";
        let dependency = tmp.path().join("dependency.fl");
        std::fs::write(&dependency, "export const value = 42").unwrap();
        let interface = iface(
            source,
            HashMap::from([(
                dependency.clone(),
                ModuleInterface::fingerprint(b"export const value = 42"),
            )]),
            false,
        );
        let path = Path::new("answer.fl");
        store.write(path, &interface).unwrap();
        assert!(store.check(path, source));
        assert!(!store.check(path, "const answer = 43"));
        std::fs::write(&dependency, "export const value = 43").unwrap();
        assert!(!store.check(path, source));
        std::fs::remove_file(&dependency).unwrap();
        assert!(!store.check(path, source));
        std::fs::write(&dependency, "export const value = 42").unwrap();
        assert!(store.check(path, source));

        let file = store.cache_path(path);
        let bytes = std::fs::read(&file).unwrap();
        // Even damage after the fingerprints must invalidate a check.
        let mut corrupt = bytes.clone();
        *corrupt.last_mut().unwrap() ^= 1;
        std::fs::write(&file, corrupt).unwrap();
        assert!(!store.check(path, source));
        assert!(store.read(path).is_none());
        std::fs::write(&file, &bytes[..bytes.len() - 1]).unwrap();
        assert!(!store.check(path, source));
        let other_context = CacheStore {
            cache_dir: store.cache_dir.clone(),
            context: OnceLock::from(Some(1)),
            project_root: None,
        };
        std::fs::write(&file, bytes).unwrap();
        assert!(!other_context.check(path, source));
        store
            .write(path, &iface(source, HashMap::new(), true))
            .unwrap();
        assert!(!store.check(path, source));
    }

    #[test]
    fn unused_project_cache_does_not_fingerprint() {
        let tmp = TempDir::new().unwrap();
        let store = CacheStore::for_project(tmp.path().join("cache"), tmp.path());
        assert!(store.context.get().is_none());
        assert!(store.read(Path::new("missing.fl")).is_none());
        assert!(!store.check(Path::new("missing.fl"), "const x = 1"));
        assert!(store.context.get().is_none());
        store
            .write(
                Path::new("x.fl"),
                &iface("const x = 1", HashMap::new(), false),
            )
            .unwrap();
        assert!(store.read(Path::new("x.fl")).is_some());
        assert!(store.context.get().is_some());
    }

    #[test]
    fn project_context_rejects_same_length_config_changes_and_unreadable_inputs() {
        let tmp = TempDir::new().unwrap();
        let cache_dir = tmp.path().join("cache");
        let config = tmp.path().join("package.json");
        std::fs::write(&config, r#"{"name":"first"}"#).unwrap();
        let source = "const x = 1";
        let path = Path::new("x.fl");
        let original = CacheStore::for_project(cache_dir.clone(), tmp.path());
        original
            .write(path, &iface(source, HashMap::new(), false))
            .unwrap();
        let unchanged = CacheStore::for_project(cache_dir.clone(), tmp.path());
        assert!(unchanged.check(path, source));
        std::fs::write(&config, r#"{"name":"other"}"#).unwrap();
        let changed = CacheStore::for_project(cache_dir.clone(), tmp.path());
        assert!(!changed.check(path, source));
        assert!(changed.read(path).is_none());
        std::fs::remove_file(&config).unwrap();
        std::fs::create_dir(&config).unwrap();
        let unreadable = CacheStore::for_project(cache_dir, tmp.path());
        assert!(unreadable.read(path).is_none());
        assert!(!unreadable.check(path, source));
        assert!(
            unreadable
                .write(path, &iface(source, HashMap::new(), false))
                .is_err()
        );
        assert!(original.check(path, source));
    }

    #[test]
    #[ignore = "targeted unused cache startup cost measurement"]
    fn unused_cache_startup_profile() {
        use std::hint::black_box;
        use std::time::Instant;

        let tmp = TempDir::new().unwrap();
        let cache_dir = tmp.path().join("cache");
        let start = Instant::now();
        let store = CacheStore::for_project(cache_dir.clone(), tmp.path());
        assert!(store.read(Path::new("missing.fl")).is_none());
        let lazy = start.elapsed();
        let start = Instant::now();
        black_box(CacheStore::project_fingerprint(tmp.path()).unwrap());
        let eager = start.elapsed();
        eprintln!("unused cache startup: eager={eager:?}, lazy={lazy:?}");
    }

    #[test]
    fn streamed_fingerprint_covers_boundaries_and_same_length_edits() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("executable");
        for size in [0, 1, 65535, 65536, 65537, 196619] {
            let mut bytes: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
            std::fs::write(&path, &bytes).unwrap();
            let original = CacheStore::file_fingerprint(&path).unwrap();
            assert_eq!(original, ModuleInterface::fingerprint(&bytes));
            if let Some(last) = bytes.last_mut() {
                *last ^= 1;
                std::fs::write(&path, &bytes).unwrap();
                let changed = CacheStore::file_fingerprint(&path).unwrap();
                assert_ne!(original, changed);
                assert_eq!(changed, ModuleInterface::fingerprint(&bytes));
            }
        }
    }

    #[test]
    fn executable_partitions_invalidate_same_length_changes_and_fail_closed() {
        use std::io::{Seek, SeekFrom, Write};

        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("compiler");
        let len = 16 * 1024 * 1024 + 7;
        let mut file = std::fs::File::create(&path).unwrap();
        file.set_len(len).unwrap();
        let original = CacheStore::file_fingerprint(&path).unwrap();
        let store = CacheStore {
            cache_dir: tmp.path().join("cache"),
            context: OnceLock::from(Some(original)),
            project_root: None,
        };
        let source = "const answer = 42";
        store
            .write(
                Path::new("answer.fl"),
                &iface(source, HashMap::new(), false),
            )
            .unwrap();
        for offset in std::iter::once(0)
            .chain((1..8).flat_map(|part| [(len / 8) * part - 1, (len / 8) * part]))
            .chain(std::iter::once(len - 1))
        {
            file.seek(SeekFrom::Start(offset)).unwrap();
            file.write_all(&[1]).unwrap();
            let changed = CacheStore::file_fingerprint(&path).unwrap();
            assert_ne!(original, changed, "missed byte {offset}");
            let changed_store = CacheStore {
                cache_dir: store.cache_dir.clone(),
                context: OnceLock::from(Some(changed)),
                project_root: None,
            };
            assert!(!changed_store.check(Path::new("answer.fl"), source));
            assert!(changed_store.read(Path::new("answer.fl")).is_none());
            file.seek(SeekFrom::Start(offset)).unwrap();
            file.write_all(&[0]).unwrap();
        }
        assert_eq!(original, CacheStore::file_fingerprint(&path).unwrap());
        file.set_len(len + 1).unwrap();
        assert_ne!(original, CacheStore::file_fingerprint(&path).unwrap());
        // A partition shortened after its length was obtained must fail, not
        // hash a prefix and silently accept it as a complete executable.
        file.set_len(len / 2).unwrap();
        let file = std::sync::Mutex::new(std::fs::File::open(&path).unwrap());
        assert_eq!(
            CacheStore::partition_fingerprint(&file, len, 7)
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::UnexpectedEof
        );
        assert!(CacheStore::file_fingerprint(tmp.path()).is_err());
        assert!(CacheStore::file_fingerprint(&tmp.path().join("missing")).is_err());
    }

    #[test]
    fn fingerprint_retries_interrupted_reads_but_rejects_partial_failures() {
        struct Reader {
            interrupted: bool,
            failed: bool,
        }
        impl std::io::Read for Reader {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                if !self.interrupted {
                    self.interrupted = true;
                    return Err(std::io::ErrorKind::Interrupted.into());
                }
                if !self.failed {
                    self.failed = true;
                    buf[..3].copy_from_slice(b"abc");
                    return Ok(3);
                }
                Err(std::io::ErrorKind::PermissionDenied.into())
            }
        }
        assert_eq!(
            CacheStore::reader_fingerprint(Reader {
                interrupted: false,
                failed: false,
            })
            .unwrap_err()
            .kind(),
            std::io::ErrorKind::PermissionDenied
        );
    }

    #[test]
    #[ignore = "targeted full-content executable fingerprint cost measurement"]
    fn executable_fingerprint_profile() {
        use std::hint::black_box;
        use std::time::Instant;

        let path = std::env::current_exe().unwrap();
        let start = Instant::now();
        black_box(CacheStore::reader_fingerprint(std::fs::File::open(&path).unwrap()).unwrap());
        let sequential = start.elapsed();
        let start = Instant::now();
        black_box(CacheStore::file_fingerprint(&path).unwrap());
        let parallel = start.elapsed();
        eprintln!(
            "full executable fingerprint ({} bytes): sequential={sequential:?}, parallel={parallel:?}",
            std::fs::metadata(path).unwrap().len()
        );
    }
}

#[cfg(test)]
#[path = "cache_check_tests.rs"]
mod check_tests;
