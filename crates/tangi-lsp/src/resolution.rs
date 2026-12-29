use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tangi_core::interop;

use super::index::SymbolIndex;

/// Resolve an npm package specifier to its .d.ts file path.
///
/// Walks up from the project directory, because a workspace hoists
/// `node_modules` above the package that imports from it. The per-directory
/// lookup, including `exports` handling and the `node:` scheme, lives in
/// `tangi_core::interop`, so the language server and the compiler resolve a
/// specifier the same way.
pub(super) fn resolve_npm_dts(specifier: &str, project_dir: &Path) -> Option<PathBuf> {
    interop::find_package_dts(project_dir, specifier)
}

/// Resolve local Tangi and foreign imports with the compiler's Tangi ordering.
pub(super) fn resolve_relative_import(specifier: &str, source_dir: &Path) -> Option<PathBuf> {
    let path = resolve_relative_import_with(specifier, source_dir, Path::is_file)?;
    Some(path.canonicalize().unwrap_or(path))
}

pub(super) fn resolve_relative_import_with(
    specifier: &str,
    source_dir: &Path,
    mut exists: impl FnMut(&Path) -> bool,
) -> Option<PathBuf> {
    if let Ok(Some(path)) = tangi_core::resolve::classify_source(
        source_dir,
        specifier,
        &tangi_core::resolve::TsconfigPaths::default(),
        &mut exists,
    ) {
        return Some(path);
    }
    let base = source_dir.join(specifier);
    let substitutions: &[&str] = match base.extension().and_then(|extension| extension.to_str()) {
        // A runtime specifier may target TypeScript, but a declaration
        // beside an actual implementation must not redirect a file move.
        Some("js") => &["ts", "tsx", "js", "d.ts"],
        Some("jsx") => &["ts", "tsx", "jsx", "d.ts"],
        Some("mjs") => &["mts", "mjs", "d.mts"],
        Some("cjs") => &["cts", "cjs", "d.cts"],
        _ => &[],
    };
    for extension in substitutions {
        let candidate = base.with_extension(extension);
        if exists(&candidate) {
            return Some(candidate);
        }
    }
    if !substitutions.is_empty() {
        return None;
    }
    if base.extension().is_some_and(|extension| {
        matches!(
            extension.to_str(),
            Some("ts" | "tsx" | "mts" | "cts" | "json")
        )
    }) {
        return exists(&base).then_some(base);
    }
    for suffix in [
        ".ts",
        ".tsx",
        "/index.ts",
        "/index.tsx",
        ".js",
        "/index.js",
        ".d.ts",
        "/index.d.ts",
    ] {
        let path = PathBuf::from(format!("{}{suffix}", base.display()));
        if exists(&path) {
            return Some(path);
        }
    }
    exists(&base).then_some(base)
}

/// Enrich local bindings from this document's checked imports.
pub(super) fn enrich_from_imports(
    index: &mut SymbolIndex,
    foreign: &HashMap<String, interop::native::EditorSymbol>,
) {
    for sym in &mut index.symbols {
        let Some(specifier) = sym.import_source.as_deref() else {
            continue;
        };
        let Some(symbol) = foreign.get(&sym.name) else {
            continue;
        };
        let type_str = interop::ts_type_to_string(&symbol.ts_type);
        sym.detail = format!("(import) {}: {type_str}\nfrom \"{specifier}\"", sym.name);

        if let interop::TsType::Function { params, .. } = &symbol.ts_type {
            sym.kind = tower_lsp::lsp_types::SymbolKind::FUNCTION;
            sym.first_param_type = params
                .first()
                .map(|p| Arc::new(interop::wrap_boundary_type(&p.ty)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Simulate a minimal `@types/node` layout and verify that `node:X`
    /// specifiers route through to `@types/node/X.d.ts`. Regression for #1356.
    #[test]
    fn resolve_npm_dts_routes_node_scheme_to_types_node() {
        let dir = tempfile::tempdir().unwrap();
        let at_node = dir.path().join("node_modules/@types/node");
        std::fs::create_dir_all(&at_node).unwrap();
        std::fs::write(
            at_node.join("crypto.d.ts"),
            "declare module \"node:crypto\" {}",
        )
        .unwrap();
        std::fs::write(at_node.join("index.d.ts"), "").unwrap();

        let resolved = resolve_npm_dts("node:crypto", dir.path()).expect("should resolve");
        assert!(
            resolved.ends_with("crypto.d.ts"),
            "expected crypto.d.ts, got {}",
            resolved.display()
        );
    }

    #[test]
    fn resolve_npm_dts_node_scheme_falls_back_to_index() {
        let dir = tempfile::tempdir().unwrap();
        let at_node = dir.path().join("node_modules/@types/node");
        std::fs::create_dir_all(&at_node).unwrap();
        // No crypto.d.ts — only index.d.ts.
        std::fs::write(at_node.join("index.d.ts"), "").unwrap();

        let resolved = resolve_npm_dts("node:crypto", dir.path()).expect("should resolve");
        assert!(
            resolved.ends_with("index.d.ts"),
            "expected index.d.ts fallback, got {}",
            resolved.display()
        );
    }

    #[test]
    fn resolve_npm_dts_node_scheme_missing_types_node_returns_none() {
        let dir = tempfile::tempdir().unwrap();
        // No @types/node installed at all.
        assert!(resolve_npm_dts("node:crypto", dir.path()).is_none());
    }
}
