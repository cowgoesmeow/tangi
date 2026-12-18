//! Build orchestration: take `.fl` source files, compile each to
//! TypeScript, and report what succeeded. Drives the CLI's `build` and
//! `check` commands.

pub mod cache;
pub mod package_compiler;

pub use cache::{CacheStore, ModuleInterface};
pub use package_compiler::{CompiledFile, PackageCompiler};

/// A conservative source-level interface for watch invalidation.
///
/// Fully annotated function bodies cannot change their callers' types. Everything
/// else (including inferred results, constants, imports and implementations) is
/// retained verbatim. Parse failures must never produce a reusable signature.
pub fn watch_signature(source: &str) -> Option<String> {
    use crate::parser::{Parser, ast::ItemKind};

    let program = Parser::parse(source).ok()?;
    let mut signature = String::with_capacity(source.len());
    let mut start = 0;
    for item in &program.items {
        if let ItemKind::Function(function) = &item.kind
            && function.return_type.is_some()
            && function.params.iter().all(|param| param.type_ann.is_some())
        {
            let span = function.body.span;
            signature.push_str(source.get(start..span.start)?);
            signature.push_str("{}");
            start = span.end;
        }
    }
    signature.push_str(source.get(start..)?);
    Some(signature)
}
