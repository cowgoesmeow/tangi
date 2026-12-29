use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::Result;
use clap::Parser;
use tangi_doc_check::check_paths;

/// Syntax-check Tangi code samples embedded in Markdown docs.
#[derive(Parser, Debug)]
#[command(name = "tangi-doc-check", version)]
struct Cli {
    /// Markdown files or directories to scan. Directories are walked recursively.
    #[arg(required = true)]
    paths: Vec<PathBuf>,
}

fn main() -> Result<ExitCode> {
    let cli = Cli::parse();
    let errors = check_paths(&cli.paths)?;

    if errors.is_empty() {
        println!("All Tangi code samples parse cleanly.");
        return Ok(ExitCode::SUCCESS);
    }

    for err in &errors {
        println!("{err}");
    }
    eprintln!("\n{} parse error(s) in Tangi code samples.", errors.len());
    Ok(ExitCode::FAILURE)
}
