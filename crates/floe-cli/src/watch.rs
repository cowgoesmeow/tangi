use std::collections::{BTreeSet, HashMap};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use anyhow::{Context, Result};
use notify::{RecursiveMode, Watcher};

use crate::{Project, cmd_build, cmd_check, find_project_dir, publish, source_relative_to_cwd};
use floe_core::build::ModuleInterface;

fn relevant(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|ext| ext.to_str()),
        Some("fl" | "ts" | "tsx" | "mts" | "cts" | "json" | "jsonc")
    ) || matches!(
        path.file_name().and_then(|s| s.to_str()),
        Some("bun.lock" | "bun.lockb")
    )
}

#[derive(Clone, Copy)]
pub(super) enum Mode {
    Check,
    Build,
}

pub(super) struct Inputs {
    watcher: notify::RecommendedWatcher,
    project: PathBuf,
    peers: BTreeSet<PathBuf>,
}

impl Inputs {
    // Observe directories, not files: atomic replacement must keep working.
    // For missing inputs, watch the closest existing parent until recovery.
    pub(super) fn observe<'a>(
        &mut self,
        paths: impl IntoIterator<Item = &'a PathBuf>,
    ) -> Result<()> {
        for path in paths {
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

pub(super) fn run(settings: &Project, mode: Mode) -> Result<()> {
    let source = settings
        .source
        .canonicalize()
        .with_context(|| settings.source.display().to_string())?;
    let project = if settings.implicit {
        settings.root.clone()
    } else if source.starts_with(&settings.root) {
        find_project_dir(&settings.root)
    } else {
        find_project_dir(source.parent().unwrap_or(&source))
    };
    let build = match mode {
        Mode::Check => None,
        Mode::Build => Some(source_relative_to_cwd(&source, &settings.root)?),
    };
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
    };
    inputs.observe(&floe_core::resolve::project_inputs(&inputs.project))?;
    let mut generated = BTreeSet::new();
    if build.is_some() {
        generated.extend(publish::generated_paths(&settings.output)?);
    }
    let mut seen: HashMap<PathBuf, Option<u64>> = HashMap::new();
    rebuild(settings, &source, build, &mut inputs, &mut generated)?;
    println!("watching {} for changes...", settings.source.display());
    std::io::stdout().flush()?;
    while let Ok(first) = rx.recv() {
        let mut paths = BTreeSet::new();
        let mut dirty = false;
        // Coalesce a save's truncate/write/rename events, including both
        // sides of an atomic replacement. Never walk node_modules on a save.
        for event in std::iter::once(first).chain(std::iter::from_fn(|| {
            rx.recv_timeout(Duration::from_millis(25)).ok()
        })) {
            match event {
                Ok(event) => {
                    dirty |= event.need_rescan();
                    for path in event.paths {
                        if inputs.detach_peer(&path, event.kind)? {
                            seen.retain(|file, _| !file.starts_with(&path));
                            dirty = true;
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
                            paths.insert(path);
                        } else if matches!(
                            event.kind,
                            notify::EventKind::Remove(notify::event::RemoveKind::Folder)
                        ) || path.is_dir()
                            && !(build.is_some() && path.starts_with(&settings.output))
                        {
                            dirty = true;
                        }
                    }
                }
                Err(error) => {
                    eprintln!("watch error: {error}");
                    dirty = true;
                }
            }
        }
        for path in paths.difference(&generated) {
            let stamp = match std::fs::read(path) {
                Ok(bytes) => Some(ModuleInterface::fingerprint(&bytes)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(_) => {
                    dirty = true;
                    continue;
                }
            };
            dirty |= seen.insert(path.clone(), stamp) != Some(stamp);
        }
        if dirty {
            rebuild(settings, &source, build, &mut inputs, &mut generated)?;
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
) -> Result<()> {
    let (action, result) = if let Some(scope) = build {
        let output = &settings.output;
        let result = if source.try_exists()? {
            cmd_build(settings, Some(inputs))
        } else {
            // Only a scope observed at startup may be pruned.
            publish::publish(output, scope, Default::default())
        };
        if result.is_ok() {
            generated.extend(publish::generated_paths(output)?);
        }
        ("build", result)
    } else {
        ("check", cmd_check(settings, Some(inputs), false))
    };
    if let Err(error) = result {
        eprintln!("  error: {error}");
        println!("watch {action} failed");
    } else {
        println!("watch {action} complete");
    }
    std::io::stdout().flush()?;
    Ok(())
}
