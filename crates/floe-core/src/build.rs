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
/// retained. Source locations and expression identities are not public types.
pub fn watch_signature(source: &str) -> Option<String> {
    let program = crate::parser::Parser::parse(source).ok()?;
    watch_program_signature(&program)
}

/// Compute the watch interface without parsing a previously inspected module again.
pub fn watch_program_signature(program: &crate::parser::ast::Program) -> Option<String> {
    use crate::parser::ast::ItemKind;
    use serde_json::Value;

    fn normalize(value: &mut Value) {
        match value {
            Value::Object(fields) => {
                fields.remove("span");
                fields.remove("id");
                for field in fields.values_mut() {
                    normalize(field);
                }
            }
            Value::Array(values) => {
                for value in values {
                    normalize(value);
                }
            }
            _ => {}
        }
    }

    let mut value = serde_json::to_value(program).ok()?;
    let items = value.get_mut("items")?.as_array_mut()?;
    for (item, value) in program.items.iter().zip(items) {
        if let ItemKind::Function(function) = &item.kind
            && function.return_type.is_some()
            && function.params.iter().all(|param| param.type_ann.is_some())
        {
            value
                .get_mut("kind")?
                .get_mut("Function")?
                .as_object_mut()?
                .remove("body");
        }
    }
    normalize(&mut value);
    serde_json::to_string(&value).ok()
}
