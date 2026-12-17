use std::fs::File;
use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use clap::Subcommand;
use floe_core::environment::{Config, Environment};

#[derive(Subcommand)]
pub(super) enum ConfigCommand {
    /// Create a portable floe.config.fl in the current directory
    Init {
        /// Create floe.jsonc instead
        #[arg(long)]
        jsonc: bool,
    },
    /// Validate the active configuration and its inherited settings
    Validate,
    /// Show all resolved runtime environments
    Show,
}

impl ConfigCommand {
    pub(super) fn run(self) -> Result<()> {
        match self {
            Self::Init { jsonc } => init(jsonc),
            Self::Validate => {
                let config = active_config()?;
                println!("Valid configuration: {}", config.path.display());
                Ok(())
            }
            Self::Show => {
                let config = active_config()?;
                println!("Config: {}", config.path.display());
                for environment in &config.environments {
                    print_environment(environment);
                }
                Ok(())
            }
        }
    }
}

fn active_config() -> Result<Config> {
    let config = Config::load(Path::new("."))
        .map_err(anyhow::Error::msg)?
        .context("no runtime configuration found; run `floe config init`")?;
    warn_if_shadowed(&config.path);
    Ok(config)
}

fn init(jsonc: bool) -> Result<()> {
    let (path, other, contents) = if jsonc {
        (
            "floe.jsonc",
            "floe.config.fl",
            include_str!("scaffold/project/es.jsonc.in"),
        )
    } else {
        (
            "floe.config.fl",
            "floe.jsonc",
            r#"import { defineConfig } from "floe/config"

let config = defineConfig({ runtime: "es" })

export default config
"#,
        )
    };
    ensure!(
        !Path::new(other).try_exists()?,
        "{other} already exists; refusing to create {path}"
    );
    let mut file = File::create_new(path).with_context(|| format!("cannot create {path}"))?;
    file.write_all(contents.as_bytes())
        .with_context(|| format!("cannot write {path}"))?;
    println!("Created {path}");
    Ok(())
}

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
        print_environment(environment);
    }
    Ok(())
}

fn print_environment(environment: &Environment) {
    println!("Environment: {}", environment.name);
    println!("  Runtime: {}", environment.runtime.as_str());
    println!("  Types: {}", environment.types.join(", "));
    println!(
        "  Conditions: {}",
        environment.effective_conditions().join(", ")
    );
    println!("  Include: {}", environment.files.join(", "));
}
