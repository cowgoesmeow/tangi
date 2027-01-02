//! npm / .d.ts interop module.
//!
//! Resolve foreign modules in-process and wrap their types at the Tangi boundary.
//!
//! Boundary conversions:
//! - `T | null`          -> `T | null`
//! - `T | undefined`     -> `Option<T>`
//! - `T | null | undefined` -> `Option<T | null>`
//! - `any`               -> `unknown`

pub mod ambient;
#[cfg(test)]
mod dts;
#[cfg(feature = "native")]
pub mod native;
pub mod package_exports;
pub mod packages;
mod required_presence;
mod ts_types;
pub(crate) use required_presence::{admits_undefined, missing_required_fields};
pub mod tsrs;
mod wrapper;

#[cfg(test)]
mod tests;

use std::collections::HashMap;
#[cfg(test)]
use std::path::{Path, PathBuf};

use crate::checker::Type;

// Re-export public API
#[cfg(test)]
pub(crate) use dts::parse_dts_exports;
// `find_package_dts` is the whole surface other modules need. The rest of
// `package_exports` stays reachable through the module path, which is how the
// tests read it.
pub use package_exports::find_package_dts;
pub use ts_types::{FunctionParam, ObjectField, TsType, ts_type_to_string};
pub use tsrs::{TsrsResolver, TsrsResult};

/// One immutable batch of raw TSRS projections for the module being checked.
/// Borrowed answers cannot outlive this revision; only Tangi facts enter HIR.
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
pub(crate) use wrapper::wrap_boundary_type_scoped;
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

/// An export entry from a .d.ts file.
#[derive(Debug, Clone)]
pub struct DtsExport {
    pub name: String,
    pub ts_type: TsType,
}

/// Generic type parameter metadata captured at declaration time. Used to
/// pad partial type argument lists with TypeScript's own defaults so that
/// `Context<{ Bindings: B }>` and `Context<{ Bindings: B }, any, {}>`
/// resolve to the same Foreign type when the declaration reads
/// `interface Context<E = Env, P extends string = any, I extends Input = {}>`.
#[derive(Debug, Clone)]
pub struct GenericParamInfo {
    pub name: String,
    pub default: Option<TsType>,
}
