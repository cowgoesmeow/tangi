//! Reuse a completed emission across CLI invocations. The artifacts themselves
//! stay in the output tree; the cache stores only a digest, never paths or code.
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use floe_core::build::{CacheStore, CompiledFile};
use oxc_allocator::Allocator;
use oxc_parser::Parser;
use oxc_span::SourceType;

use crate::{Emit, Project, publish};

type Files = BTreeMap<PathBuf, String>;

fn fingerprint_directory(root: &Path, dir: &Path, key: &mut DefaultHasher) -> Option<()> {
    // Ambient declarations and installed TS libraries can affect inferred
    // declarations without changing any source in the closed graph.
    for parent in dir.ancestors() {
        if parent.join("tsconfig.json").try_exists().ok()?
            || parent.join("node_modules/@types").is_dir()
            || parent
                .join("node_modules/typescript/lib/lib.es5.d.ts")
                .try_exists()
                .ok()?
        {
            return None;
        }
    }
    if floe_core::environment::Config::load(dir).ok()?.is_some() {
        return None;
    }
    // Nested packages can change how a peer is emitted.
    for nested in dir.ancestors().take_while(|p| *p != root) {
        let config = nested.join("package.json");
        if config.try_exists().ok()? {
            config.hash(key);
            fs::read(config).ok()?.hash(key);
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
            Emit::Ts => &["ts", "d.fl.ts"],
            Emit::Js => &["js", "d.ts", "js.map"],
        };
        outputs.extend(extensions.iter().map(|ext| relative.with_extension(ext)));
    }
    Some((roots, outputs))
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
            project.emit == Emit::Js,
            helpers,
        )
            .hash(&mut key);
        let path = project
            .root
            .join(".floe/cache")
            .join(format!("build-{:016x}.stamp", key.finish()));
        publish::inspect(&path).ok()?;
        let (roots, mut outputs) = root_outputs(project, inputs)?;
        if helpers {
            outputs.extend(crate::helpers::NAMES.map(PathBuf::from));
        }
        // Resolve every edge afresh, including TypeScript peers. Fingerprint
        // source text, never an interface loaded from the project cache.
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
        let mut arena = Allocator::default();
        while let Some((file, code)) = sources.pop_first() {
            if !visited.insert(file.clone()) {
                continue;
            }
            if file.with_extension("tsx").try_exists().ok()? {
                return None;
            }
            if file.extension()?.to_str()? == "fl" && file.with_extension("ts").try_exists().ok()? {
                return None;
            }
            let dir = file.parent()?;
            if directories.insert(dir.to_owned()) {
                fingerprint_directory(&project.root, dir, &mut key)?;
            }
            file.hash(&mut key);
            code.hash(&mut key);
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
                // TS output keeps directory requests unchanged. Native resolution
                // can prefer a sibling declaration over the Floe directory.
                let stem = name.as_str().strip_suffix(".js").unwrap_or(name.as_str());
                if project.emit == Emit::Ts && !dir.join(format!("{stem}.fl")).is_file() {
                    return None;
                }
                if roots.contains(target) || visited.contains(target) {
                    continue;
                }
                // Only TS implementation peers are eligible. Declaration files,
                // JS, JSX and Floe outside the freshly checked roots stay cold.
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
                        ["js", "d.ts", "js.map"]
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
        let mut files = Files::new();
        for path in &self.outputs {
            let file = output.join(path);
            publish::inspect(&file).ok()?;
            files.insert(path.clone(), fs::read_to_string(file).ok()?);
        }
        (self.digest(&files) == expected).then_some(files)
    }

    pub fn save(&self, digest: [u8; 8]) -> std::io::Result<()> {
        let dir = self.path.parent().expect("cache file has a parent");
        fs::create_dir_all(dir)?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        tmp.write_all(&digest)?;
        tmp.persist(&self.path)?;
        Ok(())
    }
}
