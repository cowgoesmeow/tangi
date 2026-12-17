use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use floe_core::build::CompiledFile;
use floe_core::codegen::Codegen;
use floe_core::parser::Parser;
use floe_core::parser::ast::{ItemKind, Program};

use crate::project::Project;
use crate::{
    diagnostic, emit, ensure_fl_files_found, package_compiler, read_fl_file, report_diagnostics,
    source_project, source_relative_to_cwd, validate_config_file,
};

pub(super) fn run(
    project: &Project,
    mut inputs: Option<&mut crate::watch::Inputs>,
    filter: Option<&str>,
    jobs: usize,
) -> Result<()> {
    let files = ensure_fl_files_found(&project.source, project.implicit)?;
    if let Some(inputs) = inputs.as_deref_mut() {
        inputs.retain(&files);
    }
    let mut errors = 0;
    let mut tested = 0;
    let mut pending = Vec::new();
    let jobs = jobs.clamp(1, 64);
    for file in files {
        if inputs
            .as_deref()
            .is_some_and(|inputs| inputs.checked(&file))
        {
            continue;
        }
        let source = read_fl_file(&file)?;
        if floe_core::environment::is_config_file(&file) {
            validate_config_file(&file)?;
            continue;
        }
        let program = match Parser::new(&source).parse_program() {
            Ok(mut program) => {
                if let Some(filter) = filter {
                    program.items.retain(|item| match &item.kind {
                        ItemKind::TestBlock(test) => test.name.contains(filter),
                        _ => true,
                    });
                }
                if !program
                    .items
                    .iter()
                    .any(|item| matches!(item.kind, ItemKind::TestBlock(_)))
                {
                    if let Some(inputs) = inputs.as_deref_mut() {
                        inputs.remember(&file, [], None);
                    }
                    continue;
                }
                program
            }
            Err(errs) => {
                report_diagnostics(
                    &file.to_string_lossy(),
                    &source,
                    &diagnostic::from_parse_errors(&errs),
                );
                errors += 1;
                continue;
            }
        };
        let file = file.canonicalize()?;
        if let Some(inputs) = inputs.as_deref_mut() {
            inputs.observe(&floe_core::resolve::project_inputs(&source_project(&file)))?;
        }
        let Some(compiled) = compile(&file, source, program, inputs.as_deref_mut())? else {
            errors += 1;
            continue;
        };
        let dependencies = if inputs.is_some() {
            compiled.dependencies.iter().cloned().collect()
        } else {
            Vec::new()
        };
        let package_root;
        let root = if file.starts_with(&project.root) {
            &project.root
        } else {
            package_root = source_project(&file);
            &package_root
        };
        let artifacts = match emit::test_artifacts(root, compiled) {
            Ok(artifacts) => artifacts,
            Err(error) => {
                eprintln!("  error {}: {error}", file.display());
                errors += 1;
                continue;
            }
        };
        pending.push(Suite {
            root: root.to_owned(),
            file,
            dependencies,
            artifacts,
        });
        if pending.len() == jobs {
            flush(&mut pending, &mut inputs, &mut tested, &mut errors)?;
        }
    }
    flush(&mut pending, &mut inputs, &mut tested, &mut errors)?;
    if tested == 0 && errors == 0 {
        println!("no test blocks found");
        return Ok(());
    }
    println!();
    if errors > 0 {
        bail!("{tested} file(s) tested, {errors} with failures");
    }
    println!("{tested} file(s) tested, all passed");
    Ok(())
}

struct Suite {
    root: PathBuf,
    file: PathBuf,
    dependencies: Vec<PathBuf>,
    artifacts: BTreeMap<PathBuf, String>,
}

fn flush(
    pending: &mut Vec<Suite>,
    inputs: &mut Option<&mut crate::watch::Inputs>,
    tested: &mut usize,
    errors: &mut usize,
) -> Result<()> {
    // Both artifact graphs and buffered runtime output are bounded by jobs.
    // Join and print in discovery order, regardless of completion order.
    let results = std::thread::scope(|scope| -> Result<Vec<_>> {
        let mut handles = Vec::with_capacity(pending.len());
        for suite in pending.iter() {
            handles.push(
                std::thread::Builder::new()
                    .spawn_scoped(scope, move || {
                        execute(&suite.root, &suite.file, &suite.artifacts)
                    })
                    .context("failed to start test worker")?,
            );
        }
        handles
            .into_iter()
            .map(|handle| {
                handle
                    .join()
                    .map_err(|_| anyhow::anyhow!("test worker panicked"))?
            })
            .collect()
    })?;
    for (suite, output) in pending.drain(..).zip(results) {
        println!("testing {}...", suite.file.display());
        use std::io::Write;
        std::io::stdout().write_all(&output.stdout)?;
        std::io::stderr().write_all(&output.stderr)?;
        if !output.status.success() {
            *errors += 1;
        } else if let Some(inputs) = inputs.as_deref_mut() {
            inputs.remember(&suite.file, suite.dependencies, None);
        }
        *tested += 1;
    }
    Ok(())
}

fn compile(
    file: &Path,
    source: String,
    program: Program,
    inputs: Option<&mut crate::watch::Inputs>,
) -> Result<Option<CompiledFile>> {
    let compiler = package_compiler(source_project(file));
    let pass = compiler.analyse_parsed(file, &source, program, |_| None);
    // Failed analysis must still watch resolved peers: an external type error
    // can recover without any event inside the source package.
    if let Some(inputs) = inputs {
        inputs.observe(&pass.dep_paths)?;
    }
    let analysed = pass.analysed;
    let filename = file.to_string_lossy();
    if report_diagnostics(&filename, &source, &analysed.diagnostics) {
        return Ok(None);
    }
    let output = Codegen::with_imports(&analysed.resolved_imports)
        .with_test_mode()
        .generate_mapped(&analysed.program, file, &source);
    if report_diagnostics(&filename, &source, &output.diagnostics) {
        return Ok(None);
    }
    Ok(Some(CompiledFile {
        source_path: file.to_owned(),
        dependencies: pass.dep_paths,
        code: output.code,
        has_jsx: output.has_jsx,
        diagnostics: output.diagnostics,
        source,
    }))
}

fn execute(
    root: &Path,
    file: &Path,
    artifacts: &BTreeMap<PathBuf, String>,
) -> Result<std::process::Output> {
    let temp = tempfile::Builder::new()
        .prefix(".floe-tests-")
        .tempdir_in(root)?;
    let relative = source_relative_to_cwd(file, root)?;
    let entry = if artifacts.contains_key(&relative.with_extension("tsx")) {
        relative.with_extension("tsx")
    } else {
        relative.with_extension("ts")
    };
    let mut packages = BTreeSet::new();
    // Write every artifact before linking packages. No artifact can ever be
    // published through a package link into the original project's dependencies.
    for (path, code) in artifacts {
        ensure!(
            !path
                .components()
                .any(|part| part.as_os_str() == "node_modules"),
            "test graph cannot publish inside node_modules: {}",
            path.display()
        );
        let target = temp.path().join(&path);
        std::fs::create_dir_all(target.parent().context("missing output directory")?)?;
        std::fs::write(target, code)?;
        if let Some(parent) = path.parent() {
            packages.extend(
                parent
                    .ancestors()
                    .filter(|path| !path.as_os_str().is_empty())
                    .map(Path::to_owned),
            );
        }
    }
    for directory in packages {
        let modules = root.join(&directory).join("node_modules");
        if modules.is_dir() {
            link_packages(&modules, &temp.path().join(directory).join("node_modules"))?;
        }
    }
    // Root node_modules is already an ancestor of the temporary directory.
    std::process::Command::new("bun")
        .arg(temp.path().join(entry))
        .output()
        .context("failed to run TypeScript tests with Bun")
}

#[cfg(unix)]
fn link_packages(modules: &Path, link: &Path) -> Result<()> {
    std::os::unix::fs::symlink(modules, link)?;
    Ok(())
}

#[cfg(windows)]
fn link_packages(modules: &Path, link: &Path) -> Result<()> {
    // Directory junctions do not require Developer Mode or symlink privileges.
    let output = std::process::Command::new("bun")
        .args([
            "--eval",
            "const [target, path] = process.argv.slice(-2); require('node:fs').symlinkSync(target, path, 'junction');",
            "--",
        ])
        .arg(modules)
        .arg(link)
        .output()
        .context("failed to create test package junction")?;
    ensure!(
        output.status.success(),
        "failed to create test package junction: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}
