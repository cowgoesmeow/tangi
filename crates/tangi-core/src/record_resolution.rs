//! Record construction shapes, shared by checking and default expansion.
mod defaults;
pub(crate) use defaults::{InitializerError, validate_default_initializers};

use std::collections::{HashMap, HashSet};

use crate::parser::ast::{RecordEntry, RecordField, TypeDecl, TypeDef, TypeExpr, TypeExprKind};

const STRUCTURE_BUDGET: usize = 4096;

/// Capture the lexical origin before flattening and re-exporting declarations.
pub(crate) fn scope_default_initializers(decl: &mut TypeDecl, scope: &std::path::Path) {
    fn field(field: &mut RecordField, scope: &std::path::Path) {
        if field.default.is_some() {
            field.default_scope = Some(scope.to_owned());
        }
        ty(&mut field.type_ann, scope);
    }
    fn ty(value: &mut TypeExpr, scope: &std::path::Path) {
        match &mut value.kind {
            TypeExprKind::Record(fields) => {
                for value in fields {
                    field(value, scope);
                }
            }
            TypeExprKind::Intersection(parts)
            | TypeExprKind::Tuple(parts)
            | TypeExprKind::Named {
                type_args: parts, ..
            } => {
                for part in parts {
                    ty(part, scope);
                }
            }
            TypeExprKind::Array(inner) => ty(inner, scope),
            TypeExprKind::Function {
                params,
                return_type,
                ..
            } => {
                for param in params {
                    ty(&mut param.type_ann, scope);
                }
                ty(return_type, scope);
            }
            TypeExprKind::TypeOf(_) | TypeExprKind::StringLiteral(_) => {}
        }
    }
    match &mut decl.def {
        TypeDef::Record(entries) => {
            for entry in entries {
                if let RecordEntry::Field(value) = entry {
                    field(value, scope);
                }
            }
        }
        TypeDef::Alias(value) => ty(value, scope),
        TypeDef::Union(_) | TypeDef::StringLiteralUnion(_) => {}
    }
}

#[derive(Debug)]
pub(crate) struct ExpansionLimit;

type Lookup<'a, T> = dyn Fn(&str) -> Option<(Vec<String>, TypeDef<T>)> + 'a;

/// Bind a captured producer declaration without looking up its original bare
/// name in the consumer. Captured records keep their defaults and parameters.
pub(crate) fn binding<T: Clone>(
    declaration: &TypeDecl<T>,
    name: &str,
    span: crate::lexer::span::Span,
) -> TypeDecl<T> {
    let mut renamed = declaration.clone();
    renamed.name = name.to_owned();
    if declaration.name != name
        && declaration.attrs.class.is_none()
        && let TypeDef::Record(entries) = &renamed.def
    {
        renamed.def = TypeDef::Alias(TypeExpr {
            kind: TypeExprKind::Record(
                entries
                    .iter()
                    .filter_map(|entry| entry.as_field().cloned())
                    .collect(),
            ),
            span,
        });
    } else if declaration.name != name && matches!(renamed.def, TypeDef::Union(_)) {
        renamed.def = TypeDef::Alias(TypeExpr {
            kind: TypeExprKind::Named {
                name: declaration.name.clone(),
                type_args: declaration
                    .type_params
                    .iter()
                    .map(|name| TypeExpr {
                        kind: TypeExprKind::Named {
                            name: name.clone(),
                            type_args: vec![],
                            bounds: vec![],
                        },
                        span,
                    })
                    .collect(),
                bounds: vec![],
            },
            span,
        });
    }
    renamed
}

/// Intersections do not acquire a factory from an arbitrary constituent.
pub(crate) fn factory<T>(
    name: &str,
    lookup: impl Fn(&str) -> Option<TypeDef<T>>,
    factories: &HashMap<String, String>,
) -> Option<String> {
    let mut name = name.to_owned();
    let mut active = HashSet::new();
    while active.len() < 128 && active.insert(name.clone()) {
        if let Some(factory) = factories.get(&name) {
            return Some(factory.clone());
        }
        match lookup(&name)? {
            TypeDef::Alias(TypeExpr {
                kind: TypeExprKind::Named { name: target, .. },
                ..
            }) => name = target,
            _ => return None,
        }
    }
    None
}

/// Retain a producer's non-expandable outer identity through alias parameters.
pub(crate) fn nominal_binding(
    declaration: &TypeDecl,
    identities: &HashMap<String, String>,
    lookup: impl Fn(&str) -> Option<TypeDecl>,
) -> Result<Option<TypeDecl>, ExpansionLimit> {
    let span = crate::lexer::span::Span::new(0, 0, 0, 0);
    let mut target = TypeExpr {
        kind: TypeExprKind::Named {
            name: declaration.name.clone(),
            type_args: declaration
                .type_params
                .iter()
                .map(|name| TypeExpr {
                    kind: TypeExprKind::Named {
                        name: name.clone(),
                        type_args: vec![],
                        bounds: vec![],
                    },
                    span,
                })
                .collect(),
            bounds: vec![],
        },
        span,
    };
    let mut active = HashSet::new();
    let mut remaining = STRUCTURE_BUDGET;
    loop {
        charge(&mut remaining)?;
        let TypeExprKind::Named {
            name, type_args, ..
        } = &mut target.kind
        else {
            return Ok(None);
        };
        if active.len() >= 128 || !active.insert(name.clone()) {
            return Ok(None);
        }
        let Some(source) = lookup(name) else {
            return Ok(None);
        };
        if identities.contains_key(name) || name.contains("::") {
            if let Some(identity) = identities.get(name) {
                name.clone_from(identity);
            }
            let parameters = declaration.type_params.iter().map(String::as_str).collect();
            for arg in type_args {
                capture_expr(
                    arg,
                    &|name| {
                        if identities.contains_key(name) || name.contains("::") {
                            None
                        } else {
                            lookup(name)
                        }
                    },
                    &parameters,
                    &mut HashSet::new(),
                    &mut remaining,
                )?;
            }
            let mut captured = declaration.clone();
            captured.opaque |= source.opaque;
            captured.def = TypeDef::Alias(target);
            return Ok(Some(captured));
        }
        let TypeDef::Alias(mut alias) = source.def else {
            return Ok(None);
        };
        let substitutions = source
            .type_params
            .iter()
            .map(String::as_str)
            .zip(type_args.iter())
            .collect();
        substitute(&mut alias, &substitutions, &mut remaining)?;
        target = alias;
    }
}
pub(crate) fn has_struct_constructor_or<'a, T: 'a>(
    name: &'a str,
    lookup: impl Fn(&str) -> Option<&'a TypeDecl<T>>,
    known: impl Fn(&str) -> bool,
) -> bool {
    let mut name = name;
    let mut active = HashSet::new();
    while active.len() < 128 && active.insert(name) {
        if known(name) {
            return true;
        }
        let Some(decl) = lookup(name) else {
            return false;
        };
        if decl.opaque || decl.attrs.brand {
            return false;
        }
        match &decl.def {
            TypeDef::Record(_) => return true,
            TypeDef::Alias(TypeExpr {
                kind: TypeExprKind::Named { name: target, .. },
                ..
            }) => name = target,
            _ => return false,
        }
    }
    false
}

pub(crate) fn owner(name: &str, lookup: impl Fn(&str) -> Option<TypeDef>) -> Option<String> {
    let mut name = name.to_owned();
    let mut active = HashSet::new();
    while active.len() < 128 && active.insert(name.clone()) {
        match lookup(&name)? {
            TypeDef::Record(_) => return Some(name),
            // A bare owner cannot represent a specialization. Keep the
            // checked alias so field reads still substitute its arguments.
            TypeDef::Alias(TypeExpr {
                kind:
                    TypeExprKind::Named {
                        name: target,
                        type_args,
                        ..
                    },
                ..
            }) if type_args.is_empty() => name = target,
            _ => return None,
        }
    }
    None
}

pub(crate) fn display_name(name: &str) -> &str {
    name.rsplit("::").next().unwrap_or(name)
}

pub(crate) fn is_scoped_alias<T>(definition: &TypeDef<T>) -> bool {
    matches!(definition, TypeDef::Alias(TypeExpr { kind: TypeExprKind::Named { name, .. }, .. }) if name.contains("::"))
}

/// Capture the complete field contract in the producer's namespace. Nested
/// aliases and records must not retain names that a consumer can redefine.
/// Opaque outer aliases keep their boundary instead of becoming structural.
pub(crate) fn capture<T: Clone>(
    declaration: &TypeDecl<T>,
    lookup: impl Fn(&str) -> Option<TypeDecl<T>>,
) -> Result<Option<TypeDecl<T>>, ExpansionLimit> {
    if matches!(declaration.def, TypeDef::StringLiteralUnion(_)) {
        return Ok(Some(declaration.clone()));
    }
    let span = match &declaration.def {
        TypeDef::Alias(target) => target.span,
        TypeDef::Record(entries) => entries.first().map_or(
            crate::lexer::span::Span::new(0, 0, 0, 0),
            |entry| match entry {
                RecordEntry::Field(field) => field.span,
                RecordEntry::Spread(spread) => spread.span,
            },
        ),
        _ => return Ok(None),
    };
    let mut target = TypeExpr {
        kind: TypeExprKind::Named {
            name: declaration.name.clone(),
            type_args: declaration
                .type_params
                .iter()
                .map(|name| TypeExpr {
                    kind: TypeExprKind::Named {
                        name: name.clone(),
                        type_args: vec![],
                        bounds: vec![],
                    },
                    span,
                })
                .collect(),
            bounds: vec![],
        },
        span,
    };
    let parameters: HashSet<_> = declaration.type_params.iter().map(String::as_str).collect();
    let mut remaining = STRUCTURE_BUDGET;
    let opaque = capture_expr(
        &mut target,
        &lookup,
        &parameters,
        &mut HashSet::new(),
        &mut remaining,
    )?;
    let mut captured = declaration.clone();
    if opaque {
        captured.opaque = true;
    } else if matches!(declaration.def, TypeDef::Alias(_)) {
        captured.def = TypeDef::Alias(target);
    } else if let TypeExprKind::Record(fields) = target.kind {
        captured.def = TypeDef::Record(
            fields
                .into_iter()
                .map(|field| RecordEntry::Field(Box::new(field)))
                .collect(),
        );
    } else {
        return Ok(None);
    }
    Ok(Some(captured))
}

// Once a producer's literal catalog is captured, retain only the requested
// column. Otherwise every intermediate record embeds the entire table for
// each reference. Leave computed keys and missing fields to the checker.
fn literal_column<T: Clone>(args: &[TypeExpr<T>]) -> Option<TypeExprKind<T>> {
    fn wrapped<'a, T>(ty: &'a TypeExpr<T>, wrapper: &str) -> Option<&'a TypeExprKind<T>> {
        let TypeExprKind::Named {
            name, type_args, ..
        } = &ty.kind
        else {
            return None;
        };
        let [inner] = type_args.as_slice() else {
            return None;
        };
        (name == wrapper).then_some(&inner.kind)
    }

    let [element, key] = args else { return None };
    let TypeExprKind::StringLiteral(key) = &key.kind else {
        return None;
    };
    let TypeExprKind::Named {
        name, type_args, ..
    } = &element.kind
    else {
        return None;
    };
    if name != "ElementOf" {
        return None;
    }
    let [catalog] = type_args.as_slice() else {
        return None;
    };
    let TypeExprKind::Tuple(rows) = wrapped(catalog, "Readonly")? else {
        return None;
    };
    let mut keys = HashSet::new();
    let mut values = Vec::new();
    for row in rows {
        let TypeExprKind::Record(fields) = wrapped(row, "Readonly")? else {
            return None;
        };
        let field = &fields.iter().find(|field| &field.name == key)?.type_ann;
        let TypeExprKind::StringLiteral(value) = &field.kind else {
            return None;
        };
        if keys.insert(value) {
            values.push(field.clone());
        }
    }
    match values.len() {
        0 => None,
        1 => Some(values.remove(0).kind),
        _ => Some(TypeExprKind::Named {
            name: "OneOf".to_owned(),
            type_args: values,
            bounds: Vec::new(),
        }),
    }
}

fn capture_expr<T: Clone>(
    target: &mut TypeExpr<T>,
    lookup: &impl Fn(&str) -> Option<TypeDecl<T>>,
    parameters: &HashSet<&str>,
    active: &mut HashSet<String>,
    remaining: &mut usize,
) -> Result<bool, ExpansionLimit> {
    charge(remaining)?;
    match &mut target.kind {
        TypeExprKind::Named {
            name, type_args, ..
        } => {
            for arg in type_args.iter_mut() {
                capture_expr(arg, lookup, parameters, active, remaining)?;
            }
            if name == "__Indexed"
                && let Some(column) = literal_column(type_args)
            {
                target.kind = column;
                return Ok(false);
            }
            if parameters.contains(name.as_str()) || active.contains(name) {
                return Ok(false);
            }
            let Some(declaration) = lookup(name) else {
                return Ok(false);
            };
            if declaration.opaque {
                return Ok(true);
            }
            if active.len() >= 128 {
                return Err(ExpansionLimit);
            }
            let name = name.clone();
            let substitutions: HashMap<_, _> = declaration
                .type_params
                .iter()
                .map(String::as_str)
                .zip(type_args.iter())
                .collect();
            let mut expanded = match declaration.def {
                TypeDef::Alias(mut alias) => {
                    substitute(&mut alias, &substitutions, remaining)?;
                    alias
                }
                TypeDef::Record(_) => {
                    let Some(fields) = named(
                        &name,
                        type_args,
                        &|name| {
                            lookup(name)
                                .filter(|decl| !decl.opaque)
                                .map(|decl| (decl.type_params, decl.def))
                        },
                        &mut HashSet::new(),
                        remaining,
                    )?
                    else {
                        return Ok(false);
                    };
                    TypeExpr {
                        kind: TypeExprKind::Record(fields),
                        span: target.span,
                    }
                }
                TypeDef::StringLiteralUnion(values) => TypeExpr {
                    kind: TypeExprKind::Named {
                        name: "OneOf".to_owned(),
                        type_args: values
                            .into_iter()
                            .map(|value| TypeExpr {
                                kind: TypeExprKind::StringLiteral(value),
                                span: target.span,
                            })
                            .collect(),
                        bounds: Vec::new(),
                    },
                    span: target.span,
                },
                TypeDef::Union(_) => return Ok(false),
            };
            active.insert(name.clone());
            let opaque = capture_expr(&mut expanded, lookup, parameters, active, remaining)?;
            active.remove(&name);
            *target = expanded;
            return Ok(opaque);
        }
        TypeExprKind::Record(fields) => {
            for field in fields {
                capture_expr(&mut field.type_ann, lookup, parameters, active, remaining)?;
            }
        }
        TypeExprKind::Function {
            params,
            return_type,
            type_params,
        } => {
            let mut parameters = parameters.clone();
            parameters.extend(type_params.iter().map(|p| p.name.as_str()));
            for param in params {
                capture_expr(&mut param.type_ann, lookup, &parameters, active, remaining)?;
            }
            capture_expr(return_type, lookup, &parameters, active, remaining)?;
        }
        TypeExprKind::Array(inner) => {
            capture_expr(inner, lookup, parameters, active, remaining)?;
        }
        TypeExprKind::Tuple(parts) => {
            for part in parts {
                capture_expr(part, lookup, parameters, active, remaining)?;
            }
        }
        TypeExprKind::Intersection(parts) => {
            let mut opaque = false;
            for part in parts.iter_mut() {
                opaque |= capture_expr(part, lookup, parameters, active, remaining)?;
            }
            if opaque {
                return Ok(true);
            }
            if let Some(fields) = flatten_intersection(parts) {
                target.kind = TypeExprKind::Record(fields);
            }
        }
        TypeExprKind::TypeOf(_) | TypeExprKind::StringLiteral(_) => {}
    }
    Ok(false)
}

fn flatten_intersection<T>(parts: &mut Vec<TypeExpr<T>>) -> Option<Vec<RecordField<T>>> {
    if !parts
        .iter()
        .all(|part| matches!(part.kind, TypeExprKind::Record(_)))
    {
        return None;
    }
    let mut fields = Vec::new();
    for part in std::mem::take(parts) {
        if let TypeExprKind::Record(inherited) = part.kind {
            fields.extend(inherited);
        }
    }
    Some(fields)
}

pub(crate) fn fields<T: Clone + PartialEq>(
    name: &str,
    lookup: impl Fn(&str) -> Option<(Vec<String>, TypeDef<T>)>,
) -> Option<Vec<RecordField<T>>> {
    try_fields(name, lookup).ok().flatten()
}

/// The checker has already compared initializer contracts. Lowering may have
/// replaced the same initializer with calls through differently named imports;
/// coalesce those without reinterpreting their generated spelling.
pub(crate) fn fields_for_emission<T: Clone + PartialEq>(
    name: &str,
    lookup: impl Fn(&str) -> Option<(Vec<String>, TypeDef<T>)>,
) -> Option<Vec<RecordField<T>>> {
    resolve_fields(name, lookup, false).ok().flatten()
}

pub(crate) enum FieldError {
    Limit,
    ConflictingDefault(String),
}

pub(crate) fn try_fields<T: Clone + PartialEq>(
    name: &str,
    lookup: impl Fn(&str) -> Option<(Vec<String>, TypeDef<T>)>,
) -> Result<Option<Vec<RecordField<T>>>, FieldError> {
    resolve_fields(name, lookup, true)
}

fn resolve_fields<T: Clone + PartialEq>(
    name: &str,
    lookup: impl Fn(&str) -> Option<(Vec<String>, TypeDef<T>)>,
    validate_defaults: bool,
) -> Result<Option<Vec<RecordField<T>>>, FieldError> {
    let mut remaining = STRUCTURE_BUDGET;
    let Some(mut fields) = named(name, &[], &lookup, &mut HashSet::new(), &mut remaining)
        .map_err(|_| FieldError::Limit)?
    else {
        return Ok(None);
    };
    // Intersections and diamond inheritance can reach the same initializer
    // more than once. Reject disagreement before inserting any default.
    let mut defaults = HashMap::new();
    let mut duplicates = Vec::new();
    for (index, field) in fields.iter().enumerate() {
        let Some(default) = &field.default else {
            continue;
        };
        if let Some((previous, scope)) =
            defaults.insert(&field.name, (&default.kind, &field.default_scope))
        {
            let literal = matches!(
                default.kind,
                crate::parser::ast::ExprKind::Number(_)
                    | crate::parser::ast::ExprKind::String(_)
                    | crate::parser::ast::ExprKind::Bool(_)
                    | crate::parser::ast::ExprKind::Null
                    | crate::parser::ast::ExprKind::Unit
                    | crate::parser::ast::ExprKind::Unchanged
            );
            if validate_defaults
                && (previous != &default.kind || (!literal && scope != &field.default_scope))
            {
                return Err(FieldError::ConflictingDefault(field.name.clone()));
            }
            duplicates.push(index);
        }
    }
    if !duplicates.is_empty() {
        let mut duplicates = duplicates.into_iter().peekable();
        let mut index = 0;
        fields.retain(|_| {
            let keep = duplicates.next_if_eq(&index).is_none();
            index += 1;
            keep
        });
    }
    Ok(Some(fields))
}

fn named<T: Clone>(
    name: &str,
    args: &[TypeExpr<T>],
    lookup: &Lookup<'_, T>,
    active: &mut HashSet<String>,
    remaining: &mut usize,
) -> Result<Option<Vec<RecordField<T>>>, ExpansionLimit> {
    charge(remaining)?;
    if active.len() >= 128 {
        return Err(ExpansionLimit);
    }
    if !active.insert(name.to_owned()) {
        return Ok(None);
    }
    let result = (|| {
        let Some((params, def)) = lookup(name) else {
            return Ok(None);
        };
        // Borrow arguments: cloning here would duplicate an already-expanded
        // tree before its size had been charged to the shared budget.
        let substitutions: HashMap<_, _> = params.iter().map(String::as_str).zip(args).collect();
        match def {
            TypeDef::Record(entries) => {
                let mut fields = Vec::new();
                for entry in entries {
                    match entry {
                        RecordEntry::Field(mut field) => {
                            substitute(&mut field.type_ann, &substitutions, remaining)?;
                            fields.push(*field);
                        }
                        RecordEntry::Spread(spread) => {
                            let mut target = spread.type_expr.unwrap_or(TypeExpr {
                                kind: TypeExprKind::Named {
                                    name: spread.type_name,
                                    type_args: vec![],
                                    bounds: vec![],
                                },
                                span: spread.span,
                            });
                            substitute(&mut target, &substitutions, remaining)?;
                            // A recursive spread contributes no new fields.
                            // Declaration validation diagnoses the cycle; retain
                            // independently declared omission contracts.
                            if let TypeExprKind::Named { name, .. } = &target.kind
                                && active.contains(name)
                            {
                                continue;
                            }
                            let Some(inherited) = expression(&target, lookup, active, remaining)?
                            else {
                                return Ok(None);
                            };
                            fields.extend(inherited);
                        }
                    }
                }
                Ok(Some(fields))
            }
            TypeDef::Alias(mut target) => {
                substitute(&mut target, &substitutions, remaining)?;
                expression(&target, lookup, active, remaining)
            }
            _ => Ok(None),
        }
    })();
    active.remove(name);
    result
}

fn expression<T: Clone>(
    target: &TypeExpr<T>,
    lookup: &Lookup<'_, T>,
    active: &mut HashSet<String>,
    remaining: &mut usize,
) -> Result<Option<Vec<RecordField<T>>>, ExpansionLimit> {
    match &target.kind {
        TypeExprKind::Named {
            name, type_args, ..
        } => named(name, type_args, lookup, active, remaining),
        TypeExprKind::Record(fields) => {
            charge_expr(target, remaining)?;
            Ok(Some(fields.clone()))
        }
        TypeExprKind::Intersection(parts) => {
            let mut fields = Vec::new();
            for part in parts {
                let Some(inherited) = expression(part, lookup, active, remaining)? else {
                    return Ok(None);
                };
                fields.extend(inherited);
            }
            Ok(Some(fields))
        }
        _ => Ok(None),
    }
}

fn charge(remaining: &mut usize) -> Result<(), ExpansionLimit> {
    *remaining = remaining.checked_sub(1).ok_or(ExpansionLimit)?;
    Ok(())
}

fn charge_expr<T>(expr: &TypeExpr<T>, remaining: &mut usize) -> Result<(), ExpansionLimit> {
    charge(remaining)?;
    match &expr.kind {
        TypeExprKind::Named { type_args, .. } => {
            for arg in type_args {
                charge_expr(arg, remaining)?;
            }
        }
        TypeExprKind::Record(fields) => {
            for field in fields {
                charge_expr(&field.type_ann, remaining)?;
            }
        }
        TypeExprKind::Function {
            params,
            return_type,
            ..
        } => {
            for param in params {
                charge_expr(&param.type_ann, remaining)?;
            }
            charge_expr(return_type, remaining)?;
        }
        TypeExprKind::Array(inner) => charge_expr(inner, remaining)?,
        TypeExprKind::Tuple(parts) | TypeExprKind::Intersection(parts) => {
            for part in parts {
                charge_expr(part, remaining)?;
            }
        }
        TypeExprKind::TypeOf(_) | TypeExprKind::StringLiteral(_) => {}
    }
    Ok(())
}

fn substitute<T: Clone>(
    expr: &mut TypeExpr<T>,
    args: &HashMap<&str, &TypeExpr<T>>,
    remaining: &mut usize,
) -> Result<(), ExpansionLimit> {
    charge(remaining)?;
    match &mut expr.kind {
        TypeExprKind::Named {
            name, type_args, ..
        } => {
            if type_args.is_empty()
                && let Some(target) = args.get(name.as_str())
            {
                charge_expr(target, remaining)?;
                *expr = (*target).clone();
                return Ok(());
            }
            for arg in type_args {
                substitute(arg, args, remaining)?;
            }
        }
        TypeExprKind::Record(fields) => {
            for field in fields {
                substitute(&mut field.type_ann, args, remaining)?;
            }
        }
        TypeExprKind::Function {
            params,
            return_type,
            type_params,
        } => {
            let args = args
                .iter()
                .filter(|(name, _)| !type_params.iter().any(|p| p.name == **name))
                .map(|(name, ty)| (*name, *ty))
                .collect();
            for param in params {
                substitute(&mut param.type_ann, &args, remaining)?;
            }
            substitute(return_type, &args, remaining)?;
        }
        TypeExprKind::Array(inner) => substitute(inner, args, remaining)?,
        TypeExprKind::Tuple(parts) | TypeExprKind::Intersection(parts) => {
            for part in parts {
                substitute(part, args, remaining)?;
            }
        }
        TypeExprKind::TypeOf(_) | TypeExprKind::StringLiteral(_) => {}
    }
    Ok(())
}
