//! npm / .d.ts interop module.
//!
//! Resolve foreign modules in-process and wrap their types at the Floe boundary.
//!
//! Boundary conversions:
//! - `T | null`          -> `Option<T>`
//! - `T | undefined`     -> `Option<T>`
//! - `T | null | undefined` -> `Option<T>`
//! - `any`               -> `unknown`

pub mod ambient;
mod dts;
#[cfg(feature = "native")]
pub mod native;
pub mod package_exports;
pub mod packages;
mod ts_types;
pub mod tsrs;
mod wrapper;

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::checker::Type;

// Re-export public API
pub use dts::{
    DtsExport, GenericParamInfo, collect_generic_param_defs_from_source, parse_dts_exports,
    parse_dts_exports_for_specifier,
};
// `find_package_dts` is the whole surface other modules need. The rest of
// `package_exports` stays reachable through the module path, which is how the
// tests read it.
pub use package_exports::find_package_dts;
pub use ts_types::{FunctionParam, ObjectField, TsType, ts_type_to_string};
pub use tsrs::{TsrsResolver, TsrsResult};

/// One immutable batch of raw TSRS projections for the module being checked.
/// Borrowed answers cannot outlive this revision; only Floe facts enter HIR.
pub(crate) trait ForeignTypeEngine {
    fn resolve_export(&self, module: &str, name: &str) -> Option<&TsType>;
    fn expression_type(&self, probe: &str) -> Option<&TsType>;
}

impl ForeignTypeEngine for HashMap<String, Vec<DtsExport>> {
    fn resolve_export(&self, module: &str, name: &str) -> Option<&TsType> {
        self.get(module)?
            .iter()
            .find(|e| e.name == name)
            .map(|e| &e.ts_type)
    }

    fn expression_type(&self, probe: &str) -> Option<&TsType> {
        self.values()
            .flatten()
            .find(|e| e.name == probe)
            .map(|e| &e.ts_type)
    }
}
pub use wrapper::{
    IMPLICIT_OBJECT_METHOD_NAMES, inject_implicit_object_methods, is_implicit_object_method,
    wrap_boundary_type,
};

// Re-export internal helpers so tests (and sibling submodules) can access via `use super::*`
#[cfg(test)]
#[allow(unused_imports)]
use dts::{
    parse_const_export, parse_dts_exports_for_specifier_from_str, parse_dts_exports_from_str,
    parse_function_export, parse_interface_export, parse_type_export,
};
#[cfg(test)]
#[allow(unused_imports)]
use ts_types::{find_matching_paren, parse_param_types, parse_type_str, split_at_top_level};

// ── Module Resolution ───────────────────────────────────────────

/// Result of resolving an npm module.
#[derive(Debug, Clone)]
pub struct ResolvedModule {
    /// Absolute path to the .d.ts file
    pub dts_path: PathBuf,
    /// The module specifier as written in the import (e.g. "react")
    pub specifier: String,
}

/// Result of looking up exports from a resolved module.
#[derive(Debug, Clone)]
pub struct ModuleExports {
    /// Named exports: name -> wrapped Floe type
    pub exports: HashMap<String, Type>,
    /// The module specifier
    pub specifier: String,
}

/// Resolve the package declaration without invoking a global TypeScript installation.
pub fn resolve_module(specifier: &str, project_dir: &Path) -> Result<ResolvedModule, String> {
    let dts_path = find_package_dts(project_dir, specifier)
        .ok_or_else(|| format!("could not resolve module '{specifier}'"))?;
    Ok(ResolvedModule {
        dts_path,
        specifier: specifier.to_owned(),
    })
}

/// Resolves a module specifier and returns wrapped Floe types for its exports.
///
/// This is the main entry point: resolve the module, parse its .d.ts,
/// and wrap all exported types at the boundary.
pub fn resolve_and_wrap(specifier: &str, project_dir: &Path) -> Result<ModuleExports, String> {
    let resolved = resolve_module(specifier, project_dir)?;
    let dts_exports = parse_dts_exports(&resolved.dts_path)?;

    let mut exports = HashMap::new();
    for export in dts_exports {
        let wrapped = wrap_boundary_type(&export.ts_type);
        exports.insert(export.name, wrapped);
    }

    Ok(ModuleExports {
        exports,
        specifier: specifier.to_string(),
    })
}
