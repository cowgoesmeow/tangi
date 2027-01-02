//! Preserve checked parameter inference at the typed-AST boundary.
use std::collections::HashMap;

use crate::lexer::span::Span;
use crate::parser::ast::{
    BinOp, FnTypeParam, FunctionDecl, RecordField, TypeExpr, TypeExprKind, TypeParam,
};

use super::{Checker, ErrorCode, Type};

pub(super) enum InputRequirement {
    Member {
        receiver: Type,
        field: String,
        result: Type,
        span: Span,
    },
    Operation {
        left: Type,
        right: Type,
        string_concat: bool,
        op: BinOp,
        span: Span,
    },
}

impl Checker {
    pub(super) fn validate_inferred_inputs(&mut self) {
        for requirement in std::mem::take(&mut self.inferred_input_requirements) {
            match requirement {
                InputRequirement::Member {
                    receiver,
                    field,
                    result,
                    span,
                } => {
                    let receiver = receiver.deep_resolved();
                    if matches!(receiver, Type::Var(_)) {
                        self.emit_error_with_help(
                            "cannot infer a parameter type from member access",
                            span,
                            ErrorCode::TypeMismatch,
                            "the input has no inferred concrete type",
                            "add an explicit parameter type annotation",
                        );
                        continue;
                    }
                    // Reuse ordinary member validation, including nominal and opaque ownership.
                    let actual = self.resolve_member_type(&receiver, &field, span);
                    let unified = super::unify::unify(&result, &actual);
                    let result = result.deep_resolved();
                    let actual = actual.deep_resolved();
                    if matches!(unified, Err(super::unify::UnifyError::InfiniteType)) {
                        self.emit_error(
                            format!("member `.{field}` has an infinite inferred type"),
                            span,
                            ErrorCode::TypeMismatch,
                            "recursive member result has no finite type",
                        );
                    } else if unified.is_err() || !self.types_compatible(&result, &actual) {
                        self.emit_error(
                            format!(
                                "member `.{field}`: expected `{}`, found `{actual}`",
                                result.resolved()
                            ),
                            span,
                            ErrorCode::TypeMismatch,
                            format!("expected `{}`", result.resolved()),
                        );
                    }
                }
                InputRequirement::Operation {
                    left,
                    right,
                    string_concat,
                    op,
                    span,
                } => {
                    if !string_concat
                        && !matches!(op, BinOp::Eq | BinOp::NotEq)
                        && [&left, &right].into_iter().any(Type::is_unbound)
                    {
                        let operation = match op {
                            BinOp::Lt | BinOp::Gt | BinOp::LtEq | BinOp::GtEq => {
                                "relational comparison"
                            }
                            BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod => {
                                "arithmetic"
                            }
                            BinOp::And | BinOp::Or => "logical operation",
                            BinOp::Is => "runtime identity test",
                            BinOp::Eq | BinOp::NotEq => unreachable!(),
                        };
                        self.emit_error_with_help(
                            format!("cannot infer a parameter type from {operation}"),
                            span,
                            ErrorCode::TypeMismatch,
                            "the input has no inferred concrete type",
                            "add an explicit parameter type annotation",
                        );
                    } else {
                        self.validate_binary_operands(&left, op, &right, span);
                    }
                }
            }
        }
    }
    pub(super) fn record_inferred_signature(&mut self, decl: &FunctionDecl, signature: &Type) {
        let Type::Function {
            params,
            return_type,
            ..
        } = signature
        else {
            return;
        };
        let deferred_adoption = super::type_var::any_nested(
            return_type,
            &|ty| matches!(ty, Type::Applied { name, .. } if name == crate::type_layout::TYPE_AWAITED),
        );
        let async_adoption =
            (decl.async_fn || super::body_has_promise_await(&decl.body)) && deferred_adoption;
        let bound_names: HashMap<_, _> = self
            .active_type_params
            .iter()
            .filter_map(|(name, ty)| ty.var_id().map(|id| (id, name.clone())))
            .collect();
        let mut names = HashMap::new();
        let mut generics = Vec::new();
        for (param, ty) in decl.params.iter().zip(params) {
            if param.type_ann.is_some() || param.name == "self" {
                continue;
            }
            if param.destructure.is_some() && param.default.is_none() {
                continue;
            }
            let ty = ty.deep_resolved();
            let annotation = annotation(&ty, param.span, &mut |id| {
                if let Some(name) = bound_names.get(&id) {
                    return name.clone();
                }
                names
                    .entry(id)
                    .or_insert_with(|| {
                        // `$` is unavailable to source identifiers, avoiding capture by
                        // explicit generics, imports and local type declarations.
                        let name = format!("$T{}", generics.len());
                        generics.push(TypeParam {
                            name: name.clone(),
                            bounds: Vec::new(),
                            constraint: None,
                            default: None,
                        });
                        name
                    })
                    .clone()
            });
            // An empty-array bottom is neutral inference evidence, not a
            // public parameter contract inferred from a default alone.
            let annotation = annotation.filter(|_| !super::type_var::any_nested(&ty, &|ty| {
                matches!(ty, Type::Array(inner) if matches!(inner.resolved(), Type::Never))
            }));
            if let Some(annotation) = annotation {
                self.expr_types
                    .resolution_mut()
                    .inferred_params
                    .insert(param.span, annotation);
            } else {
                self.emit_error_with_help(
                    format!(
                        "cannot infer a representable parameter type for `{}`",
                        param.name
                    ),
                    param.span,
                    ErrorCode::TypeMismatch,
                    format!("inferred type `{ty}` cannot be emitted as a parameter annotation"),
                    "add an explicit parameter type annotation",
                );
            }
        }
        if async_adoption
            || (decl.return_type.is_none()
                && (deferred_adoption
                    || decl
                        .params
                        .iter()
                        .any(|param| param.type_ann.is_none() && param.name != "self")))
        {
            self.record_inferred_return(decl, return_type, &names, &bound_names, async_adoption);
        }
        let resolution = self.expr_types.resolution_mut();
        resolution.generic_scopes.insert(
            decl.name.clone(),
            bound_names.into_iter().chain(names.clone()).collect(),
        );
        resolution.generic_names.extend(names);
        if !generics.is_empty() {
            resolution.inferred_generics.insert(decl.body.id, generics);
        }
    }

    /// Methods require annotated inputs; only their inferred result needs
    /// projection, with owner and method parameters kept in their lexical scope.
    pub(super) fn record_inferred_method_return(
        &mut self,
        decl: &FunctionDecl,
        return_type: &Type,
    ) {
        if decl.return_type.is_some() {
            return;
        }
        let bound_names = self
            .active_type_params
            .iter()
            .filter_map(|(name, ty)| ty.var_id().map(|id| (id, name.clone())))
            .collect();
        let async_adoption = (decl.async_fn || super::body_has_promise_await(&decl.body))
            && super::type_var::any_nested(
                return_type,
                &|ty| matches!(ty, Type::Applied { name, .. } if name == crate::type_layout::TYPE_AWAITED),
            );
        self.record_inferred_return(
            decl,
            return_type,
            &HashMap::new(),
            &bound_names,
            async_adoption,
        );
    }

    pub(super) fn warn_public_return(
        &mut self,
        decl: &FunctionDecl,
        return_type: &Type,
        span: Span,
    ) {
        if decl.internal || decl.return_type.is_some() || decl.overload {
            return;
        }
        if !decl.satisfies.is_empty()
            && self.contract_types(&decl.satisfies, span).iter().any(|contract| {
                matches!(contract, Type::Function { params, .. } if params.len() == decl.params.len())
            })
        {
            return;
        }
        // Adding a result context must not freeze inferred input generics.
        // Project only types whose names resolve in this declaration's scope.
        let annotation = if decl
            .params
            .iter()
            .all(|param| param.type_ann.is_some() || param.name == "self")
        {
            let ty = return_type.deep_resolved();
            let ty = if decl.async_fn {
                match &ty {
                    Type::Promise(inner) => inner.as_ref(),
                    _ => &ty,
                }
            } else {
                &ty
            };
            let names = &self.expr_types.resolution().generic_names;
            let mut missing = false;
            let annotation = annotation(ty, span, &mut |id| {
                names
                    .get(&id)
                    .filter(|name| decl.type_params.iter().any(|param| &param.name == *name))
                    .cloned()
                    .unwrap_or_else(|| {
                        missing = true;
                        String::new()
                    })
            });
            annotation.filter(|_| !missing).and_then(|annotation| {
                return_annotation(
                    &annotation,
                    0,
                    &|name| {
                        if decl.type_params.iter().any(|param| param.name == name) {
                            return true;
                        }
                        self.env.lookup_type(name).is_some()
                    },
                    &|name| decl.type_params.iter().any(|param| param.name == name),
                )
            })
        } else {
            None
        };
        let help = annotation.map_or_else(
            || "automatic return annotation withheld: the inferred signature requires contextual, generic, nominal or foreign type validation; add an explicit return type deliberately".to_owned(),
            |ty| format!("add return annotation `{ty}`"),
        );
        self.problems.push(
            crate::diagnostic::Diagnostic::warning(
                format!(
                    "public function `{}` is missing a return annotation",
                    decl.name
                ),
                span,
            )
            .with_code("W012")
            .with_help(help),
        );
    }

    fn record_inferred_return(
        &mut self,
        decl: &FunctionDecl,
        return_type: &Type,
        names: &HashMap<u64, String>,
        bound_names: &HashMap<u64, String>,
        async_adoption: bool,
    ) {
        let return_type = return_type.deep_resolved();
        let mut missing = false;
        let result = annotation(&return_type, decl.body.span, &mut |id| {
            names
                .get(&id)
                .or_else(|| bound_names.get(&id))
                .cloned()
                .unwrap_or_else(|| {
                    missing = true;
                    String::new()
                })
        });
        if !missing && let Some(result) = result {
            let resolution = self.expr_types.resolution_mut();
            resolution.inferred_returns.insert(decl.body.id, result);
            if async_adoption {
                resolution.inferred_async_overloads.insert(decl.body.id);
            }
        }
    }

    pub(super) fn complete_type_arguments(&mut self) {
        let pending = std::mem::take(&mut self.expr_types.resolution_mut().pending_type_args);
        let scopes = std::mem::take(&mut self.expr_types.resolution_mut().generic_scopes);
        for (callee, (span, types, owner)) in pending {
            let mut unresolved = false;
            let annotations = types
                .iter()
                .map(|ty| {
                    // Empty literals carry unknown element types. Preserve that
                    // checked contract rather than inventing a concrete payload.
                    let ty = super::type_var::map_children(&ty.deep_resolved(), &mut |ty| {
                        matches!(ty, Type::Unknown).then(|| Type::Named("unknown".into()))
                    });
                    annotation(&ty, span, &mut |id| {
                        owner
                            .as_ref()
                            .and_then(|owner| scopes.get(owner))
                            .and_then(|scope| scope.get(&id))
                            .cloned()
                            .unwrap_or_else(|| {
                                unresolved = true;
                                String::new()
                            })
                    })
                })
                .collect::<Option<Vec<_>>>();
            if !unresolved && let Some(annotations) = annotations {
                self.expr_types
                    .resolution_mut()
                    .completed_type_args
                    .insert(callee, annotations);
            } else {
                self.emit_error_with_help(
                    "cannot infer a representable trailing type argument",
                    span,
                    ErrorCode::TypeMismatch,
                    "explicit type application needs a resolved trailing type",
                    "supply all type arguments or add a type annotation to the partial application",
                );
            }
        }
    }
}

fn return_annotation(
    ty: &TypeExpr,
    depth: usize,
    in_scope: &impl Fn(&str) -> bool,
    shadowed: &impl Fn(&str) -> bool,
) -> Option<String> {
    if depth > 16 {
        return None;
    }
    let nested = |ty| return_annotation(ty, depth + 1, in_scope, shadowed);
    match &ty.kind {
        TypeExprKind::Named {
            name, type_args, ..
        } if name == "()" && type_args.is_empty() => Some("()".into()),
        TypeExprKind::Named {
            name, type_args, ..
        } => {
            let primitive = matches!(
                name.as_str(),
                "number" | "string" | "boolean" | "null" | "undefined" | "never" | "Unit"
            );
            let builtin = matches!(
                name.as_str(),
                "Array" | "Promise" | "Option" | "Result" | "Map" | "Set" | "Record" | "OneOf"
            );
            if builtin && shadowed(name) {
                return None;
            }
            if !primitive && !(builtin && !shadowed(name)) && !in_scope(name) {
                return None;
            }
            if !annotation_name(name) {
                return None;
            }
            let args = type_args.iter().map(nested).collect::<Option<Vec<_>>>()?;
            Some(if name == "Unit" {
                "()".into()
            } else if args.is_empty() {
                name.clone()
            } else {
                format!("{name}<{}>", args.join(", "))
            })
        }
        TypeExprKind::Tuple(items) => Some(format!(
            "({})",
            items
                .iter()
                .map(nested)
                .collect::<Option<Vec<_>>>()?
                .join(", ")
        )),
        TypeExprKind::StringLiteral(value) => serde_json::to_string(value).ok(),
        // Function/record contexts can change nested callback inference. Keep
        // those diagnostic-only rather than treating assignability as equality.
        _ => None,
    }
}

/// Checked expression types and public overload arms, independent of source
/// offsets and alpha-renaming of inference variables. Fix clients compare this
/// before and after the complete overlay, not just the absence of new errors.
pub fn return_fix_semantics(program: &crate::parser::ast::TypedProgram) -> Vec<String> {
    fn canonical(ty: &Type, names: &mut HashMap<u64, u64>) -> Type {
        super::type_var::map_children(ty, &mut |node| {
            let Type::Var(_) = node else { return None };
            let resolved = node.resolved();
            let Some(id) = resolved.var_id() else {
                return Some(canonical(&resolved, names));
            };
            let next = names.len() as u64;
            let id = *names.entry(id).or_insert(next);
            Some(if resolved.is_generic_var() {
                Type::generic(id)
            } else {
                Type::unbound(id)
            })
        })
    }
    let mut names = HashMap::new();
    let mut types = Vec::new();
    crate::walk::walk_program(program, &mut |expr| {
        // Full structural debug retains foreign inference arguments; Type's
        // compatibility equality intentionally ignores them and compares vars
        // by allocation identity, neither of which is appropriate here.
        types.push(format!("{:?}", canonical(&expr.ty, &mut names)));
        if let Some(result) = program.resolution.public_returns.get(&expr.id) {
            types.push(format!("public:{:?}", canonical(result, &mut names)));
        }
        if let Some(overload) = program.resolution.overloads.get(&expr.id) {
            types.push(format!("overload-slot:{}", overload.slot));
            for (input, output) in &overload.cases {
                types.push(format!("{:?}", canonical(input, &mut names)));
                types.push(format!("{:?}", canonical(output, &mut names)));
            }
        }
    });
    types
}

pub(crate) fn annotation(
    ty: &Type,
    span: Span,
    generic: &mut impl FnMut(u64) -> String,
) -> Option<TypeExpr> {
    let mut named = |name: &str, args: &[&Type]| -> Option<TypeExprKind> {
        Some(TypeExprKind::Named {
            name: name.into(),
            type_args: args
                .iter()
                .map(|ty| annotation(ty, span, generic))
                .collect::<Option<_>>()?,
            bounds: Vec::new(),
        })
    };
    let kind = match ty {
        Type::Number => named("number", &[])?,
        Type::String => named("string", &[])?,
        Type::Bool => named("boolean", &[])?,
        Type::Undefined => named("undefined", &[])?,
        Type::Null => named("null", &[])?,
        Type::Unit => named(crate::type_layout::TYPE_UNIT, &[])?,
        Type::Never => named("never", &[])?,
        Type::Named(name) | Type::Opaque { name, .. } => named(name, &[])?,
        Type::Applied { name, args } if name == "__MutationField" => {
            let payload = args.first()?;
            named("Option", &[payload.option_inner().unwrap_or(payload)])?
        }
        Type::Applied { name, args } if name == "__Overload" => TypeExprKind::Intersection(
            args.iter()
                .map(|signature| annotation(signature, span, generic))
                .collect::<Option<_>>()?,
        ),
        Type::Applied { name, args } => named(name, &args.iter().collect::<Vec<_>>())?,
        Type::Foreign { name, args, .. } if args.is_empty() && annotation_name(name) => {
            named(name, &[])?
        }
        Type::Var(_) => {
            let resolved = ty.resolved();
            if !matches!(resolved, Type::Var(_)) {
                return annotation(&resolved, span, generic);
            }
            let name = generic(resolved.var_id()?);
            if name.is_empty() {
                return None;
            }
            TypeExprKind::Named {
                name,
                type_args: Vec::new(),
                bounds: Vec::new(),
            }
        }
        Type::Array(inner) => named(crate::type_layout::TYPE_ARRAY, &[inner])?,
        Type::Promise(inner) => named("Promise", &[inner])?,
        Type::Settable(inner) => named("Settable", &[inner])?,
        Type::Set { element } => named("Set", &[element])?,
        Type::Map { key, value } => named("Map", &[key, value])?,
        Type::RecordMap { key, value } => named("Record", &[key, value])?,
        Type::Union { .. } if ty.is_option() => named("Option", &[ty.option_inner()?])?,
        Type::Union { .. } if ty.is_result() => {
            named("Result", &[ty.result_ok()?, ty.result_err()?])?
        }
        Type::TsUnion(items) => named(
            crate::type_layout::TYPE_ONE_OF,
            &items.iter().collect::<Vec<_>>(),
        )?,
        Type::Tuple(items) => TypeExprKind::Tuple(
            items
                .iter()
                .map(|ty| annotation(ty, span, generic))
                .collect::<Option<_>>()?,
        ),
        Type::Record(fields) => TypeExprKind::Record(
            fields
                .iter()
                .map(|(name, ty)| {
                    Some(RecordField {
                        sensitive: false,
                        name: name.clone(),
                        type_ann: annotation(ty, span, generic)?,
                        default: None,
                        default_scope: None,
                        span,
                    })
                })
                .collect::<Option<_>>()?,
        ),
        Type::Function {
            params,
            required_params,
            return_type,
        } => TypeExprKind::Function {
            type_params: Vec::new(),
            params: params
                .iter()
                .enumerate()
                .map(|(index, ty)| {
                    Some(FnTypeParam {
                        label: None,
                        optional: index >= *required_params && ty.rest_tuple().is_none(),
                        rest: ty.rest_tuple().is_some(),
                        type_ann: annotation(ty.rest_tuple().unwrap_or(ty), span, generic)?,
                        span,
                    })
                })
                .collect::<Option<_>>()?,
            return_type: Box::new(annotation(return_type, span, generic)?),
        },
        Type::StringLiteral(value) => TypeExprKind::StringLiteral(value.clone()),
        Type::NumberLiteral(value) => named(value, &[])?,
        Type::BoolLiteral(value) => named(&value.to_string(), &[])?,
        Type::Unknown | Type::Error | Type::Foreign { .. } | Type::Union { .. } => return None,
    };
    Some(TypeExpr { kind, span })
}

fn annotation_name(name: &str) -> bool {
    name.split('.').all(|part| {
        !matches!(part, "any" | "_")
            && !part.is_empty()
            && part.chars().enumerate().all(|(i, ch)| {
                ch == '_' || ch == '$' || ch.is_alphabetic() || (i > 0 && ch.is_ascii_digit())
            })
    })
}

#[cfg(test)]
mod tests {
    use super::{Span, Type, annotation};
    #[test]
    fn unresolved_sdk_results_are_not_importable_named_types() {
        let span = Span::new(0, 0, 1, 1);
        let opaque = Type::foreign("_").async_return_type();
        assert!(annotation(&opaque, span, &mut |_| unreachable!()).is_none());
        assert!(
            annotation(
                &Type::foreign("SDK.Response"),
                span,
                &mut |_| unreachable!()
            )
            .is_some()
        );
    }
}
