use super::{Checker, ErrorCode, Type};
use crate::lexer::span::Span;
use crate::parser::ast::{Param, TypeExpr, TypeExprKind, TypeParam};

impl Checker {
    pub(super) fn generic_return_compatible(&self, expected: &Type, actual: &Type) -> bool {
        if super::type_var::any_nested(expected, &Type::is_generic_var) {
            self.record_types_compatible(expected, actual)
        } else {
            self.types_compatible(expected, actual)
        }
    }

    pub(super) fn generic_bound_satisfied(&self, bound: &Type, actual: &Type) -> bool {
        let expected = self
            .resolve_named_to_concrete(bound)
            .unwrap_or_else(|| bound.clone());
        let actual = self
            .resolve_named_to_concrete(actual)
            .unwrap_or_else(|| actual.clone());
        // A tuple pack satisfies an array bound element by element. Keep its
        // actual tuple type so forwarding does not grant push/pop permission.
        if let (Type::Array(element), Type::Tuple(items)) = (&expected, &actual) {
            return items
                .iter()
                .all(|item| self.types_compatible(element, item));
        }
        if let (Type::Record(requirements), Type::Record(fields)) = (&expected, &actual) {
            return requirements.iter().all(|(name, required)| {
                fields
                    .iter()
                    .find(|(candidate, _)| candidate == name)
                    .is_some_and(|(_, field)| self.types_compatible(required, field))
            });
        }
        self.types_compatible(&expected, &actual)
    }

    pub(super) fn rigid_callable_signature(&self, signature: &Type) -> Option<Type> {
        let (binders, _) = self.callable_generic_metadata(signature)?;
        let ids = binders.iter().filter_map(Type::var_id).collect::<Vec<_>>();
        Some(super::type_var::map_children(signature, &mut |ty| {
            let id = ty.var_id()?;
            ids.iter()
                .position(|candidate| *candidate == id)
                .map(|index| Type::Named(format!("__CallableBinder{index}")))
        }))
    }

    pub(super) fn align_callable_implementation(&self, signature: &Type) -> Type {
        if let Some(signature) = self.rigid_callable_signature(signature) {
            return signature;
        }
        let mut binders = Vec::new();
        super::type_var::map_children(signature, &mut |ty| {
            if !ty.is_generic_var()
                || self
                    .active_type_params
                    .values()
                    .any(|outer| outer.var_id() == ty.var_id())
            {
                return None;
            }
            let id = ty.var_id()?;
            let index = binders
                .iter()
                .position(|candidate| *candidate == id)
                .unwrap_or_else(|| {
                    binders.push(id);
                    binders.len() - 1
                });
            Some(Type::Named(format!("__CallableBinder{index}")))
        })
    }

    pub(super) fn parameter_value_contract(
        &self,
        implementation: &Type,
        contract: &Type,
        implementation_has_default: bool,
    ) -> bool {
        self.types_compatible(implementation, contract)
            || (implementation_has_default
                && contract
                    .option_inner()
                    .is_some_and(|payload| self.types_compatible(implementation, payload)))
    }

    pub(super) fn function_parameter_contract(
        &self,
        expected: &[Type],
        actual: &[Type],
        actual_required: usize,
        unknown_is_absence: bool,
    ) -> bool {
        fn expand(params: &[Type], arity: usize) -> std::borrow::Cow<'_, [Type]> {
            let Some(rest) = params.last().and_then(Type::rest_tuple) else {
                return std::borrow::Cow::Borrowed(params);
            };
            let mut result = params[..params.len() - 1].to_vec();
            match rest.resolved() {
                Type::Tuple(elements) => result.extend(
                    elements
                        .into_iter()
                        .map(|element| element.tuple_slot_payload().cloned().unwrap_or(element)),
                ),
                Type::Array(element) => {
                    result.resize(arity.max(result.len()), element.as_ref().clone())
                }
                _ => return std::borrow::Cow::Borrowed(params),
            }
            std::borrow::Cow::Owned(result)
        }
        let expected = expand(expected, actual.len());
        let actual = expand(actual, expected.len());
        if actual.len() > expected.len() {
            return false;
        }
        actual
            .iter()
            .zip(expected.iter())
            .enumerate()
            .all(|(index, (implementation, contract))| {
                // A concrete default consumes absence before entering the body,
                // but an Option implementation still receives the full value
                // contract. Do not erase absence from identical signatures.
                self.parameter_value_contract(implementation, contract, index >= actual_required)
                    || (unknown_is_absence && implementation.is_undetermined())
            })
    }

    pub(super) fn callable_generic_metadata(
        &self,
        signature: &Type,
    ) -> Option<(Vec<Type>, Vec<Option<Type>>)> {
        self.callable_generics
            .iter()
            .find_map(|(id, (_, binders, defaults))| {
                super::type_var::any_nested(signature, &|ty| ty.var_id() == Some(*id))
                    .then(|| (binders.clone(), defaults.clone()))
            })
    }

    pub(super) fn register_generic_metadata(
        &mut self,
        name: &str,
        type_params: &[TypeParam],
        params: &[Param],
        span: Span,
    ) {
        if type_params.is_empty() {
            return;
        }
        for parameter in type_params {
            let mut constraints = Vec::new();
            if let Some(constraint) = &parameter.constraint {
                fn collect<'a>(ty: &'a TypeExpr, parts: &mut Vec<&'a TypeExpr>) {
                    if let TypeExprKind::Intersection(members) = &ty.kind {
                        for member in members {
                            collect(member, parts);
                        }
                    } else {
                        parts.push(ty);
                    }
                }
                let mut parts = Vec::new();
                collect(constraint, &mut parts);
                for part in parts {
                    if matches!(&part.kind, TypeExprKind::Named { name, .. } if self.traits.trait_defs.contains_key(name))
                    {
                        continue;
                    }
                    let bound = self.resolve_type(part);
                    constraints.push(self.resolve_type_to_concrete(&bound));
                }
            }
            for bound in &parameter.bounds {
                if parameter.constraint.is_some() {
                    break;
                }
                if self.traits.trait_defs.contains_key(bound.as_str()) {
                    continue;
                }
                let annotation = TypeExpr {
                    kind: TypeExprKind::Named {
                        name: bound.clone(),
                        type_args: Vec::new(),
                        bounds: Vec::new(),
                    },
                    span,
                };
                let bound = self.resolve_type(&annotation);
                constraints.push(self.resolve_type_to_concrete(&bound));
            }
            if let Some(id) = self
                .active_type_params
                .get(&parameter.name)
                .and_then(Type::var_id)
                && !constraints.is_empty()
            {
                self.generic_constraints.insert(id, constraints);
            }
        }
        let inference_params = params
            .iter()
            .map(|param| {
                param
                    .type_ann
                    .as_ref()
                    .and_then(|annotation| self.generic_inference_template(annotation))
            })
            .collect::<Vec<_>>();
        if inference_params.iter().any(Option::is_some) {
            self.fn_inference_params
                .insert(name.to_owned(), inference_params);
        }
        let mut saw_default = false;
        let defaults = type_params.iter().map(|parameter| {
            if let Some(default) = &parameter.default {
                saw_default = true;
                let resolved = self.resolve_type(default);
                if let Some(id) = self.active_type_params.get(&parameter.name).and_then(Type::var_id)
                    && let Some(bounds) = self.generic_constraints.get(&id).cloned()
                {
                    for bound in bounds {
                        if !resolved.is_generic_var() && !self.generic_bound_satisfied(&bound, &resolved) {
                            self.emit_error_with_help(
                                format!("default type `{resolved}` does not satisfy constraint `{bound}`"),
                                default.span,
                                ErrorCode::TypeMismatch,
                                "generic default violates its constraint",
                                "choose a default satisfying the declared constraint",
                            );
                        }
                    }
                }
                Some(resolved)
            } else {
                if saw_default {
                    self.emit_error_with_help(
                        "required type parameters cannot follow defaulted type parameters",
                        span,
                        ErrorCode::TypeMismatch,
                        "missing type parameter default",
                        "move required type parameters before defaulted parameters",
                    );
                }
                None
            }
        }).collect::<Vec<_>>();
        if saw_default {
            self.fn_generic_defaults.insert(name.to_owned(), defaults);
        }
    }

    /// A NoInfer occurrence participates in validation and contextual typing,
    /// but is bottom evidence during inference. Keep its surrounding shape.
    pub(super) fn generic_inference_template(
        &mut self,
        annotation: &TypeExpr,
    ) -> Option<super::Type> {
        fn contains(ty: &TypeExpr) -> bool {
            match &ty.kind {
                TypeExprKind::Named {
                    name, type_args, ..
                } => name == "NoInfer" || type_args.iter().any(contains),
                TypeExprKind::Record(fields) => {
                    fields.iter().any(|field| contains(&field.type_ann))
                }
                TypeExprKind::Function {
                    params,
                    return_type,
                    ..
                } => params.iter().any(|param| contains(&param.type_ann)) || contains(return_type),
                TypeExprKind::Array(inner) => contains(inner),
                TypeExprKind::Tuple(parts) | TypeExprKind::Intersection(parts) => {
                    parts.iter().any(contains)
                }
                TypeExprKind::TypeOf(_) | TypeExprKind::StringLiteral(_) => false,
            }
        }
        if !contains(annotation) {
            return None;
        }
        fn mask(ty: &mut TypeExpr) -> bool {
            match &mut ty.kind {
                TypeExprKind::Named {
                    name,
                    type_args,
                    bounds,
                } => {
                    if name == "NoInfer" {
                        *name = "never".into();
                        type_args.clear();
                        bounds.clear();
                        true
                    } else {
                        type_args
                            .iter_mut()
                            .fold(false, |found, arg| mask(arg) | found)
                    }
                }
                TypeExprKind::Record(fields) => fields
                    .iter_mut()
                    .fold(false, |found, field| mask(&mut field.type_ann) | found),
                TypeExprKind::Function {
                    params,
                    return_type,
                    ..
                } => {
                    let inputs = params
                        .iter_mut()
                        .fold(false, |found, param| mask(&mut param.type_ann) | found);
                    mask(return_type) | inputs
                }
                TypeExprKind::Array(inner) => mask(inner),
                TypeExprKind::Tuple(parts) | TypeExprKind::Intersection(parts) => parts
                    .iter_mut()
                    .fold(false, |found, part| mask(part) | found),
                TypeExprKind::TypeOf(_) | TypeExprKind::StringLiteral(_) => false,
            }
        }
        let mut template = annotation.clone();
        mask(&mut template).then(|| self.resolve_type(&template))
    }
}
