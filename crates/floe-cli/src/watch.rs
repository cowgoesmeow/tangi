use std::collections::{BTreeSet, HashMap};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use anyhow::Result;
use notify::{RecursiveMode, Watcher};

use crate::{
    Emit, cmd_build, current_working_dir, find_project_dir, publish, source_relative_to_cwd,
};
use floe_core::build::ModuleInterface;

fn relevant(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|ext| ext.to_str()),
        Some("fl" | "ts" | "tsx" | "mts" | "cts" | "json")
    ) || matches!(
        path.file_name().and_then(|s| s.to_str()),
        Some("bun.lock" | "bun.lockb")
    )
}

// Watch directories rather than files so an atomic save or recreation keeps
// the watch alive. Do not recursively watch a sibling's node_modules or dist.
fn watch_peer(
    watcher: &mut impl Watcher,
    watched: &mut BTreeSet<PathBuf>,
    project: &Path,
    dependency: &Path,
) -> Result<()> {
    if !dependency.starts_with(project)
        && let Some(dir) = dependency.parent()
        && !watched.contains(dir)
        && dir.is_dir()
    {
        watcher.watch(dir, RecursiveMode::NonRecursive)?;
        watched.insert(dir.to_owned());
    }
    Ok(())
}

pub(super) fn run(path: &Path, out_dir: Option<&Path>) -> Result<()> {
    let cwd = current_working_dir()?;
    let output = cwd.join(out_dir.unwrap_or(Path::new(".floe")));
    let source = path.canonicalize()?;
    let scope = source_relative_to_cwd(&source, &cwd)?;
    let project = find_project_dir(&cwd);
    let (tx, rx) = mpsc::channel();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        if !matches!(&event, Ok(event) if event.kind.is_access()) {
            let _ = tx.send(event);
        }
    })?;
    // Register before the initial build: no edit can fall into a startup gap.
    watcher.watch(&project, RecursiveMode::Recursive)?;
    if let Some(workspace) = project
        .ancestors()
        .skip(1)
        .find(|p| p.join("bun.lock").exists())
    {
        watcher.watch(workspace, RecursiveMode::NonRecursive)?;
    }
    let mut generated = BTreeSet::new();
    let mut seen: HashMap<PathBuf, Option<u64>> = HashMap::new();
    let mut watched = BTreeSet::new();
    let mut rebuild = |generated: &mut BTreeSet<PathBuf>| -> Result<()> {
        let result = if source.try_exists()? {
            cmd_build(path, Some(&output), Emit::Ts, |dependency| {
                watch_peer(&mut watcher, &mut watched, &project, dependency)
            })
        } else {
            // Only a previously observed scope can be pruned. A typo at
            // startup must fail rather than claim a successful empty build.
            publish::publish(&output, scope, Default::default())
        };
        if let Err(error) = result {
            eprintln!("  error: {error}");
            println!("watch build failed");
        } else {
            generated.extend(publish::generated_paths(&output)?);
            println!("watch build complete");
        }
        std::io::stdout().flush()?;
        Ok(())
    };
    generated.extend(publish::generated_paths(&output)?);
    rebuild(&mut generated)?;
    println!("watching {} for changes...", path.display());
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
                        if path
                            .strip_prefix(&project)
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
                        ) || path.is_dir() && !path.starts_with(&output)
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
            rebuild(&mut generated)?;
        }
    }
    Ok(())
}
