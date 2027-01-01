use super::{Checker, ErrorCode, Type};
use crate::lexer::span::Span;
use crate::parser::ast::{Param, TypeExpr, TypeExprKind, TypeParam};

impl Checker {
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
            for bound in &parameter.bounds {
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
                        if !resolved.is_generic_var() && !self.types_compatible(&bound, &resolved) {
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
