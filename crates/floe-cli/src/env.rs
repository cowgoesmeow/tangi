use std::fs::File;
use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use clap::Subcommand;
use floe_core::environment::{Config, Environment, Runtime};

#[derive(Subcommand)]
pub(super) enum ConfigCommand {
    /// Create a runtime configuration in the current directory
    Init {
        /// Create floe.jsonc instead
        #[arg(long)]
        jsonc: bool,
        /// Runtime profile for the generated configuration
        #[arg(long, default_value = "es", value_parser = Runtime::ALL.map(Runtime::as_str))]
        runtime: String,
    },
    /// Validate the active configuration and its inherited settings
    Validate,
    /// Show all resolved runtime environments
    Show,
    /// Enable generated interop helpers and their separate package export
    Helpers {
        /// Preview the manifest edit without writing
        #[arg(long)]
        dry_run: bool,
    },
}

impl ConfigCommand {
    pub(super) fn run(self) -> Result<()> {
        match self {
            Self::Init { jsonc, runtime } => init(jsonc, &runtime),
            Self::Helpers { dry_run } => crate::helpers::setup(dry_run),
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

fn init(jsonc: bool, runtime: &str) -> Result<()> {
    let (path, other) = if jsonc {
        ("floe.jsonc", "floe.config.fl")
    } else {
        ("floe.config.fl", "floe.jsonc")
    };
    ensure!(
        !Path::new(other).try_exists()?,
        "{other} already exists; edit it and run `floe config validate` instead of creating {path}"
    );
    let mut file = File::create_new(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::AlreadyExists {
            anyhow::anyhow!("{path} already exists; edit it and run `floe config validate`")
        } else {
            anyhow::Error::new(error).context(format!("cannot create {path}"))
        }
    })?;
    if jsonc && runtime == "es" {
        file.write_all(include_bytes!("scaffold/project/es.jsonc.in"))
    } else if jsonc {
        writeln!(file, "{{\n  \"runtime\": \"{runtime}\",\n}}")
    } else {
        writeln!(
            file,
            r#"import {{ defineConfig }} from "floe/config"

let config = defineConfig({{ runtime: "{runtime}" }})

export default config"#
        )
    }
    .with_context(|| format!("cannot write {path}"))?;
    println!(
        "Created {path} for runtime {runtime}. Run `floe config show` to inspect the resolved settings."
    );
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
