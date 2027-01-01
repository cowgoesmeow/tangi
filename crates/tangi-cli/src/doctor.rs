use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, ensure};
use serde_json::Value;

/// Check the actual archive, not workspace resolution or the producer's tsconfig.
pub(super) fn package() -> Result<()> {
    let project = crate::project::Project::load()?;
    project
        .manifest
        .context("doctor --package needs a package.json")?;
    let temp = tempfile::Builder::new()
        .prefix("tangi-package-")
        .tempdir()?;
    let consumer = temp.path().canonicalize()?;
    for parent in consumer.ancestors().skip(1) {
        ensure!(
            parent != project.root && !parent.join("node_modules").try_exists()?,
            "set the temporary directory outside the project and any node_modules search path"
        );
    }
    let archive = temp.path().join("library.tgz");
    let status = Command::new("bun")
        .current_dir(&project.root)
        .args(["pm", "pack", "--ignore-scripts", "--quiet", "--filename"])
        .arg(&archive)
        .status()
        .context("doctor --package requires Bun to pack the library")?;
    ensure!(status.success(), "bun pm pack failed");
    let status = Command::new("tar")
        .current_dir(temp.path())
        .args(["-xzf", "library.tgz"])
        .status()
        .context("doctor --package requires tar to unpack the library")?;
    ensure!(status.success(), "cannot extract the packed library");

    // Resolve from a real module outside the workspace. Node's second resolve
    // argument lets us follow ESM imports without evaluating package code.
    std::fs::write(
        temp.path().join("verify.mjs"),
        include_str!("doctor/package.mjs"),
    )?;
    let status = Command::new("node")
        .current_dir(temp.path())
        .args([
            "--no-global-search-paths",
            "--experimental-import-meta-resolve",
            "verify.mjs",
        ])
        .arg(project.root)
        .arg(project.output)
        .status()
        .context("doctor --package requires Node.js")?;
    ensure!(status.success(), "packed package verification failed");
    Ok(())
}

pub(super) fn run() -> Result<()> {
    println!("Tangi {}", env!("CARGO_PKG_VERSION"));
    if crate::workspace::doctor()? {
        return Ok(());
    }
    let project = crate::project::Project::load().context(
        "cannot load project settings; fix the reported package.json or tsconfig before retrying `tangi doctor`",
    )?;
    println!("Project root: {}", project.root.display());
    println!("Source root: {}", project.source.display());
    println!("Output root: {}", project.output.display());
    crate::helpers::doctor(&project)?;
    println!(
        "Emit: {}",
        match project.emit {
            crate::Emit::Js => "js",
            crate::Emit::Ts => "ts",
            crate::Emit::Dts => "dts",
        }
    );
    if let Some(config) = &project.tsconfig {
        println!("TypeScript config: {}", config.display());
        if let Some(config) = &project.config {
            let options = &config["compilerOptions"];
            if let Some(out) = options["outDir"].as_str() {
                println!(
                    "Warning: tsconfig compilerOptions.outDir ({out}) does not control Tangi output; set package.json tangi.outDir or pass --out-dir to build/watch."
                );
            }
            if project.tsconfig.as_deref().and_then(Path::parent) == Some(&project.root)
                && let Some(source) = project
                    .manifest
                    .as_ref()
                    .and_then(|p| p["tangi"]["source"].as_str())
                && let Some(root) = options["rootDir"].as_str()
                && project.root.join(source) != project.root.join(root)
            {
                println!(
                    "Warning: conflicting source settings: tangi.source ({source}) overrides tsconfig rootDir ({root}); remove the unused setting or align the roots."
                );
            }
        }
    } else {
        println!("TypeScript config: none (optional)");
    }

    let workspace = crate::scaffold::enclosing_workspace(&project.root).context(
        "workspace membership failed; fix the nearest workspace's package.json workspaces entries",
    )?;
    match (
        workspace,
        project.manifest.as_ref().and_then(|p| p.get("workspaces")),
    ) {
        (Some(root), _) => println!("Workspace: {} (member)", root.display()),
        (None, Some(workspaces)) => {
            println!("Workspace: {} (root)", project.root.display());
            for pattern in crate::scaffold::workspace_patterns(workspaces)? {
                pattern.context("invalid workspace pattern; fix package.json workspaces")?;
            }
        }
        (None, None) => println!("Workspace: none (standalone project)"),
    }

    if let Some(manifest) = &project.manifest {
        if manifest["tangi"].is_string() {
            println!(
                "Note: legacy package.json tangi string is a package entry, not project settings; use a tangi object to configure source, outDir and emit."
            );
        }
        integrations(&project.root, manifest);
    } else {
        println!("Package manifest: none (optional)");
    }
    println!("Checking source and import resolution (no cache or output writes)...");
    crate::cmd_check(&project, None, false).context(
        "source or import resolution failed; check the diagnostics and package exports. For missing links, run bun install at the workspace root",
    )?;
    println!("Doctor: source and import resolution OK");
    Ok(())
}

fn integrations(root: &Path, manifest: &Value) {
    let declared = |name: &str| {
        [
            "dependencies",
            "devDependencies",
            "peerDependencies",
            "optionalDependencies",
        ]
        .iter()
        .any(|section| manifest[section].get(name).is_some())
    };
    for (dependency, adapter) in [
        ("vite", "vite"),
        ("tsdown", "rolldown"),
        ("bunup", "bun"),
        ("esbuild", "esbuild"),
    ] {
        if declared(dependency)
            && !declared(&format!("@tangilang/{adapter}-plugin"))
            && !root.join(format!("tangi/{adapter}.ts")).is_file()
        {
            println!(
                "Warning: missing Tangi {dependency} integration; run `tangi add {dependency}` in {} (review with --dry-run first) before importing .tg files through {dependency}.",
                root.display()
            );
        }
    }
}

/// Probe a clean Neovim process. The live editor's LSP state is deliberately
/// reported as unknown rather than confused with this process's empty clients.
pub(super) fn editors() -> Result<()> {
    println!("CLI: compatible (version {})", env!("CARGO_PKG_VERSION"));
    let script = format!(
        "local ok, err = pcall(function() local c = (function()\n{}\nend)(); for _, line in ipairs(c.report('{}', true)) do print(line) end end); if not ok then print(err); vim.cmd('cquit 1') end",
        include_str!("../../../editors/neovim/lua/tangi/compat.lua"),
        env!("CARGO_PKG_VERSION")
    );
    let output = std::process::Command::new("nvim")
        .args(["--headless", "-u", "NONE", "-i", "NONE", "-n", "-c"])
        .arg(format!("lua {script}"))
        .args(["-c", "qa!"])
        .output();
    match output {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            println!("Neovim: absent (version unknown)");
            println!("Neovim plugin: unknown (version unknown)");
            println!("Loaded parser: unknown (version unknown)");
        }
        Err(error) => return Err(error).context("cannot inspect Neovim"),
        Ok(output) => {
            let version = std::process::Command::new("nvim")
                .arg("--version")
                .output()?;
            println!(
                "Neovim: {}",
                String::from_utf8_lossy(&version.stdout)
                    .lines()
                    .next()
                    .unwrap_or("unknown")
            );
            print!("{}", String::from_utf8_lossy(&output.stdout));
            print!("{}", String::from_utf8_lossy(&output.stderr));
            anyhow::ensure!(output.status.success(), "Neovim editor probe failed");
        }
    }
    println!(
        "Running editor LSP: unknown (version unknown); use :checkhealth tangi in the running session"
    );
    println!(
        "Clean runtime probe only; config-managed plugins may not be visible. No configuration loaded or changed."
    );
    println!(
        "Update explicitly with :TangiUpdateParser, then restart Neovim and run :checkhealth tangi."
    );
    Ok(())
}
