//! Reuse a completed emission across CLI invocations. The artifacts themselves
//! stay in the output tree; the cache stores only a digest, never paths or code.
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Write;
use std::path::{Path, PathBuf};

use floe_core::build::{CacheStore, CompiledFile};
use oxc_allocator::Allocator;
use oxc_parser::Parser;
use oxc_span::SourceType;

use crate::{Emit, Project, publish};

type Files = BTreeMap<PathBuf, String>;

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
        let mut dirs = BTreeSet::new();
        let mut roots = BTreeSet::new();
        let mut outputs = Vec::new();
        for input in inputs {
            let file = input.source_path.canonicalize().ok()?;
            if project.root.join(&input.source_path) != file || !roots.insert(file.clone()) {
                return None;
            }
            dirs.insert(file.parent()?.to_owned());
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
            file.hash(&mut key);
            input.code.hash(&mut key);
        }
        if helpers {
            outputs.extend(crate::helpers::NAMES.map(PathBuf::from));
        }
        for dir in dirs {
            if floe_core::environment::Config::load(&dir).ok()?.is_some()
                || dir
                    .ancestors()
                    .any(|p| p.join("node_modules/@types").is_dir())
            {
                return None;
            }
            for nested in dir.ancestors().take_while(|p| *p != project.root) {
                let manifest = nested.join("package.json");
                if manifest.try_exists().ok()? {
                    manifest.hash(&mut key);
                    fs::read(manifest).ok()?.hash(&mut key);
                }
            }
        }
        let mut arena = Allocator::default();
        for file in &roots {
            if file.with_extension("ts").try_exists().ok()?
                || file.with_extension("tsx").try_exists().ok()?
            {
                return None;
            }
        }
        for input in inputs {
            arena.reset();
            let parsed = Parser::new(&arena, &input.code, SourceType::ts()).parse();
            if !parsed.errors.is_empty()
                || !parsed.module_record.dynamic_imports.is_empty()
                || input.code.contains("/// <reference")
            {
                return None;
            }
            for name in parsed.module_record.requested_modules.keys() {
                let mut targets = BTreeSet::new();
                crate::emit::deployment_target(&input.source_path, name.as_str(), &mut targets)
                    .ok()?;
                let target = targets.first()?;
                if !roots.contains(target) {
                    return None;
                }
                // Directory imports can be shadowed by index declarations or a manifest.
                let stem = name.as_str().strip_suffix(".js").unwrap_or(name.as_str());
                if !input
                    .source_path
                    .parent()?
                    .join(format!("{stem}.fl"))
                    .is_file()
                {
                    return None;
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
        let expected = fs::read(&self.path).ok()?;
        let mut files = Files::new();
        for path in &self.outputs {
            let file = output.join(path);
            publish::inspect(&file).ok()?;
            files.insert(path.clone(), fs::read_to_string(file).ok()?);
        }
        (self.digest(&files) == expected.as_slice()).then_some(files)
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
