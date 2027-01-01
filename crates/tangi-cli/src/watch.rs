use std::collections::{BTreeSet, HashMap};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use notify::{RecursiveMode, Watcher};

#[cfg(test)]
use crate::cmd_build;
use crate::{Project, cmd_check, find_project_dir, publish, source_relative_to_cwd};

// Emission owns the code strings. Retain diagnostic source only when warnings
// need replaying; dependency membership lives separately in the revision graph.
pub(super) fn emission_input(
    output: &tangi_core::build::CompiledFile,
) -> tangi_core::build::CompiledFile {
    tangi_core::build::CompiledFile {
        source_path: output.source_path.clone(),
        code: output.code.clone(),
        declaration_code: output.declaration_code.clone(),
        has_jsx: output.has_jsx,
        dependencies: Default::default(),
        diagnostics: output.diagnostics.clone(),
        source: if output.diagnostics.is_empty() {
            String::new()
        } else {
            output.source.clone()
        },
    }
}

fn relevant(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|ext| ext.to_str()),
        Some(
            "tg" | "ts"
                | "tsx"
                | "mts"
                | "cts"
                | "js"
                | "jsx"
                | "mjs"
                | "cjs"
                | "json"
                | "jsonc"
                | "yaml"
                | "yml"
                | "toml"
                | "lock"
                | "lockb"
        )
    ) || matches!(
        path.file_name().and_then(|s| s.to_str()),
        Some("bun.lock" | "bun.lockb")
    )
}

// Ambient declarations and project/resolution settings can affect roots which
// never recorded an import edge to them. Never treat them as ordinary modules.
fn global_input(path: &Path) -> bool {
    tangi_core::environment::is_config_file(path)
        || path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .is_some_and(|stem| stem.ends_with(".d"))
        || !matches!(
            path.extension().and_then(|ext| ext.to_str()),
            Some("tg" | "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs")
        )
}

pub(super) enum Mode {
    Check,
    Build,
    Test {
        filter: Option<String>,
        jobs: usize,
        options: crate::test_runner::Options,
    },
}

pub(super) struct Inputs {
    watcher: notify::RecommendedWatcher,
    project: PathBuf,
    peers: BTreeSet<PathBuf>,
    revision: Revision,
}

#[derive(Default)]
struct Revision {
    modules: HashMap<PathBuf, SavedModule>,
    // Exactly the reverse of SavedModule::dependencies, including self edges.
    // Empty entries are removed so key membership also tracks known inputs.
    importers: HashMap<PathBuf, BTreeSet<PathBuf>>,
    emission: crate::emit::Cache,
}

struct SavedModule {
    dependencies: BTreeSet<PathBuf>,
    signature: Option<String>,
    dependency_signatures: HashMap<PathBuf, String>,
    output: Option<tangi_core::build::CompiledFile>,
    emitted: bool,
    complete: bool,
    selected_test: bool,
}

pub(super) struct Dependencies {
    paths: BTreeSet<PathBuf>,
    complete: bool,
}

impl Dependencies {
    pub(super) fn discover(paths: impl IntoIterator<Item = PathBuf>) -> Self {
        let mut paths = paths.into_iter().collect();
        let complete = crate::emit::watch_dependencies(&mut paths).is_ok();
        Self { paths, complete }
    }

    pub(super) fn merge(&mut self, other: Self) {
        self.paths.extend(other.paths);
        self.complete &= other.complete;
    }
}

impl Revision {
    fn remove_edges(
        importers: &mut HashMap<PathBuf, BTreeSet<PathBuf>>,
        file: &Path,
        dependencies: impl IntoIterator<Item = impl AsRef<Path>>,
    ) {
        for dependency in dependencies {
            let dependency = dependency.as_ref();
            if let Some(parents) = importers.get_mut(dependency) {
                parents.remove(file);
                if parents.is_empty() {
                    importers.remove(dependency);
                }
            }
        }
    }

    fn retain_modules(&mut self, mut keep: impl FnMut(&PathBuf, &SavedModule) -> bool) {
        let importers = &mut self.importers;
        self.modules.retain(|file, module| {
            if keep(file, module) {
                true
            } else {
                Self::remove_edges(importers, file, &module.dependencies);
                false
            }
        });
    }

    fn clear(&mut self) {
        self.modules.clear();
        self.importers.clear();
        self.emission = Default::default();
    }

    fn affected(&self, paths: impl IntoIterator<Item = PathBuf>) -> BTreeSet<PathBuf> {
        let mut affected: BTreeSet<_> = paths.into_iter().collect();
        let importers = &self.importers;
        // An incomplete discovery can hide edges from this root, not from
        // every other package. Recheck it and its dependents conservatively.
        affected.extend(
            self.modules
                .iter()
                .filter(|(_, module)| !module.complete)
                .map(|(file, _)| file.clone()),
        );
        let mut pending: Vec<_> = affected.iter().cloned().collect();
        while let Some(path) = pending.pop() {
            if let Some(parents) = importers.get(path.as_path()) {
                for parent in parents {
                    if affected.insert(parent.clone()) {
                        pending.push(parent.clone());
                    }
                }
            }
        }
        affected
    }

    fn invalidate_compilation(&mut self, paths: &BTreeSet<PathBuf>, rescan: bool) {
        // Only roots are independently checked. An external leaf's body may
        // contain errors, so its importers must still be checked.
        let unchanged: BTreeSet<_> = paths
            .iter()
            .filter(|path| {
                !global_input(path)
                    && path.extension().is_some_and(|ext| ext == "tg")
                    && self.fresh(path).is_some_and(|saved| {
                        saved.complete
                            && saved.signature.is_some()
                            && self.importers.get(*path).is_none_or(|parents| {
                                parents.iter().all(|file| {
                                    file == *path
                                        || self.modules[file].dependency_signatures.get(*path)
                                            == saved.signature.as_ref()
                                })
                            })
                            && std::fs::read_to_string(path)
                                .ok()
                                .and_then(|source| tangi_core::build::watch_signature(&source))
                                == saved.signature
                    })
            })
            .cloned()
            .collect();
        if rescan
            || paths.is_empty()
            || paths
                .iter()
                .any(|path| global_input(path) || !self.importers.contains_key(path))
        {
            self.clear();
            return;
        }
        let affected = self.affected(paths.difference(&unchanged).cloned());
        self.retain_modules(|file, module| {
            !paths.contains(file)
                && module.dependencies.is_disjoint(&affected)
                // Foreign graphs may expose implementation-sensitive types.
                && (module.dependencies.is_disjoint(paths)
                    || !module.dependencies.iter().any(|dependency| {
                        matches!(dependency.extension().and_then(|ext| ext.to_str()),
                            Some("ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs"))
                    }))
        });
    }

    fn invalidate(&mut self, paths: &BTreeSet<PathBuf>, rescan: bool) {
        // A newly created module may shadow an earlier resolution candidate.
        // Known paths include external transitive dependencies as well as roots.
        if rescan
            || paths.is_empty()
            || paths
                .iter()
                .any(|path| global_input(path) || !self.importers.contains_key(path))
        {
            self.clear();
        } else {
            let affected = self.affected(paths.iter().cloned());
            self.retain_modules(|_, module| module.dependencies.is_disjoint(&affected));
        }
    }

    fn fresh(&self, file: &Path) -> Option<&SavedModule> {
        self.modules
            .get(&file.canonicalize().unwrap_or_else(|_| file.to_owned()))
    }

    fn save(
        &mut self,
        file: &Path,
        dependencies: impl IntoIterator<Item = PathBuf>,
        output: Option<tangi_core::build::CompiledFile>,
    ) {
        let file = file.canonicalize().unwrap_or_else(|_| file.to_owned());
        let dependencies = Dependencies::discover(
            dependencies
                .into_iter()
                .chain(std::iter::once(file.clone())),
        );
        self.save_dependencies(file, dependencies, output);
    }

    fn save_dependencies(
        &mut self,
        file: PathBuf,
        dependencies: Dependencies,
        output: Option<tangi_core::build::CompiledFile>,
    ) {
        let Dependencies {
            mut paths,
            complete,
        } = dependencies;
        paths.insert(file.clone());
        if let Some(previous) = self.modules.get(&file) {
            Self::remove_edges(
                &mut self.importers,
                &file,
                previous.dependencies.difference(&paths),
            );
            for dependency in paths.difference(&previous.dependencies) {
                self.importers
                    .entry(dependency.clone())
                    .or_default()
                    .insert(file.clone());
            }
        } else {
            for dependency in &paths {
                self.importers
                    .entry(dependency.clone())
                    .or_default()
                    .insert(file.clone());
            }
        }
        self.modules.insert(
            file,
            SavedModule {
                dependencies: paths,
                signature: None,
                // Filled from consumed compiler snapshots, never from disk.
                dependency_signatures: HashMap::new(),
                output,
                emitted: false,
                complete,
                selected_test: false,
            },
        );
    }
}

impl Inputs {
    pub(super) fn workspace_session(
        project: PathBuf,
        tx: mpsc::Sender<notify::Result<notify::Event>>,
    ) -> Result<Self> {
        let watcher = notify::recommended_watcher(move |event| {
            let _ = tx.send(event);
        })?;
        let mut inputs = Self {
            watcher,
            project,
            peers: BTreeSet::new(),
            revision: Revision::default(),
        };
        inputs.observe(&tangi_core::resolve::project_inputs(&inputs.project))?;
        Ok(inputs)
    }

    pub(super) fn invalidate_workspace(&mut self, paths: &BTreeSet<PathBuf>, rescan: bool) {
        // Workspace publication must also refresh implementation-sensitive
        // codegen users (inline bodies, reflection and generated defaults).
        self.revision.invalidate(paths, rescan);
    }

    pub(super) fn failed_workspace(&mut self) {
        self.revision.clear();
    }
    pub(super) fn remember_source(&mut self, file: &Path, source: &str) {
        let file = file.canonicalize().unwrap_or_else(|_| file.to_owned());
        if let Some(saved) = self.revision.modules.get_mut(&file) {
            saved.signature = tangi_core::build::watch_signature(source);
        }
    }

    pub(super) fn remember_dependencies(
        &mut self,
        file: &Path,
        signatures: HashMap<PathBuf, String>,
    ) {
        let file = file.canonicalize().unwrap_or_else(|_| file.to_owned());
        if let Some(saved) = self.revision.modules.get_mut(&file) {
            saved.dependency_signatures = signatures;
        }
    }

    pub(super) fn artifacts(
        &mut self,
        project: &Project,
        files: &[PathBuf],
    ) -> Result<std::borrow::Cow<'_, std::collections::BTreeMap<PathBuf, String>>> {
        let mut pending = Vec::new();
        let mut dirty = BTreeSet::new();
        for file in files {
            let canonical = file.canonicalize().unwrap_or_else(|_| file.to_owned());
            if let Some(saved) = self.revision.modules.get(&canonical)
                && let Some(output) = &saved.output
            {
                if !saved.emitted {
                    dirty.insert(output.source_path.canonicalize()?);
                }
                pending.push(output);
            }
        }
        let artifacts = crate::emit::artifacts_borrowed(
            &project.root,
            pending,
            project.emit,
            crate::emit::OutputLayout {
                prefix: &project.prefix,
                directory: &project.output,
                dependencies: project.dependencies,
            },
            &mut self.revision.emission,
            &dirty,
        )?;
        for saved in self.revision.modules.values_mut() {
            saved.emitted = true;
        }
        Ok(artifacts)
    }

    pub(super) fn cached(&self, file: &Path) -> Option<&tangi_core::build::CompiledFile> {
        self.revision.fresh(file)?.output.as_ref()
    }

    pub(super) fn checked(&self, file: &Path) -> bool {
        let Some(saved) = self.revision.fresh(file) else {
            return false;
        };
        if let Some(output) = &saved.output {
            crate::report_diagnostics(&file.to_string_lossy(), &output.source, &output.diagnostics);
        }
        true
    }

    pub(super) fn remember(
        &mut self,
        file: &Path,
        dependencies: impl IntoIterator<Item = PathBuf>,
        output: Option<tangi_core::build::CompiledFile>,
    ) {
        self.revision.save(file, dependencies, output);
    }

    pub(super) fn remember_observed(
        &mut self,
        file: &Path,
        dependencies: Dependencies,
        output: Option<tangi_core::build::CompiledFile>,
    ) {
        let file = file.canonicalize().unwrap_or_else(|_| file.to_owned());
        self.revision.save_dependencies(file, dependencies, output);
    }

    pub(super) fn selected_test_suite(&self, file: &Path) -> bool {
        self.revision
            .fresh(file)
            .is_some_and(|saved| saved.selected_test)
    }

    pub(super) fn remember_test_suite(&mut self, file: &Path, dependencies: Dependencies) {
        self.remember_observed(file, dependencies, None);
        let file = file.canonicalize().unwrap_or_else(|_| file.to_owned());
        if let Some(saved) = self.revision.modules.get_mut(&file) {
            saved.selected_test = true;
        }
    }

    pub(super) fn retain(&mut self, files: &[PathBuf]) {
        let files: BTreeSet<_> = files
            .iter()
            .map(|file| file.canonicalize().unwrap_or_else(|_| file.to_owned()))
            .collect();
        self.revision.retain_modules(|file, _| files.contains(file));
    }

    // Observe directories, not files: atomic replacement must keep working.
    // For missing inputs, watch the closest existing parent until recovery.
    pub(super) fn observe<'a>(
        &mut self,
        paths: impl IntoIterator<Item = &'a PathBuf>,
    ) -> Result<()> {
        self.observe_dependencies(&Dependencies::discover(paths.into_iter().cloned()))
    }

    pub(super) fn observe_dependencies(&mut self, dependencies: &Dependencies) -> Result<()> {
        // Partial discovery still observes resolved inputs; incomplete roots
        // and their dependents are rechecked when the next event arrives.
        for path in &dependencies.paths {
            if !path.starts_with(&self.project) {
                self.watch_parent(path)?;
            }
        }
        Ok(())
    }

    fn watch_parent(&mut self, path: &Path) -> Result<()> {
        if let Some(dir) = path.ancestors().skip(1).find(|p| p.is_dir())
            && !self.peers.contains(dir)
        {
            self.watcher.watch(dir, RecursiveMode::NonRecursive)?;
            self.peers.insert(dir.to_owned());
        }
        Ok(())
    }

    // A watch belongs to the old directory, even if a clean build has
    // already recreated the same path by the end of the event batch.
    fn detach_peer(&mut self, path: &Path, kind: notify::EventKind) -> Result<bool> {
        use notify::EventKind::{Create, Modify, Remove};
        use notify::event::ModifyKind::Name;

        if !matches!(kind, Remove(_) | Modify(Name(_)) | Create(_)) || !self.peers.remove(path) {
            return Ok(false);
        }
        // Some backends already removed the watch on deletion.
        let _ = self.watcher.unwatch(path);
        if !path.is_dir() {
            self.watch_parent(path)?;
        }
        Ok(true)
    }
}

fn watch_source(settings: &Project, mode: &Mode) -> Result<PathBuf> {
    if settings.implicit
        && !settings.source.exists()
        && matches!(mode, Mode::Test { .. } | Mode::Check)
    {
        Ok(settings.root.canonicalize()?)
    } else {
        settings
            .source
            .canonicalize()
            .with_context(|| settings.source.display().to_string())
    }
}

fn subscribe(project: PathBuf) -> Result<(Inputs, mpsc::Receiver<notify::Result<notify::Event>>)> {
    let (tx, rx) = mpsc::channel();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        if !matches!(&event, Ok(event) if event.kind.is_access()) {
            let _ = tx.send(event);
        }
    })?;
    // Register before the initial build: no edit can fall into a startup gap.
    watcher.watch(&project, RecursiveMode::Recursive)?;
    let mut inputs = Inputs {
        watcher,
        project,
        peers: BTreeSet::new(),
        revision: Revision::default(),
    };
    inputs.observe(&tangi_core::resolve::project_inputs(&inputs.project))?;
    Ok((inputs, rx))
}

pub(super) fn run(settings: &Project, mode: &Mode) -> Result<()> {
    let source = watch_source(settings, mode)?;
    let project = if settings.implicit {
        settings.root.clone()
    } else if source.starts_with(&settings.root) {
        find_project_dir(&settings.root)
    } else {
        find_project_dir(source.parent().unwrap_or(&source))
    };
    let build = match mode {
        Mode::Check | Mode::Test { .. } => None,
        Mode::Build => Some(source_relative_to_cwd(&source, &settings.root)?),
    };
    let (mut inputs, rx) = subscribe(project)?;
    let mut generated = BTreeSet::new();
    if build.is_some() {
        generated.extend(publish::generated_paths(&settings.output)?);
    }
    rebuild(settings, &source, build, &mut inputs, &mut generated, mode)?;
    println!("watching {} for changes...", settings.source.display());
    std::io::stdout().flush()?;
    while let Ok(first) = rx.recv() {
        let mut paths = BTreeSet::new();
        let mut dirty = false;
        let mut rescan = false;
        // Coalesce a save's truncate/write/rename events, including both
        // sides of an atomic replacement. Never walk node_modules on a save.
        // Start the bound only after a meaningful event. Unrelated activity
        // must neither consume a save's quiet window nor defer it forever.
        let mut deadline = None;
        let mut event = first;
        loop {
            match event {
                Ok(event) => {
                    dirty |= event.need_rescan();
                    rescan |= event.need_rescan();
                    for path in event.paths {
                        if inputs.detach_peer(&path, event.kind)? {
                            dirty = true;
                            rescan = true;
                        }
                        if path
                            .strip_prefix(&source)
                            .or_else(|_| path.strip_prefix(&inputs.project))
                            .unwrap_or_else(|_| Path::new(path.file_name().unwrap_or_default()))
                            .components()
                            .any(|c| c.as_os_str().to_string_lossy().starts_with('.'))
                        {
                            continue;
                        }
                        if relevant(&path) || path == source {
                            if generated.contains(&path) && path.exists() {
                                continue;
                            }
                            paths.insert(path);
                        } else if matches!(
                            event.kind,
                            notify::EventKind::Remove(notify::event::RemoveKind::Folder)
                        ) || path.is_dir()
                            && !(build.is_some() && path.starts_with(&settings.output))
                        {
                            dirty = true;
                            rescan = true;
                        }
                    }
                }
                Err(error) => {
                    eprintln!("watch error: {error}");
                    dirty = true;
                    rescan = true;
                }
            }
            if !dirty && paths.is_empty() {
                break;
            }
            let now = Instant::now();
            let end = deadline.get_or_insert_with(|| now + Duration::from_millis(100));
            let Some(remaining) = end.checked_duration_since(now) else {
                break;
            };
            let Ok(next) = rx.recv_timeout(remaining.min(Duration::from_millis(25))) else {
                break;
            };
            event = next;
        }
        // Never deduplicate against a disk fingerprint taken after compilation:
        // queued edits may restore earlier bytes after analysis saw an interim
        // revision. Every source event invalidates its saved dependency users.
        paths.retain(|path| {
            if !generated.contains(path) {
                return true;
            }
            // Restore an owned file only if still missing after debounce.
            dirty |= !path.exists();
            false
        });
        if dirty || !paths.is_empty() {
            if rescan || !paths.is_empty() {
                if matches!(mode, Mode::Test { .. }) {
                    inputs.revision.invalidate(&paths, rescan);
                } else {
                    inputs.revision.invalidate_compilation(&paths, rescan);
                }
            }
            rebuild(settings, &source, build, &mut inputs, &mut generated, mode)?;
        }
    }
    Ok(())
}

fn rebuild(
    settings: &Project,
    source: &Path,
    build: Option<&Path>,
    inputs: &mut Inputs,
    generated: &mut BTreeSet<PathBuf>,
    mode: &Mode,
) -> Result<()> {
    let (action, result) = if let Some(scope) = build {
        let output = &settings.output;
        let result = if source.try_exists()? {
            crate::build_project(settings, Some(inputs), true, Some(generated))
        } else {
            // Only a scope observed at startup may be pruned.
            publish::publish_excluding_tracked(
                output,
                scope,
                &Default::default(),
                &[],
                &settings.prefix,
                generated,
            )
        };
        ("build", result)
    } else if let Mode::Test {
        filter,
        jobs,
        options,
    } = mode
    {
        (
            "test",
            crate::test_runner::run(settings, Some(inputs), filter.as_deref(), *jobs, options),
        )
    } else {
        ("check", cmd_check(settings, Some(inputs), false))
    };
    if let Err(error) = result {
        // Failed resolution can omit missing inputs; recovery needs a new graph.
        inputs.revision.clear();
        eprintln!("  error: {error}");
        println!("watch {action} failed");
    } else {
        println!("watch {action} complete");
    }
    std::io::stdout().flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    #[cfg(target_os = "linux")]
    fn warm_cached_test_suite_is_retained_across_unrelated_edits() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let suite = root.join("suite.tg");
        let other = root.join("other.tg");
        std::fs::write(root.join("package.json"), "{\"name\":\"watch-cache\"}").unwrap();
        std::fs::write(&suite, "test \"passes\" { assert true }\n").unwrap();
        std::fs::write(&other, "export const value = 1\n").unwrap();
        let project = Project {
            root: root.to_owned(),
            source: root.to_owned(),
            output: root.join("out"),
            emit: crate::emit::Emit::Ts,
            dependencies: crate::emit::Dependencies::Emit,
            manifest: None,
            tsconfig: None,
            config: None,
            implicit: false,
            prefix: PathBuf::new(),
        };
        let options = crate::test_runner::Options::default();
        // Populate the private artifact cache before constructing a new watch
        // revision, so the first watched run takes the warm cache path.
        crate::test_runner::run(&project, None, None, 1, &options).unwrap();
        let mut inputs = Inputs {
            watcher: notify::recommended_watcher(|_| {}).unwrap(),
            project: root.to_owned(),
            peers: BTreeSet::new(),
            revision: Revision::default(),
        };
        crate::test_runner::run(&project, Some(&mut inputs), None, 1, &options).unwrap();
        assert!(inputs.selected_test_suite(&suite));
        std::fs::write(&other, "export const value = 2\n").unwrap();
        inputs
            .revision
            .invalidate(&BTreeSet::from([other.clone()]), false);
        assert!(inputs.selected_test_suite(&suite));
        assert!(!inputs.checked(&other));
        crate::test_runner::run(&project, Some(&mut inputs), None, 1, &options).unwrap();
        assert!(inputs.selected_test_suite(&suite));
        inputs
            .revision
            .invalidate(&BTreeSet::from([suite.clone()]), false);
        assert!(!inputs.selected_test_suite(&suite));
    }

    #[test]
    fn observed_graph_is_retained_without_rediscovery() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let file = root.join("main.tg");
        let peer = root.join("peer.ts");
        let leaf = root.join("leaf.ts");
        std::fs::write(&file, "").unwrap();
        std::fs::write(&peer, "export { value } from './leaf';").unwrap();
        std::fs::write(&leaf, "export const value = 1;").unwrap();
        let dependencies = Dependencies::discover([peer.clone()]);
        assert!(dependencies.complete);
        assert!(dependencies.paths.contains(&leaf));
        // A queued edit must not cause retention to traverse a newer graph.
        std::fs::write(&peer, "export const value = 2;").unwrap();
        let mut revision = Revision::default();
        revision.save_dependencies(file.clone(), dependencies, None);
        assert!(revision.fresh(&file).unwrap().dependencies.contains(&leaf));
        revision.invalidate(&BTreeSet::from([leaf]), false);
        assert!(revision.fresh(&file).is_none());
    }

    #[test]
    fn dependency_first_chain_invalidation_measurement() {
        let mut revision = Revision::default();
        for index in 0..128 {
            let file = PathBuf::from(format!("module-{index}.tg"));
            let mut paths = BTreeSet::from([file.clone()]);
            if index > 0 {
                paths.insert(PathBuf::from(format!("module-{}.tg", index - 1)));
            }
            revision.save_dependencies(
                file,
                Dependencies {
                    paths,
                    complete: true,
                },
                None,
            );
        }
        let leaf = BTreeSet::from([PathBuf::from("module-0.tg")]);
        let started = std::time::Instant::now();
        for _ in 0..100 {
            assert_eq!(revision.affected(leaf.iter().cloned()).len(), 128);
        }
        eprintln!(
            "128-module chain, 100 invalidations: {:?}",
            started.elapsed()
        );
        revision.invalidate(&leaf, false);
        assert!(revision.modules.is_empty());
    }

    #[test]
    fn replaced_edges_and_removed_roots_do_not_leave_stale_membership() {
        for compilation in [false, true] {
            let mut revision = Revision::default();
            let root = PathBuf::from("root.tg");
            let consumer = PathBuf::from("consumer.tg");
            let old = PathBuf::from("old.tg");
            let new = PathBuf::from("new.tg");
            let save = |revision: &mut Revision, file: &PathBuf, dependency: &PathBuf| {
                revision.save_dependencies(
                    file.clone(),
                    Dependencies {
                        paths: BTreeSet::from([dependency.clone()]),
                        complete: true,
                    },
                    None,
                );
            };
            save(&mut revision, &root, &old);
            save(&mut revision, &consumer, &root);
            save(&mut revision, &root, &new);
            assert_eq!(
                revision.affected([old.clone()]),
                BTreeSet::from([old.clone()])
            );
            assert_eq!(
                revision.affected([new.clone()]),
                BTreeSet::from([new.clone(), root.clone(), consumer.clone()])
            );
            // Removing a root must drop its outgoing edges but preserve incoming
            // edges: a surviving consumer still depends on the missing root.
            revision.retain_modules(|file, _| file != &root);
            assert_eq!(
                revision.affected([new.clone()]),
                BTreeSet::from([new.clone()])
            );
            assert_eq!(
                revision.affected([root.clone()]),
                BTreeSet::from([root.clone(), consumer.clone()])
            );
            // The orphaned dependency is now unknown, so its edit must trigger
            // resolution-wide invalidation rather than reuse the consumer.
            let changed = BTreeSet::from([new]);
            if compilation {
                revision.invalidate_compilation(&changed, false);
            } else {
                revision.invalidate(&changed, false);
            }
            assert!(revision.fresh(&consumer).is_none());
            save(&mut revision, &root, &old);
            // Rescans must also discard reverse edges from the prior revision.
            revision.invalidate(&BTreeSet::from([root.clone()]), true);
            save(&mut revision, &consumer, &root);
            assert_eq!(revision.affected([old.clone()]), BTreeSet::from([old]));
        }
    }

    #[test]
    fn incomplete_package_does_not_evict_unrelated_monorepo_roots() {
        for compilation in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            let mut revision = Revision::default();
            let leaf = root.join("packages/edited/leaf.ts");
            let cycle = root.join("packages/edited/cycle.ts");
            let consumer = root.join("packages/app/main.tg");
            let uncertain = root.join("packages/incomplete/main.tg");
            let uncertain_consumer = root.join("packages/incomplete-app/main.tg");
            let unrelated = root.join("packages/unrelated/main.tg");
            std::fs::create_dir_all(leaf.parent().unwrap()).unwrap();
            std::fs::write(&leaf, "export const value = 1;").unwrap();
            let save = |revision: &mut Revision, file: &PathBuf, paths, complete| {
                revision.save_dependencies(file.clone(), Dependencies { paths, complete }, None);
            };
            // Scale independent packages without wall-clock assertions:
            // all of these cached roots used to be discarded on every save.
            let independent: Vec<_> = (0..128)
                .map(|index| root.join(format!("packages/independent-{index}/main.tg")))
                .collect();
            for file in &independent {
                save(&mut revision, file, BTreeSet::new(), true);
            }
            for (file, dependencies, complete) in [
                (&leaf, BTreeSet::from([cycle.clone()]), true),
                (&cycle, BTreeSet::from([leaf.clone()]), true),
                (&consumer, BTreeSet::from([cycle.clone()]), true),
                (&uncertain, BTreeSet::new(), false),
                (
                    &uncertain_consumer,
                    BTreeSet::from([uncertain.clone()]),
                    true,
                ),
                (&unrelated, BTreeSet::new(), true),
            ] {
                save(&mut revision, file, dependencies, complete);
            }
            let changed = BTreeSet::from([leaf.clone()]);
            if compilation {
                revision.invalidate_compilation(&changed, false);
            } else {
                revision.invalidate(&changed, false);
            }
            assert!(revision.fresh(&unrelated).is_some());
            for file in [&leaf, &cycle, &consumer, &uncertain, &uncertain_consumer] {
                assert!(revision.fresh(file).is_none(), "{file:?}");
            }
            // Recovered discovery replaces uncertainty with a complete graph.
            save(&mut revision, &uncertain, BTreeSet::new(), true);
            save(&mut revision, &leaf, BTreeSet::from([cycle.clone()]), true);
            save(&mut revision, &cycle, BTreeSet::from([leaf.clone()]), true);
            save(
                &mut revision,
                &consumer,
                BTreeSet::from([cycle.clone()]),
                true,
            );
            // A deleted dependency must still invalidate the whole cycle and
            // its consumer; independent packages remain reusable.
            std::fs::remove_file(&leaf).unwrap();
            if compilation {
                revision.invalidate_compilation(&changed, false);
            } else {
                revision.invalidate(&changed, false);
            }
            assert!(revision.fresh(&unrelated).is_some());
            assert!(revision.fresh(&uncertain).is_some());
            assert!(revision.fresh(&leaf).is_none());
            assert!(revision.fresh(&cycle).is_none());
            assert!(revision.fresh(&consumer).is_none());
            std::fs::write(&leaf, "export const value = 2;").unwrap();
            save(&mut revision, &leaf, BTreeSet::from([cycle.clone()]), true);
            save(&mut revision, &cycle, BTreeSet::from([leaf.clone()]), true);
            save(
                &mut revision,
                &consumer,
                BTreeSet::from([cycle.clone()]),
                true,
            );
            assert!(revision.fresh(&consumer).is_some());
            assert!(revision.fresh(&unrelated).is_some());
            assert!(
                independent
                    .iter()
                    .all(|file| revision.fresh(file).is_some())
            );
        }
    }

    use super::*;
    use tangi_core::build::PackageCompiler;

    #[test]
    fn queued_signature_edit_uses_each_importers_consumed_revision() {
        for build in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            let importer = root.join("a.tg");
            let leaf = root.join("z.tg");
            let source = "import { value } from \"./z\"\nexport const result: number = value()\n";
            let before = "export fn value(): number { 1 }\n";
            let after = "export fn value(): string { \"changed\" }\n";
            std::fs::write(&importer, source).unwrap();
            std::fs::write(&leaf, before).unwrap();
            let compiler = PackageCompiler::new(root.to_owned());
            let mut inputs = Inputs {
                watcher: notify::recommended_watcher(|_| {}).unwrap(),
                project: root.to_owned(),
                peers: BTreeSet::new(),
                revision: Revision::default(),
            };
            // Deterministically interleave a save with the initial traversal:
            // a.tg consumes number, then z.tg is checked as string.
            for (file, source) in [(&importer, source), (&leaf, after)] {
                if file == &leaf {
                    std::fs::write(&leaf, after).unwrap();
                }
                let dependencies = if build {
                    let output = compiler.compile_file(file, source.to_owned());
                    assert!(!output.has_errors());
                    output.dependencies
                } else {
                    let pass = compiler.analyse_path(file, source).unwrap();
                    assert!(!pass.analysed.diagnostics.iter().any(|diagnostic| {
                        diagnostic.severity == tangi_core::diagnostic::Severity::Error
                    }));
                    pass.dep_paths
                };
                let signatures = compiler.dependency_signatures(&dependencies);
                inputs.remember(file, dependencies, None);
                inputs.remember_source(file, source);
                inputs.remember_dependencies(file, signatures);
            }
            assert_ne!(
                inputs
                    .revision
                    .fresh(&importer)
                    .unwrap()
                    .dependency_signatures
                    .get(&leaf),
                inputs.revision.fresh(&leaf).unwrap().signature.as_ref()
            );
            inputs
                .revision
                .invalidate_compilation(&BTreeSet::from([leaf]), false);
            assert!(inputs.revision.fresh(&importer).is_none());
            let project = Project {
                root: root.to_owned(),
                source: root.to_owned(),
                output: root.join("out"),
                emit: crate::emit::Emit::Ts,
                dependencies: crate::emit::Dependencies::Emit,
                manifest: None,
                tsconfig: None,
                config: None,
                implicit: false,
                prefix: PathBuf::new(),
            };
            if build {
                assert!(cmd_build(&project, Some(&mut inputs)).is_err());
                assert!(cmd_build(&project, None).is_err());
            } else {
                assert!(cmd_check(&project, Some(&mut inputs), false).is_err());
                assert!(cmd_check(&project, None, false).is_err());
            }
        }
    }

    #[test]
    fn diamond_reads_pin_the_consumed_revision_before_queued_invalidation() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let importer = root.join("a.tg");
        let bridge = root.join("b.tg");
        let leaf = root.join("z.tg");
        let source = "import { value } from \"./z\"\nimport { other } from \"./b\"\nexport const result: number = value()\nexport const second: number = other()\n";
        let before = "export fn value(): number { 1 }\n";
        let after = "export fn value(): string { \"changed\" }\n";
        std::fs::write(&importer, source).unwrap();
        std::fs::write(
            &bridge,
            "import { value } from \"./z\"\nexport fn other(): number { value() }\n",
        )
        .unwrap();
        std::fs::write(&leaf, before).unwrap();
        let compiler = PackageCompiler::new(root.to_owned());
        let changed = std::cell::Cell::new(false);
        let pass = compiler.analyse_parsed(
            &importer,
            source,
            tangi_core::parser::Parser::parse(source).unwrap(),
            |path| {
                if path == bridge && !changed.replace(true) {
                    std::fs::write(&leaf, after).unwrap();
                }
                None
            },
        );
        assert!(changed.get());
        assert!(
            !pass.analysed.diagnostics.iter().any(|diagnostic| {
                diagnostic.severity == tangi_core::diagnostic::Severity::Error
            })
        );
        let consumed = compiler.dependency_signatures(&pass.dep_paths);
        assert_eq!(
            consumed.get(&leaf),
            tangi_core::build::watch_signature(before).as_ref()
        );
        let mut revision = Revision::default();
        revision.save(&importer, pass.dep_paths, None);
        let saved = revision.modules.get_mut(&importer).unwrap();
        saved.signature = tangi_core::build::watch_signature(source);
        saved.dependency_signatures = consumed;
        // Later roots see the new disk revision, but cannot overwrite what
        // the diamond's direct import actually consumed.
        let pass = compiler.analyse_path(&leaf, after).unwrap();
        revision.save(&leaf, pass.dep_paths, None);
        revision.modules.get_mut(&leaf).unwrap().signature =
            tangi_core::build::watch_signature(after);
        revision.invalidate_compilation(&BTreeSet::from([leaf]), false);
        assert!(revision.fresh(&importer).is_none());
        let clean = compiler.analyse_path(&importer, source).unwrap();
        assert!(
            clean.analysed.diagnostics.iter().any(|diagnostic| {
                diagnostic.severity == tangi_core::diagnostic::Severity::Error
            })
        );
    }

    #[test]
    fn compilation_invalidation_falls_back_for_uncertain_and_foreign_graphs() {
        let dir = tempfile::tempdir().unwrap();
        let leaf = dir.path().join("leaf.tg");
        let importer = dir.path().join("importer.tg");
        let peer = dir.path().join("peer.ts");
        std::fs::write(&importer, "export const result = 1\n").unwrap();
        std::fs::write(&peer, "export const foreign = 1;\n").unwrap();
        for (before, after, foreign, root) in [
            (
                "export const value = 1\n",
                "export const value = \"text\"\n",
                false,
                true,
            ),
            (
                "export fn value(): number { 1 }\n",
                "export fn value(): number { 2 }\n",
                true,
                true,
            ),
            (
                "export fn value(): number { 1 }\n",
                "export fn value(): number { 2 }\n",
                false,
                false,
            ),
            (
                "export fn value(): number { 1 }\n",
                "export fn value(",
                false,
                true,
            ),
        ] {
            std::fs::write(&leaf, before).unwrap();
            let mut revision = Revision::default();
            if root {
                revision.save(&leaf, [], None);
                revision.modules.get_mut(&leaf).unwrap().signature =
                    tangi_core::build::watch_signature(before);
            }
            let mut dependencies = vec![leaf.clone()];
            if foreign {
                dependencies.push(peer.clone());
            }
            revision.save(&importer, dependencies, None);
            std::fs::write(&leaf, after).unwrap();
            revision.invalidate_compilation(&BTreeSet::from([leaf.clone()]), false);
            assert!(revision.fresh(&importer).is_none());
        }
    }

    #[test]
    fn compilation_body_edits_reuse_importers_but_signature_edits_propagate() {
        for build in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            let leaf = root.join("leaf.tg");
            let middle = root.join("middle.tg");
            let consumer = root.join("consumer.tg");
            std::fs::write(&leaf, "export fn value(): number { 1 }\n").unwrap();
            std::fs::write(
                &middle,
                "import { value } from \"./leaf\"\nexport fn forwarded(): number { value() }\n",
            )
            .unwrap();
            std::fs::write(
                &consumer,
                "import { forwarded } from \"./middle\"\nexport const result: number = forwarded()\n",
            )
            .unwrap();
            let project = Project {
                root: root.to_owned(),
                source: root.to_owned(),
                output: root.join("out"),
                emit: crate::emit::Emit::Ts,
                dependencies: crate::emit::Dependencies::Emit,
                manifest: None,
                tsconfig: None,
                config: None,
                implicit: false,
                prefix: PathBuf::new(),
            };
            let mut inputs = Inputs {
                watcher: notify::recommended_watcher(|_| {}).unwrap(),
                project: root.to_owned(),
                peers: BTreeSet::new(),
                revision: Revision::default(),
            };
            let run = |inputs: Option<&mut Inputs>| {
                if build {
                    cmd_build(&project, inputs)
                } else {
                    cmd_check(&project, inputs, false)
                }
            };
            run(Some(&mut inputs)).unwrap();
            std::fs::write(&leaf, "export fn value(): number { 200 }\n").unwrap();
            inputs
                .revision
                .invalidate_compilation(&BTreeSet::from([leaf.clone()]), false);
            assert!(inputs.revision.fresh(&leaf).is_none());
            assert!(inputs.revision.fresh(&middle).is_some());
            assert!(inputs.revision.fresh(&consumer).is_some());
            // Exactly one of three roots requires analysis/codegen.
            assert_eq!(inputs.revision.modules.len(), 2);
            run(Some(&mut inputs)).unwrap();
            let incremental = build.then(|| std::fs::read(project.output.join("leaf.ts")).unwrap());
            run(None).unwrap();
            if let Some(incremental) = incremental {
                assert_eq!(
                    incremental,
                    std::fs::read(project.output.join("leaf.ts")).unwrap()
                );
                assert!(String::from_utf8(incremental).unwrap().contains("200"));
            }
            std::fs::write(&leaf, "export fn value(): string { \"changed\" }\n").unwrap();
            inputs
                .revision
                .invalidate_compilation(&BTreeSet::from([leaf.clone()]), false);
            assert!(inputs.revision.fresh(&middle).is_none());
            assert!(inputs.revision.fresh(&consumer).is_none());
            assert!(run(Some(&mut inputs)).is_err());
            assert!(run(None).is_err());
            // The real watch failure boundary must discard all successful
            // snapshots, including roots visited before a failing module.
            rebuild(
                &project,
                root,
                build.then_some(Path::new("")),
                &mut inputs,
                &mut BTreeSet::new(),
                &if build { Mode::Build } else { Mode::Check },
            )
            .unwrap();
            assert!(inputs.revision.modules.is_empty());
            assert!(inputs.revision.importers.is_empty());

            check_private_and_reexport_revisions(&project, &mut inputs, build);
        }
    }

    fn check_private_and_reexport_revisions(project: &Project, inputs: &mut Inputs, build: bool) {
        let leaf = project.root.join("leaf.tg");
        let middle = project.root.join("middle.tg");
        let consumer = project.root.join("consumer.tg");
        let run = |inputs: Option<&mut Inputs>| {
            if build {
                cmd_build(project, inputs)
            } else {
                cmd_check(project, inputs, false)
            }
        };
        std::fs::write(
            &leaf,
            "fn hidden(): number { 1 }\nexport fn value(): number { hidden() }\n",
        )
        .unwrap();
        std::fs::write(&middle, "export { value } from \"./leaf\"\n").unwrap();
        std::fs::write(
            &consumer,
            "import { value } from \"./middle\"\nexport const result: number = value()\n",
        )
        .unwrap();
        run(Some(inputs)).unwrap();
        std::fs::write(
            &leaf,
            "fn hidden(): number { 2 }\nexport fn value(): number { hidden() }\n",
        )
        .unwrap();
        inputs
            .revision
            .invalidate_compilation(&BTreeSet::from([leaf.clone()]), false);
        assert!(inputs.revision.fresh(&middle).is_some());
        assert!(inputs.revision.fresh(&consumer).is_some());
        run(Some(inputs)).unwrap();
        run(None).unwrap();
        // Removing an annotation must expose the same unknown-result
        // diagnostic through re-exports as a clean compilation.
        std::fs::write(
            &leaf,
            "fn hidden(): number { 2 }\nexport fn value() { hidden() }\n",
        )
        .unwrap();
        inputs
            .revision
            .invalidate_compilation(&BTreeSet::from([leaf.clone()]), false);
        assert!(inputs.revision.fresh(&middle).is_none());
        assert!(inputs.revision.fresh(&consumer).is_none());
        assert!(run(Some(inputs)).is_err());
        assert!(run(None).is_err());
        // Removing an exported signature must not retain a successful
        // re-export or its transitive consumer.
        std::fs::write(&leaf, "fn hidden(): number { 2 }\n").unwrap();
        inputs
            .revision
            .invalidate_compilation(&BTreeSet::from([leaf]), false);
        assert!(inputs.revision.fresh(&middle).is_none());
        assert!(inputs.revision.fresh(&consumer).is_none());
        assert!(run(Some(inputs)).is_err());
        assert!(run(None).is_err());
    }

    #[test]
    fn ambient_inputs_never_reuse_success_when_clean_check_fails() {
        for declarations in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().join("project");
            let external = dir.path().join("external");
            std::fs::create_dir(&root).unwrap();
            std::fs::create_dir(&external).unwrap();
            let changed = if declarations {
                let base = external.join("base.d.ts");
                std::fs::write(&base, "export const independent: number;\ndeclare global { interface GlobalValue { value: number } }\n").unwrap();
                std::fs::write(root.join("api.d.ts"), "/// <reference path='../external/base.d.ts' />\nexport const value: GlobalValue;\n").unwrap();
                std::fs::write(
                    root.join("main.tg"),
                    "import { value } from \"./api\"\nexport const result: number = value.value\n",
                )
                .unwrap();
                std::fs::write(root.join("other.tg"), "import { independent } from \"../external/base.d.ts\"\nexport const other = independent\n").unwrap();
                base
            } else {
                let config = root.join("tsconfig.json");
                std::fs::write(&config, r#"{"compilerOptions":{"lib":["esnext","dom"]}}"#).unwrap();
                std::fs::write(root.join("peer.ts"), "export const value = 1;\n").unwrap();
                std::fs::write(
                    root.join("main.tg"),
                    "import { value } from \"./peer\"\nexport const result = value\n",
                )
                .unwrap();
                std::fs::write(
                    root.join("other.tg"),
                    "export fn title(): string { document.title }\n",
                )
                .unwrap();
                config
            };
            let project = Project {
                root: root.clone(),
                source: root.clone(),
                output: root.join("out"),
                emit: crate::emit::Emit::Ts,
                dependencies: crate::emit::Dependencies::Emit,
                manifest: None,
                tsconfig: (!declarations).then(|| changed.clone()),
                config: None,
                implicit: false,
                prefix: PathBuf::new(),
            };
            let mut inputs = Inputs {
                watcher: notify::recommended_watcher(|_| {}).unwrap(),
                project: root,
                peers: BTreeSet::new(),
                revision: Revision::default(),
            };
            cmd_check(&project, Some(&mut inputs), false).unwrap();
            if declarations {
                assert!(inputs.peers.contains(&external));
                std::fs::write(&changed, "export const independent: number;\ndeclare global { interface GlobalValue { value: string } }\n").unwrap();
            } else {
                std::fs::write(&changed, r#"{"compilerOptions":{"lib":["esnext"]}}"#).unwrap();
            }
            inputs
                .revision
                .invalidate(&BTreeSet::from([changed]), false);
            assert!(cmd_check(&project, None, false).is_err());
            assert!(cmd_check(&project, Some(&mut inputs), false).is_err());
        }
    }

    #[test]
    fn known_resolution_inputs_invalidate_even_roots_without_edges() {
        let dir = tempfile::tempdir().unwrap();
        let consumer = dir.path().join("consumer.tg");
        let ambient = dir.path().join("ambient.tg");
        for name in [
            "tsconfig.json",
            "package.json",
            "bun.lock",
            "bun.lockb",
            "package-lock.json",
            "pnpm-lock.yaml",
            "types.d.ts",
            "types.d.mts",
            "types.d.cts",
        ] {
            let input = dir.path().join(name);
            std::fs::write(&input, "").unwrap();
            let mut revision = Revision::default();
            revision.save(&consumer, [input.clone()], None);
            revision.save(&ambient, [], None);
            assert!(relevant(&input));
            revision.invalidate(&BTreeSet::from([input]), false);
            assert!(revision.fresh(&ambient).is_none(), "{name}");
        }
    }

    #[test]
    fn incomplete_peer_graph_still_observes_external_reference_and_import_paths() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        let external = dir.path().join("external");
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(&external).unwrap();
        let peer = root.join("peer.ts");
        std::fs::write(&peer, "/// <reference path='../external/base.d.ts' />\nimport 'configured-alias';\nexport { value } from '../external/peer';\n").unwrap();
        std::fs::write(
            external.join("base.d.ts"),
            "declare const ambient: string;\n",
        )
        .unwrap();
        std::fs::write(external.join("peer.ts"), "export const value = 1;\n").unwrap();
        let mut inputs = Inputs {
            watcher: notify::recommended_watcher(|_| {}).unwrap(),
            project: root,
            peers: BTreeSet::new(),
            revision: Revision::default(),
        };
        inputs.observe([&peer]).unwrap();
        assert!(inputs.peers.contains(&external));
        inputs.remember(&peer, [peer.clone()], None);
        assert!(!inputs.revision.fresh(&peer).unwrap().complete);
        for name in ["base.d.ts", "peer.ts"] {
            assert!(
                inputs
                    .revision
                    .fresh(&peer)
                    .unwrap()
                    .dependencies
                    .contains(&external.join(name))
            );
        }
    }

    #[test]
    fn mixed_peer_edges_are_transitive_shared_and_resolution_safe() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let leaf = root.join("leaf.tg");
        let peer = root.join("peer.tsx");
        let bridge = root.join("bridge.ts");
        let unrelated = root.join("unrelated.tg");
        std::fs::write(&leaf, "export const value = 1\n").unwrap();
        std::fs::write(&peer, "export { value } from './leaf.js';\n").unwrap();
        std::fs::write(&bridge, "export { value } from './peer';\n").unwrap();
        std::fs::write(&unrelated, "export const value = 2\n").unwrap();
        let left = root.join("left.tg");
        let right = root.join("right.tg");
        let save = |revision: &mut Revision| {
            for file in [&left, &right] {
                revision.save(file, [bridge.clone()], None);
            }
            revision.save(&unrelated, [], None);
        };
        let mut revision = Revision::default();
        for changed in [&peer, &leaf] {
            save(&mut revision);
            revision.invalidate(&BTreeSet::from([changed.clone()]), false);
            assert!(revision.fresh(&left).is_none());
            assert!(revision.fresh(&right).is_none());
            assert!(revision.fresh(&unrelated).is_some());
        }
        save(&mut revision);
        std::fs::remove_file(&peer).unwrap();
        revision.invalidate(&BTreeSet::from([peer.clone()]), false);
        assert!(revision.fresh(&left).is_none());
        assert!(revision.fresh(&unrelated).is_some());
        // Failed resolution must not retain an incomplete graph.
        save(&mut revision);
        revision.invalidate(&BTreeSet::from([unrelated.clone()]), false);
        assert!(revision.fresh(&left).is_none());
        std::fs::write(&peer, "export const value = 3;\n").unwrap();
        save(&mut revision);
        let ambiguous = root.join("peer.ts");
        std::fs::write(&ambiguous, "export const value = 4;\n").unwrap();
        revision.invalidate(&BTreeSet::from([ambiguous]), false);
        assert!(revision.fresh(&unrelated).is_none());
        save(&mut revision);
        revision.invalidate(&BTreeSet::from([root.join("tsconfig.json")]), false);
        assert!(revision.fresh(&left).is_none());
    }

    #[test]
    fn shared_transitive_edit_invalidates_importers_not_unrelated_modules() {
        let dir = tempfile::tempdir().unwrap();
        let leaf = dir.path().join("leaf.tg");
        let middle = dir.path().join("middle.tg");
        let left = dir.path().join("left.tg");
        let right = dir.path().join("right.tg");
        let unrelated = dir.path().join("unrelated.tg");
        std::fs::write(&leaf, "export fn value(): number { 1 }\n").unwrap();
        std::fs::write(
            &middle,
            "import { value } from \"./leaf\"\nexport fn shared(): number { value() }\n",
        )
        .unwrap();
        for path in [&left, &right] {
            std::fs::write(
                path,
                "import { shared } from \"./middle\"\nexport fn run(): number { shared() }\n",
            )
            .unwrap();
        }
        std::fs::write(&unrelated, "export const other = 1\n").unwrap();
        let mut revision = Revision::default();
        let compiler = PackageCompiler::new(dir.path().to_owned()).in_revision();
        for file in [&leaf, &middle, &left, &right, &unrelated] {
            let output = compiler.compile_file(file, std::fs::read_to_string(file).unwrap());
            assert!(!output.has_errors(), "{:?}", output.diagnostics);
            let dependencies = output.dependencies.iter().cloned().collect::<Vec<_>>();
            revision.save(file, dependencies, Some(output));
        }
        assert!(revision.fresh(&left).is_some());
        // Atomic replacement, with no sleep or timestamp assumptions.
        let replacement = dir.path().join("save.tmp");
        std::fs::write(&replacement, "export fn value(): string { \"changed\" }\n").unwrap();
        std::fs::rename(replacement, &leaf).unwrap();
        revision.invalidate(&BTreeSet::from([leaf.clone()]), false);
        for file in [&leaf, &middle, &left, &right] {
            assert!(revision.fresh(file).is_none(), "{}", file.display());
        }
        assert!(revision.fresh(&unrelated).is_some());
        let clean = PackageCompiler::new(dir.path().to_owned());
        assert!(
            clean
                .compile_file(&middle, std::fs::read_to_string(&middle).unwrap())
                .has_errors()
        );
        std::fs::remove_file(&leaf).unwrap();
        assert!(revision.fresh(&right).is_none());
        std::fs::write(&leaf, "export fn value(): number { 1 }\n").unwrap();
        assert!(revision.fresh(&left).is_none());
    }

    #[test]
    fn queued_atomic_save_invalidates_even_when_disk_returns_to_previous_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("main.tg");
        let source = "export const value = 1\n";
        std::fs::write(&file, source).unwrap();
        let mut revision = Revision::default();
        let output = PackageCompiler::new(dir.path().to_owned()).compile_file(&file, source.into());
        assert!(!output.has_errors());
        revision.save(&file, [], Some(output));
        let replacement = dir.path().join("save");
        std::fs::write(&replacement, source).unwrap();
        std::fs::rename(replacement, &file).unwrap();
        // Model compilation having observed interim bytes before the queued
        // atomic-save event is drained, although disk now contains old bytes.
        revision.invalidate(&BTreeSet::from([file.clone()]), false);
        assert!(revision.fresh(&file).is_none());
        std::fs::write(&file, "export const value = 2\n").unwrap();
        assert!(revision.fresh(&file).is_none());
    }

    #[test]
    fn peer_inferred_declarations_track_transitive_tangi_changes_without_emitting_independent_roots()
     {
        for (emit, change_peer) in [
            (crate::emit::Emit::Ts, false),
            (crate::emit::Emit::Js, false),
            (crate::emit::Emit::Ts, true),
            (crate::emit::Emit::Js, true),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().canonicalize().unwrap();
            let source = root.join("src");
            std::fs::create_dir(&source).unwrap();
            let dep = source.join("dep.tg");
            std::fs::write(&dep, "export const value = 1\n").unwrap();
            std::fs::write(
                source.join("bridge.ts"),
                "export { value as copy } from './transitive';\n",
            )
            .unwrap();
            let transitive = source.join("transitive.tsx");
            std::fs::write(&transitive, "export { value } from './dep.js';\n").unwrap();
            std::fs::write(
                source.join("main.tg"),
                "import { copy } from \"./bridge\"\nexport const own = copy\n",
            )
            .unwrap();
            std::fs::write(
                source.join("upper.tg"),
                "import { own } from \"./main\"\nexport const top = own\n",
            )
            .unwrap();
            std::fs::write(
                source.join("independent.tg"),
                "import { other } from \"./independent-peer\"\nexport const own = other\n",
            )
            .unwrap();
            std::fs::write(
                source.join("independent-peer.ts"),
                "export const other = 1;\n",
            )
            .unwrap();
            let mut project = Project {
                root: root.clone(),
                source,
                output: root.join("out"),
                emit,
                dependencies: crate::emit::Dependencies::Emit,
                manifest: None,
                tsconfig: None,
                config: None,
                implicit: false,
                prefix: PathBuf::new(),
            };
            let mut inputs = Inputs {
                watcher: notify::recommended_watcher(|_| {}).unwrap(),
                project: root,
                peers: BTreeSet::new(),
                revision: Revision::default(),
            };
            cmd_build(&project, Some(&mut inputs)).unwrap();
            let independent = project.output.join("src/independent").with_extension(
                if emit == crate::emit::Emit::Js {
                    "js"
                } else {
                    "ts"
                },
            );
            let before = std::fs::metadata(&independent).unwrap();
            let changed = if change_peer {
                std::fs::write(&transitive, "export const value = 'changed';\n").unwrap();
                transitive
            } else {
                std::fs::write(&dep, "export const value = \"changed\"\n").unwrap();
                dep
            };
            inputs
                .revision
                .invalidate(&BTreeSet::from([changed]), false);
            assert!(
                inputs
                    .revision
                    .fresh(&project.source.join("independent.tg"))
                    .is_some()
            );
            assert!(
                inputs
                    .revision
                    .fresh(&project.source.join("main.tg"))
                    .is_none()
            );
            cmd_build(&project, Some(&mut inputs)).unwrap();
            for module in ["main", "upper"] {
                assert!(
                    inputs
                        .revision
                        .emission
                        .selected
                        .contains(&PathBuf::from(format!("src/{module}.ts"))),
                    "{module}"
                );
            }
            assert!(
                !inputs
                    .revision
                    .emission
                    .selected
                    .contains(Path::new("src/independent.ts"))
            );
            if emit == crate::emit::Emit::Js {
                assert!(
                    !inputs
                        .revision
                        .emission
                        .selected
                        .contains(Path::new("src/independent-peer.ts"))
                );
            }
            let extension = if emit == crate::emit::Emit::Js {
                "d.ts"
            } else {
                "d.tg.ts"
            };
            for module in ["main", "upper"] {
                let declaration = std::fs::read_to_string(
                    project.output.join(format!("src/{module}.{extension}")),
                )
                .unwrap();
                assert!(
                    declaration.contains("\"changed\"") || declaration.contains(": string"),
                    "{declaration}"
                );
            }
            let after = std::fs::metadata(&independent).unwrap();
            assert_eq!(before.modified().unwrap(), after.modified().unwrap());
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                assert_eq!(before.ino(), after.ino());
            }
            let incremental = project.output.clone();
            project.output = dir.path().join("clean");
            cmd_build(&project, None).unwrap();
            let mut modules = vec!["dep", "main", "upper", "independent"];
            if emit == crate::emit::Emit::Js {
                modules.extend(["bridge", "transitive", "independent-peer"]);
            }
            let extensions: &[&str] = if emit == crate::emit::Emit::Js {
                &["js", "js.map", "d.ts", "d.ts.map"]
            } else {
                &["ts", "d.tg.ts", "d.tg.ts.map"]
            };
            for module in modules {
                for extension in extensions {
                    let path = PathBuf::from(format!("src/{module}.{extension}"));
                    assert_eq!(
                        std::fs::read(incremental.join(&path)).unwrap(),
                        std::fs::read(project.output.join(&path)).unwrap(),
                        "{}",
                        path.display()
                    );
                }
            }
        }
    }

    #[test]
    fn incremental_publication_matches_clean_ts_and_js_after_failure_and_delete() {
        for (emit, configured) in [
            (crate::emit::Emit::Ts, false),
            (crate::emit::Emit::Ts, true),
            (crate::emit::Emit::Js, false),
            (crate::emit::Emit::Js, true),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().canonicalize().unwrap();
            if configured {
                std::fs::write(root.join("tangi.jsonc"), r#"{"runtime":"browser"}"#).unwrap();
            }
            let source = root.join("src");
            std::fs::create_dir(&source).unwrap();
            let dep = source.join("dep.tg");
            let main = source.join("main.tg");
            let unused = source.join("unused.tg");
            std::fs::write(&dep, "export fn value(): number { 1 }\n").unwrap();
            std::fs::write(
                &main,
                "import { value } from \"./dep\"\nexport fn run(): number { value() }\n",
            )
            .unwrap();
            std::fs::write(&unused, "export const other = 1\n").unwrap();
            let inferred = source.join("inferred.tg");
            for name in ["inferred.tg", "overlap.tg"] {
                std::fs::write(
                    source.join(name),
                    "import { value } from \"./dep\"\nexport const result = value()\n",
                )
                .unwrap();
            }
            let mut project = Project {
                root: root.clone(),
                source: source.clone(),
                output: root.join("out"),
                emit,
                dependencies: crate::emit::Dependencies::Emit,
                manifest: None,
                tsconfig: None,
                config: None,
                implicit: false,
                prefix: PathBuf::new(),
            };
            let mut inputs = Inputs {
                watcher: notify::recommended_watcher(|_| {}).unwrap(),
                project: root,
                peers: BTreeSet::new(),
                revision: Revision::default(),
            };
            cmd_build(&project, Some(&mut inputs)).unwrap();
            assert_eq!(inputs.revision.emission.selected.len(), 5);
            let declaration = project.output.join("src/inferred").with_extension(
                if emit == crate::emit::Emit::Ts {
                    "d.tg.ts"
                } else {
                    "d.ts"
                },
            );
            let text = std::fs::read_to_string(declaration).unwrap();
            assert!(text.contains("result: number"), "{text}");
            let watch_output = project.output.clone();
            project.output = dir.path().join("clean-initial");
            cmd_build(&project, None).unwrap();
            assert_eq!(files(&watch_output), files(&project.output));
            project.output = watch_output;
            std::fs::write(
                &inferred,
                "import { value } from \"./dep\"\nexport const result = value() + 1\n",
            )
            .unwrap();
            inputs
                .revision
                .invalidate(&BTreeSet::from([inferred]), false);
            cmd_build(&project, Some(&mut inputs)).unwrap();
            assert_eq!(
                inputs.revision.emission.selected,
                BTreeSet::from([PathBuf::from("src/inferred.ts")])
            );
            assert!(inputs.cached(&unused).is_some());
            let unused_output = project.output.join("src/unused").with_extension(
                if emit == crate::emit::Emit::Ts {
                    "ts"
                } else {
                    "js"
                },
            );
            let metadata = std::fs::metadata(&unused_output).unwrap();
            std::fs::write(&dep, "export fn value(): number { 2 }\n").unwrap();
            inputs
                .revision
                .invalidate(&BTreeSet::from([dep.clone()]), false);
            cmd_build(&project, Some(&mut inputs)).unwrap();
            assert_eq!(
                inputs.revision.emission.selected,
                BTreeSet::from(
                    [
                        "src/dep.ts",
                        "src/main.ts",
                        "src/inferred.ts",
                        "src/overlap.ts"
                    ]
                    .map(PathBuf::from)
                )
            );
            assert_eq!(
                metadata.modified().unwrap(),
                std::fs::metadata(&unused_output)
                    .unwrap()
                    .modified()
                    .unwrap()
            );
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                assert_eq!(
                    metadata.ino(),
                    std::fs::metadata(&unused_output).unwrap().ino()
                );
            }
            std::fs::remove_file(&unused_output).unwrap();
            cmd_build(&project, Some(&mut inputs)).unwrap();
            assert!(unused_output.is_file());
            let incremental = files(&project.output);
            let watch_output = project.output.clone();
            project.output = dir.path().join("clean-incremental");
            cmd_build(&project, None).unwrap();
            assert_eq!(incremental, files(&project.output));
            project.output = watch_output;
            let before = std::fs::read(project.output.join("src/main").with_extension(
                if emit == crate::emit::Emit::Ts {
                    "ts"
                } else {
                    "js"
                },
            ))
            .unwrap();
            std::fs::write(&dep, "export fn value(): string { \"bad\" }\n").unwrap();
            inputs
                .revision
                .invalidate(&BTreeSet::from([dep.clone()]), false);
            let mut generated = BTreeSet::new();
            rebuild(
                &project,
                &source,
                Some(Path::new("src")),
                &mut inputs,
                &mut generated,
                &Mode::Build,
            )
            .unwrap();
            assert!(inputs.revision.modules.is_empty());
            assert!(inputs.revision.importers.is_empty());
            assert_eq!(
                before,
                std::fs::read(project.output.join("src/main").with_extension(
                    if emit == crate::emit::Emit::Ts {
                        "ts"
                    } else {
                        "js"
                    }
                ))
                .unwrap()
            );
            std::fs::write(&dep, "export fn value(): number { 2 }\n").unwrap();
            cmd_build(&project, Some(&mut inputs)).unwrap();
            std::fs::remove_file(&unused).unwrap();
            inputs
                .revision
                .invalidate(&BTreeSet::from([unused.clone()]), false);
            cmd_build(&project, Some(&mut inputs)).unwrap();
            fn files(root: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
                fn visit(
                    root: &Path,
                    path: &Path,
                    result: &mut std::collections::BTreeMap<PathBuf, Vec<u8>>,
                ) {
                    for entry in std::fs::read_dir(path).unwrap() {
                        let path = entry.unwrap().path();
                        if path.is_dir() {
                            visit(root, &path, result);
                        } else if !path.file_name().unwrap().to_string_lossy().starts_with('.') {
                            result.insert(
                                path.strip_prefix(root).unwrap().to_owned(),
                                std::fs::read(path).unwrap(),
                            );
                        }
                    }
                }
                let mut result = std::collections::BTreeMap::new();
                visit(root, root, &mut result);
                result
            }
            let incremental = files(&project.output);
            project.output = dir.path().join("clean");
            cmd_build(&project, None).unwrap();
            assert_eq!(incremental, files(&project.output));
        }
    }

    #[test]
    fn config_new_resolution_candidates_and_rescans_discard_saved_graph() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("main.tg");
        std::fs::write(&file, "export const value = 1\n").unwrap();
        for (path, rescan) in [
            (dir.path().join("tsconfig.json"), false),
            (dir.path().join("package.json"), false),
            (dir.path().join("tangi.config.tg"), false),
            (dir.path().join("new.tg"), false),
            (file.clone(), true),
        ] {
            let mut revision = Revision::default();
            revision.save(&file, [], None);
            revision.invalidate(&BTreeSet::from([path]), rescan);
            assert!(revision.fresh(&file).is_none());
        }
        let mut revision = Revision::default();
        revision.save(&file, [], None);
        revision.invalidate(&BTreeSet::from([file.clone()]), false);
        assert!(revision.fresh(&file).is_none());
    }

    #[test]
    fn queued_edit_after_analysis_cannot_certify_stale_output() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("main.tg");
        let original = "export const value = 1\n";
        std::fs::write(&file, original).unwrap();
        let output =
            PackageCompiler::new(dir.path().to_owned()).compile_file(&file, original.into());
        std::fs::write(&file, "export const value = 2\n").unwrap();
        let mut revision = Revision::default();
        revision.save(&file, [], Some(output));
        revision.invalidate(&BTreeSet::from([file.clone()]), false);
        assert!(revision.fresh(&file).is_none());
    }

    #[test]
    fn unrelated_event_does_not_read_unchanged_sources() {
        let dir = tempfile::tempdir().unwrap();
        let unchanged = dir.path().join("unchanged.tg");
        let changed = dir.path().join("changed.tg");
        std::fs::write(&unchanged, "export const value = 1\n").unwrap();
        std::fs::write(&changed, "export const other = 1\n").unwrap();
        let mut revision = Revision::default();
        revision.save(&unchanged, [], None);
        revision.save(&changed, [], None);
        // No event for this source has been consumed. The revision must not
        // reread it while processing a different module's event batch.
        std::fs::remove_file(&unchanged).unwrap();
        revision.invalidate(&BTreeSet::from([changed.clone()]), false);
        assert!(revision.fresh(&unchanged).is_some());
        assert!(revision.fresh(&changed).is_none());
        revision.invalidate(&BTreeSet::from([unchanged.clone()]), false);
        assert!(revision.fresh(&unchanged).is_none());
    }
    #[test]
    fn shared_package_body_edits_retain_unrelated_checks_and_emit_both_consumers() {
        use std::fs;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for package in ["a", "b", "unrelated"] {
            fs::create_dir(root.join(package)).unwrap();
            fs::write(
                root.join(package).join("package.json"),
                r#"{"type":"module"}"#,
            )
            .unwrap();
        }
        fs::write(root.join("package.json"), r#"{"type":"module"}"#).unwrap();
        let leaf = root.join("value.tg");
        fs::write(&leaf, "export fn value(): number { 1 }\n").unwrap();
        fs::write(
            root.join("bridge.tg"),
            "export { value } from \"./value\"\n",
        )
        .unwrap();
        fs::write(root.join("a/main.tg"), "import { value } from \"../value\"\nimport { value as forwarded } from \"../bridge\"\nexport fn run(): number { value() + forwarded() }\n").unwrap();
        fs::write(
            root.join("b/main.tg"),
            "import { value } from \"../bridge\"\nexport fn run(): number { value() }\n",
        )
        .unwrap();
        fs::write(
            root.join("unrelated/main.tg"),
            "export fn run(): number { 99 }\n",
        )
        .unwrap();
        let project = Project {
            root: root.to_owned(),
            source: root.to_owned(),
            output: root.join("dist"),
            emit: crate::emit::Emit::Js,
            dependencies: crate::emit::Dependencies::Emit,
            manifest: None,
            tsconfig: None,
            config: None,
            implicit: false,
            prefix: PathBuf::new(),
        };
        let mut inputs = Inputs {
            watcher: notify::recommended_watcher(|_| {}).unwrap(),
            project: root.to_owned(),
            peers: BTreeSet::new(),
            revision: Revision::default(),
        };
        cmd_build(&project, Some(&mut inputs)).unwrap();
        fs::write(&leaf, "export fn value(): number { 2 }\n").unwrap();
        inputs
            .revision
            .invalidate_compilation(&BTreeSet::from([leaf.clone()]), false);
        assert!(inputs.cached(&leaf).is_none());
        for file in ["a/main.tg", "b/main.tg", "unrelated/main.tg"] {
            assert!(inputs.cached(&root.join(file)).is_some(), "{file}");
        }
        cmd_build(&project, Some(&mut inputs)).unwrap();
        assert_eq!(
            inputs.revision.emission.selected,
            BTreeSet::from([
                PathBuf::from("a/main.ts"),
                PathBuf::from("b/main.ts"),
                PathBuf::from("bridge.ts"),
                PathBuf::from("value.ts"),
            ])
        );
        fs::write(&leaf, "export fn value(): string { \"broken\" }\n").unwrap();
        inputs
            .revision
            .invalidate_compilation(&BTreeSet::from([leaf]), false);
        assert!(inputs.cached(&root.join("a/main.tg")).is_none());
        assert!(inputs.cached(&root.join("b/main.tg")).is_none());
        assert!(inputs.cached(&root.join("unrelated/main.tg")).is_some());
        assert!(cmd_build(&project, Some(&mut inputs)).is_err());
    }
}
