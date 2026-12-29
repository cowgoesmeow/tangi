use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use tangi_core::build::PackageCompiler;
use tangi_core::build::package_compiler::is_test_module;
use tangi_core::diagnostic::Severity;
use tangi_core::parser::ast::{ConstBinding, ItemKind};

#[derive(clap::Args)]
pub(super) struct Options {
    /// Changed package inputs (default: the whole package)
    #[arg(value_name = "FILE")]
    files: Vec<PathBuf>,
    /// Return a deterministic, schema-versioned report
    #[arg(long)]
    json: bool,
}

#[derive(Default)]
struct Node {
    dependencies: BTreeSet<PathBuf>,
    exports: Vec<Value>,
    tests: Vec<String>,
    unused: Vec<Value>,
}

fn name(root: &Path, path: &Path) -> Result<String> {
    Ok(path
        .strip_prefix(root)
        .unwrap_or(path)
        .to_str()
        .context("impact paths must be UTF-8")?
        .replace(std::path::MAIN_SEPARATOR, "/"))
}

struct Package {
    graph: BTreeMap<PathBuf, Node>,
    known: BTreeSet<PathBuf>,
    build_inputs: BTreeSet<PathBuf>,
}

fn declarations(node: &mut Node, module: &tangi_core::analyse::AnalysedModule, file: &str) {
    for item in &module.program.items {
        let declaration = match &item.kind {
            ItemKind::TraitDecl(t) => Some((&t.name, "trait", t.exported)),
            ItemKind::DefaultExport(d) => {
                node.exports.push(json!({"file": file, "name": "default", "kind": "default", "span": d.name_span}));
                None
            }
            ItemKind::ReExport(r) => {
                for spec in &r.specifiers {
                    node.exports.push(json!({"file": file, "name": spec.alias.as_ref().unwrap_or(&spec.name), "kind": "re-export", "span": spec.span}));
                }
                None
            }
            ItemKind::Function(f) => Some((&f.name, "function", f.exported)),
            ItemKind::TypeDecl(t) => Some((&t.name, "type", t.exported)),
            ItemKind::Const(c) => match &c.binding {
                ConstBinding::Name(n) => Some((n, "value", c.exported)),
                _ => None,
            },
            ItemKind::TestBlock(t) => {
                node.tests.push(t.name.clone());
                None
            }
            _ => None,
        };
        if let Some((symbol, kind, exported)) = declaration {
            let record = json!({"file": file, "name": symbol, "kind": kind, "span": item.span});
            if exported {
                node.exports.push(record);
            } else if module
                .diagnostics
                .iter()
                .any(|d| d.code.as_deref() == Some("W001") && d.span == item.span)
            {
                node.unused.push(record);
            }
        }
    }
    node.tests.sort();
}

fn affected_by(graph: &BTreeMap<PathBuf, Node>, selected: &BTreeSet<PathBuf>) -> BTreeSet<PathBuf> {
    let mut affected = selected.clone();
    let mut importers = BTreeMap::<&Path, Vec<&PathBuf>>::new();
    for (file, node) in graph {
        for input in &node.dependencies {
            importers.entry(input).or_default().push(file);
        }
    }
    let mut pending: Vec<_> = selected.iter().collect();
    while let Some(file) = pending.pop() {
        if let Some(users) = importers.get(file.as_path()) {
            for &user in users {
                if affected.insert(user.clone()) {
                    pending.push(user);
                }
            }
        }
    }
    affected
}

fn analyse_module(compiler: &PackageCompiler, root: &Path, file: &Path) -> Result<Node> {
    if !file.extension().is_some_and(|ext| ext == "tg") {
        return Ok(Node {
            dependencies: crate::emit::peer_dependencies(file)?,
            ..Node::default()
        });
    }
    let source = crate::read_fl_file(file)?;
    let pass = compiler
        .analyse_path(file, &source)
        .map_err(|diagnostics| {
            anyhow::anyhow!(
                "incomplete impact graph: {}",
                tangi_core::diagnostic::render_diagnostics(
                    &file.to_string_lossy(),
                    &source,
                    &diagnostics
                )
            )
        })?;
    ensure!(
        !pass
            .analysed
            .diagnostics
            .iter()
            .any(|d| d.severity == Severity::Error),
        "incomplete impact graph: {}",
        tangi_core::diagnostic::render_diagnostics(
            &file.to_string_lossy(),
            &source,
            &pass.analysed.diagnostics
        )
    );
    let mut node = Node::default();
    declarations(&mut node, &pass.analysed, &name(root, file)?);
    for item in &pass.analysed.program.items {
        let source = match &item.kind {
            ItemKind::Import(i) => &i.source,
            ItemKind::ReExport(r) => &r.source,
            _ => continue,
        };
        if source.ends_with(".cjs")
            || source.ends_with(".mjs")
            || source.ends_with(".js")
            || ((source.starts_with("./") || source.starts_with("../"))
                && file.parent().is_some_and(|parent| {
                    [".cjs", "/index.cjs"]
                        .iter()
                        .any(|suffix| parent.join(format!("{source}{suffix}")).is_file())
                }))
        {
            crate::emit::deployment_target(file, source, &mut node.dependencies)?;
        }
    }
    node.dependencies.extend(pass.dep_paths);
    Ok(node)
}

fn analyse(project: &crate::project::Project) -> Result<Package> {
    let root = &project.root;
    let files = crate::test_runner::discover(project)?;
    let mut pending = BTreeSet::new();
    let mut build_inputs = BTreeSet::new();
    for file in files {
        let file = file.canonicalize()?;
        ensure!(
            file.starts_with(root),
            "source outside package: {}",
            file.display()
        );
        if !is_test_module(&file) && file.starts_with(&project.source) {
            build_inputs.insert(file.clone());
        }
        pending.insert(file);
    }
    let compiler = PackageCompiler::new(root.clone());
    compiler
        .config()
        .map_err(|error| anyhow::anyhow!("{error}"))?;
    let mut graph = BTreeMap::<PathBuf, Node>::new();
    let mut known = BTreeSet::new();
    while let Some(file) = pending.pop_first() {
        if graph.contains_key(&file) {
            continue;
        }
        known.insert(file.clone());
        if tangi_core::environment::is_config_file(&file) {
            continue;
        }
        let mut node = analyse_module(&compiler, root, &file)?;
        for dependency in std::mem::take(&mut node.dependencies) {
            // Resolution probes are inputs too, including paths not present yet.
            let dependency = if dependency.exists() {
                dependency.canonicalize()?
            } else {
                dependency
            };
            ensure!(
                dependency.is_absolute(),
                "incomplete impact graph: relative dependency {}",
                dependency.display()
            );
            let peer = matches!(
                dependency.extension().and_then(|s| s.to_str()),
                Some("js" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts")
            ) && dependency.starts_with(root)
                && !dependency
                    .components()
                    .any(|c| c.as_os_str() == "node_modules")
                && !dependency
                    .file_stem()
                    .is_some_and(|s| s.to_string_lossy().ends_with(".d"));
            if (peer || dependency.extension().is_some_and(|ext| ext == "tg"))
                && dependency.is_file()
            {
                ensure!(
                    dependency.starts_with(root),
                    "incomplete impact graph: linked source outside package: {}",
                    dependency.display()
                );
                if !graph.contains_key(&dependency) {
                    pending.insert(dependency.clone());
                }
            }
            known.insert(dependency.clone());
            node.dependencies.insert(dependency);
        }
        graph.insert(file, node);
    }
    Ok(Package {
        graph,
        known,
        build_inputs,
    })
}

impl Options {
    pub(super) fn run(self) -> Result<()> {
        let project = crate::project::Project::load()?;
        let root = &project.root;
        let Package {
            graph,
            mut known,
            build_inputs,
        } = analyse(&project)?;
        // Configuration and manifest edits affect every checked module.
        let mut package_inputs = BTreeSet::new();
        for input in tangi_core::resolve::project_inputs(root) {
            let input = if input.exists() {
                input.canonicalize()?
            } else {
                input
            };
            known.insert(input.clone());
            package_inputs.insert(input);
        }
        let whole = self.files.is_empty();
        let mut selected = BTreeSet::new();
        for input in self.files {
            let input = input
                .canonicalize()
                .with_context(|| format!("unknown impact input: {}", input.display()))?;
            ensure!(
                input.starts_with(root),
                "impact input outside package: {}",
                input.display()
            );
            ensure!(
                input.is_file() && known.contains(&input),
                "unknown impact input: {}",
                input.display()
            );
            selected.insert(input);
        }
        let affected = if whole || !selected.is_disjoint(&package_inputs) {
            graph.keys().cloned().collect::<BTreeSet<_>>()
        } else {
            affected_by(&graph, &selected)
        };
        let mut dependencies = Vec::new();
        let mut exports = Vec::new();
        let mut tests = Vec::new();
        let mut unused = Vec::new();
        for (file, node) in &graph {
            dependencies.push(json!({"file": name(root, file)?, "inputs": node.dependencies.iter().map(|p| name(root, p)).collect::<Result<Vec<_>>>()?}));
            unused.extend(node.unused.iter().cloned());
            if affected.contains(file) {
                exports.extend(node.exports.iter().cloned());
                if !node.tests.is_empty() {
                    tests.push(json!({"file": name(root, file)?, "names": node.tests}));
                }
            }
        }
        let builds = affected
            .intersection(&build_inputs)
            .map(|p| name(root, p))
            .collect::<Result<Vec<_>>>()?;
        let mut commands = Vec::new();
        if !builds.is_empty() {
            commands.push(json!({"cwd": root, "argv": ["tangi", "build"], "reason": "Whole-package publication preserves unrelated package outputs; do not loop over selective builds."}));
        }
        for test in &tests {
            commands.push(json!({"cwd": root, "argv": ["tangi", "test", "--", test["file"]]}));
        }
        let report = json!({"schema": 1, "compiler": env!("CARGO_PKG_VERSION"), "package": root,
            "scope": if whole { "package" } else { "files" },
            "inputs": selected.iter().map(|p| name(root, p)).collect::<Result<Vec<_>>>()?,
            "dependencies": dependencies, "affectedBuildInputs": builds, "affectedTests": tests,
            "exportsAtRisk": exports, "unusedPrivateDeclarations": unused, "commands": commands,
            "limitations": ["Conservative file-level impact, not proof that an export changed or is unused.", "Unused private declarations are only compiler W001 findings, not whole-program dead-code analysis.", "Linked Tangi sources outside this package are rejected; runtime dynamic imports are not inferred.", "Commands are suggestions only; test hosts and configured harnesses must already be available."]});
        if self.json {
            println!("{report}");
        } else {
            println!("Impact (read-only; conservative file-level graph)");
            for (label, key) in [
                ("Dependencies", "dependencies"),
                ("Affected build inputs", "affectedBuildInputs"),
                ("Affected tests", "affectedTests"),
                ("Public exports at risk", "exportsAtRisk"),
                (
                    "Unused private declarations (compiler findings)",
                    "unusedPrivateDeclarations",
                ),
                (
                    "Safe commands (argv; run from package directory)",
                    "commands",
                ),
                ("Limitations", "limitations"),
            ] {
                println!("{label}: {}", serde_json::to_string_pretty(&report[key])?);
            }
        }
        Ok(())
    }
}
