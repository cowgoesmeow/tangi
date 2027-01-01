use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};
use clap::Subcommand;
use serde_json::{Value, json};

pub(crate) const SCRIPT: &str = include_str!("api.js");

#[derive(Subcommand)]
pub(crate) enum ApiCommand {
    /// Capture the public declaration graph without executing package code
    Snapshot {
        #[arg(long, default_value = ".")]
        package: PathBuf,
        #[arg(short, long, default_value = "tangi-api.json")]
        output: PathBuf,
        /// Override public paths, e.g. --entry .=src/index.ts --entry ./math=src/math.tg
        #[arg(long)]
        entry: Vec<String>,
    },
    /// Check the current package against a saved public API
    Check {
        #[arg(default_value = "tangi-api.json")]
        baseline: PathBuf,
        #[arg(long, default_value = ".")]
        package: PathBuf,
        #[arg(long)]
        entry: Vec<String>,
        /// Also check whether the saved package can replace the current one
        #[arg(long)]
        rollback: bool,
        /// Emit the completed compatibility report as JSON
        #[arg(long)]
        json: bool,
    },
}

pub(crate) fn invoke(request: &Value) -> Result<Value> {
    let mut child = Command::new("node")
        .args(["-e", SCRIPT])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("API comparison requires Node and consumer-installed TypeScript; nothing is installed automatically")?;
    child
        .stdin
        .take()
        .context("missing checker stdin")?
        .write_all(&serde_json::to_vec(request)?)?;
    let output = child.wait_with_output()?;
    if !output.status.success() {
        bail!(
            "API checker failed (requires consumer-installed TypeScript):\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    serde_json::from_slice(&output.stdout).context("invalid API checker response")
}

fn overlays(
    compiler: &tangi_core::build::PackageCompiler,
    dir: &Path,
    result: &mut BTreeMap<String, String>,
) -> Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_symlink() {
            continue;
        }
        if path.is_dir() {
            let name = entry.file_name();
            if ["node_modules", ".git", ".jj", ".tangi", "dist", "target"]
                .iter()
                .any(|skip| name == *skip)
                || path.join("package.json").exists()
            {
                continue;
            }
            overlays(compiler, &path, result)?;
        } else if path.extension().is_some_and(|ext| ext == "tg")
            && !tangi_core::environment::is_config_file(&path)
        {
            let mut module = crate::compile_checked(compiler, &path, crate::read_fl_file(&path)?)?;
            if let Some(contract) = module.declaration_code.take() {
                module.code = contract;
            }
            crate::emit::bundler_imports(&path, &mut module, compiler, &[], false)?;
            let extension = if module.has_jsx { "tsx" } else { "ts" };
            result.insert(format!("{}.{extension}", path.display()), module.code);
        }
    }
    Ok(())
}

fn snapshot(package: &Path, entries: &[String]) -> Result<Value> {
    let root = package
        .canonicalize()
        .context("invalid API package directory")?;
    let mut request = json!({"action":"snapshot", "root":root});
    if !entries.is_empty() {
        let mut map = BTreeMap::new();
        for entry in entries {
            let (key, file) = entry
                .split_once('=')
                .context("--entry requires export-path=file")?;
            if key != "." && !key.starts_with("./") {
                bail!("export paths must be . or ./subpath");
            }
            if map.insert(key, file).is_some() {
                bail!("duplicate API export path: {key}");
            }
        }
        request["entries"] = json!(map);
    }
    let mut sources = BTreeMap::new();
    let compiler = crate::package_compiler(root.clone());
    overlays(&compiler, &root, &mut sources)?;
    request["overlays"] = json!(sources);
    invoke(&request)
}

impl ApiCommand {
    pub(crate) fn run(self) -> Result<()> {
        match self {
            Self::Snapshot {
                package,
                output,
                entry,
            } => {
                let value = snapshot(&package, &entry)?;
                // Snapshot replacement is explicitly opt-in; failed generation never truncates it.
                let parent = output
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .unwrap_or(Path::new("."));
                let mut staged = tempfile::NamedTempFile::new_in(parent)?;
                serde_json::to_writer_pretty(&mut staged, &value)?;
                staged.write_all(b"\n")?;
                staged.persist(&output).map_err(|error| error.error)?;
                println!("API snapshot: {}", output.display());
                Ok(())
            }
            Self::Check {
                baseline,
                package,
                entry,
                rollback,
                json,
            } => {
                let old: Value = serde_json::from_slice(&std::fs::read(&baseline)?)?;
                let candidate = snapshot(&package, &entry)?;
                let result = invoke(
                    &json!({"action":"check", "root":package.canonicalize()?, "baseline":old,"candidate":candidate,"rollback":rollback}),
                )?;
                if json {
                    println!("{result}");
                }
                if result["compatible"] == true {
                    if !json {
                        println!("Public API is compatible");
                    }
                    return Ok(());
                }
                if json {
                    bail!("public API is incompatible");
                }
                for change in result["changes"]
                    .as_array()
                    .context("missing API changes")?
                {
                    if rollback {
                        eprint!(
                            "{}: ",
                            change["direction"].as_str().context("missing direction")?
                        );
                    }
                    eprintln!(
                        "{} :: {}: {}\n  before: {}\n  after:  {}",
                        change["path"].as_str().unwrap_or(""),
                        change["export"].as_str().unwrap_or(""),
                        change["reason"].as_str().unwrap_or(""),
                        change["before"].as_str().unwrap_or(""),
                        change["after"].as_str().unwrap_or("")
                    );
                }
                bail!("public API is incompatible")
            }
        }
    }
}
