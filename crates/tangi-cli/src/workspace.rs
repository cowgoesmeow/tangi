use crate::{Emit, Project};
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[derive(clap::Args, Clone, Default)]
pub(super) struct Selection {
    /// Select every Tangi package in the enclosing workspace.
    #[arg(long)]
    pub workspace: bool,
    /// Select a workspace package by its package.json name (repeatable).
    #[arg(short = 'p', long = "package")]
    pub packages: Vec<String>,
    /// Explain package ordering, cache reuse and stale dependents.
    #[arg(long)]
    pub explain: bool,
}

struct Member {
    root: PathBuf,
    manifest: Value,
}
pub(super) struct Plan {
    pub root: PathBuf,
    pub projects: Vec<Project>,
    edges: Vec<Vec<usize>>,
    selection: Selection,
    options: (
        Option<PathBuf>,
        Option<Emit>,
        Option<PathBuf>,
        Option<crate::emit::Dependencies>,
    ),
}

fn manifest(root: &Path) -> Result<Value> {
    serde_json::from_slice(&std::fs::read(root.join("package.json"))?)
        .context("invalid package.json")
}
fn tangi(member: &Member) -> bool {
    let mut pending = vec![member.root.clone()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_file()
                && entry.path().extension().is_some_and(|x| x == "tg")
                && !tangi_core::environment::is_config_file(&entry.path())
            {
                return true;
            }
            if kind.is_dir()
                && !excluded(&entry.file_name())
                && !entry.path().join("package.json").is_file()
            {
                pending.push(entry.path());
            }
        }
    }
    false
}
fn excluded(name: &std::ffi::OsStr) -> bool {
    matches!(
        name.to_str(),
        Some("node_modules" | ".git" | ".tangi" | "target" | "dist")
    )
}
fn package_directories(root: &Path) -> Result<Vec<PathBuf>> {
    let mut pending = vec![root.to_owned()];
    let mut packages = Vec::new();
    while let Some(dir) = pending.pop() {
        if dir.join("package.json").is_file() {
            packages.push(dir.clone());
        }
        for entry in std::fs::read_dir(&dir)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() && !excluded(&entry.file_name()) {
                pending.push(entry.path());
            }
        }
    }
    Ok(packages)
}

fn inspect_consumer_exports(root: &Path, value: &Value, condition: Option<&str>) {
    match value {
        Value::Object(entries) => {
            for (key, entry) in entries {
                inspect_consumer_exports(root, entry, Some(key));
            }
        }
        Value::Array(entries) => {
            for entry in entries {
                inspect_consumer_exports(root, entry, condition);
            }
        }
        Value::String(target) if matches!(condition, Some("types" | "import" | "default")) => {
            if target.ends_with(".tg") {
                println!(
                    "Warning: built consumer condition {} resolves to Tangi source {target}",
                    condition.unwrap()
                );
            } else if target.starts_with("./")
                && !target.contains('*')
                && !root.join(target).is_file()
            {
                println!(
                    "Warning: missing built consumer output {} ({})",
                    root.join(target).display(),
                    condition.unwrap()
                );
            }
        }
        _ => {}
    }
}

fn enclosing_member_workspace(package: &Path) -> Result<Option<&Path>> {
    for root in package.ancestors().skip(1) {
        if !root.join("package.json").is_file() {
            continue;
        }
        let value = manifest(root)?;
        let Some(workspaces) = value.get("workspaces") else {
            continue;
        };
        let relative = package.strip_prefix(root)?;
        let mut included = false;
        for pattern in crate::scaffold::workspace_patterns(workspaces)? {
            let (exclude, pattern) = pattern?;
            if pattern.is_match(relative) {
                included = !exclude;
            }
        }
        return Ok(included.then_some(root));
    }
    Ok(None)
}

impl Plan {
    pub fn discover(
        selection: &Selection,
        path: Option<&Path>,
        output: Option<PathBuf>,
        emit: Option<Emit>,
        prefix: Option<PathBuf>,
        dependencies: Option<crate::emit::Dependencies>,
    ) -> Result<Option<Self>> {
        let cwd = crate::current_working_dir()?;
        if path.is_some() {
            ensure!(
                !selection.workspace && selection.packages.is_empty(),
                "explicit entries cannot be combined with --workspace or --package"
            );
            return Ok(None);
        }
        let package = cwd.ancestors().find(|p| p.join("package.json").is_file());
        let Some(package) = package else {
            ensure!(
                !selection.workspace && selection.packages.is_empty(),
                "no workspace package found"
            );
            return Ok(None);
        };
        let local = manifest(package)?;
        let root = if local.get("workspaces").is_some() {
            Some(package)
        } else {
            enclosing_member_workspace(package)?
        };
        let Some(root) = root else {
            ensure!(
                !selection.workspace && selection.packages.is_empty(),
                "no enclosing workspace found"
            );
            return Ok(None);
        };
        let root_manifest = manifest(root)?;
        let patterns: Vec<_> = crate::scaffold::workspace_patterns(&root_manifest["workspaces"])?
            .collect::<Result<_>>()?;
        let mut members = BTreeMap::new();
        for directory in package_directories(root)? {
            let directory = directory.as_path();
            let relative = directory.strip_prefix(root)?;
            let included = patterns.iter().fold(false, |included, (exclude, pattern)| {
                if pattern.is_match(relative) {
                    !exclude
                } else {
                    included
                }
            });
            if directory != root && !included {
                continue;
            }
            let member = Member {
                root: directory.to_owned(),
                manifest: manifest(directory)?,
            };
            if !tangi(&member) {
                continue;
            }
            let name = member.manifest["name"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| relative.to_string_lossy().into_owned());
            ensure!(
                members.insert(name.clone(), member).is_none(),
                "duplicate workspace package {name}"
            );
        }
        let mut selected = BTreeSet::new();
        if !selection.packages.is_empty() {
            for name in &selection.packages {
                ensure!(
                    members.contains_key(name),
                    "unknown Tangi workspace package {name}"
                );
                selected.insert(name.clone());
            }
        } else if selection.workspace || package == root {
            selected.extend(members.keys().cloned());
        } else if let Some((name, _)) = members.iter().find(|(_, m)| m.root == package) {
            selected.insert(name.clone());
        } else {
            return Ok(None);
        }
        let mut ordered = Vec::new();
        let mut active = BTreeSet::new();
        let mut done = BTreeSet::new();
        for name in selected {
            visit(&name, &members, &mut active, &mut done, &mut ordered)?;
        }
        ensure!(!ordered.is_empty(), "workspace contains no Tangi packages");
        ensure!(
            ordered.len() == 1 || output.is_none(),
            "--out-dir requires a single package selection"
        );
        let positions: BTreeMap<_, _> = ordered
            .iter()
            .enumerate()
            .map(|(i, n)| (n.clone(), i))
            .collect();
        let edges = ordered
            .iter()
            .map(|name| {
                dependencies_of(&members[name].manifest)
                    .filter_map(|n| positions.get(n).copied())
                    .collect()
            })
            .collect();
        let projects = ordered
            .iter()
            .map(|name| {
                Project::build_in(
                    members[name].root.clone(),
                    None,
                    output.clone(),
                    emit,
                    prefix.clone(),
                    dependencies,
                )
            })
            .collect::<Result<_>>()?;
        Ok(Some(Self {
            root: root.to_owned(),
            projects,
            edges,
            selection: selection.clone(),
            options: (output, emit, prefix, dependencies),
        }))
    }

    pub fn run(&self, check: bool, explain: bool, json: bool) -> Result<()> {
        if tangi_core::optimizer::options().explain {
            let mut failed = BTreeSet::new();
            for (index, project) in self.projects.iter().enumerate() {
                if self.edges[index].iter().any(|d| failed.contains(d)) {
                    failed.insert(index);
                    continue;
                }
                let result = if check {
                    crate::cmd_check(project, None, false)
                } else {
                    crate::cmd_build(project, None)
                };
                if let Err(error) = result {
                    eprintln!("{error:#}");
                    failed.insert(index);
                }
            }
            ensure!(
                failed.is_empty(),
                "{} workspace package(s) failed or stale",
                failed.len()
            );
            return Ok(());
        }
        let mut sessions: Vec<_> = self.projects.iter().map(|_| None).collect();
        self.run_sessions(check, explain, json, &mut sessions, &[])
    }

    fn run_sessions(
        &self,
        check: bool,
        explain: bool,
        json: bool,
        sessions: &mut [Option<crate::watch::Inputs>],
        reasons: &[&str],
    ) -> Result<()> {
        struct StatusGuard(bool);
        impl Drop for StatusGuard {
            fn drop(&mut self) {
                crate::QUIET_STATUS.store(self.0, std::sync::atomic::Ordering::Relaxed);
            }
        }
        let _status =
            StatusGuard(crate::QUIET_STATUS.swap(json, std::sync::atomic::Ordering::Relaxed));
        let mut failed = BTreeSet::new();
        let mut done = BTreeSet::new();
        let mut reports = BTreeMap::new();
        let jobs = std::thread::available_parallelism().map_or(1, |n| n.get().min(4));
        let optimizer = tangi_core::optimizer::options();
        while done.len() < self.projects.len() {
            let ready: BTreeSet<_> = (0..self.projects.len())
                .filter(|index| {
                    !done.contains(index) && self.edges[*index].iter().all(|d| done.contains(d))
                })
                .take(jobs)
                .collect();
            ensure!(
                !ready.is_empty(),
                "workspace dependency scheduling made no progress"
            );
            let results = std::thread::scope(|scope| {
                let mut workers = Vec::new();
                for (index, (project, session)) in
                    self.projects.iter().zip(sessions.iter_mut()).enumerate()
                {
                    if !ready.contains(&index) {
                        continue;
                    }
                    let blocked = self.edges[index].iter().any(|d| failed.contains(d));
                    workers.push((
                        index,
                        scope.spawn(move || {
                            if blocked {
                                return (false, true, Ok(()));
                            }
                            let reused =
                                explain && !check && session.is_none() && reusable(project);
                            let result = tangi_core::optimizer::with_options(optimizer, || {
                                if check {
                                    crate::cmd_check(project, session.as_mut(), false)
                                } else {
                                    crate::cmd_build(project, session.as_mut())
                                }
                            })
                            .0;
                            if result.is_err()
                                && let Some(session) = session
                            {
                                session.failed_workspace();
                            }
                            (reused, false, result)
                        }),
                    ));
                }
                workers
                    .into_iter()
                    .map(|(index, worker)| {
                        worker
                            .join()
                            .map(|result| (index, result))
                            .map_err(|_| anyhow::anyhow!("workspace compiler worker panicked"))
                    })
                    .collect::<Result<Vec<_>>>()
            })?;
            for (index, (reused, blocked, result)) in results {
                done.insert(index);
                let project = &self.projects[index];
                let name = project
                    .manifest
                    .as_ref()
                    .and_then(|v| v["name"].as_str())
                    .unwrap_or("<package>");
                let status = if blocked {
                    failed.insert(index);
                    "stale"
                } else if result.is_err() {
                    failed.insert(index);
                    "failed"
                } else if reused {
                    "reused"
                } else {
                    "checked"
                };
                if blocked {
                    eprintln!(
                        "stale package {name}: dependency failed; retaining last successful outputs"
                    );
                }
                if let Err(error) = result {
                    eprintln!("{name}: {error:#}; retaining last successful outputs");
                }
                let reason = if blocked {
                    "dependency failed"
                } else if reused {
                    "compatible inputs and owned outputs unchanged"
                } else {
                    "inputs, settings or outputs require validation"
                };
                if explain && !json {
                    eprintln!("{name}: {status}: {reason}; {}", reasons.join(", "));
                }
                reports.insert(index, serde_json::json!({"package":name,"status":status,"reason":reason,"invalidations":reasons}));
            }
        }
        if explain && json {
            println!(
                "{}",
                serde_json::json!({"schema":1,"packages":reports.into_values().collect::<Vec<_>>()})
            );
        }
        if !failed.is_empty() {
            bail!("{} workspace package(s) failed or stale", failed.len());
        }
        Ok(())
    }
}
fn dependencies_of(manifest: &Value) -> impl Iterator<Item = &str> {
    [
        "dependencies",
        "devDependencies",
        "optionalDependencies",
        "peerDependencies",
    ]
    .into_iter()
    .filter_map(|key| manifest[key].as_object())
    .flat_map(|map| map.keys().map(String::as_str))
}
fn visit(
    name: &str,
    members: &BTreeMap<String, Member>,
    active: &mut BTreeSet<String>,
    done: &mut BTreeSet<String>,
    ordered: &mut Vec<String>,
) -> Result<()> {
    if done.contains(name) {
        return Ok(());
    }
    ensure!(
        active.insert(name.to_owned()),
        "cyclic Tangi workspace dependency involving {name}"
    );
    for dependency in dependencies_of(&members[name].manifest).filter(|n| members.contains_key(*n))
    {
        visit(dependency, members, active, done, ordered)?;
    }
    active.remove(name);
    done.insert(name.to_owned());
    ordered.push(name.to_owned());
    Ok(())
}
fn reusable(project: &Project) -> bool {
    let Ok(files) = crate::discover_fl_files(&project.source, project.implicit, &mut |_| Ok(()))
    else {
        return false;
    };
    let files: Vec<_> = files
        .into_iter()
        .filter(|p| !tangi_core::build::package_compiler::is_test_module(p))
        .collect();
    crate::build_cache::Standalone::new(project, &files).is_some_and(|cache| cache.unchanged())
}

pub(super) fn watch(mut plan: Plan, check: bool, explain: bool) -> Result<()> {
    use notify::Watcher;
    let (tx, rx) = std::sync::mpsc::channel();
    let events = tx.clone();
    let mut watcher = notify::recommended_watcher(move |event| {
        let _ = events.send(event);
    })?;
    watcher.watch(&plan.root, notify::RecursiveMode::Recursive)?;
    let mut saved = BTreeMap::new();
    run_watch_revision(
        &plan,
        check,
        explain,
        &tx,
        &mut saved,
        &BTreeSet::new(),
        true,
    )?;
    while let Ok(event) = rx.recv() {
        let mut paths = BTreeSet::new();
        let mut rescan = false;
        collect_event(&plan, event, &mut paths, &mut rescan);
        if paths.is_empty() && !rescan {
            continue;
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(150);
        while let Some(remaining) = deadline.checked_duration_since(std::time::Instant::now()) {
            let Ok(event) = rx.recv_timeout(remaining.min(std::time::Duration::from_millis(50)))
            else {
                break;
            };
            collect_event(&plan, event, &mut paths, &mut rescan);
        }
        let (output, emit, prefix, dependencies) = &plan.options;
        match Plan::discover(
            &plan.selection,
            None,
            output.clone(),
            *emit,
            prefix.clone(),
            *dependencies,
        ) {
            Ok(Some(next)) => {
                run_watch_revision(&next, check, explain, &tx, &mut saved, &paths, rescan)?;
                plan = next;
            }
            Ok(None) => eprintln!("workspace watch: selected workspace is no longer available"),
            Err(error) => eprintln!("workspace watch: {error:#}"),
        }
    }
    Ok(())
}

fn collect_event(
    plan: &Plan,
    event: notify::Result<notify::Event>,
    paths: &mut BTreeSet<PathBuf>,
    rescan: &mut bool,
) {
    let Ok(event) = event else {
        *rescan = true;
        return;
    };
    if event.kind.is_access() {
        return;
    }
    *rescan |= event.need_rescan();
    for path in event.paths {
        if plan
            .projects
            .iter()
            .any(|project| path.starts_with(&project.output))
            || path
                .components()
                .any(|c| matches!(c.as_os_str().to_str(), Some(".git" | ".tangi")))
        {
            continue;
        }
        if path.is_dir()
            || matches!(
                event.kind,
                notify::EventKind::Remove(notify::event::RemoveKind::Folder)
            )
        {
            *rescan = true;
        } else if path.extension().is_some_and(|x| {
            matches!(
                x.to_str(),
                Some(
                    "tg" | "ts"
                        | "tsx"
                        | "mts"
                        | "cts"
                        | "js"
                        | "json"
                        | "jsonc"
                        | "lock"
                        | "lockb"
                        | "yaml"
                        | "yml"
                )
            )
        }) {
            paths.insert(path);
        }
    }
}

fn invalidation_reasons(paths: &BTreeSet<PathBuf>, rescan: bool) -> BTreeSet<&'static str> {
    let mut reasons = BTreeSet::new();
    if rescan {
        reasons.insert("resolution: discovery or uncertain filesystem revision");
    }
    for path in paths {
        match path.extension().and_then(|x| x.to_str()) {
            Some("tg") => {
                reasons.insert("source: changed on-disk Tangi source");
                reasons.insert("interface: revalidate consumed public contract");
                reasons.insert(
                    "codegen: conservatively refresh inline, reflection, defaults and source maps",
                );
            }
            Some("ts" | "tsx" | "mts" | "cts" | "js") => {
                reasons.insert("foreign: revalidate foreign type and runtime graph");
            }
            _ => {
                reasons.insert("resolution: export map, lockfile or compiler settings changed");
            }
        }
    }
    reasons
}

fn run_watch_revision(
    plan: &Plan,
    check: bool,
    explain: bool,
    tx: &std::sync::mpsc::Sender<notify::Result<notify::Event>>,
    saved: &mut BTreeMap<PathBuf, crate::watch::Inputs>,
    paths: &BTreeSet<PathBuf>,
    rescan: bool,
) -> Result<()> {
    let mut sessions = Vec::with_capacity(plan.projects.len());
    for project in &plan.projects {
        let mut inputs = match saved.remove(&project.root) {
            Some(inputs) => inputs,
            None => crate::watch::Inputs::workspace_session(project.root.clone(), tx.clone())?,
        };
        inputs.invalidate_workspace(paths, rescan);
        sessions.push(Some(inputs));
    }
    saved.clear();
    let reasons: Vec<_> = invalidation_reasons(paths, rescan).into_iter().collect();
    // Compilation failures stay recoverable; registration/publication setup errors
    // above are not silently converted into successful watch revisions.
    let _ = plan.run_sessions(check, explain, false, &mut sessions, &reasons);
    for (project, inputs) in plan.projects.iter().zip(sessions) {
        if let Some(inputs) = inputs {
            saved.insert(project.root.clone(), inputs);
        }
    }
    Ok(())
}

pub(super) fn doctor() -> Result<bool> {
    let cwd = crate::current_working_dir()?;
    let Some(package) = cwd.ancestors().find(|p| p.join("package.json").is_file()) else {
        return Ok(false);
    };
    // Member diagnostics retain their package settings/integration report and
    // strict excluded-member validation. Aggregate only at a workspace root.
    if manifest(package)?.get("workspaces").is_none() {
        return Ok(false);
    }
    if let Some(plan) = Plan::discover(&Selection::default(), None, None, None, None, None)? {
        let mut outputs = BTreeMap::new();
        for project in &plan.projects {
            if let Some(exports) = project.manifest.as_ref().and_then(|m| m.get("exports")) {
                inspect_consumer_exports(&project.root, exports, None);
            }
            let name = project
                .manifest
                .as_ref()
                .and_then(|v| v["name"].as_str())
                .unwrap_or("<package>");
            if let Some(other) = outputs.insert(&project.output, name) {
                bail!(
                    "conflicting output directories for {other} and {name}: {}",
                    project.output.display()
                );
            }
            if !project.output.is_dir() {
                println!("Workspace output {name}: missing; run tangi build");
            } else if reusable(project) {
                println!("Workspace output {name}: compatible cached outputs");
            } else {
                println!("Workspace output {name}: stale or unverifiable; run tangi build");
            }
        }
        plan.run(true, false, false)?;
        return Ok(true);
    }
    Ok(false)
}

#[cfg(test)]
#[path = "workspace_tests.rs"]
mod tests;
