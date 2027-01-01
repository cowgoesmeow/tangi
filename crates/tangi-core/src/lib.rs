pub mod analyse;
pub mod backend;
pub mod build;
pub mod checker;
pub mod codegen;
pub mod cst;
pub mod desugar;
pub mod diagnostic;
pub mod environment;
pub mod exhaustiveness;
pub mod formatter;
pub mod hir;
pub mod interop;
pub mod lexer;
pub mod line_numbers;
pub mod lint;
pub mod lower;
pub(crate) mod lowering;
pub mod mir;
pub mod optimizer;
pub mod parse;
pub(crate) mod parse_validation;
pub mod parser;
pub mod pretty;
mod property;
pub(crate) mod record_resolution;
pub mod reference;
pub mod resolve;
mod runtime_narrowing;
pub mod sourcemap;
pub mod stdlib;
pub mod suggestions;
pub mod syntax;
pub mod timings;
pub mod type_layout;
pub mod walk;

use std::path::{Path, PathBuf};

/// Prefer the package owning the source's TypeScript configuration. Node
/// resolution can still walk to hoisted dependencies above that package.
pub fn find_project_dir(start: &Path) -> PathBuf {
    let start = if start.is_file() {
        start.parent().unwrap_or(start)
    } else {
        start
    };
    let mut dir = start.to_path_buf();
    let mut package_json_dir: Option<PathBuf> = None;
    loop {
        if dir.join("tangi.jsonc").is_file() || dir.join("tangi.config.tg").is_file() {
            return package_json_dir.unwrap_or(dir);
        }
        if dir.join("node_modules").is_dir() || dir.join("tsconfig.json").is_file() {
            return dir;
        }
        if package_json_dir.is_none() && dir.join("package.json").is_file() {
            package_json_dir = Some(dir.clone());
        }
        if !dir.pop() {
            return package_json_dir.unwrap_or_else(|| start.to_path_buf());
        }
    }
}
