use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};
use tangi_core::build::{CompiledFile, PackageCompiler};

#[derive(clap::Args)]
pub(super) struct Options {
    path: PathBuf,
    /// Treat all .tg inputs as 0.35 sources (old record declarations become structs)
    #[arg(long = "from-035", conflicts_with_all = ["from_049", "analyze", "interactive", "json"])]
    from_035: bool,
    /// Upgrade 0.49 .tg syntax; comparisons require explicit structural-equality review
    #[arg(long = "from-049", conflicts_with_all = ["from_035", "analyze", "interactive", "json"])]
    from_049: bool,
    /// Confirm every ==/!= comparison was reviewed for 0.50 identity semantics
    #[arg(long, requires = "from_049")]
    accept_identity_equality: bool,
    /// Preview the validated conversion without writing files
    #[arg(long)]
    dry_run: bool,
    #[command(flatten)]
    analysis: Analysis,
    /// Ask before creating each validated candidate (EOF denies)
    #[arg(long)]
    interactive: bool,
}

#[derive(clap::Args)]
struct Analysis {
    /// Report per-file readiness and dependency order without writing
    #[arg(long)]
    analyze: bool,
    /// Emit a machine-readable analysis report (never writes candidates)
    #[arg(long, requires = "analyze", conflicts_with_all = ["dry_run", "interactive"])]
    json: bool,
}

impl Options {
    pub(super) fn run(self) -> Result<()> {
        if self.from_035 {
            crate::migrate_035::run(&self.path, self.dry_run)
        } else if self.from_049 {
            crate::migrate_050::run(&self.path, self.dry_run, self.accept_identity_equality)
        } else if self.analysis.json {
            report_json(&self.path, &mut std::io::stdout().lock())
        } else {
            run(
                &self.path,
                self.dry_run,
                self.analysis.analyze,
                self.interactive,
            )
        }
    }
}

#[derive(Debug)]
struct MigrationDiagnostic(serde_json::Value);

impl std::fmt::Display for MigrationDiagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}:{}:{}-{}:{}: [{}] {}\n  TypeScript: {}\n  Help: {}",
            self.0["file"].as_str().unwrap_or_default(),
            self.0["range"]["start"]["line"],
            self.0["range"]["start"]["column"],
            self.0["range"]["end"]["line"],
            self.0["range"]["end"]["column"],
            self.0["code"].as_str().unwrap_or_default(),
            self.0["message"].as_str().unwrap_or_default(),
            self.0["evidence"].as_str().unwrap_or_default(),
            self.0["help"].as_str().unwrap_or_default()
        )
    }
}

impl std::error::Error for MigrationDiagnostic {}

/// Conversion and Tangi validation are independent of API comparison and publication.
pub(crate) fn candidate(path: &Path) -> Result<CompiledFile> {
    let path = path
        .canonicalize()
        .context("cannot open migration source")?;
    if path.extension().and_then(|s| s.to_str()) != Some("ts")
        || path
            .file_name()
            .is_some_and(|s| s.to_string_lossy().ends_with(".d.ts"))
    {
        bail!("migrate requires a TypeScript implementation (.ts) file");
    }
    let output = Command::new("node")
        .args(["-e", include_str!("migrate.cjs")])
        .arg(&path)
        .output()
        .context("migration requires Node.js and consumer-installed TypeScript")?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        if let Ok(diagnostic) = serde_json::from_str::<serde_json::Value>(stderr.trim()) {
            return Err(MigrationDiagnostic(diagnostic).into());
        }
        bail!("{}", stderr.trim());
    }
    let source = String::from_utf8(output.stdout).context("invalid converter output")?;
    let has_imports = source.lines().any(|line| line.starts_with("import "));
    // Keep TypeScript imports intact: dependencies remain the original modules.
    let proposed = path.with_extension("tg");
    let compiler = PackageCompiler::new(
        path.parent()
            .context("migration source has no parent")?
            .to_path_buf(),
    );
    let candidate = super::compile_checked(&compiler, &proposed, source)?;
    if let Some(dependency) = candidate.dependencies.iter().find(|dependency| {
        *dependency != &proposed
            && dependency.extension().is_some_and(|ext| ext == "tg")
            && dependency.is_file()
    }) {
        bail!(
            "migration import resolves to Tangi dependency {} instead of the original TypeScript module; use explicit TypeScript imports",
            dependency.display()
        );
    }
    if !has_imports {
        return Ok(candidate);
    }
    let mut validator = Command::new("node")
        .args(["-e", include_str!("migrate.cjs")])
        .arg(&path)
        .arg("--validate-imports")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("cannot validate migration import semantics")?;
    validator
        .stdin
        .take()
        .context("missing import validator input")?
        .write_all(candidate.code.as_bytes())?;
    let validation = validator.wait_with_output()?;
    if !validation.status.success() {
        bail!("{}", String::from_utf8_lossy(&validation.stderr).trim());
    }
    Ok(candidate)
}

/// Compare declarations using a virtual replacement, never a sibling filesystem write.
fn compare(path: &Path, candidate: &CompiledFile) -> Result<()> {
    let path = path.canonicalize()?;
    let root = tangi_core::find_project_dir(&path);
    let relative = path.strip_prefix(&root)?.to_string_lossy();
    let baseline = crate::api::invoke(&serde_json::json!({
        "action": "snapshot", "root": root, "entries": {".": relative}
    }))?;
    let overlays = std::collections::BTreeMap::from([(path.to_string_lossy(), &candidate.code)]);
    let replacement = crate::api::invoke(&serde_json::json!({
        "action": "snapshot", "root": root, "entries": {".": relative},
        "overlays": overlays
    }))?;
    let result = crate::api::invoke(&serde_json::json!({
        "action": "check", "root": root, "baseline": baseline, "candidate": replacement
    }))?;
    if result["compatible"] != true {
        bail!(
            "migration changes the public API:\n{}",
            serde_json::to_string_pretty(&result["changes"])?
        );
    }
    Ok(())
}

pub(crate) fn run(path: &Path, dry_run: bool, analyze: bool, interactive: bool) -> Result<()> {
    let mut input = std::io::stdin().lock();
    let mut output = std::io::stdout().lock();
    run_with_io(path, dry_run, analyze, interactive, &mut input, &mut output)
}

fn discover(path: &Path, files: &mut Vec<PathBuf>) -> Result<()> {
    let metadata = path.symlink_metadata()?;
    if metadata.file_type().is_symlink() {
        return Ok(());
    }
    if metadata.is_dir() {
        let mut entries = std::fs::read_dir(path)?
            .map(|entry| entry.map(|entry| entry.path()))
            .collect::<std::io::Result<Vec<_>>>()?;
        entries.sort();
        for entry in entries {
            let name = entry.file_name().unwrap().to_string_lossy();
            if name.starts_with('.')
                || matches!(
                    name.as_ref(),
                    "node_modules"
                        | "target"
                        | "dist"
                        | "build"
                        | "coverage"
                        | "vendor"
                        | "generated"
                        | "__generated__"
                )
            {
                continue;
            }
            discover(&entry, files)?;
        }
    } else if metadata.is_file()
        && path.extension().is_some_and(|ext| ext == "ts")
        && !path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .ends_with(".d.ts")
        && !path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .ends_with(".generated.ts")
    {
        files.push(path.to_path_buf());
    }
    Ok(())
}

struct ImportProbes {
    siblings: Vec<PathBuf>,
    aliases: Vec<String>,
}

impl ImportProbes {
    fn check(&self, file: &Path, planned: &BTreeSet<PathBuf>) -> Result<()> {
        if planned.is_empty() {
            return Ok(());
        }
        // The destination does not exist yet, but its source directory does.
        let is_planned = |path: &Path| {
            planned.contains(path)
                || path
                    .parent()
                    .zip(path.file_name())
                    .is_some_and(|(dir, name)| {
                        dir.canonicalize()
                            .is_ok_and(|base| planned.contains(&base.join(name)))
                    })
        };
        if let Some(target) = self.siblings.iter().find(|p| is_planned(p)) {
            bail!(
                "Ambiguous import: {} would shadow the original dependency. Use an explicit TypeScript extension or separate the source trees",
                target.display()
            );
        }
        if !self.aliases.is_empty() {
            let dir = file.parent().context("missing migration parent")?;
            let paths = tangi_core::resolve::TsconfigPaths::from_project_dir(dir);
            for alias in &self.aliases {
                if let Ok(Some(target)) =
                    tangi_core::resolve::classify_source(dir, alias, &paths, |p| {
                        p.is_file() || is_planned(p)
                    })
                    && is_planned(&target)
                {
                    bail!(
                        "Ambiguous import: {alias} would resolve to {}",
                        target.display()
                    );
                }
            }
        }
        Ok(())
    }
}

fn dependencies(path: &Path, files: &BTreeSet<PathBuf>) -> Result<(Vec<PathBuf>, ImportProbes)> {
    let output = Command::new("node")
        .args(["-e", include_str!("migrate.cjs")])
        .arg(path)
        .arg("--dependencies")
        .output()
        .context("dependency analysis requires Node.js and consumer-installed TypeScript")?;
    if !output.status.success() {
        bail!("{}", String::from_utf8_lossy(&output.stderr).trim());
    }
    let (dependencies, siblings, aliases): (Vec<PathBuf>, Vec<PathBuf>, Vec<String>) =
        serde_json::from_slice(&output.stdout)?;
    let mut resolved = BTreeSet::new();
    for dependency in dependencies {
        if let Ok(target) = dependency.canonicalize()
            && files.contains(&target)
        {
            resolved.insert(target);
        }
    }
    Ok((
        resolved.into_iter().collect(),
        ImportProbes { siblings, aliases },
    ))
}

fn visit(
    path: &Path,
    graph: &BTreeMap<PathBuf, Vec<PathBuf>>,
    active: &mut Vec<PathBuf>,
    done: &mut BTreeSet<PathBuf>,
    order: &mut Vec<PathBuf>,
    cycles: &mut BTreeSet<Vec<PathBuf>>,
) {
    if let Some(start) = active.iter().position(|item| item == path) {
        let mut cycle = active[start..].to_vec();
        cycle.push(path.to_path_buf());
        cycles.insert(cycle);
        return;
    }
    if done.contains(path) {
        return;
    }
    active.push(path.to_path_buf());
    for dependency in &graph[path] {
        visit(dependency, graph, active, done, order, cycles);
    }
    active.pop();
    done.insert(path.to_path_buf());
    order.push(path.to_path_buf());
}

fn approved(input: &mut impl BufRead, output: &mut impl Write, path: &Path) -> Result<bool> {
    write!(
        output,
        "Create {}? [y/N] ",
        path.with_extension("tg").display()
    )?;
    output.flush()?;
    let mut answer = String::new();
    input.read_line(&mut answer)?;
    Ok(matches!(
        answer.trim().to_ascii_lowercase().as_str(),
        "y" | "yes"
    ))
}

struct Plan {
    order: Vec<PathBuf>,
    cycles: BTreeSet<Vec<PathBuf>>,
    failures: BTreeMap<PathBuf, String>,
    unpinned: BTreeMap<PathBuf, ImportProbes>,
}

fn plan(path: &Path) -> Result<Plan> {
    let directory = path.is_dir();
    if path.symlink_metadata()?.file_type().is_symlink() {
        bail!("migration does not follow symlinks");
    }
    let mut files = Vec::new();
    if directory {
        discover(path, &mut files)?;
    } else {
        files.push(path.to_path_buf());
    }
    let files: BTreeSet<_> = files
        .into_iter()
        .map(|file| file.canonicalize())
        .collect::<std::io::Result<_>>()?;
    let mut graph = BTreeMap::new();
    let mut failures = BTreeMap::new();
    let mut unpinned = BTreeMap::new();
    for file in &files {
        match dependencies(file, &files) {
            Ok((deps, imports)) => {
                graph.insert(file.clone(), deps);
                if !imports.siblings.is_empty() || !imports.aliases.is_empty() {
                    unpinned.insert(file.clone(), imports);
                }
            }
            Err(error) => {
                failures.insert(file.clone(), error.to_string());
                graph.insert(file.clone(), Vec::new());
            }
        }
    }
    let mut order = Vec::new();
    let mut cycles = BTreeSet::new();
    let mut done = BTreeSet::new();
    for file in &files {
        visit(
            file,
            &graph,
            &mut Vec::new(),
            &mut done,
            &mut order,
            &mut cycles,
        );
    }
    Ok(Plan {
        order,
        cycles,
        failures,
        unpinned,
    })
}

fn report_order(
    output: &mut impl Write,
    order: &[PathBuf],
    cycles: &BTreeSet<Vec<PathBuf>>,
) -> Result<()> {
    writeln!(
        output,
        "Dependency order (dependencies first; cycles require manual migration):"
    )?;
    for file in order {
        writeln!(output, "  {}", file.display())?;
    }
    for cycle in cycles {
        let paths = cycle
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>();
        writeln!(output, "Cycle: {}", paths.join(" -> "))?;
    }
    Ok(())
}

fn validate_proposal(
    file: &Path,
    failures: &BTreeMap<PathBuf, String>,
    unpinned: &BTreeMap<PathBuf, ImportProbes>,
    planned: &BTreeSet<PathBuf>,
) -> Result<CompiledFile> {
    let destination = file.with_extension("tg");
    if destination.symlink_metadata().is_ok() {
        bail!("refusing to replace existing {}", destination.display());
    }
    if let Some(error) = failures.get(file) {
        bail!("{error}");
    }
    if let Some(probes) = unpinned.get(file) {
        probes.check(file, planned)?;
    }
    let proposal = candidate(file)?;
    compare(file, &proposal)?;
    Ok(proposal)
}

pub(crate) fn report_json(path: &Path, output: &mut impl Write) -> Result<()> {
    let Plan {
        order,
        cycles,
        failures,
        unpinned,
    } = plan(path)?;
    let mut files = Vec::new();
    let mut planned = BTreeSet::new();
    let mut ready = 0;
    for file in &order {
        let destination = file.with_extension("tg");
        let result = validate_proposal(file, &failures, &unpinned, &planned);
        let diagnostics = match result {
            Ok(_) => {
                ready += 1;
                planned.insert(destination);
                Vec::new()
            }
            Err(error) => vec![match error.downcast_ref::<MigrationDiagnostic>() {
                Some(diagnostic) => diagnostic.0.clone(),
                None => serde_json::json!({
                    "code": "migration/validation", "file": file,
                    "message": format!("{error:#}"),
                    "help": "Resolve the reported validation failure and rerun analysis."
                }),
            }],
        };
        files.push(serde_json::json!({
            "file": file, "ready": diagnostics.is_empty(), "diagnostics": diagnostics
        }));
    }
    serde_json::to_writer_pretty(
        &mut *output,
        &serde_json::json!({
            "schemaVersion": 1, "order": order, "cycles": cycles, "files": files,
            "ready": ready, "total": order.len()
        }),
    )?;
    writeln!(output)?;
    if ready != order.len() || !cycles.is_empty() {
        bail!("migration requires manual work; see JSON diagnostics and dependency cycles");
    }
    Ok(())
}

fn run_with_io(
    path: &Path,
    dry_run: bool,
    analyze: bool,
    interactive: bool,
    input: &mut impl BufRead,
    output: &mut impl Write,
) -> Result<()> {
    let directory = path.is_dir();
    let Plan {
        order,
        cycles,
        failures,
        unpinned,
    } = plan(path)?;
    if directory || analyze {
        report_order(output, &order, &cycles)?;
    }
    let mut ready = 0;
    let mut planned = BTreeSet::new();
    for file in &order {
        let destination = file.with_extension("tg");
        let proposal = validate_proposal(file, &failures, &unpinned, &planned);
        let proposal = match proposal {
            Ok(proposal) => proposal,
            Err(error) => {
                if !directory && !analyze {
                    return Err(error);
                }
                writeln!(
                    output,
                    "{}: NOT READY (compatibility not established): {error:#}. Resolve the reported construct/range and rerun.",
                    file.display()
                )?;
                continue;
            }
        };
        ready += 1;
        if dry_run || analyze {
            planned.insert(destination.clone());
        }
        if directory || analyze {
            writeln!(
                output,
                "{}: READY — converter, Tangi check and declaration compatibility passed",
                file.display()
            )?;
        }
        if dry_run {
            if directory {
                writeln!(output, "--- {} ---", destination.display())?;
            }
            write!(output, "{}", proposal.source)?;
        } else if !analyze && (!interactive || approved(input, output, file)?) {
            publish(&destination, proposal.source.as_bytes())?;
            writeln!(
                output,
                "Created {} (original TypeScript retained)",
                destination.display()
            )?;
        }
    }
    if directory || analyze {
        writeln!(
            output,
            "Readiness: {ready}/{} files validated; {} dependency cycles",
            order.len(),
            cycles.len()
        )?;
    }
    if ready != order.len() || !cycles.is_empty() {
        bail!("migration requires manual work; see per-file diagnostics and dependency cycles");
    }
    Ok(())
}

fn publish(destination: &Path, source: &[u8]) -> Result<()> {
    let parent = destination
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut file = tempfile::NamedTempFile::new_in(parent)
        .with_context(|| format!("cannot prepare {}", destination.display()))?;
    file.write_all(source)
        .with_context(|| format!("cannot write candidate for {}", destination.display()))?;
    file.persist_noclobber(destination)
        .with_context(|| format!("refusing to replace {}", destination.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_preview_and_approval_require_consent() {
        let (dir, path) = fixture("project", "export const value: number = 1;");
        for (dry, analyze, answer) in [
            (true, false, "yes\n"),
            (false, true, "yes\n"),
            (false, false, ""),
            (false, false, "no\n"),
        ] {
            run_with_io(
                dir.path(),
                dry,
                analyze,
                true,
                &mut answer.as_bytes(),
                &mut Vec::new(),
            )
            .unwrap();
            assert!(!path.with_extension("tg").exists());
        }
        run_with_io(
            dir.path(),
            false,
            false,
            true,
            &mut "yes\n".as_bytes(),
            &mut Vec::new(),
        )
        .unwrap();
        assert!(path.with_extension("tg").exists());
    }

    #[test]
    fn discovery_skips_dependencies_generated_and_symlinks() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["node_modules", "dist", "generated", ".cache"] {
            std::fs::create_dir(dir.path().join(name)).unwrap();
            std::fs::write(dir.path().join(name).join("hidden.ts"), "").unwrap();
        }
        for name in ["b.ts", "a.ts", "types.d.ts", "skip.generated.ts"] {
            std::fs::write(dir.path().join(name), "").unwrap();
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.path().join("a.ts"), dir.path().join("link.ts")).unwrap();
        let mut files = Vec::new();
        discover(dir.path(), &mut files).unwrap();
        assert_eq!(
            files,
            vec![dir.path().join("a.ts"), dir.path().join("b.ts")]
        );
    }

    #[test]
    fn project_reports_cycles_ranges_and_incompatible_files() {
        let (dir, path) = fixture(
            "cycle",
            "import { other } from './other';\nexport const value = other;",
        );
        std::fs::write(
            dir.path().join("other.ts"),
            "import { value } from './input';\nexport const other = value;",
        )
        .unwrap();
        // Named imports are supported. Exercise source ranges independently
        // of the cycle, with an import that requires manual migration.
        std::fs::write(dir.path().join("side-effect.ts"), "import 'registration';").unwrap();
        let mut output = Vec::new();
        assert!(
            run_with_io(
                dir.path(),
                false,
                true,
                false,
                &mut "".as_bytes(),
                &mut output
            )
            .is_err()
        );
        let output = String::from_utf8(output).unwrap();
        assert!(output.contains("Cycle:"));
        assert!(output.contains("side-effect.ts:1:1"), "{output}");
        assert!(output.contains("side-effect.ts: NOT READY"), "{output}");
        assert!(!path.with_extension("tg").exists());
    }

    #[test]
    fn dependencies_are_ordered_before_dependents() {
        let a = PathBuf::from("a.ts");
        let b = PathBuf::from("b.ts");
        let graph = BTreeMap::from([(a.clone(), vec![b.clone()]), (b.clone(), vec![])]);
        let mut order = Vec::new();
        visit(
            &a,
            &graph,
            &mut Vec::new(),
            &mut BTreeSet::new(),
            &mut order,
            &mut BTreeSet::new(),
        );
        assert_eq!(order, vec![b, a]);
    }

    #[test]
    fn publication_keeps_existing_destination_and_cleans_temporary_files() {
        let dir = tempfile::tempdir().unwrap();
        let destination = dir.path().join("candidate.tg");
        publish(&destination, b"complete candidate").unwrap();
        assert_eq!(std::fs::read(&destination).unwrap(), b"complete candidate");
        assert!(publish(&destination, b"replacement").is_err());
        assert_eq!(std::fs::read(&destination).unwrap(), b"complete candidate");
        let entries: Vec<_> = std::fs::read_dir(dir.path()).unwrap().collect();
        assert_eq!(entries.len(), 1);
    }

    fn fixture(name: &str, text: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::Builder::new()
            .prefix(name)
            .tempdir_in(env!("CARGO_MANIFEST_DIR"))
            .unwrap();
        let path = dir.path().join("input.ts");
        std::fs::write(&path, text).unwrap();
        (dir, path)
    }

    #[test]
    fn converts_and_checks_functions_without_creating_a_sibling() {
        let text = "export interface User { name: string; }\n\
            export function greet(user: User, formal: boolean): string {\n\
              const prefix = \"Hello \";\n\
              if (formal) { return prefix + user.name; } else { return user.name; }\n\
            }\n\
            export const numbers: number[] = [1, 2, 3];";
        let (dir, path) = fixture("supported", text);
        let proposal = candidate(&path).unwrap();
        assert!(proposal.code.contains("greet"));
        assert!(!path.with_extension("tg").exists());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        drop(dir);
    }

    #[test]
    fn converts_async_objects_and_discriminated_union_types() {
        let text = "export type State = { kind: 'ready'; value: string } | { kind: 'waiting' };\n\
            export interface Item { name: string; }\n\
            export const item: Item = { name: 'sample' };\n\
            export async function echo(value: string): Promise<string> { return value; }\n\
            export function absent(): string | undefined { return undefined; }";
        let (dir, path) = fixture("shapes", text);
        let proposal = candidate(&path).unwrap();
        assert!(proposal.code.contains("echo"));
        assert!(!path.with_extension("tg").exists());
        drop(dir);
    }

    #[test]
    fn refuses_distinct_absence_and_object_identity_with_source_ranges() {
        for (name, text) in [
            ("absence", "export type Maybe = string | null | undefined;"),
            (
                "identity",
                "export function same(a: number[], b: number[]): boolean { return a === b; }",
            ),
            (
                "mutation",
                "export function increment(n: number): number { n++; return n; }",
            ),
        ] {
            let (dir, path) = fixture(name, text);
            let error = match candidate(&path) {
                Ok(_) => panic!("lossy migration accepted"),
                Err(error) => error.to_string(),
            };
            assert!(error.contains("input.ts:1:"), "{error}");
            assert!(!path.with_extension("tg").exists());
            drop(dir);
        }
    }

    #[test]
    fn refuses_existing_sibling_without_touching_inputs() {
        let dir = tempfile::tempdir().unwrap();
        let ts = dir.path().join("input.ts");
        let tg = dir.path().join("input.tg");
        std::fs::write(&ts, "export const value = 1;").unwrap();
        std::fs::write(&tg, "keep me").unwrap();
        assert!(
            run(&ts, false, false, false)
                .unwrap_err()
                .to_string()
                .contains("refusing to replace")
        );
        assert_eq!(std::fs::read_to_string(&tg).unwrap(), "keep me");
        assert_eq!(
            std::fs::read_to_string(&ts).unwrap(),
            "export const value = 1;"
        );
    }
}
