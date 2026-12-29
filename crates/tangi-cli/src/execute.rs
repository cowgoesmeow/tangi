use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, ensure};

use crate::{compile_checked, emit, package_compiler, read_fl_file, source_project};

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
pub(super) enum Host {
    Bun,
    Node,
}

fn source_path(path: &Path) -> Result<PathBuf> {
    ensure!(
        path.extension().is_some_and(|ext| ext == "tg"),
        "expected a .tg source file: {}",
        path.display()
    );
    ensure!(
        !tangi_core::build::package_compiler::is_test_module(path),
        "cannot execute or preview test-only module {}",
        path.display()
    );
    ensure!(
        !tangi_core::environment::is_config_file(path),
        "environment configuration is not an executable module"
    );
    // The buffer need not exist yet, but its directory establishes real package resolution.
    let absolute = tangi_core::environment::absolute(path);
    let parent = absolute
        .parent()
        .context("missing source directory")?
        .canonicalize()
        .with_context(|| format!("source directory does not exist: {}", path.display()))?;
    Ok(parent.join(absolute.file_name().context("missing source filename")?))
}

pub(super) fn preview(path: &Path) -> Result<()> {
    let path = source_path(path)?;
    let mut source = String::new();
    std::io::stdin()
        .read_to_string(&mut source)
        .context("failed to read source from stdin")?;
    let compiler = package_compiler(source_project(&path));
    let output = compile_checked(&compiler, &path, source)?;
    std::io::stdout().lock().write_all(output.code.as_bytes())?;
    Ok(())
}

fn prepare_maps(
    artifacts: &mut BTreeMap<PathBuf, String>,
    originals: &BTreeMap<PathBuf, PathBuf>,
    host: Host,
    directory: &Path,
    root: &Path,
) -> Result<PathBuf> {
    // Native source-map consumers resolve URLs reliably, even after graph relocation.
    for (generated, original) in originals {
        let map_path = generated.with_extension("js.map");
        if let Some(body) = artifacts.get_mut(&map_path) {
            let mut map: serde_json::Value = serde_json::from_str(body)?;
            if map["sources"]
                .as_array()
                .is_some_and(|sources| sources.len() == 1)
            {
                map["sources"] = serde_json::json!([url::Url::from_file_path(original)
                    .map_err(|()| anyhow::anyhow!("invalid source path {}", original.display()))?
                    .as_str()]);
                map.as_object_mut()
                    .context("invalid source map")?
                    .remove("sourceRoot");
                *body = serde_json::to_string(&map)?;
            }
        }
    }
    // Bun does not consistently consume external JS maps. Observe failures without
    // swallowing them or changing import.meta.main and process.argv for the entry.
    let monitor = directory.join(".tangi-stack.mjs");
    if matches!(host, Host::Bun) {
        let mapper = crate::test_runner::stack::mapper(
            artifacts,
            originals,
            Path::new(".tangi-stack.mjs"),
            root,
        )?;
        std::fs::write(
            &monitor,
            format!(
                r#"{mapper}
process.on('uncaughtExceptionMonitor', error => {{
  for (const location of tangiFrames(error)) console.error('    at ' + location);
}});
"#
            ),
        )?;
    }
    Ok(monitor)
}

fn exit_code(status: std::process::ExitStatus) -> i32 {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        status
            .code()
            .unwrap_or_else(|| 128 + status.signal().unwrap_or(1))
    }
    #[cfg(not(unix))]
    status.code().unwrap_or(1)
}

pub(super) fn run(path: &Path, host: Host, args: &[OsString]) -> Result<()> {
    let path = source_path(path)?
        .canonicalize()
        .with_context(|| format!("failed to read {}", path.display()))?;
    let package = source_project(&path);
    // Include all declared workspace members in the graph, not just the invoking package.
    let root = crate::scaffold::enclosing_workspace(&package)?
        .unwrap_or(&package)
        .to_path_buf();
    let compiler = package_compiler(package);
    let environment = emit::module_target(&compiler, &path, None, None)?;
    if let Some(environment) = environment {
        use tangi_core::environment::Runtime;
        ensure!(
            matches!(
                environment.runtime,
                Runtime::Es | Runtime::Bun | Runtime::Node
            ),
            "{} cannot run on Bun or Node",
            environment.runtime.as_str()
        );
        ensure!(
            environment.runtime != Runtime::Bun || matches!(host, Host::Bun),
            "Bun environment requires --host bun"
        );
        ensure!(
            environment.runtime != Runtime::Node || matches!(host, Host::Node),
            "Node environment requires --host node"
        );
    }
    let selected = environment.cloned();
    let compiler = match &selected {
        Some(environment) => compiler.with_emit_target(environment.name.clone()),
        None => compiler,
    };
    let input = compile_checked(&compiler, &path, read_fl_file(&path)?)?;
    let temp = tempfile::Builder::new()
        .prefix(".tangi-run-")
        .tempdir_in(&root)
        .context("failed to create temporary runtime graph")?;
    let (mut artifacts, originals) =
        emit::test_artifacts(&root, input, selected.as_ref(), false, temp.path(), false)?;
    let relative = path
        .strip_prefix(&root)
        .context("entrypoint is outside its workspace")?;
    let entry = relative.with_extension("js");
    let monitor = prepare_maps(&mut artifacts, &originals, host, temp.path(), &root)?;
    artifacts.insert(
        PathBuf::from("package.json"),
        "{\"type\":\"module\"}".into(),
    );
    for (relative, body) in artifacts {
        ensure!(
            !relative.is_absolute()
                && !relative
                    .components()
                    .any(|part| matches!(part, std::path::Component::ParentDir)),
            "invalid runtime output path"
        );
        let target = temp.path().join(relative);
        std::fs::create_dir_all(target.parent().context("missing output directory")?)?;
        std::fs::write(target, body)?;
    }
    let executable = match host {
        Host::Bun => "bun",
        Host::Node => "node",
    };
    let mut command = Command::new(executable);
    if matches!(host, Host::Node) {
        command.arg("--enable-source-maps");
    } else {
        command.arg("--no-install").arg("--preload").arg(monitor);
    }
    if let Some(environment) = &selected {
        for condition in environment.effective_conditions() {
            command.arg(format!("--conditions={condition}"));
        }
    }
    // Preserve package-local resolution in monorepos as well as root dependencies.
    for generated in originals.keys() {
        for directory in generated.parent().into_iter().flat_map(Path::ancestors) {
            let modules = root.join(directory).join("node_modules");
            let target = temp.path().join(directory).join("node_modules");
            if modules.is_dir() && !target.exists() {
                std::fs::create_dir_all(target.parent().context("missing package directory")?)?;
                crate::test_runner::link_packages(&modules, &target, executable)?;
            }
        }
    }
    let status = command.arg(temp.path().join(entry)).args(args).status()
        .with_context(|| format!("failed to start {executable}; install it and make it available on PATH (tangi run never installs runtimes)"))?;
    drop(temp);
    if !status.success() {
        std::process::exit(exit_code(status));
    }
    Ok(())
}
