//! Boundary type wrapping: converts TypeScript types to Floe types at the import boundary.
use std::sync::Arc;

#[cfg(test)]
#[path = "optional_parameter_tests.rs"]
mod optional_parameter_tests;

use super::{TsType, Type};
use crate::type_layout;

/// Converts a TypeScript type to a Floe type, applying boundary wrapping:
/// - `T | null` -> `Option<T>`
/// - `T | undefined` -> `Option<T>`
/// - `T | null | undefined` -> `Option<T>`
/// - `any` -> `unknown`
pub fn wrap_boundary_type(ts_type: &TsType) -> Type {
    match ts_type {
        TsType::Primitive(name) => match name.as_str() {
            "string" => Type::String,
            "number" => Type::Number,
            "boolean" => Type::Bool,
            "void" | "never" => Type::Unit,
            _ => Type::Unknown,
        },

        TsType::Null | TsType::Undefined => Type::Undefined,

        // any/unknown/this -> unknown (forces narrowing in Floe;
        // `this` falls back to Unknown when unresolved)
        TsType::Any | TsType::Unknown | TsType::This => Type::Unknown,

        TsType::Named(name) => {
            // Single uppercase letter = generic type variable (T, U, S)
            if name.len() == 1 && name.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
                Type::Named(name.clone())
            } else {
                Type::foreign(name.clone())
            }
        }
        TsType::StandardMap { key, value } => Type::Map {
            key: Arc::new(wrap_boundary_type(key)),
            value: Arc::new(wrap_boundary_type(value)),
        },

        TsType::Generic { name, args } => {
            match name.as_str() {
                "Array" | "ReadonlyArray" if args.len() == 1 => {
                    Type::Array(Arc::new(wrap_boundary_type(&args[0])))
                }
                "Promise" if args.len() == 1 => {
                    Type::Promise(Arc::new(wrap_boundary_type(&args[0])))
                }
                // FloeOption<T> → Option<T> (our probe wrapper for Option)
                "FloeOption" if args.len() == 1 => Type::option_of(wrap_boundary_type(&args[0])),
                // TS Record<K, V> → Floe RecordMap<K, V> (plain-object map)
                "Record" if args.len() == 2 => Type::RecordMap {
                    key: Arc::new(wrap_boundary_type(&args[0])),
                    value: Arc::new(wrap_boundary_type(&args[1])),
                },
                // React's Dispatch<SetStateAction<T>> is a function: (T) -> ()
                "Dispatch" if args.len() == 1 => {
                    let inner = unwrap_set_state_action(&args[0]);
                    Type::Function {
                        params: vec![wrap_boundary_type(inner)],
                        return_type: Arc::new(Type::Unit),
                        required_params: 1,
                    }
                }
                _ => wrap_foreign_application(name, args),
            }
        }

        TsType::Union(parts) => wrap_union_boundary(parts),

        TsType::Function {
            params,
            return_type,
        } => {
            let required_params = params.iter().filter(|p| !p.optional).count();
            let wrapped_params: Vec<Type> = params
                .iter()
                .map(|p| {
                    let ty = wrap_boundary_type(&p.ty);
                    if p.optional
                        && matches!(&p.ty, TsType::Union(parts) if parts.contains(&TsType::Null))
                    {
                        Type::Settable(Arc::new(wrap_non_null_inner(&p.ty)))
                    } else if p.optional && !p.ty.is_nullable() && !matches!(p.ty, TsType::Rest(_)) {
                        Type::option_of(ty)
                    } else {
                        ty
                    }
                })
                .collect();
            let wrapped_return = wrap_boundary_type(return_type);
            Type::Function {
                params: wrapped_params,
                return_type: Arc::new(wrapped_return),
                required_params,
            }
        }

        TsType::Array(inner) => Type::Array(Arc::new(wrap_boundary_type(inner))),
        TsType::Rest(inner) => wrap_boundary_type(inner),

        TsType::Object(fields) => {
            let mut wrapped: Vec<(String, Type)> = fields
                .iter()
                .map(|f| {
                    let ty = if f.optional
                        && matches!(&f.ty, TsType::Union(parts) if parts.contains(&TsType::Null))
                    {
                        // x?: T | null → Settable<T>
                        // Wrap the non-null inner type directly, skipping the Option wrapper
                        let inner = wrap_non_null_inner(&f.ty);
                        Type::Settable(Arc::new(inner))
                    } else if f.optional {
                        // x?: T → Option<T>
                        Type::option_of(wrap_non_null_inner(&f.ty))
                    } else {
                        wrap_boundary_type(&f.ty)
                    };
                    (f.name.clone(), ty)
                })
                .collect();
            inject_implicit_object_methods(&mut wrapped);
            Type::Record(wrapped)
        }

        TsType::Tuple(parts) => Type::Tuple(parts.iter().map(wrap_boundary_type).collect()),

        // String/number/boolean literal types carry discriminator information.
        // `StringLiteral` maps to Floe's `Type::StringLiteral` so union discrimination
        // (e.g. `"GET" | "POST"`) survives. Numeric/boolean literals don't have a
        // dedicated Floe variant — widen to the underlying primitive.
        TsType::StringLiteral(s) => Type::StringLiteral(s.clone()),
        TsType::NumberLiteral(_) => Type::Number,
        TsType::BooleanLiteral(_) => Type::Bool,

        // Indexed access `Obj["key"]` — evaluate the lookup when the
        // shape is concrete enough, else fall back to Unknown. Earlier
        // stages (checker-side generic substitution) should have
        // already reduced `E["Bindings"]` to `X["Bindings"]` when `E`
        // is bound to `X`; here we just finish the lookup.
        TsType::IndexedAccess { object, index } => evaluate_indexed_access(object, index)
            .map(|ts| wrap_boundary_type(&ts))
            .unwrap_or(Type::Unknown),
    }
}

fn wrap_foreign_application(name: &str, args: &[TsType]) -> Type {
    let wrapped: Vec<_> = args.iter().map(wrap_boundary_type).collect();
    // Unresolved placeholders participate in inference, not name comparisons.
    let display = if wrapped.iter().any(contains_placeholder_param) {
        name.to_owned()
    } else {
        // Render from TS to preserve literals (e.g. Hono's 201 vs 400).
        let rendered: Vec<_> = args.iter().map(render_generic_arg_ts).collect();
        format!("{name}<{}>", rendered.join(", "))
    };
    Type::foreign_application(display, wrapped)
}

/// Render a generic argument for the Foreign name string, preserving
/// numeric/boolean/string literals that Floe's `Type` can't carry
/// natively. For non-literal shapes we fall back to the wrapped Type's
/// string form (e.g. `Array<string>`, `Foo<Bar>`).
fn render_generic_arg_ts(arg: &TsType) -> String {
    match arg {
        TsType::NumberLiteral(n) => {
            if n.fract() == 0.0 && n.is_finite() {
                format!("{}", *n as i64)
            } else {
                format!("{n}")
            }
        }
        TsType::BooleanLiteral(b) => b.to_string(),
        TsType::StringLiteral(s) => format!("\"{s}\""),
        _ => wrap_boundary_type(arg).to_string(),
    }
}

/// Evaluate concrete indexed reads after substitution. A missing key in any
/// branch must defer the entire lookup, not silently narrow the result.
pub(super) fn evaluate_indexed_access(object: &TsType, index: &TsType) -> Option<TsType> {
    use TsType::*;
    fn union(values: impl Iterator<Item = Option<TsType>>) -> Option<TsType> {
        let mut parts = Vec::new();
        for value in values {
            match value? {
                Union(types) => parts.extend(types),
                ty => parts.push(ty),
            }
        }
        Some(Union(parts))
    }
    if let Union(keys) = index {
        return union(keys.iter().map(|key| evaluate_indexed_access(object, key)));
    }
    match (object, index) {
        (Object(fields), StringLiteral(key)) => {
            let field = fields.iter().find(|f| &f.name == key)?;
            let ty = field.ty.clone();
            if !field.optional {
                return Some(ty);
            }
            let mut types = match ty {
                Union(types) => types,
                ty => vec![ty],
            };
            if !types.contains(&Undefined) {
                types.push(Undefined);
            }
            Some(Union(types))
        }
        (Tuple(items), NumberLiteral(n)) if *n >= 0.0 && n.fract() == 0.0 => {
            items.get(*n as usize).cloned()
        }
        (Tuple(items), Primitive(name)) if name == "number" => {
            union(items.iter().cloned().map(Some))
        }
        (Array(item), Primitive(name)) if name == "number" => Some(item.as_ref().clone()),
        (Array(item), NumberLiteral(_)) => Some(item.as_ref().clone()),
        (Any, _) => Some(Any),
        (Unknown, _) => Some(Unknown),
        _ => None,
    }
}

/// Names of the methods that TypeScript inherits from `Object` onto every
/// interface. Single source of truth for both the wrapper (which injects them)
/// and the assignability check (which knows to skip them).
pub const IMPLICIT_OBJECT_METHOD_NAMES: &[&str] = &["toString", "toLocaleString", "valueOf"];

/// True if `name` is one of `IMPLICIT_OBJECT_METHOD_NAMES`.
pub fn is_implicit_object_method(name: &str) -> bool {
    IMPLICIT_OBJECT_METHOD_NAMES.contains(&name)
}

/// Append the methods that TypeScript inherits from `Object` to every interface
/// (`toString`, `toLocaleString`, `valueOf`). TS treats every interface as
/// implicitly extending `Object`, but Floe's interop only collects the members
/// written in the interface body — so legitimate calls like `url.toString()`
/// or `date.toLocaleString()` would otherwise miss. Existing fields with the
/// same name win, so an interface that explicitly overrides `toString` keeps
/// its declared signature.
pub fn inject_implicit_object_methods(fields: &mut Vec<(String, Type)>) {
    for name in IMPLICIT_OBJECT_METHOD_NAMES {
        if fields.iter().any(|(n, _)| n == name) {
            continue;
        }
        // `valueOf` returns `Object` in TS — widen to `unknown` so the user
        // narrows before use. The other two return `string`.
        let return_type = match *name {
            "valueOf" => Type::Unknown,
            _ => Type::String,
        };
        fields.push((
            (*name).to_string(),
            Type::Function {
                params: vec![],
                return_type: Arc::new(return_type),
                required_params: 0,
            },
        ));
    }
}

/// Wraps a union type at the boundary, converting null/undefined members to Option.
fn wrap_union_boundary(parts: &[TsType]) -> Type {
    let has_null = parts.iter().any(|p| matches!(p, TsType::Null));
    let has_undefined = parts.iter().any(|p| matches!(p, TsType::Undefined));
    let nullable = has_null || has_undefined;

    // Filter out null and undefined from the union
    let non_null_parts: Vec<&TsType> = parts
        .iter()
        .filter(|p| !matches!(p, TsType::Null | TsType::Undefined))
        .collect();

    // Check for Result pattern: { ok: true, value: T } | { ok: false, error: E }
    if non_null_parts.len() == 2
        && let Some(result_type) = try_parse_result_union(&non_null_parts)
    {
        return if nullable {
            Type::option_of(result_type)
        } else {
            result_type
        };
    }

    let inner_type = if non_null_parts.len() == 1 {
        wrap_boundary_type(non_null_parts[0])
    } else if non_null_parts.is_empty() {
        // `null | undefined` -> Option<Void> (shouldn't happen in practice)
        Type::Unit
    } else if let Some(merged) = try_merge_object_union(&non_null_parts) {
        // All union members are objects — merge common fields for destructuring
        merged
    } else {
        // Distinct TS literals can wrap to the same Floe type (true/false
        // both become Bool). Normalize after wrapping, including unions
        // assembled from common fields of record variants.
        let mut members = Vec::with_capacity(non_null_parts.len());
        for part in non_null_parts {
            let member = wrap_boundary_type(part);
            if !members.contains(&member) {
                members.push(member);
            }
        }
        if members.len() == 1 {
            members.remove(0)
        } else {
            Type::TsUnion(members)
        }
    };

    if nullable {
        Type::option_of(inner_type)
    } else {
        inner_type
    }
}

/// Try to merge a union of object types into a single Record with common fields.
/// Each field's type is the union of that field across all members.
/// Returns None if any member is not an object or if there are no common fields.
///
/// Example: `{ data: A, error: null } | { data: B, error: E }` → `Record { data: A|B, error: null|E }`
fn try_merge_object_union(parts: &[&TsType]) -> Option<Type> {
    use super::ts_types::ObjectField;
    use std::collections::HashMap;

    if parts.len() < 2 {
        return None;
    }

    // Check all parts are objects
    let objects: Vec<&Vec<ObjectField>> = parts
        .iter()
        .filter_map(|p| {
            if let TsType::Object(fields) = p {
                Some(fields)
            } else {
                None
            }
        })
        .collect();
    if objects.len() != parts.len() {
        return None;
    }

    // Find field names that appear in ALL members
    let first_names: Vec<&str> = objects[0].iter().map(|f| f.name.as_str()).collect();
    let common_names: Vec<&str> = first_names
        .into_iter()
        .filter(|name| {
            objects[1..]
                .iter()
                .all(|obj| obj.iter().any(|f| f.name == *name))
        })
        .collect();
    if common_names.is_empty() {
        return None;
    }

    // Build merged fields: each field's type is a union of its type across all members
    let mut merged_fields: Vec<(String, Type)> = Vec::new();
    for name in &common_names {
        let mut field_types: Vec<TsType> = Vec::new();
        let mut any_optional = false;
        for obj in &objects {
            if let Some(field) = obj.iter().find(|f| f.name == *name) {
                any_optional |= field.optional;
                field_types.push(field.ty.clone());
            }
        }
        // Deduplicate identical types
        field_types.dedup();
        let merged_ty = if field_types.len() == 1 {
            let ty = wrap_boundary_type(&field_types[0]);
            if any_optional {
                Type::option_of(ty)
            } else {
                ty
            }
        } else {
            // Create a union and wrap it
            let ty = wrap_boundary_type(&TsType::Union(field_types));
            if any_optional && !ty.is_option() {
                Type::option_of(ty)
            } else {
                ty
            }
        };
        // Collect into a hashmap to avoid duplicates from different key positions
        merged_fields.push((name.to_string(), merged_ty));
    }

    // Deduplicate by field name (shouldn't happen but just in case)
    let mut seen = HashMap::new();
    let deduped: Vec<(String, Type)> = merged_fields
        .into_iter()
        .filter(|(name, _)| seen.insert(name.clone(), ()).is_none())
        .collect();

    Some(Type::Record(deduped))
}

/// Try to detect the Result discriminated union pattern:
/// `{ ok: true, value: T } | { ok: false, error: E }` → `Result<T, E>`
fn try_parse_result_union(parts: &[&TsType]) -> Option<Type> {
    if parts.len() != 2 {
        return None;
    }

    let mut ok_type = None;
    let mut err_type = None;

    for part in parts {
        let TsType::Object(fields) = part else {
            return None;
        };
        let tag = fields
            .iter()
            .find(|f| f.name == type_layout::OK_FIELD && !f.optional)?;
        let payload_name = match &tag.ty {
            TsType::BooleanLiteral(true) => type_layout::VALUE_FIELD,
            TsType::BooleanLiteral(false) => type_layout::ERROR_FIELD,
            _ => return None,
        };
        let payload = fields
            .iter()
            .find(|f| f.name == payload_name && !f.optional)?;
        let slot = match &tag.ty {
            TsType::BooleanLiteral(true) => &mut ok_type,
            TsType::BooleanLiteral(false) => &mut err_type,
            _ => unreachable!(),
        };
        // Two success (or two failure) arms do not form a Result.
        if slot.is_some() {
            return None;
        }
        *slot = Some(wrap_boundary_type(&payload.ty));
    }

    if let (Some(ok), Some(err)) = (ok_type, err_type) {
        Some(Type::result_of(ok, err))
    } else {
        None
    }
}

/// Extract the non-null/non-undefined inner type and wrap it.
/// For `T | null` returns wrapped T. For bare `null` returns Unit.
fn wrap_non_null_inner(ty: &TsType) -> Type {
    match ty {
        TsType::Union(parts) => {
            let non_null: Vec<&TsType> = parts
                .iter()
                .filter(|p| !matches!(p, TsType::Null | TsType::Undefined))
                .collect();
            if non_null.len() == 1 {
                wrap_boundary_type(non_null[0])
            } else if non_null.is_empty() {
                Type::Unit
            } else {
                Type::Unknown
            }
        }
        TsType::Null | TsType::Undefined => Type::Unit,
        other => wrap_boundary_type(other),
    }
}

/// True if `ty` contains anywhere in its tree a single-uppercase-letter
/// `Named` — the convention for an unresolved TypeScript generic parameter
/// (`T`, `E`, `U`). Used when deciding whether to encode generic args into
/// a Foreign name string: a placeholder baked into the string blocks later
/// substitution during Foreign-vs-Foreign compat.
fn contains_placeholder_param(ty: &Type) -> bool {
    crate::checker::type_any_nested(ty, &|t: &Type| match t {
        Type::Var(_) => true,
        Type::Named(n) => n.len() == 1 && n.chars().next().is_some_and(|c| c.is_ascii_uppercase()),
        _ => false,
    })
}

/// Unwrap SetStateAction<T> → T. If not a SetStateAction, return as-is.
fn unwrap_set_state_action(ty: &TsType) -> &TsType {
    if let TsType::Generic { name, args } = ty
        && name == "SetStateAction"
        && args.len() == 1
    {
        &args[0]
    } else {
        ty
    }
}
