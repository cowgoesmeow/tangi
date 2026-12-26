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
    pub(super) fn validate_inferred_inputs(&mut self, params: &[Type]) {
        for requirement in std::mem::take(&mut self.inferred_input_requirements) {
            match requirement {
                InputRequirement::Member {
                    receiver,
                    field,
                    result,
                    span,
                } => {
                    let receiver = receiver.deep_resolved();
                    if let Some(id) = receiver.var_id() {
                        // Context-free callbacks on rejected foreign calls have fresh
                        // variables unrelated to this function's inferred signature.
                        if !params.iter().any(|param| contains_variable(param, id)) {
                            continue;
                        }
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
                        && [&left, &right].into_iter().any(|ty| {
                            ty.is_unbound() && ty.var_id().is_some_and(|id| {
                                params.iter().any(|param| contains_variable(param, id))
                            })
                        })
                    {
                        let operation = match op {
                            BinOp::Lt | BinOp::Gt | BinOp::LtEq | BinOp::GtEq => {
                                "relational comparison"
                            }
                            BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod => {
                                "arithmetic"
                            }
                            BinOp::And | BinOp::Or => "logical operation",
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
        let async_adoption = decl.return_type.is_none()
            && (decl.async_fn || super::body_has_promise_await(&decl.body))
            && super::type_var::any_nested(
                return_type,
                &|ty| matches!(ty, Type::Applied { name, .. } if name == crate::type_layout::TYPE_AWAITED),
            );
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
                if let Some(name) = self.expr_types.resolution().generic_names.get(&id) {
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
                        });
                        name
                    })
                    .clone()
            });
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
        if decl.return_type.is_none()
            && (async_adoption
                || decl
                    .params
                    .iter()
                    .any(|p| p.type_ann.is_none() && p.name != "self"))
        {
            let return_type = return_type.deep_resolved();
            let mut missing = false;
            let result = annotation(&return_type, decl.body.span, &mut |id| {
                names
                    .get(&id)
                    .or_else(|| self.expr_types.resolution().generic_names.get(&id))
                    .cloned()
                    .unwrap_or_else(|| {
                        missing = true;
                        String::new()
                    })
            });
            if !missing && let Some(result) = result {
                self.expr_types
                    .resolution_mut()
                    .inferred_returns
                    .insert(decl.body.id, result);
                if async_adoption {
                    self.expr_types
                        .resolution_mut()
                        .inferred_async_overloads
                        .insert(decl.body.id);
                }
            }
        }
        let resolution = self.expr_types.resolution_mut();
        resolution.generic_names.extend(names);
        if !generics.is_empty() {
            resolution.inferred_generics.insert(decl.body.id, generics);
        }
    }
}

fn annotation(ty: &Type, span: Span, generic: &mut impl FnMut(u64) -> String) -> Option<TypeExpr> {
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
        Type::Unit => named(crate::type_layout::TYPE_UNIT, &[])?,
        Type::Never => named("never", &[])?,
        Type::Named(name) => named(name, &[])?,
        Type::Applied { name, args } => named(name, &args.iter().collect::<Vec<_>>())?,
        Type::Opaque { name, .. } => named(name, &[])?,
        Type::Foreign { name, args, .. }
            if args.is_empty()
                && name.split('.').all(|part| {
                    part != "any"
                        && !part.is_empty()
                        && part.chars().enumerate().all(|(i, ch)| {
                            ch == '_'
                                || ch == '$'
                                || ch.is_alphabetic()
                                || (i > 0 && ch.is_ascii_digit())
                        })
                }) =>
        {
            named(name, &[])?
        }
        Type::Var(_) => TypeExprKind::Named {
            name: generic(ty.var_id()?),
            type_args: Vec::new(),
            bounds: Vec::new(),
        },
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
        } if *required_params == params.len() => TypeExprKind::Function {
            params: params
                .iter()
                .map(|ty| {
                    Some(FnTypeParam {
                        label: None,
                        type_ann: annotation(ty, span, generic)?,
                        span,
                    })
                })
                .collect::<Option<_>>()?,
            return_type: Box::new(annotation(return_type, span, generic)?),
        },
        Type::StringLiteral(value) => TypeExprKind::StringLiteral(value.clone()),
        Type::Unknown
        | Type::Error
        | Type::Foreign { .. }
        | Type::Union { .. }
        | Type::TsUnion(_)
        | Type::Function { .. } => return None,
    };
    Some(TypeExpr { kind, span })
}

fn contains_variable(ty: &Type, id: u64) -> bool {
    super::type_var::any_nested(ty, &|nested| {
        let Type::Var(var) = nested else { return false };
        match super::type_var::snapshot(var) {
            super::type_var::TypeVar::Link { type_ } => contains_variable(&type_, id),
            super::type_var::TypeVar::Unbound { id: actual }
            | super::type_var::TypeVar::Generic { id: actual } => actual == id,
        }
    })
}
