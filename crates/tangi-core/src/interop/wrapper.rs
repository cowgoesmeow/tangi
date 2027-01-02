//! Boundary type wrapping: converts TypeScript types to Tangi types at the import boundary.
use std::collections::HashMap;
use std::sync::Arc;

#[cfg(test)]
#[path = "optional_parameter_tests.rs"]
mod optional_parameter_tests;

use super::{TsType, Type};

use crate::type_layout;

fn wrap_parameter(param: &TsType, optional: bool, scope: Option<&HashMap<String, Type>>) -> Type {
    let ty = wrap_boundary_type_at(param, true, scope);
    if optional && matches!(param, TsType::Union(parts) if parts.contains(&TsType::Null)) {
        Type::Settable(Arc::new(wrap_non_null_inner(param, scope)))
    } else if optional && !matches!(param, TsType::Rest(_)) {
        Type::option_of(ty.unwrap_option())
    } else {
        ty
    }
}

/// Converts a TypeScript type to a Tangi type, applying boundary wrapping:
/// - `T | null` -> `T | null`
/// - `T | undefined` -> `Option<T>`
/// - `T | null | undefined` -> `Option<T | null>`
/// - `any` -> `unknown`
pub fn wrap_boundary_type(ts_type: &TsType) -> Type {
    wrap_boundary_type_at(ts_type, false, None)
}

pub(crate) fn wrap_boundary_type_scoped(ts_type: &TsType, scope: &HashMap<String, Type>) -> Type {
    wrap_boundary_type_at(ts_type, false, Some(scope))
}

fn wrap_boundary_type_at(
    ts_type: &TsType,
    patch: bool,
    scope: Option<&HashMap<String, Type>>,
) -> Type {
    let wrap = |ty: &TsType| wrap_boundary_type_at(ty, patch, scope);
    match ts_type {
        TsType::Primitive(name) => match name.as_str() {
            "string" => Type::String,
            "number" => Type::Number,
            "boolean" => Type::Bool,
            "bigint" => Type::Named("bigint".to_string()),
            "void" => Type::Unit,
            "never" => Type::Never,
            _ => Type::Unknown,
        },

        TsType::Null => Type::Null,
        TsType::Undefined => Type::Undefined,

        // any/unknown/this -> unknown (forces narrowing in Tangi;
        // `this` falls back to Unknown when unresolved)
        TsType::Any | TsType::Unknown | TsType::This => Type::Unknown,

        TsType::TangiNamed(name) => Type::Named(name.clone()),
        TsType::TypeParameter(name) => scope
            .and_then(|scope| scope.get(name))
            .cloned()
            .unwrap_or_else(|| Type::Named(name.clone())),
        TsType::Named(name) => {
            // Single uppercase letter = generic type variable (T, U, S)
            if name.len() == 1 && name.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
                Type::Named(name.clone())
            } else {
                Type::foreign(name.clone())
            }
        }
        TsType::StandardMap { key, value } => Type::Map {
            key: Arc::new(wrap(key)),
            value: Arc::new(wrap(value)),
        },

        TsType::Generic { name, args } => {
            match name.as_str() {
                "Array" if args.len() == 1 => Type::Array(Arc::new(wrap(&args[0]))),
                "ReadonlyArray" if args.len() == 1 => {
                    Type::readonly(Type::Array(Arc::new(wrap(&args[0]))))
                }
                "Readonly" if args.len() == 1 => Type::readonly(wrap(&args[0])),
                "Promise" if args.len() == 1 => Type::Promise(Arc::new(wrap(&args[0]))),
                "globalThis.Awaited" if args.len() == 1 => Type::Applied {
                    name: crate::type_layout::TYPE_AWAITED.into(),
                    args: vec![wrap(&args[0])].into(),
                },
                // TangiOption<T> → Option<T> (our probe wrapper for Option)
                "TangiOption" if args.len() == 1 => Type::option_of(wrap(&args[0])),
                // TS Record<K, V> → Tangi RecordMap<K, V> (plain-object map)
                "Record" if args.len() == 2 => Type::RecordMap {
                    key: Arc::new(wrap(&args[0])),
                    value: Arc::new(wrap(&args[1])),
                },
                // React's Dispatch<SetStateAction<T>> is a function: (T) -> ()
                "Dispatch" if args.len() == 1 => {
                    let inner = unwrap_set_state_action(&args[0]);
                    Type::Function {
                        params: vec![wrap(inner)],
                        return_type: Arc::new(Type::Unit),
                        required_params: 1,
                    }
                }
                _ => wrap_foreign_application(name, args, scope),
            }
        }

        TsType::Union(parts) => wrap_union_boundary_at(parts, patch, scope),

        TsType::Function {
            params,
            return_type,
        } => {
            let required_params = params.iter().filter(|p| !p.optional).count();
            let wrapped_params: Vec<Type> = params
                .iter()
                .map(|p| wrap_parameter(&p.ty, p.optional, scope))
                .collect();
            let wrapped_return = wrap_boundary_type_at(return_type, false, scope);
            Type::Function {
                params: wrapped_params,
                return_type: Arc::new(wrapped_return),
                required_params,
            }
        }

        TsType::Array(inner) => Type::Array(Arc::new(wrap(inner))),
        TsType::Rest(inner) => wrap(inner),

        TsType::Object(fields) | TsType::NamedIntersection { fields, .. } => {
            let mut wrapped: Vec<(String, Type)> = fields
                .iter()
                .map(|f| {
                    let ty = if patch && f.preserves_clear() {
                        Type::Settable(Arc::new(wrap_non_null_inner(&f.ty, scope)))
                    } else if f.optional {
                        // Optional reads retain null, while absence is undefined.
                        Type::option_of(wrap(&f.ty).unwrap_option())
                    } else {
                        wrap(&f.ty)
                    };
                    (f.name.clone(), ty)
                })
                .collect();
            inject_implicit_object_methods(&mut wrapped);
            Type::Record(wrapped)
        }

        TsType::Tuple(parts) => Type::Tuple(parts.iter().map(wrap).collect()),

        // Literal constraints must survive the boundary for discriminants and calls.
        TsType::StringLiteral(s) => Type::StringLiteral(s.clone()),
        TsType::NumberLiteral(value) => Type::NumberLiteral(value.to_string()),
        TsType::BooleanLiteral(value) => Type::BoolLiteral(*value),

        // Indexed access `Obj["key"]` — evaluate the lookup when the
        // shape is concrete enough, else fall back to Unknown. Earlier
        // stages (checker-side generic substitution) should have
        // already reduced `E["Bindings"]` to `X["Bindings"]` when `E`
        // is bound to `X`; here we just finish the lookup.
        TsType::IndexedAccess { object, index } => evaluate_indexed_access(object, index)
            .map(|ts| wrap(&ts))
            .unwrap_or(Type::Unknown),
    }
}

fn wrap_foreign_application(
    name: &str,
    args: &[TsType],
    scope: Option<&HashMap<String, Type>>,
) -> Type {
    let wrapped: Vec<_> = args
        .iter()
        .map(|arg| wrap_boundary_type_at(arg, false, scope))
        .collect();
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
/// numeric/boolean/string literals that Tangi's `Type` can't carry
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
/// implicitly extending `Object`, but Tangi's interop only collects the members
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

/// Preserve null as a value; only undefined introduces Option.
fn wrap_union_boundary_at(
    parts: &[TsType],
    patch: bool,
    scope: Option<&HashMap<String, Type>>,
) -> Type {
    let has_undefined = parts.contains(&TsType::Undefined);
    let payload: Vec<&TsType> = parts
        .iter()
        .filter(|p| !matches!(p, TsType::Undefined))
        .collect();
    let inner = if payload.len() == 1 {
        wrap_boundary_type_at(payload[0], patch, scope)
    } else if payload.is_empty() {
        return Type::Undefined;
    } else if payload.len() == 2
        && let Some(result) = try_parse_result_union(&payload, scope)
    {
        result
    } else if let Some(merged) = try_merge_object_union(&payload, patch, scope) {
        merged
    } else {
        let mut members = Vec::with_capacity(payload.len());
        for part in payload {
            let member = wrap_boundary_type_at(part, patch, scope);
            if !members.contains(&member) {
                members.push(member);
            }
        }
        if members.contains(&Type::Bool)
            || (members.contains(&Type::BoolLiteral(true))
                && members.contains(&Type::BoolLiteral(false)))
        {
            let mut seen_boolean = false;
            members.retain_mut(|member| {
                if matches!(member, Type::Bool | Type::BoolLiteral(_)) {
                    if seen_boolean {
                        return false;
                    }
                    *member = Type::Bool;
                    seen_boolean = true;
                }
                true
            });
        }
        if members.len() == 1 {
            members.remove(0)
        } else {
            Type::TsUnion(members)
        }
    };
    if has_undefined {
        Type::option_of(inner)
    } else {
        inner
    }
}

/// Try to merge a union of object types into a single Record with common fields.
/// Each field's type is the union of that field across all members.
/// Returns None if any member is not an object or if there are no common fields.
///
/// Example: `{ data: A, error: null } | { data: B, error: E }` → `Record { data: A|B, error: null|E }`
fn try_merge_object_union(
    parts: &[&TsType],
    patch: bool,
    scope: Option<&HashMap<String, Type>>,
) -> Option<Type> {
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
        // A common literal tag links each alternative to its own payload.
        // Flattening it here would leave nothing to narrow in a guard.
        if !any_optional
            && field_types.iter().all(|ty| {
                matches!(
                    ty,
                    TsType::StringLiteral(_) | TsType::NumberLiteral(_) | TsType::BooleanLiteral(_)
                )
            })
            && field_types.windows(2).any(|pair| pair[0] != pair[1])
        {
            return None;
        }
        // Deduplicate identical types
        field_types.dedup();
        let merged_ts = if field_types.len() == 1 {
            field_types.remove(0)
        } else {
            TsType::Union(field_types)
        };
        let ty = wrap_boundary_type_at(&merged_ts, patch, scope);
        let merged_ty = if any_optional
            && patch
            && matches!(&merged_ts, TsType::Union(parts) if parts.contains(&TsType::Null))
        {
            Type::Settable(Arc::new(wrap_non_null_inner(&merged_ts, scope)))
        } else if any_optional {
            Type::option_of(ty.unwrap_option())
        } else {
            ty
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
fn try_parse_result_union(
    parts: &[&TsType],
    scope: Option<&HashMap<String, Type>>,
) -> Option<Type> {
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
        *slot = Some(wrap_boundary_type_at(&payload.ty, false, scope));
    }

    if let (Some(ok), Some(err)) = (ok_type, err_type) {
        Some(Type::result_of(ok, err))
    } else {
        None
    }
}

/// Extract the non-null/non-undefined inner type and wrap it.
/// For `T | null` returns wrapped T. For bare `null` returns Unit.
fn wrap_non_null_inner(ty: &TsType, scope: Option<&HashMap<String, Type>>) -> Type {
    match ty {
        // Use the same normalization as required fields: native projection can
        // supply boolean while declaration decoding supplies false | true.
        // Both must retain the same payload after optionality is removed.
        TsType::Union(parts) => {
            let payload: Vec<_> = parts
                .iter()
                .filter(|part| !matches!(part, TsType::Null | TsType::Undefined))
                .cloned()
                .collect();
            if payload.is_empty() {
                Type::Unit
            } else {
                wrap_union_boundary_at(&payload, true, scope)
            }
        }
        TsType::Null | TsType::Undefined => Type::Unit,
        other => wrap_boundary_type_at(other, true, scope),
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
#[cfg(test)]
mod required_property_tests {
    use super::*;
    #[test]
    fn required_undefined_property_retains_option_payload() {
        let ty = wrap_boundary_type(&TsType::Object(vec![super::super::ObjectField {
            name: "value".into(),
            ty: TsType::Union(vec![TsType::Primitive("string".into()), TsType::Undefined]),
            optional: false,
        }]));
        let Type::Record(fields) = ty else {
            panic!("expected record")
        };
        let (_, value) = fields.iter().find(|(name, _)| name == "value").unwrap();
        assert_eq!(*value, Type::option_of(Type::String));
    }
}
