//! The finite runtime shapes accepted by `parse`, shared by checking and emission.
use crate::checker::{Type, simple_resolve_type_expr};
use crate::parser::ast::{RecordEntry, TypeDef, TypeExpr, TypeExprKind};

pub(crate) fn expression_type<T>(expr: &TypeExpr<T>) -> Type {
    match &expr.kind {
        TypeExprKind::StringLiteral(value) => Type::StringLiteral(value.clone()),
        TypeExprKind::Named {
            name, type_args, ..
        } if name == "OneOf" => Type::TsUnion(type_args.iter().map(expression_type).collect()),
        TypeExprKind::Named { name, .. } if name == "unknown" => Type::Unknown,
        TypeExprKind::Array(inner) => Type::Array(std::sync::Arc::new(expression_type(inner))),
        TypeExprKind::Record(fields) => Type::Record(
            fields
                .iter()
                .map(|f| (f.name.clone(), expression_type(&f.type_ann)))
                .collect(),
        ),
        TypeExprKind::Tuple(items) => Type::Tuple(items.iter().map(expression_type).collect()),
        TypeExprKind::Named {
            name, type_args, ..
        } if name == "Array" || name == "Option" || name == "Settable" => {
            let inner = type_args
                .first()
                .map(expression_type)
                .unwrap_or(Type::Unknown);
            match name.as_str() {
                "Array" => Type::Array(std::sync::Arc::new(inner)),
                "Option" => Type::option_of(inner),
                _ => Type::Settable(std::sync::Arc::new(inner)),
            }
        }
        TypeExprKind::TypeOf(_) | TypeExprKind::Intersection(_) => Type::Error,
        _ => simple_resolve_type_expr(expr),
    }
}

pub(crate) fn definition_type<T>(def: &TypeDef<T>) -> Option<Type> {
    match def {
        TypeDef::Alias(expr) => Some(expression_type(expr)),
        TypeDef::StringLiteralUnion(items) => Some(Type::TsUnion(
            items.iter().cloned().map(Type::StringLiteral).collect(),
        )),
        TypeDef::Record(entries) => {
            let mut fields = Vec::new();
            for entry in entries {
                match entry {
                    RecordEntry::Field(f) => {
                        fields.push((f.name.clone(), expression_type(&f.type_ann)))
                    }
                    // Spreads are expanded by the same named-type walker below.
                    RecordEntry::Spread(s) => {
                        fields.push((String::new(), Type::Named(s.type_name.clone())))
                    }
                }
            }
            Some(Type::Record(fields))
        }
        TypeDef::Union(_) => None,
    }
}

pub(crate) fn finite_type(ty: &Type, lookup: &impl Fn(&str) -> Option<Type>) -> Option<Type> {
    fn walk(
        ty: &Type,
        lookup: &impl Fn(&str) -> Option<Type>,
        active: &mut Vec<String>,
    ) -> Option<Type> {
        Some(match ty.resolved() {
            Type::Named(name) => {
                if active.contains(&name) {
                    return None;
                }
                active.push(name.clone());
                let result = walk(&lookup(&name)?, lookup, active);
                active.pop();
                return result;
            }
            Type::Opaque { base, .. } => return walk(&base, lookup, active),
            Type::Array(inner) => Type::Array(std::sync::Arc::new(walk(&inner, lookup, active)?)),
            Type::Tuple(items) => Type::Tuple(
                items
                    .iter()
                    .map(|t| walk(t, lookup, active))
                    .collect::<Option<_>>()?,
            ),
            Type::Record(fields) => {
                let mut result = Vec::new();
                for (name, ty) in fields {
                    let ty = walk(&ty, lookup, active)?;
                    if name.is_empty() {
                        let Type::Record(spread) = ty else {
                            return None;
                        };
                        result.extend(spread);
                    } else {
                        result.push((name, ty));
                    }
                }
                Type::Record(result)
            }
            Type::Settable(inner) => {
                Type::Settable(std::sync::Arc::new(walk(&inner, lookup, active)?))
            }
            ty @ Type::Union { .. } => {
                return ty
                    .option_inner()
                    .and_then(|inner| walk(inner, lookup, active))
                    .map(Type::option_of);
            }
            Type::TsUnion(items) if items.len() == 2 && items.contains(&Type::Null) => {
                let Some(other) = items.iter().find(|ty| !matches!(ty, Type::Null)) else {
                    return Some(Type::Null);
                };
                match walk(other, lookup, active)? {
                    Type::Null => Type::Null,
                    other => Type::TsUnion(vec![other, Type::Null]),
                }
            }
            Type::TsUnion(items)
                if !items.is_empty()
                    && items.iter().all(|t| matches!(t, Type::StringLiteral(_))) =>
            {
                Type::TsUnion(items)
            }
            ty @ (Type::String
            | Type::StringLiteral(_)
            | Type::Number
            | Type::Bool
            | Type::Unknown
            | Type::Unit
            | Type::Null
            | Type::Undefined
            | Type::Never) => ty,
            _ => return None,
        })
    }
    walk(ty, lookup, &mut Vec::new())
}
