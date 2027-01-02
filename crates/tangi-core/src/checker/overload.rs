use std::sync::Arc;

use super::{Checker, ErrorCode, Type};
use crate::lexer::span::Span;
use crate::parser::ast::{Arg, Expr, ExprId, ExprKind, FunctionDecl, LiteralPattern, PatternKind};

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CheckedOverload {
    pub params: Vec<Type>,
    pub result: Type,
    pub required: usize,
    pub names: Vec<String>,
    pub span: Span,
    pub type_parameters: Vec<Type>,
    pub constraints: Vec<Vec<Type>>,
    pub defaults: Vec<Option<Type>>,
}

impl CheckedOverload {
    pub(super) fn callable_type(&self) -> Type {
        Type::Function {
            params: self.params.clone(),
            return_type: Arc::new(self.result.clone()),
            required_params: self.required,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DispatchSignature {
    pub slot: usize,
    pub cases: Vec<(Type, Type)>,
    pub contracts: Vec<CheckedOverload>,
}

pub(crate) fn overload_union(mut types: Vec<Type>) -> Type {
    let mut unique = Vec::with_capacity(types.len());
    for ty in types.drain(..) {
        match ty {
            Type::TsUnion(parts) => {
                for part in parts {
                    if !unique.contains(&part) {
                        unique.push(part);
                    }
                }
            }
            ty => {
                if !unique.contains(&ty) {
                    unique.push(ty);
                }
            }
        }
    }
    if unique.len() > 1 {
        unique.retain(|ty| *ty != Type::Never);
    }
    if unique.len() == 1 {
        return unique.pop().unwrap();
    }
    if unique.contains(&Type::Undefined) {
        unique.retain(|ty| *ty != Type::Undefined);
        if !unique.is_empty() {
            return Type::option_of(overload_union(unique));
        }
    }
    Type::TsUnion(unique)
}

fn literal_key(pattern: &PatternKind) -> Option<Type> {
    match pattern {
        PatternKind::Literal(LiteralPattern::String(s)) => Some(Type::StringLiteral(s.clone())),
        PatternKind::Literal(LiteralPattern::Number(s)) => Some(Type::NumberLiteral(s.clone())),
        PatternKind::Literal(LiteralPattern::Bool(b)) => Some(Type::BoolLiteral(*b)),
        PatternKind::Literal(LiteralPattern::Null) => Some(Type::Null),
        _ => None,
    }
}

impl Checker {
    pub(super) fn public_overload_type(&self, name: &str) -> Option<Type> {
        let contracts = self.explicit_overload_contracts(name)?;
        Some(Type::overloaded(
            contracts
                .iter()
                .map(CheckedOverload::callable_type)
                .collect(),
        ))
    }

    pub(super) fn method_overload_type(&self, body: Option<ExprId>) -> Option<Type> {
        let contracts = &self
            .expr_types
            .resolution()
            .overloads
            .get(&body?)?
            .contracts;
        Some(Type::overloaded(
            contracts
                .iter()
                .map(CheckedOverload::callable_type)
                .collect(),
        ))
    }

    pub(super) fn overload_header(ty: &Type) -> Option<Type> {
        let signatures = ty.overload_signatures()?;
        let signatures = signatures
            .iter()
            .filter_map(|signature| match signature {
                Type::Function {
                    params,
                    return_type,
                    required_params,
                } => Some((params, return_type, *required_params)),
                _ => None,
            })
            .collect::<Vec<_>>();
        let length = signatures.iter().map(|(params, _, _)| params.len()).max()?;
        let params = (0..length)
            .map(|slot| {
                overload_union(
                    signatures
                        .iter()
                        .map(|(params, _, _)| params.get(slot).cloned().unwrap_or(Type::Undefined))
                        .collect(),
                )
            })
            .collect();
        let result = overload_union(
            signatures
                .iter()
                .map(|(_, result, _)| result.as_ref().clone())
                .collect(),
        );
        Some(Type::Function {
            params,
            return_type: Arc::new(result),
            required_params: signatures
                .iter()
                .map(|(_, _, required)| *required)
                .min()
                .unwrap_or(0),
        })
    }

    pub(super) fn record_overload_alias(&mut self, value: &Expr, span: Span) {
        if let ExprKind::Identifier(name) = &value.kind
            && let Some(contracts) = self.explicit_overload_contracts(name)
        {
            self.imported_dispatch.insert(
                span,
                DispatchSignature {
                    slot: 0,
                    cases: Vec::new(),
                    contracts,
                },
            );
        }
    }

    fn value_overload_contracts(
        &self,
        callee: ExprId,
        name: &str,
        span: Span,
    ) -> Option<Vec<CheckedOverload>> {
        let signatures = self.expr_types.get(&callee)?.overload_signatures()?;
        signatures
            .iter()
            .map(|signature| {
                let Type::Function {
                    params,
                    return_type,
                    required_params,
                } = signature
                else {
                    return None;
                };
                let mut type_parameters = Vec::new();
                super::type_var::map_children(signature, &mut |ty| {
                    if ty.is_generic_var()
                        && !type_parameters
                            .iter()
                            .any(|parameter: &Type| parameter.var_id() == ty.var_id())
                    {
                        type_parameters.push(ty.clone());
                    }
                    None
                });
                let constraints = type_parameters
                    .iter()
                    .map(|parameter| {
                        parameter
                            .var_id()
                            .and_then(|id| self.generic_constraints.get(&id).cloned())
                            .unwrap_or_default()
                    })
                    .collect();
                let names = self
                    .fn_param_names
                    .get(name)
                    .filter(|names| names.len() == params.len())
                    .cloned()
                    .unwrap_or_else(|| {
                        (0..params.len()).map(|slot| format!("arg{slot}")).collect()
                    });
                Some(CheckedOverload {
                    params: params.clone(),
                    result: return_type.as_ref().clone(),
                    required: *required_params,
                    names,
                    span,
                    defaults: vec![None; type_parameters.len()],
                    type_parameters,
                    constraints,
                })
            })
            .collect()
    }

    fn describe_overload(
        &self,
        name: &str,
        contract: &CheckedOverload,
        params: &[Type],
        result: &Type,
    ) -> String {
        let render = |ty: &Type| {
            super::inferred_type_annotation(ty, contract.span, &mut |id| {
                self.expr_types
                    .resolution()
                    .generic_names
                    .get(&id)
                    .cloned()
                    .unwrap_or_default()
            })
            .map(|annotation| crate::parser::ast::type_expr_to_string(&annotation))
            .unwrap_or_else(|| ty.to_string())
        };
        let generics = if contract.type_parameters.is_empty() {
            String::new()
        } else {
            format!(
                "<{}>",
                contract
                    .type_parameters
                    .iter()
                    .map(render)
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        let params = params
            .iter()
            .enumerate()
            .map(|(index, ty)| {
                let optional = if index >= contract.required {
                    " = …"
                } else {
                    ""
                };
                format!(
                    "{}: {}{optional}",
                    contract.names.get(index).map_or("_", String::as_str),
                    render(ty)
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        format!("fn {name}{generics}({params}): {}", render(result))
    }
    pub(super) fn contract_types(&mut self, names: &[String], span: Span) -> Vec<Type> {
        names
            .iter()
            .map(|name| self.named_contract(name, span))
            .collect()
    }

    pub(super) fn verify_contracts(&mut self, contracts: &[Type], actual: &Type, span: Span) {
        // A shape assertion checks readable object properties without creating
        // a mutable alias. Keep collection readonly restrictions intact.
        fn shape(ty: &Type) -> Type {
            super::type_var::map_children(ty, &mut |ty| {
                ty.readonly_inner()
                    .filter(|inner| matches!(inner, Type::Record(_)))
                    .map(shape)
            })
        }
        let shape = super::type_var::any_nested(actual, &|ty| {
            ty.readonly_inner()
                .is_some_and(|inner| matches!(inner, Type::Record(_)))
        })
        .then(|| shape(actual));
        fn requirement(checker: &Checker, ty: &Type, depth: usize) -> Type {
            if depth == 0 {
                return ty.clone();
            }
            super::type_var::map_children(ty, &mut |ty| {
                let name = match ty {
                    Type::Named(name) | Type::Applied { name, .. } => name,
                    _ => return None,
                };
                let info = checker.env.lookup_type(name)?;
                if info.opaque || info.attrs.brand || info.attrs.class.is_some() {
                    return None;
                }
                let resolved = checker.env.resolve_to_concrete(ty);
                (resolved != *ty).then(|| requirement(checker, &resolved, depth - 1))
            })
        }
        for expected in contracts {
            let required = requirement(self, expected, 32);
            if !self.types_compatible(&required, shape.as_ref().unwrap_or(actual)) {
                self.emit_error(
                    format!("declaration does not satisfy `{expected}`"),
                    span,
                    ErrorCode::TypeMismatch,
                    format!("found `{actual}`"),
                );
            }
        }
    }

    pub(super) fn validate_overload_contracts(
        &mut self,
        previous: &[CheckedOverload],
        contract: &CheckedOverload,
    ) {
        for earlier in previous {
            if earlier.required == contract.required && earlier.params == contract.params {
                self.emit_error(
                    "duplicate overload signature",
                    contract.span,
                    ErrorCode::TypeMismatch,
                    "parameter names and erased brands are not runtime discriminants",
                );
            } else if earlier.required <= contract.required
                && earlier.params.len() >= contract.params.len()
                && contract
                    .params
                    .iter()
                    .zip(&earlier.params)
                    .all(|(actual, expected)| self.types_compatible(expected, actual))
            {
                self.emit_error(
                    "shadowed overload signature",
                    contract.span,
                    ErrorCode::TypeMismatch,
                    "put the more specific contract before the broader contract",
                );
            }
            let overlap = earlier.required.max(contract.required)
                <= earlier.params.len().min(contract.params.len())
                && earlier
                    .params
                    .iter()
                    .zip(&contract.params)
                    .all(|(a, b)| self.types_compatible(a, b) || self.types_compatible(b, a));
            if overlap
                && !self.types_compatible(&earlier.result, &contract.result)
                && !self.types_compatible(&contract.result, &earlier.result)
            {
                self.emit_error(
                    "incompatible overlapping overload signatures",
                    contract.span,
                    ErrorCode::TypeMismatch,
                    "the same runtime arguments cannot promise incompatible results",
                );
            }
        }
    }

    pub(super) fn register_explicit_overloads(
        &mut self,
        decl: &FunctionDecl,
        span: Span,
    ) -> Option<(Vec<Type>, Type, usize)> {
        if decl.overload_signatures.is_empty() {
            return None;
        }
        let mut contracts: Vec<CheckedOverload> =
            Vec::with_capacity(decl.overload_signatures.len());
        for signature in &decl.overload_signatures {
            let contract = self.check_overload_signature(
                &signature.type_params,
                &signature.params,
                signature.return_type.as_ref(),
                signature.async_fn,
                signature.body.span,
            );
            self.validate_overload_contracts(&contracts, &contract);
            contracts.push(contract);
        }
        let length = contracts.iter().map(|c| c.params.len()).max().unwrap_or(0);
        if decl.params.len() != length {
            self.emit_error(
                "overload implementation parameter count does not cover its contracts",
                span,
                ErrorCode::TypeMismatch,
                format!("expected {length} implementation parameter slots"),
            );
        }
        let required = contracts.iter().map(|c| c.required).min().unwrap_or(0);
        let params = (0..length)
            .map(|slot| {
                let types = contracts
                    .iter()
                    .map(|c| c.params.get(slot).cloned().unwrap_or(Type::Undefined))
                    .collect();
                overload_union(types)
            })
            .collect();
        let result = overload_union(contracts.iter().map(|c| c.result.clone()).collect());
        let slot = (0..length)
            .find(|slot| {
                contracts.iter().all(|c| {
                    c.params.get(*slot).is_some_and(|ty| {
                        matches!(
                            ty,
                            Type::StringLiteral(_)
                                | Type::NumberLiteral(_)
                                | Type::BoolLiteral(_)
                                | Type::Null
                        )
                    })
                })
            })
            .unwrap_or(0);
        let cases = contracts
            .iter()
            .filter_map(|c| {
                c.params
                    .get(slot)
                    .map(|key| (key.clone(), c.result.clone()))
            })
            .collect();
        self.dispatch_functions.insert(span, decl.body.id);
        self.expr_types.resolution_mut().overloads.insert(
            decl.body.id,
            DispatchSignature {
                slot,
                cases,
                contracts,
            },
        );
        Some((params, result, required))
    }

    pub(super) fn check_overload_signature(
        &mut self,
        type_params: &[crate::parser::ast::TypeParam],
        parameters: &[crate::parser::ast::Param],
        result: Option<&crate::parser::ast::TypeExpr>,
        asynchronous: bool,
        span: Span,
    ) -> CheckedOverload {
        let outer = std::mem::take(&mut self.active_type_params);
        let mut hydrator = super::hydrator::Hydrator::new();
        for parameter in type_params {
            let generic = outer
                .get(&parameter.name)
                .cloned()
                .unwrap_or_else(|| hydrator.generic_for(&parameter.name, &mut self.next_var));
            self.expr_types
                .resolution_mut()
                .generic_names
                .insert(generic.var_id().unwrap(), parameter.name.clone());
            self.active_type_params
                .insert(parameter.name.clone(), generic);
        }
        self.register_generic_metadata("<overload>", type_params, parameters, span);
        let type_parameters: Vec<_> = type_params
            .iter()
            .filter_map(|p| self.active_type_params.get(&p.name).cloned())
            .collect();
        let constraints = type_parameters
            .iter()
            .map(|p| {
                p.var_id()
                    .and_then(|id| self.generic_constraints.get(&id).cloned())
                    .unwrap_or_default()
            })
            .collect();
        let defaults = self
            .fn_generic_defaults
            .remove("<overload>")
            .unwrap_or_else(|| vec![None; type_parameters.len()]);
        let params = parameters
            .iter()
            .map(|p| {
                p.type_ann
                    .as_ref()
                    .map(|t| self.resolve_type(t))
                    .unwrap_or(Type::Unknown)
            })
            .collect();
        let result = result.map(|t| self.resolve_type(t)).unwrap_or(Type::Unit);
        let result = if asynchronous {
            Type::Promise(Arc::new(result))
        } else {
            result
        };
        self.active_type_params = outer;
        CheckedOverload {
            params,
            result,
            required: parameters
                .iter()
                .rposition(|p| p.default.is_none())
                .map_or(0, |i| i + 1),
            names: parameters.iter().map(|p| p.name.clone()).collect(),
            span,
            type_parameters,
            constraints,
            defaults,
        }
    }

    pub(super) fn register_imported_overloads(
        &mut self,
        function: &crate::resolve::ImportedFunction,
        span: Span,
    ) {
        if function.overload_signatures.is_empty() {
            return;
        }
        let contracts = function
            .overload_signatures
            .iter()
            .map(|signature| {
                self.check_overload_signature(
                    &signature.type_params,
                    &signature.params,
                    signature.return_type.as_ref(),
                    signature.async_fn,
                    signature.declaration_span.unwrap_or(span),
                )
            })
            .collect();
        self.imported_dispatch.insert(
            span,
            DispatchSignature {
                slot: 0,
                cases: Vec::new(),
                contracts,
            },
        );
    }

    pub(super) fn explicit_overload_contracts(&self, name: &str) -> Option<Vec<CheckedOverload>> {
        let definition = self.env.lookup_def_span(name);
        if let Some(Type::Function { params, .. }) = self.env.lookup(name)
            && let Some(receiver) = params.first()
            && let Some((id, span)) = self
                .extension_overload_sets
                .get(name)
                .and_then(|sets| sets.get(super::dispatch::receiver_name(receiver).as_ref()))
            && definition.is_none_or(|definition| definition == *span)
        {
            return self
                .expr_types
                .resolution()
                .overloads
                .get(id)
                .map(|set| set.contracts.clone());
        }
        let span = definition?;
        let signatures = self.imported_dispatch.get(&span).or_else(|| {
            self.expr_types
                .resolution()
                .overloads
                .get(self.dispatch_functions.get(&span)?)
        })?;
        (!signatures.contracts.is_empty()).then(|| signatures.contracts.clone())
    }

    pub(super) fn resolve_explicit_overload(
        &mut self,
        name: &str,
        callee: ExprId,
        args: &[Arg],
        actual: &[Type],
        offset: usize,
        span: Span,
        explicit: &[Type],
    ) -> Option<Type> {
        let contracts = self
            .expr_types
            .resolution()
            .overloads
            .get(&callee)
            .map(|set| set.contracts.clone())
            .or_else(|| {
                self.expr_types
                    .resolution()
                    .dispatch
                    .get(&callee)
                    .and_then(|dispatch| {
                        self.struct_methods
                            .get(name)
                            .and_then(|methods| methods.get(&dispatch.receiver))
                            .and_then(|method| method.overload_body)
                            .or_else(|| {
                                self.extension_overload_sets
                                    .get(name)?
                                    .get(&dispatch.receiver)
                                    .map(|(id, _)| *id)
                            })
                    })
                    .and_then(|id| self.expr_types.resolution().overloads.get(&id))
                    .map(|set| set.contracts.clone())
            })
            .or_else(|| {
                if self.expr_types.resolution().dispatch.contains_key(&callee) {
                    return None;
                }
                self.explicit_overload_contracts(name)
                    .or_else(|| self.value_overload_contracts(callee, name, span))
            })?;
        let mut actual = actual.to_vec();
        for (index, arg) in args.iter().enumerate() {
            let (Arg::Positional(value) | Arg::Named { value, .. }) = arg;
            let literal = match &value.kind {
                ExprKind::String(s) => Some(Type::StringLiteral(s.clone())),
                ExprKind::Number(n) => Some(Type::NumberLiteral(n.clone())),
                ExprKind::Bool(b) => Some(Type::BoolLiteral(*b)),
                _ => None,
            };
            if let Some(literal) = literal {
                if let Some(ty) = actual.get_mut(index + offset) {
                    *ty = literal;
                }
            }
        }
        let candidates = contracts
            .iter()
            .map(|contract| crate::hir::OverloadCandidate {
                declaration_span: contract.span,
                signature: self.describe_overload(
                    name,
                    contract,
                    &contract.params,
                    &contract.result,
                ),
                selected: false,
                rejection: Some(
                    "argument names, arity, constraints or types do not satisfy this contract"
                        .into(),
                ),
            })
            .collect();
        self.expr_types.resolution_mut().overload_calls.insert(
            callee,
            crate::hir::OverloadCall {
                callee_span: span,
                candidates,
            },
        );
        let mut tuples = vec![Vec::with_capacity(actual.len())];
        for (index, ty) in actual.iter().enumerate() {
            let concrete = self.resolve_type_to_concrete(&ty.deep_resolved());
            let mut alternatives = match concrete {
                Type::TsUnion(parts) => parts,
                Type::Bool => vec![Type::BoolLiteral(true), Type::BoolLiteral(false)],
                _ => vec![ty.clone()],
            };
            // Independent union positions that no candidate distinguishes
            // stay together and are checked once, without a Cartesian product.
            let distinguishes = alternatives.len() > 1
                && contracts.iter().any(|contract| {
                    let argument = index.checked_sub(offset).and_then(|i| args.get(i));
                    let slot = match argument {
                        Some(Arg::Named { label, .. }) => {
                            contract.names.iter().position(|name| name == label)
                        }
                        _ => Some(index),
                    };
                    let Some(expected) = slot.and_then(|slot| contract.params.get(slot)) else {
                        return false;
                    };
                    let accepts = alternatives
                        .iter()
                        .map(|part| self.types_compatible(expected, part))
                        .collect::<Vec<_>>();
                    accepts.iter().any(|accepts| *accepts)
                        && accepts.iter().any(|accepts| !*accepts)
                });
            if !distinguishes {
                alternatives = vec![ty.clone()];
            }
            if tuples.len().saturating_mul(alternatives.len()) > 4096 {
                self.emit_error(
                    "cannot prove finite overload coverage within the checked tuple budget",
                    span,
                    ErrorCode::TypeMismatch,
                    "narrow correlated arguments before calling this overload set",
                );
                return Some(Type::Error);
            }
            let mut next = Vec::with_capacity(tuples.len() * alternatives.len());
            for tuple in tuples {
                for alternative in &alternatives {
                    let mut tuple = tuple.clone();
                    tuple.push(alternative.clone());
                    next.push(tuple);
                }
            }
            tuples = next;
        }
        let mut results = Vec::new();
        let mut selected = Vec::new();
        let mut selected_layout: Option<Vec<crate::hir::Argument>> = None;
        for tuple in tuples {
            let mut found = None;
            for contract in &contracts {
                if explicit.len() > contract.type_parameters.len() {
                    continue;
                }
                let mut substitutions = std::collections::HashMap::new();
                for (index, parameter) in contract.type_parameters.iter().enumerate() {
                    if let Some(id) = parameter.var_id() {
                        let value = explicit.get(index).cloned().unwrap_or_else(|| {
                            let value = Type::unbound(self.next_var);
                            self.next_var += 1;
                            value
                        });
                        substitutions.insert(id, value);
                    }
                }
                let mut instantiate = |ty: &Type| {
                    super::type_var::map_children(ty, &mut |part| {
                        part.var_id().and_then(|id| substitutions.get(&id).cloned())
                    })
                };
                let params: Vec<_> = contract.params.iter().map(&mut instantiate).collect();
                let result = instantiate(&contract.result);
                let mut covered = vec![false; params.len()];
                let mut applicable = tuple.len() <= params.len();
                let mut layout = vec![crate::hir::Argument::Default; params.len()];
                let mut named = false;
                let mut callbacks = Vec::new();
                for (index, ty) in tuple.iter().enumerate() {
                    let argument = index.checked_sub(offset).and_then(|i| args.get(i));
                    if let Some(Arg::Named { .. }) = argument {
                        named = true;
                    } else if argument.is_some() && named {
                        applicable = false;
                        break;
                    }
                    let slot = match argument {
                        Some(Arg::Named { label, .. }) => {
                            contract.names.iter().position(|name| name == label)
                        }
                        _ => Some(index),
                    };
                    let Some(slot) = slot.filter(|slot| *slot < params.len()) else {
                        applicable = false;
                        break;
                    };
                    if covered[slot] {
                        applicable = false;
                        break;
                    }
                    covered[slot] = true;
                    layout[slot] = index
                        .checked_sub(offset)
                        .map_or(crate::hir::Argument::Pipe, crate::hir::Argument::Source);
                    if let Some(Arg::Positional(value) | Arg::Named { value, .. }) = argument
                        && matches!(value.kind, ExprKind::Arrow { .. })
                    {
                        callbacks.push((value, slot));
                        continue;
                    }
                    if super::unify::unify(&params[slot], ty).is_err()
                        && !self.types_compatible(&params[slot], ty)
                    {
                        applicable = false;
                        break;
                    }
                }
                applicable &= covered
                    .iter()
                    .take(contract.required)
                    .all(|covered| *covered);
                let definitions_before = self.unused.defined_names.len();
                let imports_before = self.unused.imported_names.len();
                let mut invalid_before = Vec::new();
                let mut callback_diagnostics = Vec::new();
                if applicable && !callbacks.is_empty() {
                    for (callback, _) in &callbacks {
                        crate::walk::walk_expr(callback, &mut |expr| {
                            invalid_before.push((expr.id, self.invalid_exprs.contains(&expr.id)));
                        });
                    }
                    let outer = std::mem::take(&mut self.problems);
                    for (callback, slot) in callbacks {
                        let actual =
                            self.check_expr_with_expected(callback, Some(params[slot].clone()));
                        if super::unify::unify(&params[slot], &actual).is_err()
                            && !self.types_compatible(&params[slot], &actual)
                        {
                            applicable = false;
                        }
                    }
                    applicable &= !self.problems.has_errors();
                    let rejection = self
                        .problems
                        .errors()
                        .map(|diagnostic| diagnostic.message.as_str())
                        .collect::<Vec<_>>()
                        .join("; ");
                    callback_diagnostics = self.problems.take();
                    self.problems = outer;
                    if !rejection.is_empty()
                        && let Some(candidate) = self
                            .expr_types
                            .resolution_mut()
                            .overload_calls
                            .get_mut(&callee)
                            .and_then(|call| {
                                call.candidates
                                    .iter_mut()
                                    .find(|candidate| candidate.declaration_span == contract.span)
                            })
                    {
                        candidate.rejection = Some(rejection);
                    }
                }
                if applicable {
                    for (index, parameter) in contract.type_parameters.iter().enumerate() {
                        let Some(value) = parameter.var_id().and_then(|id| substitutions.get(&id))
                        else {
                            continue;
                        };
                        if value.is_unbound()
                            && let Some(Some(default)) = contract.defaults.get(index)
                        {
                            let default = instantiate(default);
                            let _ = super::unify::unify(value, &default);
                        }
                        for constraint in &contract.constraints[index] {
                            if !self
                                .types_compatible(&instantiate(constraint), &value.deep_resolved())
                            {
                                applicable = false;
                            }
                        }
                    }
                }
                applicable &= covered
                    .iter()
                    .take(contract.required)
                    .all(|covered| *covered);
                if !applicable {
                    self.unused.defined_names.truncate(definitions_before);
                    self.unused.imported_names.truncate(imports_before);
                    for (id, was_invalid) in invalid_before {
                        if !was_invalid {
                            self.invalid_exprs.remove(&id);
                        }
                    }
                }
                if applicable {
                    for diagnostic in callback_diagnostics {
                        self.problems.push(diagnostic);
                    }
                    while layout.last() == Some(&crate::hir::Argument::Default) {
                        layout.pop();
                    }
                    found = Some((
                        result.deep_resolved(),
                        contract.span,
                        params,
                        contract.required,
                        layout,
                        contract,
                    ));
                    break;
                }
            }
            if let Some((result, definition, params, required, layout, contract)) = found {
                if selected_layout
                    .as_ref()
                    .is_some_and(|previous| previous != &layout)
                {
                    self.emit_error(
                        "ambiguous named overload argument positions",
                        span,
                        ErrorCode::TypeMismatch,
                        "narrow the arguments to one contract before using named arguments",
                    );
                    return Some(Type::Error);
                }
                selected_layout = Some(layout);
                let description = self.describe_overload(name, contract, &params, &result);
                results.push(result.clone());
                selected.push(definition);
                let signature = Type::Function {
                    params,
                    return_type: Arc::new(result),
                    required_params: required,
                };
                if let Some(projection) = self
                    .expr_types
                    .resolution_mut()
                    .overload_calls
                    .get_mut(&callee)
                    && let Some(candidate) = projection
                        .candidates
                        .iter_mut()
                        .find(|candidate| candidate.declaration_span == definition)
                {
                    candidate.selected = true;
                    candidate.rejection = None;
                    candidate.signature = description;
                }
                self.expr_types.insert(callee, Arc::new(signature));
            } else {
                let candidates = contracts
                    .iter()
                    .map(|c| {
                        format!(
                            "({}) -> {}",
                            c.params
                                .iter()
                                .map(ToString::to_string)
                                .collect::<Vec<_>>()
                                .join(", "),
                            c.result
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("; ");
                self.emit_error(
                    format!("no overload of `{name}` accepts these arguments"),
                    span,
                    ErrorCode::TypeMismatch,
                    format!(
                        "candidates: {candidates}; no candidate covers argument tuple ({})",
                        tuple
                            .iter()
                            .map(ToString::to_string)
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                );
                return Some(Type::Error);
            }
        }
        selected.dedup();
        if let Some(layout) = selected_layout {
            self.argument_slots.insert(callee, layout);
        }
        self.expr_types
            .resolution_mut()
            .selected_overloads
            .insert(callee, selected);
        Some(overload_union(results))
    }

    pub(super) fn dispatch_result(
        &self,
        name: &str,
        args: &[Arg],
        actual: &[Type],
        offset: usize,
    ) -> Option<Arc<Type>> {
        let span = self.env.lookup_def_span(name)?;
        let signature = self.imported_dispatch.get(&span).or_else(|| {
            self.expr_types
                .resolution()
                .overloads
                .get(self.dispatch_functions.get(&span)?)
        })?;
        let index = args.iter().enumerate().position(|(i, a)| match a {
            Arg::Named { label, .. } => {
                self.fn_param_names
                    .get(name)
                    .and_then(|names| names.get(signature.slot))
                    == Some(label)
            }
            Arg::Positional(_) => i + offset == signature.slot,
        })?;
        let (Arg::Named { value, .. } | Arg::Positional(value)) = &args[index];
        let key = match &value.kind {
            ExprKind::String(s) => Type::StringLiteral(s.clone()),
            ExprKind::Number(n) => Type::NumberLiteral(n.clone()),
            ExprKind::Bool(b) => Type::BoolLiteral(*b),
            _ => actual.get(index + offset)?.deep_resolved(),
        };
        signature
            .cases
            .iter()
            .find(|(t, _)| t == &key)
            .map(|(_, ty)| Arc::new(ty.clone()))
    }
}

/// Restrict a body to a written argument tuple before checking that tuple's result.
/// No runtime dispatch is synthesized; only statically impossible match arms disappear.
pub(super) fn restrict_body(body: &mut Expr, names: &[String], params: &[Type]) {
    fn value_type(expr: &Expr, names: &[String], params: &[Type]) -> Option<Type> {
        match &expr.kind {
            ExprKind::Identifier(name) => names
                .iter()
                .position(|n| n == name)
                .and_then(|slot| params.get(slot))
                .cloned(),
            ExprKind::String(value) => Some(Type::StringLiteral(value.clone())),
            ExprKind::Number(value) => Some(Type::NumberLiteral(value.clone())),
            ExprKind::Bool(value) => Some(Type::BoolLiteral(*value)),
            ExprKind::Null => Some(Type::Null),
            _ => None,
        }
    }
    fn matches(pattern: &PatternKind, ty: &Type) -> Option<bool> {
        if let Type::TsUnion(parts) = ty {
            let results = parts
                .iter()
                .map(|part| matches(pattern, part))
                .collect::<Option<Vec<_>>>()?;
            return Some(results.into_iter().any(|result| result));
        }
        if let Some(key) = literal_key(pattern)
            && matches!(
                ty,
                Type::StringLiteral(_) | Type::NumberLiteral(_) | Type::BoolLiteral(_) | Type::Null
            )
        {
            return Some(key == *ty);
        }
        match pattern {
            PatternKind::Wildcard | PatternKind::Binding(_) => Some(true),
            PatternKind::Variant { name, .. } if name == "None" => {
                if *ty == Type::Undefined {
                    Some(true)
                } else if ty.is_option() {
                    None
                } else {
                    Some(false)
                }
            }
            PatternKind::Variant { name, fields } if name == "Some" => {
                if *ty == Type::Undefined {
                    return Some(false);
                }
                if ty.is_option() {
                    return None;
                }
                if let crate::parser::ast::VariantPatternFields::Positional(fields) = fields
                    && let [field] = fields.as_slice()
                {
                    matches(&field.kind, ty)
                } else {
                    Some(true)
                }
            }
            _ => None,
        }
    }
    fn covers(pattern: &PatternKind, ty: &Type) -> bool {
        if let Type::TsUnion(parts) = ty {
            parts.iter().all(|part| covers(pattern, part))
        } else {
            matches(pattern, ty) == Some(true)
        }
    }
    fn condition(expr: &Expr, names: &[String], params: &[Type]) -> Option<bool> {
        use crate::parser::ast::BinOp;
        if let ExprKind::Bool(value) = &expr.kind {
            return Some(*value);
        }
        let ExprKind::Binary { left, op, right } = &expr.kind else {
            return None;
        };
        let left = value_type(left, names, params)?;
        if *op == BinOp::Is {
            let ExprKind::Identifier(name) = &right.kind else {
                return None;
            };
            let kind = match left {
                Type::String | Type::StringLiteral(_) => "string",
                Type::Number | Type::NumberLiteral(_) => "number",
                Type::Bool | Type::BoolLiteral(_) => "boolean",
                _ => return None,
            };
            return Some(kind == name);
        }
        let right = value_type(right, names, params)?;
        if matches!(
            (&left, &right),
            (Type::StringLiteral(_), Type::StringLiteral(_))
                | (Type::NumberLiteral(_), Type::NumberLiteral(_))
                | (Type::BoolLiteral(_), Type::BoolLiteral(_))
        ) {
            match op {
                BinOp::Eq => Some(left == right),
                BinOp::NotEq => Some(left != right),
                _ => None,
            }
        } else {
            None
        }
    }
    crate::walk::walk_expr_mut(body, &mut |expr| {
        match &mut expr.kind {
            ExprKind::Match { subject, arms } => {
                let Some(ty) = value_type(subject, names, params) else {
                    return;
                };
                // Preserve the absence arm for Option exhaustiveness, but
                // exclude its unreachable result from a present call's proof.
                for arm in arms.iter_mut() {
                    if matches(&arm.pattern.kind, &ty) == Some(false)
                        && matches!(&arm.pattern.kind, PatternKind::Variant { name, .. } if name == "None")
                    {
                        arm.body.kind = ExprKind::Unreachable;
                    }
                }
                arms.retain(|arm| matches(&arm.pattern.kind, &ty) != Some(false)
                    || matches!(&arm.pattern.kind, PatternKind::Variant { name, .. } if name == "None"));
                if let [arm] = arms.as_mut_slice()
                    && arm.guard.is_none()
                    && covers(&arm.pattern.kind, &ty)
                    && (matches!(
                        arm.pattern.kind,
                        PatternKind::Literal(_) | PatternKind::Wildcard
                    ) || matches!(&arm.pattern.kind, PatternKind::Variant { name, .. } if name == "None"))
                {
                    arm.pattern.kind = PatternKind::Wildcard;
                }
            }
            ExprKind::If {
                branches,
                otherwise,
            } => {
                let mut chosen = false;
                for branch in branches {
                    match condition(&branch.condition, names, params) {
                        Some(false) => branch.body.kind = ExprKind::Unreachable,
                        Some(true) if !chosen => {
                            chosen = true;
                            branch.condition.kind = ExprKind::Bool(true);
                        }
                        _ if chosen => branch.body.kind = ExprKind::Unreachable,
                        _ => {}
                    }
                }
                if chosen {
                    otherwise.kind = ExprKind::Unreachable;
                }
            }
            _ => {}
        }
    });
}
