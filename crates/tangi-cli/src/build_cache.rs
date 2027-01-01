//! Reuse a completed emission across CLI invocations. The artifacts themselves
//! stay in the output tree; the cache stores only a digest, never paths or code.
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use oxc_allocator::Allocator;
use oxc_parser::Parser;
use oxc_span::SourceType;
use tangi_core::build::{CacheStore, CompiledFile};

use crate::{Emit, Project, publish};

type Files = BTreeMap<PathBuf, String>;

#[derive(Default)]
struct DirectoryFingerprints {
    ambient: BTreeSet<PathBuf>,
    packages: BTreeSet<PathBuf>,
    configurations: BTreeSet<PathBuf>,
}

fn fingerprint_directory(
    root: &Path,
    dir: &Path,
    key: &mut DefaultHasher,
    checked: &mut DirectoryFingerprints,
) -> Option<()> {
    // Installed ambient declarations and TS libraries require an external-file
    // inventory. Self-contained compiler options can instead be hashed in full.
    for parent in dir.ancestors() {
        if !checked.ambient.insert(parent.to_owned()) {
            break;
        }
        let config = parent.join("tsconfig.json");
        if config.try_exists().ok()? {
            fingerprint_tsconfig(&config, key)?;
        }
        if parent.join("node_modules/@types").is_dir()
            || parent
                .join("node_modules/typescript/lib/lib.es5.d.ts")
                .try_exists()
                .ok()?
        {
            return None;
        }
    }
    fingerprint_configuration(dir, checked)?;
    // Nested packages can change how a peer is emitted.
    for nested in dir.ancestors().take_while(|p| *p != root) {
        if !checked.packages.insert(nested.to_owned()) {
            break;
        }
        let config = nested.join("package.json");
        if config.try_exists().ok()? {
            config.hash(key);
            fs::read(config).ok()?.hash(key);
        }
    }
    Some(())
}

fn fingerprint_tsconfig(path: &Path, key: &mut DefaultHasher) -> Option<()> {
    let text = fs::read_to_string(path).ok()?;
    let config: serde_json::Value =
        serde_json::from_str(&tangi_core::resolve::strip_jsonc_comments(&text)).ok()?;
    let config = config.as_object()?;
    if config.keys().any(|key| key != "compilerOptions") {
        return None;
    }
    if let Some(options) = config.get("compilerOptions") {
        for (name, value) in options.as_object()? {
            let safe = match name.as_str() {
                "target" | "module" | "moduleResolution" | "rootDir" | "outDir" | "jsx"
                | "newLine" => value.is_string(),
                "types" => value.as_array().is_some_and(Vec::is_empty),
                "strict"
                | "strictNullChecks"
                | "strictFunctionTypes"
                | "strictBindCallApply"
                | "strictPropertyInitialization"
                | "noImplicitAny"
                | "noImplicitThis"
                | "alwaysStrict"
                | "useUnknownInCatchVariables"
                | "noUnusedLocals"
                | "noUnusedParameters"
                | "noImplicitReturns"
                | "noFallthroughCasesInSwitch"
                | "noUncheckedIndexedAccess"
                | "exactOptionalPropertyTypes"
                | "skipLibCheck"
                | "skipDefaultLibCheck"
                | "declaration"
                | "declarationMap"
                | "sourceMap"
                | "inlineSourceMap"
                | "inlineSources"
                | "noEmit"
                | "noEmitOnError"
                | "emitDeclarationOnly"
                | "removeComments"
                | "esModuleInterop"
                | "allowSyntheticDefaultImports"
                | "forceConsistentCasingInFileNames"
                | "isolatedModules"
                | "verbatimModuleSyntax"
                | "allowImportingTsExtensions"
                | "resolveJsonModule" => value.is_boolean(),
                _ => false,
            };
            if !safe {
                return None;
            }
        }
    }
    path.hash(key);
    text.hash(key);
    tangi_core::timings::CONTEXT_BYTES.add(text.len());
    Some(())
}

fn fingerprint_configuration(dir: &Path, checked: &mut DirectoryFingerprints) -> Option<()> {
    // Eligibility only needs discovery, not parsing a configuration. Remember
    // negative discovery within this fingerprint, never across invocations.
    for parent in dir.ancestors() {
        if !checked.configurations.insert(parent.to_owned()) {
            break;
        }
        if parent.join("tangi.config.tg").try_exists().ok()?
            || parent.join("tangi.jsonc").try_exists().ok()?
        {
            return None;
        }
        if parent.join("package.json").is_file() {
            break;
        }
    }
    Some(())
}

fn root_outputs(
    project: &Project,
    inputs: &[CompiledFile],
) -> Option<(BTreeSet<PathBuf>, Vec<PathBuf>)> {
    let mut roots = BTreeSet::new();
    let mut outputs = Vec::new();
    for input in inputs {
        let file = input.source_path.canonicalize().ok()?;
        if project.root.join(&input.source_path) != file || !roots.insert(file.clone()) {
            return None;
        }
        let relative = file
            .strip_prefix(&project.root)
            .ok()?
            .strip_prefix(&project.prefix)
            .ok()?;
        let extensions: &[&str] = match project.emit {
            Emit::Ts => &["ts", "d.tg.ts", "d.tg.ts.map"],
            Emit::Js => &["js", "d.ts", "js.map", "d.ts.map"],
            Emit::Dts => &["d.ts", "d.ts.map"],
        };
        outputs.extend(extensions.iter().map(|ext| relative.with_extension(ext)));
    }
    Some((roots, outputs))
}

// A failed read is a cache miss. Only a complete read under the publication
// lock can also validate ownership; speculative reads never authorize writes.
fn read_outputs(root: &Path, paths: &[PathBuf]) -> Option<Files> {
    let _cache = tangi_core::timings::CACHE.start();
    let read = |batch: &[PathBuf]| {
        let mut inspection = publish::Inspection::default();
        batch
            .iter()
            .map(move |relative| {
                let path = root.join(relative);
                inspection.inspect(&path).ok()?;
                Some((relative.clone(), fs::read_to_string(path).ok()?))
            })
            .collect::<Option<Vec<_>>>()
    };
    if paths.len() < 256 {
        return Some(read(paths)?.into_iter().collect());
    }
    std::thread::scope(|scope| {
        let mut batches = paths.chunks(paths.len().div_ceil(4));
        let first = batches.next()?;
        let workers = batches
            .map(|batch| {
                std::thread::Builder::new()
                    .spawn_scoped(scope, move || read(batch))
                    .ok()
            })
            .collect::<Option<Vec<_>>>()?;
        let mut files = Vec::with_capacity(paths.len());
        files.extend(read(first)?);
        for worker in workers {
            files.extend(worker.join().ok()??);
        }
        Some(files.into_iter().collect())
    })
}

pub(super) struct Receipt {
    path: PathBuf,
    outputs: Vec<PathBuf>,
    key: DefaultHasher,
}

impl Receipt {
    // Always check and lower first: warnings, fresh resolution and all generated
    // source maps remain observable. Only skip TSRS for a closed virtual graph.
    pub fn new(project: &Project, inputs: &[CompiledFile]) -> Option<Self> {
        let _cache = tangi_core::timings::CACHE.start();
        if inputs.is_empty() || inputs.iter().any(|input| input.has_jsx) {
            return None;
        }
        let mut key = DefaultHasher::new();
        let helpers =
            project.emit == Emit::Js && crate::helpers::enabled(project.manifest.as_ref()).ok()?;
        (
            &project.source,
            &project.output,
            &project.prefix,
            std::mem::discriminant(&project.emit),
            project.dependencies,
            helpers,
        )
            .hash(&mut key);
        let path = project
            .root
            .join(".tangi/cache")
            .join(format!("build-{:016x}.stamp", key.finish()));
        (project.emit == Emit::Js && crate::emit::inline_sources()).hash(&mut key);
        publish::inspect(&path).ok()?;
        let (roots, mut outputs) = root_outputs(project, inputs)?;
        if helpers {
            outputs.extend(crate::helpers::NAMES.map(PathBuf::from));
        }
        // Resolve every edge afresh, including TypeScript peers. Fingerprint
        // source text, never an interface loaded from the project cache.
        // Contract text participates independently from optimized runtime code.
        // Different requests require the full native checker; matching requests
        // share the conservative resolution graph below.
        for input in inputs {
            input.declaration_code.hash(&mut key);
            if let Some(contract) = &input.declaration_code
                && contract != &input.code
            {
                let imports = |code: &str| {
                    let arena = Allocator::default();
                    let parsed = Parser::new(&arena, code, SourceType::ts()).parse();
                    parsed.errors.is_empty().then(|| {
                        parsed
                            .module_record
                            .requested_modules
                            .keys()
                            .map(|name| name.as_str().to_owned())
                            .collect::<BTreeSet<_>>()
                    })
                };
                if imports(contract)? != imports(&input.code)? {
                    return None;
                }
            }
        }
        let mut sources: BTreeMap<_, _> = inputs
            .iter()
            .map(|input| {
                (
                    input.source_path.clone(),
                    Cow::Borrowed(input.code.as_str()),
                )
            })
            .collect();
        let mut visited = BTreeSet::new();
        let mut directories = BTreeSet::new();
        let mut checked = DirectoryFingerprints::default();
        let mut arena = Allocator::default();
        while let Some((file, code)) = sources.pop_first() {
            if !visited.insert(file.clone()) {
                continue;
            }
            if file.with_extension("tsx").try_exists().ok()? {
                return None;
            }
            if file.extension()?.to_str()? == "tg" && file.with_extension("ts").try_exists().ok()? {
                return None;
            }
            let dir = file.parent()?;
            if directories.insert(dir.to_owned()) {
                fingerprint_directory(&project.root, dir, &mut key, &mut checked)?;
            }
            file.hash(&mut key);
            code.hash(&mut key);
            tangi_core::timings::SOURCE_BYTES.add(code.len());
            arena.reset();
            let parsed = Parser::new(&arena, &code, SourceType::ts()).parse();
            if !parsed.errors.is_empty()
                || !parsed.module_record.dynamic_imports.is_empty()
                // Reference directives have JS whitespace/BOM rules, not Rust's.
                // False positives only disable reuse; leave parsing to native TS.
                || code.contains("<reference")
            {
                return None;
            }
            for name in parsed.module_record.requested_modules.keys() {
                let mut targets = BTreeSet::new();
                crate::emit::deployment_target(&file, name.as_str(), &mut targets).ok()?;
                let target = targets.first()?;
                if project.dependencies == crate::emit::Dependencies::Preserve
                    && !roots.contains(target)
                {
                    // Host sources remain checked by the native compiler; this
                    // deployment-only receipt cannot attest to their diagnostics.
                    return None;
                }
                // TS output keeps directory requests unchanged. Native resolution
                // can prefer a sibling declaration over the Tangi directory.
                let stem = name.as_str().strip_suffix(".js").unwrap_or(name.as_str());
                if project.emit == Emit::Ts && !dir.join(format!("{stem}.tg")).is_file() {
                    return None;
                }
                if roots.contains(target) || visited.contains(target) {
                    continue;
                }
                // Only TS implementation peers are eligible. Declaration files,
                // JS, JSX and Tangi outside the freshly checked roots stay cold.
                if project.emit != Emit::Js
                    || target.extension()?.to_str()? != "ts"
                    || target.file_name()?.to_str()?.ends_with(".d.ts")
                {
                    return None;
                }
                let relative = target
                    .strip_prefix(&project.root)
                    .ok()?
                    .strip_prefix(&project.prefix)
                    .ok()?;
                if !sources.contains_key(target) {
                    outputs.extend(
                        ["js", "d.ts", "js.map", "d.ts.map"]
                            .iter()
                            .map(|ext| relative.with_extension(ext)),
                    );
                    sources.insert(target.clone(), Cow::Owned(fs::read_to_string(target).ok()?));
                }
            }
        }
        CacheStore::project_fingerprint(&project.root)?.hash(&mut key);
        Some(Self { path, outputs, key })
    }

    pub fn digest(&self, files: &Files) -> [u8; 8] {
        tangi_core::timings::ARTIFACT_BYTES.add_with(|| files.values().map(String::len).sum());
        let mut hash = self.key.clone();
        files.hash(&mut hash);
        hash.finish().to_le_bytes()
    }

    pub fn reuse(&self, output: &Path) -> Option<Files> {
        let mut stamp = fs::File::open(&self.path).ok()?;
        let mut expected = [0; 8];
        stamp.read_exact(&mut expected).ok()?;
        if stamp.read(&mut [0]).ok()? != 0 {
            return None;
        }
        let files = read_outputs(output, &self.outputs)?;
        (self.digest(&files) == expected).then_some(files)
    }

    pub fn save(&self, digest: [u8; 8]) -> std::io::Result<()> {
        publish::inspect(&self.path).map_err(std::io::Error::other)?;
        let dir = self.path.parent().expect("cache file has a parent");
        fs::create_dir_all(dir)?;
        publish::inspect(&self.path).map_err(std::io::Error::other)?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        tmp.write_all(&digest)?;
        tmp.persist(&self.path)?;
        Ok(())
    }
}

// Persist only fingerprints. Names come from fresh input discovery, never
// from cache data. Code remains in publication-owned output files.
struct Module {
    path: PathBuf,
    source: Option<String>,
    hash: u64,
    signature: Option<u64>,
    replay_warning: bool,
    changed: bool,
}

pub(super) struct Standalone {
    path: PathBuf,
    context: u64,
    slot: u64,
    directories: BTreeSet<PathBuf>,
    modules: Vec<Module>,
    outputs: Vec<PathBuf>,
    artifacts: Option<Files>,
    output_hash: u64,
    javascript: bool,
    complete: bool,
}

fn hash(value: impl Hash) -> u64 {
    let mut hash = DefaultHasher::new();
    value.hash(&mut hash);
    hash.finish()
}

impl Standalone {
    pub fn new(project: &Project, files: &[PathBuf]) -> Option<Self> {
        let _cache = tangi_core::timings::CACHE.start();
        tangi_core::timings::CACHE_ATTEMPTS.add(1);
        if files.is_empty() {
            return None;
        }
        // Declaration-only publication must never validate a runtime receipt.
        if project.emit == Emit::Dts {
            return None;
        }
        let slot = hash((
            &project.source,
            &project.output,
            &project.prefix,
            std::mem::discriminant(&project.emit),
            project.dependencies,
        ));
        let path = project
            .root
            .join(".tangi/cache")
            .join(format!("standalone-{slot:016x}.stamp"));
        publish::inspect(&path).ok()?;
        let mut directories = BTreeSet::new();
        let mut modules = Vec::with_capacity(files.len());
        let extensions: &[&str] = match project.emit {
            Emit::Ts => &["ts", "d.tg.ts", "d.tg.ts.map"],
            Emit::Js => &["js", "d.ts", "js.map", "d.ts.map"],
            Emit::Dts => &["d.ts", "d.ts.map"],
        };
        let mut outputs = Vec::with_capacity(files.len() * extensions.len());
        let mut inspection = publish::Inspection::default();
        for file in files {
            inspection.inspect(file).ok()?;
            // Inspection already checked every ancestor and leaf for links.
            // A normalized absolute Unix path needs no second filesystem walk.
            let canonical = if cfg!(unix)
                && file.is_absolute()
                && !file
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
            {
                file.clone()
            } else {
                file.canonicalize().ok()?
            };
            if project.root.join(file) != canonical {
                return None;
            }
            let relative = canonical
                .strip_prefix(&project.root)
                .ok()?
                .strip_prefix(&project.prefix)
                .ok()?;
            outputs.extend(extensions.iter().map(|ext| relative.with_extension(ext)));
            for directory in canonical
                .parent()?
                .ancestors()
                .take_while(|dir| dir.starts_with(&project.root))
            {
                if directories.contains(directory) {
                    break;
                }
                directories.insert(directory.to_owned());
            }
            modules.push(Module {
                path: canonical,
                hash: 0,
                signature: None,
                replay_warning: false,
                source: None,
                changed: true,
            });
        }
        if project.emit == Emit::Js && crate::helpers::enabled(project.manifest.as_ref()).ok()? {
            outputs.extend(crate::helpers::NAMES.map(PathBuf::from));
        }
        let Some(context) = Self::context(project, slot, &modules, &directories) else {
            tangi_core::timings::CACHE_CONTEXT_REJECTED.add(1);
            tangi_core::timings::record_path("cache_context_rejected", &project.root);
            return None;
        };
        tangi_core::timings::CACHE_ELIGIBLE.add(1);
        // Establish eligibility before source reads so conservative fallbacks
        // do not duplicate the real compiler's input work.
        for module in &mut modules {
            let source = fs::read_to_string(&module.path).ok()?;
            tangi_core::timings::record_path("read", &module.path);
            tangi_core::timings::SOURCE_BYTES.add(source.len());
            module.hash = hash(&source);
            module.source = Some(source);
        }
        let mut cache = Self {
            path,
            context,
            slot,
            directories,
            modules,
            outputs,
            artifacts: None,
            output_hash: 0,
            javascript: project.emit == Emit::Js,
            complete: false,
        };
        cache.restore(project);
        Some(cache)
    }

    fn context(
        project: &Project,
        slot: u64,
        modules: &[Module],
        directories: &BTreeSet<PathBuf>,
    ) -> Option<u64> {
        let _inventory = tangi_core::timings::INVENTORY.start();
        let mut key = DefaultHasher::new();
        slot.hash(&mut key);
        // Disclosure changes the output in this slot, not the identity of the slot.
        (project.emit == Emit::Js && crate::emit::inline_sources()).hash(&mut key);
        for module in modules {
            module.path.hash(&mut key);
            // A sibling implementation can compete with directory-index
            // resolution even when the directory already existed at build time.
            // Probe only selected module stems, not unrelated child trees.
            let directory = module.path.with_extension("");
            match fs::symlink_metadata(&directory) {
                Ok(metadata) if metadata.is_dir() || metadata.is_symlink() => {
                    for index in [
                        "index.tg",
                        "index.ts",
                        "index.tsx",
                        "index.js",
                        "index.mjs",
                        "index.cjs",
                    ] {
                        directory.join(index).is_file().hash(&mut key);
                    }
                }
                Ok(_) => false.hash(&mut key),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    false.hash(&mut key);
                }
                Err(_) => return None,
            }
        }
        let mut checked = DirectoryFingerprints::default();
        for dir in directories {
            fingerprint_directory(&project.root, dir, &mut key, &mut checked)?;
            // Only resolution candidates beside selected sources matter.
            // Do not recursively inventory fixtures or read unrelated TS.
            let mut candidates = Vec::new();
            for entry in fs::read_dir(dir).ok()? {
                let entry = entry.ok()?;
                tangi_core::timings::INVENTORY_ENTRIES.add(1);
                let name = entry.file_name();
                let kind = entry.file_type().ok()?;
                if (kind.is_dir() && name.to_str()?.starts_with('.'))
                    || matches!(name.to_str()?, "node_modules" | "target")
                    || entry.path() == project.output
                {
                    continue;
                }
                if kind.is_dir()
                    || kind.is_symlink()
                    || matches!(
                        Path::new(&name).extension().and_then(|ext| ext.to_str()),
                        Some(
                            "tg" | "ts"
                                | "tsx"
                                | "js"
                                | "jsx"
                                | "mts"
                                | "cts"
                                | "mjs"
                                | "cjs"
                                | "json"
                                | "jsonc"
                        )
                    )
                {
                    let target = kind.is_symlink().then(|| {
                        let path = entry.path();
                        (path.is_file(), path.is_dir(), path.canonicalize().ok())
                    });
                    candidates.push((name, kind.is_dir(), target));
                }
            }
            candidates.sort();
            dir.hash(&mut key);
            candidates.hash(&mut key);
        }
        CacheStore::project_fingerprint(&project.root)?.hash(&mut key);
        Some(key.finish())
    }

    fn restore(&mut self, project: &Project) {
        if publish::inspect(&self.path).is_err() {
            return;
        }
        let Ok(mut file) = fs::File::open(&self.path) else {
            tangi_core::timings::record_path("cache_stamp_missing", &self.path);
            return;
        };
        let mut bytes = vec![0; 16 + self.modules.len() * 17];
        if file.read_exact(&mut bytes).is_err() || file.read(&mut [0]).ok() != Some(0) {
            return;
        }
        // Fixed-width metadata cannot supply code, paths or allocation sizes.
        let number = |bytes: &[u8]| u64::from_le_bytes(bytes.try_into().unwrap());
        if number(&bytes[..8]) != self.context {
            tangi_core::timings::CACHE_CONTEXT_REJECTED.add(1);
            tangi_core::timings::record_path("cache_context_changed", &self.path);
            return;
        }
        let mut compatible = true;
        for (module, saved) in self.modules.iter_mut().zip(bytes[16..].as_chunks::<17>().0) {
            module.changed = module.hash != number(&saved[..8]);
            module.replay_warning = saved[8] & 2 != 0;
            let previous = match saved[8] & !2 {
                0 => None,
                1 => Some(number(&saved[9..17])),
                _ => return,
            };
            module.signature = if module.changed {
                tangi_core::build::watch_signature(module.source.as_ref().unwrap()).map(hash)
            } else {
                previous
            };
            compatible &=
                !module.changed || module.signature.is_some() && module.signature == previous;
        }
        if !compatible {
            tangi_core::timings::CACHE_SIGNATURE_REJECTED.add(1);
            tangi_core::timings::record_path("cache_signature_changed", &self.path);
            return;
        }
        let verified = || {
            let files = read_outputs(&project.output, &self.outputs)?;
            tangi_core::timings::ARTIFACT_BYTES.add_with(|| files.values().map(String::len).sum());
            (hash((&bytes[..8], &bytes[16..], hash(&files))) == number(&bytes[8..16]))
                .then_some(files)
        };
        if self.modules.iter().all(|module| !module.changed) {
            let Ok(source) = project.source.canonicalize() else {
                return;
            };
            let Ok(scope) = crate::source_relative_to_cwd(&source, &project.root) else {
                return;
            };
            match publish::cached_scope(&project.output, scope, &project.prefix, verified) {
                Ok(Some(publish::CachedScope::Current)) => self.complete = true,
                Ok(Some(publish::CachedScope::Republish(files))) => {
                    self.artifacts = Some(files);
                    self.complete = true;
                }
                Ok(None) | Err(_) => {}
            }
        } else {
            self.artifacts = verified();
            self.complete = self.artifacts.is_some();
        }
        if self.unchanged() {
            tangi_core::timings::CACHE_HITS.add(1);
        } else if !self.complete {
            tangi_core::timings::CACHE_ARTIFACT_REJECTED.add(1);
            tangi_core::timings::record_path("cache_artifact_rejected", &self.path);
        }
    }

    pub fn replay_public_return_diagnostics(&mut self, project: &Project) -> anyhow::Result<()> {
        if !self.complete {
            return Ok(());
        }
        let mut compiler = None;
        // The replay bit is covered by the same digest as the source,
        // public signature and output. Never deserialize diagnostic text.
        for module in self
            .modules
            .iter_mut()
            .filter(|module| !module.changed && module.replay_warning)
        {
            let compiler =
                compiler.get_or_insert_with(|| crate::package_compiler(project.root.clone()));
            let output = compiler.compile_file(&module.path, module.source.take().unwrap());
            crate::check_output(&module.path, output)?;
        }
        Ok(())
    }

    pub fn reusing(&self) -> bool {
        self.artifacts.is_some()
    }

    pub fn unchanged(&self) -> bool {
        self.complete && self.modules.iter().all(|module| !module.changed)
    }

    pub fn republish_if_needed(
        &self,
        project: &Project,
        skipped: &[PathBuf],
    ) -> anyhow::Result<()> {
        if let Some(files) = &self.artifacts {
            let source = project.source.canonicalize()?;
            let scope = crate::source_relative_to_cwd(&source, &project.root)?;
            publish::publish_excluding(&project.output, scope, files, skipped, &project.prefix)?;
        }
        Ok(())
    }

    pub fn complete(&self) -> bool {
        self.complete
    }

    pub fn source(&mut self, index: usize) -> Option<String> {
        self.modules[index].source.take()
    }

    pub fn cached(&self, index: usize) -> Option<CompiledFile> {
        let artifacts = self.artifacts.as_ref()?;
        let module = &self.modules[index];
        if module.changed {
            return None;
        }
        // Declarations suffice for native checking of changed JS modules.
        // These stand-ins are never selected for emission.
        let code_path = &self.outputs
            [index * if self.javascript { 4 } else { 3 } + usize::from(self.javascript)];
        Some(CompiledFile {
            source_path: module.path.clone(),
            dependencies: Default::default(),
            code: artifacts.get(code_path)?.clone(),
            has_jsx: false,
            source: String::new(),
            declaration_code: None,
            diagnostics: Vec::new(),
        })
    }

    pub fn changed(&self) -> BTreeSet<PathBuf> {
        self.modules
            .iter()
            .filter(|module| module.changed)
            .map(|module| module.path.clone())
            .collect()
    }

    pub fn take_artifacts(&mut self) -> Files {
        self.artifacts.take().unwrap()
    }

    pub fn finish(&mut self, inputs: &[CompiledFile], eligible: bool) {
        let _cache = tangi_core::timings::CACHE.start();
        self.complete = eligible && self.valid_inputs(inputs);
        if !self.complete {
            return;
        }
        // Shared imports must not repeat ancestor inspection and canonicalization
        // for every sibling. This memo is local to this validated input snapshot.
        let mut inspection = publish::Inspection::default();
        let mut selected_paths = BTreeMap::new();
        for (index, input) in inputs.iter().enumerate() {
            use tangi_core::parser::{Parser, ast::ItemKind};
            let Ok(program) = Parser::parse(&input.source) else {
                self.complete = false;
                return;
            };
            // Canonical dependencies hide aliases. Require a direct lexical
            // path to a selected module, including directory-index imports.
            let parent = self.modules[index].path.parent().unwrap();
            for item in &program.items {
                let source = match &item.kind {
                    ItemKind::Import(decl) => &decl.source,
                    ItemKind::ReExport(decl) => &decl.source,
                    _ => continue,
                };
                // Only leading parent traversal is stable under our directory
                // fingerprint. `child/..` can change meaning if a hidden child
                // becomes a symlink after the initial build.
                let mut descendant = false;
                let mut ancestors = parent.ancestors().skip(1);
                let direct = Path::new(source).components().all(|component| {
                    use std::path::Component;
                    match component {
                        // Even if the selected file is inside the project, a
                        // competing sibling along this route may be outside it.
                        Component::ParentDir => {
                            !descendant
                                && ancestors
                                    .next()
                                    .is_some_and(|p| self.directories.contains(p))
                        }
                        Component::Normal(_) => {
                            descendant = true;
                            true
                        }
                        Component::CurDir => true,
                        Component::RootDir | Component::Prefix(_) => false,
                    }
                });
                let path = parent.join(source);
                let mut selected = |path: &Path| {
                    if let Some(selected) = selected_paths.get(path) {
                        return *selected;
                    }
                    // Normalize parent-relative edges only after rejecting
                    // symlinks: lexical `..` must not hide a different target.
                    let selected = inspection.inspect(path).is_ok()
                        && path.canonicalize().is_ok_and(|canonical| {
                            self.modules
                                .binary_search_by(|module| module.path.cmp(&canonical))
                                .is_ok()
                        });
                    selected_paths.insert(path.to_owned(), selected);
                    selected
                };
                if !direct
                    || !descendant
                    || !(source.starts_with("./") || source.starts_with("../"))
                    || !(selected(&path.with_extension("tg")) || selected(&path.join("index.tg")))
                {
                    self.complete = false;
                    return;
                }
            }
            self.modules[index].replay_warning = !input.diagnostics.is_empty();
            self.modules[index].signature =
                tangi_core::build::watch_program_signature(&program).map(hash);
        }
    }

    pub fn validate_changed(&mut self, inputs: &[CompiledFile], eligible: bool) -> bool {
        let closed = eligible
            && inputs.iter().all(|input| {
                !input.has_jsx
                    && input.dependencies.iter().all(|dependency| {
                        self.modules
                            .binary_search_by(|module| module.path.cmp(dependency))
                            .is_ok()
                    })
            });
        self.complete &= closed && inputs.iter().all(|input| input.diagnostics.is_empty());
        if closed {
            tangi_core::timings::CACHE_HITS.add(1);
        } else {
            tangi_core::timings::CACHE_PARTIAL_REJECTED.add(1);
            tangi_core::timings::record_path("cache_partial_rejected", &self.path);
        }
        closed
    }

    fn valid_inputs(&self, inputs: &[CompiledFile]) -> bool {
        inputs.iter().all(|input| {
            input.diagnostics.iter().all(|diagnostic| {
                diagnostic.code.as_deref() == Some("W012")
                    && diagnostic.severity == tangi_core::diagnostic::Severity::Warning
            }) && input.dependencies.iter().all(|dependency| {
                self.modules
                    .binary_search_by(|module| module.path.cmp(dependency))
                    .is_ok()
            })
        })
    }

    pub fn fingerprint_outputs(&mut self, files: &Files) {
        let _cache = tangi_core::timings::CACHE.start();
        tangi_core::timings::ARTIFACT_BYTES.add_with(|| files.values().map(String::len).sum());
        self.output_hash = hash(files);
    }

    pub fn save(self, project: &Project) {
        let _cache = tangi_core::timings::CACHE.start();
        if !self.complete || !self.fresh(project) {
            self.remove();
            return;
        }
        let mut bytes = Vec::with_capacity(16 + self.modules.len() * 17);
        bytes.extend(self.context.to_le_bytes());
        bytes.extend([0; 8]);
        for module in self.modules {
            bytes.extend(module.hash.to_le_bytes());
            bytes.push(
                u8::from(module.signature.is_some()) | (u8::from(module.replay_warning) << 1),
            );
            bytes.extend(module.signature.unwrap_or_default().to_le_bytes());
        }
        let digest = hash((&bytes[..8], &bytes[16..], self.output_hash));
        bytes[8..16].copy_from_slice(&digest.to_le_bytes());
        if publish::inspect(&self.path).is_err()
            || fs::metadata(&self.path).is_ok_and(|metadata| metadata.len() == bytes.len() as u64)
                && fs::read(&self.path).ok().as_deref() == Some(&bytes)
        {
            return;
        }
        let _ = (|| -> std::io::Result<()> {
            let dir = self.path.parent().unwrap();
            fs::create_dir_all(dir)?;
            if publish::inspect(&self.path).is_err() {
                return Ok(());
            }
            let mut file = tempfile::NamedTempFile::new_in(dir)?;
            file.write_all(&bytes)?;
            file.persist(&self.path)?;
            Ok(())
        })();
    }

    fn fresh(&self, project: &Project) -> bool {
        if Self::context(project, self.slot, &self.modules, &self.directories) != Some(self.context)
        {
            return false;
        }
        // A compiler can observe a dependency after input discovery. Never
        // persist output against an earlier revision of that dependency.
        let mut source = String::new();
        let mut inspection = publish::Inspection::default();
        for module in &self.modules {
            source.clear();
            if inspection.inspect(&module.path).is_err()
                || fs::File::open(&module.path)
                    .and_then(|mut file| file.read_to_string(&mut source))
                    .is_err()
                || {
                    tangi_core::timings::record_path("read", &module.path);
                    tangi_core::timings::SOURCE_BYTES.add(source.len());
                    hash(&source) != module.hash
                }
            {
                return false;
            }
        }
        true
    }

    pub fn remove(&self) {
        if publish::inspect(&self.path).is_ok() {
            let _ = fs::remove_file(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(root: &Path) -> Project {
        Project {
            root: root.to_owned(),
            source: root.to_owned(),
            output: root.join("dist"),
            emit: Emit::Ts,
            dependencies: crate::emit::Dependencies::Emit,
            manifest: None,
            tsconfig: None,
            config: None,
            implicit: false,
            prefix: PathBuf::new(),
        }
    }

    #[cfg(unix)]
    #[test]
    fn shared_import_validation_rechecks_aliases_on_next_finish() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        fs::write(root.join("package.json"), "{}").unwrap();
        let sources = [
            (
                "a.tg",
                "import { value } from \"./shared\"\nexport fn a(): number { value() }\n",
            ),
            (
                "b.tg",
                "import { value } from \"./shared\"\nexport fn b(): number { value() }\n",
            ),
            ("other.tg", "export fn value(): number { 2 }\n"),
            ("shared.tg", "export fn value(): number { 1 }\n"),
        ];
        let files: Vec<_> = sources
            .iter()
            .map(|(name, source)| {
                let path = root.join(name);
                fs::write(&path, source).unwrap();
                path
            })
            .collect();
        let compiler = tangi_core::build::PackageCompiler::new(root.clone());
        let inputs: Vec<_> = files
            .iter()
            .zip(sources)
            .map(|(path, (_, source))| {
                let input = compiler.compile_file(path, source.to_owned());
                assert!(!input.has_errors());
                input
            })
            .collect();
        let mut cache = Standalone::new(&project(&root), &files).unwrap();
        cache.finish(&inputs, true);
        assert!(cache.complete());
        // Even a symlink to another selected module must not become eligible
        // through a memoized success from the previous validation.
        fs::remove_file(root.join("shared.tg")).unwrap();
        std::os::unix::fs::symlink(root.join("other.tg"), root.join("shared.tg")).unwrap();
        cache.finish(&inputs, true);
        assert!(!cache.complete());
    }

    #[test]
    fn negative_config_discovery_expires_and_respects_package_boundaries() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let child = root.join("child");
        fs::create_dir(&child).unwrap();
        fs::write(root.join("package.json"), "{}").unwrap();
        let eligible = || {
            fingerprint_directory(
                root,
                &child,
                &mut DefaultHasher::new(),
                &mut DirectoryFingerprints::default(),
            )
            .is_some()
        };
        assert!(eligible());
        // Even malformed configuration must force the real compiler path.
        fs::write(root.join("tangi.jsonc"), "invalid").unwrap();
        assert!(!eligible());
        fs::write(child.join("package.json"), "{}").unwrap();
        assert!(eligible());
        fs::write(child.join("tangi.config.tg"), "invalid").unwrap();
        assert!(!eligible());
        fs::remove_file(child.join("tangi.config.tg")).unwrap();
        assert!(eligible());
        fs::remove_file(child.join("package.json")).unwrap();
        assert!(!eligible());
    }

    #[test]
    fn repeat_cache_rejects_source_output_and_resolution_changes() {
        let dir = tempfile::tempdir().unwrap();
        let canonical_root = dir.path().canonicalize().unwrap();
        let root = canonical_root.as_path();
        fs::write(root.join("package.json"), "{}").unwrap();
        let project = project(root);
        let path = root.join("value.tg");
        let source = "export fn value(): number { 1 }\n";
        fs::write(&path, source).unwrap();
        let files = vec![path.clone()];
        let mut cache = Standalone::new(&project, &files).unwrap();
        assert!(!cache.reusing());
        let input = tangi_core::build::PackageCompiler::new(root.to_owned())
            .compile_file(&path, source.to_owned());
        assert!(!input.has_errors());
        cache.finish(&[input], true);
        assert!(cache.complete());
        let outputs = BTreeMap::from([
            (
                PathBuf::from("value.ts"),
                "export const value = 1;".to_owned(),
            ),
            (
                PathBuf::from("value.d.tg.ts"),
                "export declare const value: number;".to_owned(),
            ),
            (PathBuf::from("value.d.tg.ts.map"), "{}".to_owned()),
        ]);
        publish::publish(&project.output, Path::new(""), &outputs).unwrap();
        cache.fingerprint_outputs(&outputs);
        cache.save(&project);
        assert!(Standalone::new(&project, &files).unwrap().unchanged());
        fs::write(&path, "export fn value(): string { \"new\" }\n").unwrap();
        assert!(!Standalone::new(&project, &files).unwrap().reusing());
        fs::write(&path, source).unwrap();
        fs::write(project.output.join("value.ts"), "tampered").unwrap();
        assert!(!Standalone::new(&project, &files).unwrap().unchanged());
        fs::write(
            project.output.join("value.ts"),
            &outputs[Path::new("value.ts")],
        )
        .unwrap();
        assert!(Standalone::new(&project, &files).unwrap().unchanged());
        let owned = project.output.join("value.ts");
        fs::remove_file(&owned).unwrap();
        assert!(!Standalone::new(&project, &files).unwrap().unchanged());
        fs::write(&owned, &outputs[Path::new("value.ts")]).unwrap();
        publish::publish(&project.output, Path::new("value.tg"), &outputs).unwrap();
        let hit = Standalone::new(&project, &files).unwrap();
        assert!(hit.unchanged());
        hit.republish_if_needed(&project, &[]).unwrap();
        assert!(!Standalone::new(&project, &files).unwrap().reusing());
        assert!(Standalone::new(&project, &files).unwrap().unchanged());
        fs::write(root.join("value.ts"), "export const value = 2;").unwrap();
        assert!(!Standalone::new(&project, &files).unwrap().reusing());
    }

    #[test]
    #[ignore = "small-input profiling; run explicitly with --nocapture"]
    fn profile_negative_configuration_discovery() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("package.json"), "{}").unwrap();
        let directories: Vec<_> = (0..24)
            .map(|index| {
                let path = root.join(format!("src/group{index}/nested"));
                fs::create_dir_all(&path).unwrap();
                path
            })
            .collect();
        let baseline = std::time::Instant::now();
        for _ in 0..100 {
            for directory in &directories {
                assert!(
                    tangi_core::environment::Config::load(directory)
                        .unwrap()
                        .is_none()
                );
            }
        }
        let baseline = baseline.elapsed();
        let optimized = std::time::Instant::now();
        for _ in 0..100 {
            let mut checked = DirectoryFingerprints::default();
            for directory in &directories {
                fingerprint_configuration(directory, &mut checked).unwrap();
            }
        }
        eprintln!(
            "24 small directories x100: original config discovery {baseline:?}; memoized discovery {:?}",
            optimized.elapsed()
        );
    }
}
