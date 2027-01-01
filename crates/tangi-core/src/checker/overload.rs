use std::sync::Arc;

use super::{Checker, ErrorCode, Type};
use crate::lexer::span::Span;
use crate::parser::ast::{Arg, ExprKind, FunctionDecl, ItemKind, LiteralPattern, PatternKind};

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DispatchSignature {
    pub slot: usize,
    pub cases: Vec<(Type, Type)>,
}

impl DispatchSignature {
    pub(crate) fn signatures(&self) -> Vec<(Type, &Type)> {
        let mut groups: Vec<(Type, &Type)> = Vec::new();
        for (input, result) in &self.cases {
            match groups.iter_mut().find(|(_, ty)| *ty == result) {
                Some((Type::TsUnion(inputs), _)) => inputs.push(input.clone()),
                Some((first, _)) => *first = Type::TsUnion(vec![first.clone(), input.clone()]),
                None => groups.push((input.clone(), result)),
            }
        }
        groups
    }
}

fn dispatch_key(pattern: &PatternKind) -> Option<Type> {
    match pattern {
        PatternKind::Literal(LiteralPattern::String(s)) => Some(Type::StringLiteral(s.clone())),
        PatternKind::Literal(LiteralPattern::Number(s)) => Some(Type::NumberLiteral(s.clone())),
        PatternKind::Literal(LiteralPattern::Bool(b)) => Some(Type::BoolLiteral(*b)),
        PatternKind::Literal(LiteralPattern::Null) => Some(Type::Null),
        _ => None,
    }
}

fn domain(ty: &Type) -> Option<Vec<Type>> {
    match ty {
        Type::Bool => Some(vec![Type::BoolLiteral(true), Type::BoolLiteral(false)]),
        Type::TsUnion(types)
            if types.iter().all(|t| {
                matches!(
                    t,
                    Type::StringLiteral(_)
                        | Type::NumberLiteral(_)
                        | Type::BoolLiteral(_)
                        | Type::Null
                )
            }) =>
        {
            Some(types.clone())
        }
        _ => None,
    }
}

impl Checker {
    pub(super) fn contract_types(&mut self, names: &[String], span: Span) -> Vec<Type> {
        names
            .iter()
            .map(|name| self.named_contract(name, span))
            .collect()
    }

    pub(super) fn verify_contracts(&mut self, contracts: &[Type], actual: &Type, span: Span) {
        for expected in contracts {
            if !self.types_compatible(expected, actual) {
                self.emit_error(
                    format!("declaration does not satisfy `{expected}`"),
                    span,
                    ErrorCode::TypeMismatch,
                    format!("found `{actual}`"),
                );
            }
        }
    }

    pub(super) fn prepare_dispatch(
        &mut self,
        decl: &FunctionDecl,
        params: &[Type],
    ) -> Option<usize> {
        if !decl.overload {
            return None;
        }
        let result = self.dispatch_slot(decl, params);
        match result {
            Ok((slot, span)) => {
                self.dispatch_matches.insert(span);
                Some(slot)
            }
            Err(reason) => {
                self.emit_error(
                    "invalid `#[overload]`",
                    decl.body.span,
                    ErrorCode::TypeMismatch,
                    reason,
                );
                None
            }
        }
    }

    fn dispatch_slot(
        &mut self,
        decl: &FunctionDecl,
        params: &[Type],
    ) -> Result<(usize, Span), &'static str> {
        let mut expr = &*decl.body;
        if let ExprKind::Block(items) = &expr.kind {
            if let [item] = items.as_slice()
                && let ItemKind::Expr(value) = &item.kind
            {
                expr = value;
            }
        }
        let ExprKind::Match { subject, arms } = &expr.kind else {
            return Err("use a single exhaustive match as the function body");
        };
        let ExprKind::Identifier(name) = &subject.kind else {
            return Err("match a parameter directly");
        };
        let slot = decl
            .params
            .iter()
            .position(|p| &p.name == name)
            .ok_or("match a parameter directly")?;
        if decl.params[slot].default.is_some() {
            return Err(
                "a defaulted dispatch parameter cannot select a unique signature when omitted",
            );
        }
        let mut remaining = domain(&self.resolve_type_to_concrete(&params[slot]))
            .ok_or("use a finite literal union or boolean parameter")?;
        for arm in arms {
            if arm.guard.is_some() {
                return Err("guarded overloads cannot determine a unique return type");
            }
            let key = dispatch_key(&arm.pattern.kind)
                .ok_or("enumerate every literal without a catch-all")?;
            let index = remaining
                .iter()
                .position(|t| t == &key)
                .ok_or("duplicate or out-of-domain overload case")?;
            remaining.swap_remove(index);
        }
        if !remaining.is_empty() {
            return Err("missing overload cases");
        }
        Ok((slot, expr.span))
    }

    pub(super) fn finish_dispatch(
        &mut self,
        decl: &FunctionDecl,
        slot: usize,
        span: Span,
        asynchronous: bool,
    ) {
        let mut expr = &*decl.body;
        if let ExprKind::Block(items) = &expr.kind
            && let Some(item) = items.last()
            && let ItemKind::Expr(value) = &item.kind
        {
            expr = value;
        }
        let ExprKind::Match { arms, .. } = &expr.kind else {
            return;
        };
        let mut cases = Vec::with_capacity(arms.len());
        for arm in arms {
            let Some(key) = dispatch_key(&arm.pattern.kind) else {
                return;
            };
            let Some(ty) = self.expr_types.get(&arm.body.id) else {
                return;
            };
            let mut ty = ty.deep_resolved();
            if asynchronous {
                ty = ty.async_return_type();
            }
            if super::inferred_type_annotation(&ty, arm.span, &mut |_| String::new()).is_none() {
                self.emit_error(
                    "cannot expose overload result",
                    arm.span,
                    ErrorCode::TypeMismatch,
                    "return a value with a nameable public type",
                );
                return;
            }
            cases.push((key, ty));
        }
        let signature = DispatchSignature { slot, cases };
        self.dispatch_functions.insert(span, decl.body.id);
        self.expr_types
            .resolution_mut()
            .overloads
            .insert(decl.body.id, signature);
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
            _ => actual.get(index)?.deep_resolved(),
        };
        signature
            .cases
            .iter()
            .find(|(t, _)| t == &key)
            .map(|(_, ty)| Arc::new(ty.clone()))
    }
}
