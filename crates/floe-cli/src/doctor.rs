use std::path::Path;

use anyhow::{Context, Result};
use serde_json::Value;

pub(super) fn run() -> Result<()> {
    println!("Floe {}", env!("CARGO_PKG_VERSION"));
    let project = crate::project::Project::load().context(
        "cannot load project settings; fix the reported package.json or tsconfig before retrying `floe doctor`",
    )?;
    println!("Project root: {}", project.root.display());
    println!("Source root: {}", project.source.display());
    println!("Output root: {}", project.output.display());
    println!(
        "Emit: {}",
        match project.emit {
            crate::Emit::Js => "js",
            crate::Emit::Ts => "ts",
        }
    );
    if let Some(config) = &project.tsconfig {
        println!("TypeScript config: {}", config.display());
        if let Some(config) = &project.config {
            let options = &config["compilerOptions"];
            if let Some(out) = options["outDir"].as_str() {
                println!(
                    "Warning: tsconfig compilerOptions.outDir ({out}) does not control Floe output; set package.json floe.outDir or pass --out-dir to build/watch."
                );
            }
            if project.tsconfig.as_deref().and_then(Path::parent) == Some(&project.root)
                && let Some(source) = project
                    .manifest
                    .as_ref()
                    .and_then(|p| p["floe"]["source"].as_str())
                && let Some(root) = options["rootDir"].as_str()
                && project.root.join(source) != project.root.join(root)
            {
                println!(
                    "Warning: conflicting source settings: floe.source ({source}) overrides tsconfig rootDir ({root}); remove the unused setting or align the roots."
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
        if manifest["floe"].is_string() {
            println!(
                "Note: legacy package.json floe string is a package entry, not project settings; use a floe object to configure source, outDir and emit."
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
            && !declared(&format!("@floeorg/{adapter}-plugin"))
            && !root.join(format!("floe/{adapter}.ts")).is_file()
        {
            println!(
                "Warning: missing Floe {dependency} integration; run `floe add {dependency}` in {} (review with --dry-run first) before importing .fl files through {dependency}.",
                root.display()
            );
        }
    }
}
