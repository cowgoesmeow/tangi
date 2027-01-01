use crate::parser::ast::{Expr, ExprKind};

/// The target of a runtime identity test, never a structural validation.
pub(crate) fn target_name<T>(expr: &Expr<T>) -> Option<String> {
    match &expr.kind {
        ExprKind::Identifier(name) => Some(name.clone()),
        ExprKind::Null => Some("null".into()),
        ExprKind::Member { object, field } => Some(format!("{}.{field}", target_name(object)?)),
        ExprKind::Grouped(inner) => target_name(inner),
        _ => None,
    }
}

pub(crate) fn primitive_typeof(name: &str) -> Option<&'static str> {
    match name {
        "string" => Some("string"),
        "number" => Some("number"),
        "boolean" | "bool" => Some("boolean"),
        "bigint" => Some("bigint"),
        "symbol" => Some("symbol"),
        "undefined" | "unit" => Some("undefined"),
        _ => None,
    }
}
