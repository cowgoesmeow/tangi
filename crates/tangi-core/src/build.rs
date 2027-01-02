//! Build orchestration: take `.tg` source files, compile each to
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

    // Do not materialize expression bodies that are immediately discarded.
    // First builds and every annotated-body edit compute these signatures.
    let mut items = Vec::with_capacity(program.items.len());
    for item in &program.items {
        let value = match &item.kind {
            ItemKind::Function(function)
                if function.return_type.is_some()
                    && !function.inline
                    && !function.overload
                    && function.params.iter().all(|param| param.type_ann.is_some()) =>
            {
                // Exhaustive destructuring makes new declaration fields a
                // compile error here instead of silently omitting invalidation.
                let crate::parser::ast::FunctionDecl {
                    inline: _,
                    overload: _,
                    overload_signatures,
                    signature_only,
                    satisfies,
                    exported,
                    internal,
                    async_fn,
                    name,
                    type_params,
                    params,
                    return_type,
                    predicate,
                    contracts,
                    body: _,
                } = function;
                serde_json::json!({
                    "kind": { "Function": {
                        "satisfies": satisfies,
                        "overload_signatures": overload_signatures,
                        "signature_only": signature_only,
                        "exported": exported,
                        "internal": internal,
                        "async_fn": async_fn,
                        "name": name,
                        "type_params": type_params,
                        "params": params,
                        "return_type": return_type,
                        "predicate": predicate,
                        "contracts": contracts,
                    }}
                })
            }
            _ => serde_json::to_value(item).ok()?,
        };
        items.push(value);
    }
    let mut value = Value::Object(
        [("items".to_owned(), Value::Array(items))]
            .into_iter()
            .collect(),
    );
    normalize(&mut value);
    serde_json::to_string(&value).ok()
}
