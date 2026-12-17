use std::path::Path;

use anyhow::{Context, Result};
use floe_core::environment::Config;

pub(super) fn warn_if_shadowed(path: &Path) {
    if let Some(message) = floe_core::environment::precedence_warning(path) {
        eprintln!("warning: {message}");
    }
}

pub fn run(path: Option<&Path>) -> Result<()> {
    let input = path.unwrap_or(Path::new("."));
    let path = input
        .canonicalize()
        .with_context(|| format!("cannot inspect environment for {}", input.display()))?;
    let directory = if path.is_dir() {
        path.as_path()
    } else {
        path.parent().context("missing source directory")?
    };
    let config = Config::load(directory).map_err(anyhow::Error::msg)?;
    println!("Path: {}", path.display());
    let Some(config) = config else {
        println!("Root: {}", floe_core::find_project_dir(directory).display());
        println!("Config: none");
        println!("Environment: unconfigured");
        println!("Runtime: unconfigured (legacy ambient behavior)");
        println!("Reason: unconfigured (no package environment config)");
        return Ok(());
    };
    warn_if_shadowed(&config.path);
    let selection = config.explain(&path).map_err(anyhow::Error::msg)?;
    println!("Root: {}", config.root.display());
    println!("Config: {}", config.path.display());
    println!("Reason: {}", selection.reason);
    for environment in selection.environments {
        println!("Environment: {}", environment.name);
        println!("  Runtime: {}", environment.runtime.as_str());
        println!("  Types: {}", environment.types.join(", "));
        println!(
            "  Conditions: {}",
            environment.effective_conditions().join(", ")
        );
        println!("  Include: {}", environment.files.join(", "));
    }
    Ok(())
}
