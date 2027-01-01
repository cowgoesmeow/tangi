use super::{Arg, Checker, Diagnostic, Expr, ExprKind, Type, TypeDef, TypeExpr, TypeExprKind};
use crate::parser::ast::{RecordEntry, TemplatePart};
use std::collections::HashSet;

impl Checker {
    pub(super) fn sensitive_type(&self, ty: &Type) -> bool {
        self.sensitive_type_inner(ty, &mut HashSet::new())
    }

    fn sensitive_type_inner(&self, ty: &Type, seen: &mut HashSet<String>) -> bool {
        match ty.resolved() {
            Type::Named(name)
            | Type::Applied { name, .. }
            | Type::Opaque { name, .. }
            | Type::Union { name, .. } => {
                if !seen.insert(name.clone()) {
                    return false;
                }
                self.env.lookup_type(&name).is_some_and(|info| {
                    info.attrs.sensitive
                        || match &info.def {
                            TypeDef::Record(entries) => entries.iter().any(|entry| match entry {
                                RecordEntry::Field(field) => {
                                    field.sensitive
                                        || self.sensitive_annotation(&field.type_ann, seen)
                                }
                                RecordEntry::Spread(spread) => self.sensitive_type_inner(
                                    &Type::Named(spread.type_name.clone()),
                                    seen,
                                ),
                            }),
                            TypeDef::Alias(annotation) => {
                                self.sensitive_annotation(annotation, seen)
                            }
                            TypeDef::Union(variants) => variants
                                .iter()
                                .flat_map(|variant| &variant.fields)
                                .any(|field| self.sensitive_annotation(&field.type_ann, seen)),
                            TypeDef::StringLiteralUnion(_) => false,
                        }
                }) || match ty.resolved() {
                    Type::Applied { args, .. } => {
                        args.iter().any(|arg| self.sensitive_type_inner(arg, seen))
                    }
                    Type::Union { variants, .. } => variants
                        .iter()
                        .flat_map(|(_, fields)| fields)
                        .any(|field| self.sensitive_type_inner(field, seen)),
                    _ => false,
                }
            }
            Type::Array(inner) | Type::Promise(inner) | Type::Settable(inner) => {
                self.sensitive_type_inner(&inner, seen)
            }
            Type::Tuple(items) | Type::TsUnion(items) => items
                .iter()
                .any(|item| self.sensitive_type_inner(item, seen)),
            Type::Record(fields) => fields
                .iter()
                .any(|(_, ty)| self.sensitive_type_inner(ty, seen)),
            Type::Map { key, value } | Type::RecordMap { key, value } => {
                self.sensitive_type_inner(&key, seen) || self.sensitive_type_inner(&value, seen)
            }
            Type::Set { element } => self.sensitive_type_inner(&element, seen),
            _ => false,
        }
    }

    fn sensitive_annotation(&self, annotation: &TypeExpr, seen: &mut HashSet<String>) -> bool {
        match &annotation.kind {
            TypeExprKind::Named {
                name, type_args, ..
            } => {
                self.sensitive_type_inner(&Type::Named(name.clone()), seen)
                    || type_args
                        .iter()
                        .any(|arg| self.sensitive_annotation(arg, seen))
            }
            TypeExprKind::Array(inner) => self.sensitive_annotation(inner, seen),
            TypeExprKind::Tuple(items) | TypeExprKind::Intersection(items) => items
                .iter()
                .any(|item| self.sensitive_annotation(item, seen)),
            TypeExprKind::Record(fields) => fields
                .iter()
                .any(|field| field.sensitive || self.sensitive_annotation(&field.type_ann, seen)),
            _ => false,
        }
    }

    pub(super) fn sensitive_field(
        &self,
        ty: &Type,
        field: &str,
        seen: &mut HashSet<String>,
    ) -> bool {
        let name = match ty.resolved() {
            Type::Named(name) | Type::Applied { name, .. } | Type::Opaque { name, .. } => name,
            _ => return false,
        };
        if !seen.insert(name.clone()) {
            return false;
        }
        self.env.lookup_type(&name).is_some_and(|info| {
            info.attrs.sensitive
                || match &info.def {
                    TypeDef::Record(entries) => entries.iter().any(|entry| match entry {
                        RecordEntry::Field(candidate) => {
                            candidate.name == field
                                && (candidate.sensitive
                                    || self.sensitive_annotation(
                                        &candidate.type_ann,
                                        &mut HashSet::new(),
                                    ))
                        }
                        RecordEntry::Spread(spread) => self.sensitive_field(
                            &Type::Named(spread.type_name.clone()),
                            field,
                            seen,
                        ),
                    }),
                    TypeDef::Alias(annotation) => match &annotation.kind {
                        TypeExprKind::Record(fields) => fields.iter().any(|candidate| {
                            candidate.name == field
                                && (candidate.sensitive
                                    || self.sensitive_annotation(
                                        &candidate.type_ann,
                                        &mut HashSet::new(),
                                    ))
                        }),
                        _ => annotation.base_name().is_some_and(|name| {
                            self.sensitive_field(&Type::Named(name), field, seen)
                        }),
                    },
                    _ => false,
                }
        })
    }

    pub(super) fn sensitive_expr(&self, expr: &Expr) -> bool {
        if self
            .expr_types
            .resolution()
            .sensitive_exprs
            .contains(&expr.id)
        {
            return true;
        }
        if self
            .expr_types
            .get(&expr.id)
            .is_some_and(|ty| match ty.resolved() {
                Type::Named(name)
                | Type::Applied { name, .. }
                | Type::Opaque { name, .. }
                | Type::Union { name, .. } => self
                    .env
                    .lookup_type(&name)
                    .is_some_and(|info| info.attrs.sensitive),
                _ => false,
            })
        {
            return true;
        }
        match &expr.kind {
            ExprKind::Identifier(name) => self.env.lookup_def_span(name).is_some_and(|span| {
                self.sensitive_bindings
                    .get(&span)
                    .is_some_and(|names| names.contains(name))
            }),
            ExprKind::Member { object, field } => {
                self.expr_types
                    .get(&object.id)
                    .is_some_and(|ty| self.sensitive_field(ty, field, &mut HashSet::new()))
                    || self.sensitive_expr(object)
            }
            ExprKind::Index { object, index } => {
                self.sensitive_expr(object)
                    || self
                        .expr_types
                        .get(&object.id)
                        .is_some_and(|ty| match &index.kind {
                            ExprKind::String(field) => {
                                self.sensitive_field(ty, field, &mut HashSet::new())
                            }
                            _ => self.sensitive_type(ty),
                        })
            }
            ExprKind::Object(fields) => fields.iter().any(|(_, value)| {
                if let ExprKind::Spread(inner) = &value.kind {
                    // Object spread erases nominal field attributes when it
                    // produces a structural Record. Preserve that provenance
                    // before bindings and subsequent spreads reuse the value.
                    self.sensitive_expr(inner)
                        || self
                            .expr_types
                            .get(&inner.id)
                            .is_some_and(|ty| self.sensitive_type(ty))
                } else {
                    self.sensitive_expr(value)
                }
            }),
            ExprKind::Binary { left, right, .. } => {
                self.sensitive_expr(left) || self.sensitive_expr(right)
            }
            ExprKind::Unary { operand, .. } | ExprKind::Unwrap(operand) => {
                self.sensitive_expr(operand)
            }
            ExprKind::TemplateLiteral(parts) => parts.iter().any(
                |part| matches!(part, TemplatePart::Expr(value) if self.sensitive_expr(value)),
            ),
            _ => {
                let mut sensitive = false;
                crate::walk::walk_expr(expr, &mut |node| {
                    if node.id != expr.id
                        && self
                            .expr_types
                            .resolution()
                            .sensitive_exprs
                            .contains(&node.id)
                    {
                        sensitive = true;
                        return false;
                    }
                    !matches!(node.kind, ExprKind::Arrow { .. })
                });
                sensitive
            }
        }
    }

    pub(super) fn check_sensitive_logging(&mut self, expr: &Expr) {
        if self.sensitive_expr(expr) {
            self.expr_types
                .resolution_mut()
                .sensitive_exprs
                .insert(expr.id);
        }
        let (stage, pipe) = match &expr.kind {
            ExprKind::Pipe { left, right } => (right.as_ref(), Some(left.as_ref())),
            ExprKind::Call { .. } => (expr, None),
            _ => return,
        };
        let (callee, args): (_, &[Arg]) = match &stage.kind {
            ExprKind::Call { callee, args, .. } => (callee.as_ref(), args),
            _ => (stage, &[]),
        };
        let known = self
            .expr_types
            .resolution()
            .dispatch
            .get(&callee.id)
            .is_some_and(|dispatch| {
                dispatch.stdlib
                    && ((dispatch.receiver == "JSON" && dispatch.method == "stringify")
                        || (dispatch.receiver == "Console"
                            && matches!(
                                dispatch.method.as_str(),
                                "log" | "info" | "warn" | "error" | "debug"
                            )))
            });
        let ambient_sink = matches!(&callee.kind, ExprKind::Member { object, field }
            if matches!(&object.kind, ExprKind::Identifier(name)
                if self.env.lookup_def_span(name).is_none() &&
                    ((name == "Response" && field == "json") ||
                    (name == "console" && matches!(field.as_str(), "log" | "info" | "warn" | "error" | "debug")))));
        if !known && !ambient_sink {
            return;
        }
        let values = pipe.into_iter().chain(args.iter().map(|arg| match arg {
            Arg::Positional(value) | Arg::Named { value, .. } => value,
        }));
        for value in values {
            if self.sensitive_expr(value)
                || self
                    .expr_types
                    .get(&value.id)
                    .is_some_and(|ty| self.sensitive_type(ty))
            {
                self.problems.push(Diagnostic::warning("sensitive value passed to a logging or serialization sink", value.span)
                    .with_error_code(super::ErrorCode::SensitiveLogging)
                    .with_help("Use Debug.inspect for a redacted view, or explicitly project public fields. Sensitivity does not change logging or serialization."));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(source: &str) -> Vec<crate::diagnostic::Diagnostic> {
        let program = crate::parser::Parser::new(source)
            .parse_program()
            .expect("parse");
        Checker::new().check(&program)
    }

    #[test]
    fn inspect_preserves_direct_and_piped_types() {
        let diagnostics = check(
            r#"
            export fn direct(value: number): number { Debug.inspect(value) }
            export fn piped(value: string): string { value |> Debug.inspect }
        "#,
        );
        assert!(
            !diagnostics
                .iter()
                .any(|diagnostic| diagnostic.severity == crate::diagnostic::Severity::Error),
            "{diagnostics:?}"
        );
    }

    #[test]
    fn logging_warns_for_nested_values_and_stored_sensitive_extractions() {
        let diagnostics = check(
            r#"
            type Profile = { name: string, #[sensitive] password: string }
            type Group = { member: Profile }
            export fn log(profile: Profile, group: Group) {
                Console.log(group)
                JSON.stringify(group)
                Console.warn(profile.password)
                const password = profile.password
                Console.error(password)
                const wrapper = { password: profile.password }
                wrapper |> Console.info
                Console.debug(profile.name)
                const { password: extracted, name } = profile
                Console.log(extracted)
                Console.log(name)
                let retained = ""
                retained = profile.password
                Console.log(retained)
                Debug.inspect(profile)
            }
            export fn logParameter({ password, name }: Profile) {
                Console.log(password)
                Console.log(name)
            }
        "#,
        );
        assert!(
            !diagnostics
                .iter()
                .any(|diagnostic| diagnostic.severity == crate::diagnostic::Severity::Error),
            "{diagnostics:?}"
        );
        let warnings: Vec<_> = diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code.as_deref() == Some("W010"))
            .collect();
        assert_eq!(warnings.len(), 8, "{diagnostics:?}");
        assert!(
            warnings
                .iter()
                .all(|diagnostic| diagnostic.severity == crate::diagnostic::Severity::Warning)
        );
    }

    #[test]
    fn inspect_rejects_wrong_arity_without_erasing_other_errors() {
        for source in ["Debug.inspect()", "Debug.inspect(1, 2)"] {
            let diagnostics = check(source);
            assert!(
                diagnostics
                    .iter()
                    .any(|diagnostic| diagnostic.severity == crate::diagnostic::Severity::Error),
                "{source}: {diagnostics:?}"
            );
        }
    }
    #[test]
    fn sensitive_record_aliases_remain_structurally_assignable() {
        let source = r#"
            type Profile = { name: string, #[sensitive] password: string }
            type PublicProfile = { name: string, password: string }
            type Box<T> = { value: T, #[sensitive] token: string }
            export fn publicProfile(value: Profile): PublicProfile { value }
            export fn privateProfile(value: PublicProfile): Profile { value }
            export fn literalProfile(): Profile { { name: "Ada", password: "secret" } }
            export fn boxValue(value: Box<number>): number { value.value }
            export fn literalBox(): Box<number> { { value: 42, token: "secret" } }
        "#;
        let program = crate::parser::Parser::new(source)
            .parse_program()
            .expect("parse");
        let diagnostics = Checker::new().check(&program);
        assert!(
            !diagnostics
                .iter()
                .any(|diagnostic| diagnostic.severity == crate::diagnostic::Severity::Error),
            "{diagnostics:?}"
        );
    }

    #[test]
    fn sensitive_spreads_warn_after_aliasing_rebinding_and_nesting() {
        let diagnostics = check(
            r#"
            struct User { name: string, #[sensitive] password: string }
            type Alias = User
            type Profile = { name: string, #[sensitive] password: string }
            export fn log(user: Alias, profile: Profile) {
                Console.log({ ...user })
                const copy = { ...user }
                Console.log(copy)
                const reused = copy
                Console.log(reused.password)
                Console.log({ nested: { ...reused } })
                const structural = { ...profile }
                structural |> Console.info
                Console.debug({ name: user.name })
            }
        "#,
        );
        assert!(
            !diagnostics
                .iter()
                .any(|diagnostic| diagnostic.severity == crate::diagnostic::Severity::Error),
            "{diagnostics:?}"
        );
        assert_eq!(
            diagnostics
                .iter()
                .filter(|diagnostic| diagnostic.code.as_deref() == Some("W010"))
                .count(),
            5,
            "{diagnostics:?}"
        );
    }
}
