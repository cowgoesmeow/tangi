//! Record construction shapes, shared by checking and default expansion.
use std::collections::{HashMap, HashSet};

use crate::parser::ast::{RecordEntry, RecordField, TypeDecl, TypeDef, TypeExpr, TypeExprKind};

const STRUCTURE_BUDGET: usize = 4096;

#[derive(Debug)]
pub(crate) struct ExpansionLimit;

type Lookup<'a, T> = dyn Fn(&str) -> Option<(Vec<String>, TypeDef<T>)> + 'a;

/// Bind a captured producer declaration without looking up its original bare
/// name in the consumer. Captured records keep their defaults and parameters.
pub(crate) fn binding<T: Clone>(declaration: &TypeDecl<T>, name: &str, span: crate::lexer::span::Span) -> TypeDecl<T> {
    let mut renamed = declaration.clone();
    renamed.name = name.to_owned();
    if declaration.name != name && let TypeDef::Record(entries) = &renamed.def {
        renamed.def = TypeDef::Alias(TypeExpr {
            kind: TypeExprKind::Record(entries.iter().filter_map(|entry| entry.as_field().cloned()).collect()),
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
        if let Some(factory) = factories.get(&name) { return Some(factory.clone()); }
        match lookup(&name)? {
            TypeDef::Alias(TypeExpr { kind: TypeExprKind::Named { name: target, .. }, .. }) => name = target,
            _ => return None,
        }
    }
    None
}

pub(crate) fn fields<T: Clone>(
    name: &str,
    lookup: impl Fn(&str) -> Option<(Vec<String>, TypeDef<T>)>,
) -> Option<Vec<RecordField<T>>> {
    try_fields(name, lookup).ok().flatten()
}

pub(crate) fn try_fields<T: Clone>(
    name: &str,
    lookup: impl Fn(&str) -> Option<(Vec<String>, TypeDef<T>)>,
) -> Result<Option<Vec<RecordField<T>>>, ExpansionLimit> {
    let mut remaining = STRUCTURE_BUDGET;
    named(name, &[], &lookup, &mut HashSet::new(), &mut remaining)
}

fn named<T: Clone>(
    name: &str,
    args: &[TypeExpr<T>],
    lookup: &Lookup<'_, T>,
    active: &mut HashSet<String>,
    remaining: &mut usize,
) -> Result<Option<Vec<RecordField<T>>>, ExpansionLimit> {
    charge(remaining)?;
    if active.len() >= 128 { return Err(ExpansionLimit); }
    if !active.insert(name.to_owned()) { return Ok(None); }
    let result = (|| {
        let Some((params, def)) = lookup(name) else { return Ok(None) };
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
                                kind: TypeExprKind::Named { name: spread.type_name, type_args: vec![], bounds: vec![] },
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
                            let Some(inherited) = expression(&target, lookup, active, remaining)? else { return Ok(None) };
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
        TypeExprKind::Named { name, type_args, .. } => named(name, type_args, lookup, active, remaining),
        TypeExprKind::Record(fields) => {
            charge_expr(target, remaining)?;
            Ok(Some(fields.clone()))
        }
        TypeExprKind::Intersection(parts) => {
            let mut fields = Vec::new();
            for part in parts {
                let Some(inherited) = expression(part, lookup, active, remaining)? else { return Ok(None) };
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
        TypeExprKind::Named { type_args, .. } => for arg in type_args { charge_expr(arg, remaining)?; },
        TypeExprKind::Record(fields) => for field in fields { charge_expr(&field.type_ann, remaining)?; },
        TypeExprKind::Function { params, return_type } => {
            for param in params { charge_expr(&param.type_ann, remaining)?; }
            charge_expr(return_type, remaining)?;
        }
        TypeExprKind::Array(inner) => charge_expr(inner, remaining)?,
        TypeExprKind::Tuple(parts) | TypeExprKind::Intersection(parts) => for part in parts { charge_expr(part, remaining)?; },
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
        TypeExprKind::Named { name, type_args, .. } => {
            if type_args.is_empty() && let Some(target) = args.get(name.as_str()) {
                charge_expr(target, remaining)?;
                *expr = (*target).clone();
                return Ok(());
            }
            for arg in type_args { substitute(arg, args, remaining)?; }
        }
        TypeExprKind::Record(fields) => for field in fields { substitute(&mut field.type_ann, args, remaining)?; },
        TypeExprKind::Function { params, return_type } => {
            for param in params { substitute(&mut param.type_ann, args, remaining)?; }
            substitute(return_type, args, remaining)?;
        }
        TypeExprKind::Array(inner) => substitute(inner, args, remaining)?,
        TypeExprKind::Tuple(parts) | TypeExprKind::Intersection(parts) => for part in parts { substitute(part, args, remaining)?; },
        TypeExprKind::TypeOf(_) | TypeExprKind::StringLiteral(_) => {}
    }
    Ok(())
}
