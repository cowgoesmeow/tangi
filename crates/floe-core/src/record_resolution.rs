//! Record construction shapes, shared by checking and default expansion.
use std::collections::{HashMap, HashSet};
use crate::parser::ast::{RecordEntry, RecordField, TypeDef, TypeExpr, TypeExprKind};

/// A renamed binding is an alias, never a fresh nominal declaration.
pub(crate) fn binding<T: Clone>(
    declaration: &crate::parser::ast::TypeDecl<T>,
    name: &str,
    span: crate::lexer::span::Span,
) -> crate::parser::ast::TypeDecl<T> {
    let mut renamed = declaration.clone();
    if declaration.name != name {
        renamed.name = name.to_owned();
        renamed.def = TypeDef::Alias(TypeExpr {
            kind: TypeExprKind::Named {
                name: declaration.name.clone(),
                type_args: declaration.type_params.iter().map(|name| TypeExpr {
                    kind: TypeExprKind::Named { name: name.clone(), type_args: vec![], bounds: vec![] },
                    span,
                }).collect(),
                bounds: vec![],
            },
            span,
        });
    }
    renamed
}

pub(crate) fn fields<T: Clone>(
    name: &str,
    lookup: impl Fn(&str) -> Option<(Vec<String>, TypeDef<T>)>,
) -> Option<Vec<RecordField<T>>> {
    fn named<T: Clone>(name: &str, args: &[TypeExpr<T>], lookup: &impl Fn(&str) -> Option<(Vec<String>, TypeDef<T>)>, active: &mut HashSet<String>) -> Option<Vec<RecordField<T>>> {
        if active.len() >= 128 || !active.insert(name.to_owned()) { return None; }
        let result = (|| {
            let (params, def) = lookup(name)?;
            let substitutions: HashMap<_, _> = params.into_iter().zip(args.iter().cloned()).collect();
            match def {
                TypeDef::Record(entries) => {
                    let mut fields = Vec::new();
                    for entry in entries {
                        match entry {
                            RecordEntry::Field(mut field) => {
                                substitute(&mut field.type_ann, &substitutions);
                                fields.push(*field);
                            }
                            RecordEntry::Spread(spread) => {
                                let mut target = spread.type_expr.unwrap_or(TypeExpr { kind: TypeExprKind::Named { name: spread.type_name, type_args: vec![], bounds: vec![] }, span: spread.span });
                                substitute(&mut target, &substitutions);
                                fields.extend(expression(&target, lookup, active)?);
                            }
                        }
                    }
                    Some(fields)
                }
                TypeDef::Alias(mut target) => {
                    substitute(&mut target, &substitutions);
                    expression(&target, lookup, active)
                }
                _ => None,
            }
        })();
        active.remove(name);
        result
    }
    fn expression<T: Clone>(target: &TypeExpr<T>, lookup: &impl Fn(&str) -> Option<(Vec<String>, TypeDef<T>)>, active: &mut HashSet<String>) -> Option<Vec<RecordField<T>>> {
        match &target.kind {
            TypeExprKind::Named { name, type_args, .. } => named(name, type_args, lookup, active),
            TypeExprKind::Record(fields) => Some(fields.clone()),
            TypeExprKind::Intersection(parts) => {
                let mut fields = Vec::new();
                for part in parts { fields.extend(expression(part, lookup, active)?); }
                Some(fields)
            }
            _ => None,
        }
    }
    named(name, &[], &lookup, &mut HashSet::new())
}

fn substitute<T: Clone>(expr: &mut TypeExpr<T>, args: &HashMap<String, TypeExpr<T>>) {
    match &mut expr.kind {
        TypeExprKind::Named { name, type_args, .. } => {
            if type_args.is_empty() && let Some(target) = args.get(name) {
                *expr = target.clone();
                return;
            }
            for arg in type_args { substitute(arg, args); }
        }
        TypeExprKind::Record(fields) => for field in fields { substitute(&mut field.type_ann, args); },
        TypeExprKind::Function { params, return_type } => {
            for param in params { substitute(&mut param.type_ann, args); }
            substitute(return_type, args);
        }
        TypeExprKind::Array(inner) => substitute(inner, args),
        TypeExprKind::Tuple(parts) | TypeExprKind::Intersection(parts) => for part in parts { substitute(part, args); },
        TypeExprKind::TypeOf(_) | TypeExprKind::StringLiteral(_) => {}
    }
}
