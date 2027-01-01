use std::sync::Arc;

use super::{Checker, ErrorCode, Expr, ExprKind, Type};

impl Type {
    /// A shallow write restriction. Child values retain their own permissions.
    pub fn readonly(inner: Type) -> Type {
        if inner.readonly_inner().is_some() {
            inner
        } else {
            Type::Applied {
                name: "Readonly".into(),
                args: vec![inner].into(),
            }
        }
    }

    pub fn readonly_inner(&self) -> Option<&Type> {
        match self {
            Type::Applied { name, args } if name == "Readonly" => args.first(),
            _ => None,
        }
    }

    pub fn readonly_field(inner: Type) -> Type {
        Type::Applied {
            name: "__ReadonlyField".into(),
            args: vec![inner].into(),
        }
    }

    pub fn readonly_field_inner(&self) -> Option<&Type> {
        match self {
            Type::Applied { name, args } if name == "__ReadonlyField" => args.first(),
            _ => None,
        }
    }

    pub(crate) fn without_readonly(&self) -> &Type {
        self.readonly_inner().unwrap_or(self)
    }
}

impl Checker {
    pub(super) fn check_readonly_literal(&mut self, expr: &Expr) -> Type {
        if !matches!(
            expr.kind,
            ExprKind::Array(_)
                | ExprKind::Tuple(_)
                | ExprKind::Object(_)
                | ExprKind::String(_)
                | ExprKind::Number(_)
                | ExprKind::Bool(_)
                | ExprKind::Null
                | ExprKind::Grouped(_)
                | ExprKind::Unary {
                    op: super::UnaryOp::Neg,
                    ..
                }
        ) {
            self.emit_error(
                "readonly requires a literal",
                expr.span,
                ErrorCode::TypeMismatch,
                "use a Readonly type annotation for an existing value",
            );
        }
        let ty = self.check_expr_with_expected(expr, None);
        let exact = self.readonly_literal_type(expr, &ty);
        self.expr_types.insert(expr.id, Arc::new(exact.clone()));
        exact
    }

    fn readonly_literal_type(&self, expr: &Expr, inferred: &Type) -> Type {
        match &expr.kind {
            ExprKind::String(value) => Type::StringLiteral(value.clone()),
            ExprKind::Number(value) => Type::NumberLiteral(value.clone()),
            ExprKind::Bool(value) => Type::BoolLiteral(*value),
            ExprKind::Unary {
                op: super::UnaryOp::Neg,
                operand,
            } if matches!(operand.kind, ExprKind::Number(_)) => {
                let ExprKind::Number(number) = &operand.kind else {
                    unreachable!()
                };
                Type::NumberLiteral(format!("-{number}"))
            }
            ExprKind::Grouped(inner) => self.readonly_literal_type(inner, inferred),
            ExprKind::Array(items) | ExprKind::Tuple(items) => Type::readonly(Type::Tuple(
                items
                    .iter()
                    .map(|item| {
                        let ty = self
                            .expr_types
                            .get(&item.id)
                            .map(|ty| ty.as_ref())
                            .unwrap_or(&Type::Error);
                        self.readonly_literal_type(item, ty)
                    })
                    .collect(),
            )),
            ExprKind::Object(fields) => Type::readonly(Type::Record(
                fields
                    .iter()
                    .map(|(name, value)| {
                        let ty = self
                            .expr_types
                            .get(&value.id)
                            .map(|ty| ty.as_ref())
                            .unwrap_or(&Type::Error);
                        (name.clone(), self.readonly_literal_type(value, ty))
                    })
                    .collect(),
            )),
            _ => inferred.clone(),
        }
    }

    pub(super) fn check_collection_write(&mut self, place: &Expr, value: &Expr) {
        let (receiver, expected) = match &place.kind {
            ExprKind::Index { object, index } => {
                let receiver = self.check_expr_with_expected(object, None);
                let concrete = self.resolve_type_to_concrete(&receiver);
                let indexed = self.check_expr_with_expected(place, None);
                let expected = match concrete.without_readonly() {
                    Type::Array(inner) => (**inner).clone(),
                    Type::Tuple(_) => indexed,
                    Type::RecordMap { value, .. } => (**value).clone(),
                    _ => Type::Error,
                };
                let known_binding = if let ExprKind::Identifier(name) = &object.kind {
                    self.env.lookup_def_span(name)
                } else {
                    None
                };
                let known_length = match &object.kind {
                    ExprKind::Array(items) => Some(items.len()),
                    _ => known_binding.and_then(|span| self.collection_lengths.get(&span).copied()),
                };
                if matches!(concrete.without_readonly(), Type::Array(_))
                    && let (ExprKind::Number(raw), Some(length)) = (&index.kind, known_length)
                    && let Ok(index) = raw.parse::<usize>()
                {
                    if index > length {
                        self.emit_warning_with_help(
                            "array write creates empty slots",
                            place.span,
                            ErrorCode::SparseArrayWrite,
                            "index exceeds the known array length",
                            "append at the current length or use push to keep the array dense",
                        );
                    }
                    if let Some(binding) = known_binding {
                        if let Some(length) = index.checked_add(1) {
                            self.collection_lengths
                                .insert(binding, length.max(known_length.unwrap()));
                        }
                    }
                }
                (concrete, expected)
            }
            ExprKind::Member { object, field } => {
                let receiver = self.check_expr_with_expected(object, None);
                let concrete = self.resolve_type_to_concrete(&receiver);
                let expected = match concrete.without_readonly() {
                    Type::Record(fields) => fields
                        .iter()
                        .find(|(name, _)| name == field)
                        .map(|(_, ty)| ty.clone()),
                    Type::Tuple(fields) => field
                        .parse::<usize>()
                        .ok()
                        .and_then(|index| fields.get(index).cloned()),
                    _ => None,
                };
                let expected =
                    expected.unwrap_or_else(|| self.check_expr_with_expected(place, None));
                // Attach a type to the place even when its field was resolved directly.
                self.expr_types.insert(place.id, Arc::new(expected.clone()));
                (concrete, expected)
            }
            _ => {
                self.emit_error(
                    "invalid assignment target",
                    place.span,
                    ErrorCode::InvalidAssignment,
                    "assign to a binding, field, or indexed element",
                );
                self.check_expr(value);
                return;
            }
        };
        if receiver.readonly_inner().is_some() || expected.readonly_field_inner().is_some() {
            self.emit_error(
                "cannot write through a readonly value",
                place.span,
                ErrorCode::InvalidAssignment,
                "this assignment target is readonly",
            );
        }
        let expected = expected.readonly_field_inner().unwrap_or(&expected).clone();
        let expected = expected.mutation_payload().cloned().unwrap_or(expected);
        let actual = self.check_expr_with_expected(value, Some(expected.clone()));
        if !self.types_compatible(&expected, &actual) {
            self.emit_error(
                format!("cannot assign `{actual}` to `{expected}`"),
                value.span,
                ErrorCode::TypeMismatch,
                "incompatible element or field value",
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{diagnostic::Severity, parser::Parser};

    fn diagnostics(source: &str) -> Vec<crate::diagnostic::Diagnostic> {
        let program = Parser::new(source)
            .parse_program()
            .expect("parse collections");
        Checker::new().check(&program)
    }

    #[test]
    fn collections_and_tuples_support_checked_writes() {
        let errors = diagnostics(
            "struct User { readonly id: number, name: string }\nexport fn update() { const xs = [1, 2]\nxs[0] = 3\nconst pair: [string, number] = [\"a\", 1]\npair[1] = 2\nconst user = User { id: 1, name: \"old\" }\nuser.name = \"new\"\nconst map: Map<string, number> = Map.empty()\nmap.set(\"a\", 1)\nconst set: Set<number> = Set.empty()\nset.add(1)\nxs }",
        );
        assert!(
            !errors.iter().any(|d| d.severity == Severity::Error),
            "{errors:?}"
        );
    }

    #[test]
    fn readonly_targets_and_tuple_bounds_reject_writes() {
        for source in [
            "export fn update(xs: ReadonlyArray<number>) { xs[0] = 2 }",
            "export fn update() { const xs = readonly [1, 2]\nxs[0] = 2 }",
            "struct User { readonly id: number }\nexport fn update(user: User) { user.id = 2 }",
            "export fn update(pair: [number, number]) { pair[2] = 2 }",
            "export fn update(xs: ReadonlyMap<string, number>) { xs.set(\"a\", 1) }",
            "export fn update(xs: ReadonlySet<number>) { xs.add(1) }",
        ] {
            let errors = diagnostics(source);
            assert!(
                errors.iter().any(|d| d.severity == Severity::Error),
                "{source}: {errors:?}"
            );
        }
    }

    #[test]
    fn pure_array_functions_accept_readonly_literals_and_preserve_elements() {
        let errors = diagnostics(
            "export const xs = readonly [1, 2]\nexport const total: number = Array.sum(xs)\nexport const mapped: Array<number> = Array.map(xs, (x) => x + 1)\nexport const value: 1 | 2 = xs[0]",
        );
        assert!(
            !errors.iter().any(|d| d.severity == Severity::Error),
            "{errors:?}"
        );
    }

    #[test]
    fn sparse_write_warning_uses_known_length_and_allows_append() {
        let errors =
            diagnostics("export fn update() { const xs = [1, 2]\nxs[2] = 3\nxs[5] = 6\nxs }");
        assert_eq!(
            errors
                .iter()
                .filter(|d| d.code.as_deref() == Some(ErrorCode::SparseArrayWrite.code()))
                .count(),
            1,
            "{errors:?}"
        );
    }
}
