use std::sync::Arc;

use super::{Arg, Checker, Expr, ExprId, ExprKind, Span, Type};
use crate::hir::{Argument, Boundary, CallableId, ResolvedCall};

impl Checker {
    pub(super) fn record_reference(&mut self, id: ExprId, name: &str) {
        let span = self.env.lookup_def_span(name);
        let hir = self.expr_types.resolution_mut();
        let symbol = hir.binding(name, span);
        hir.references.insert(id, symbol);
        if !hir.foreign_types.contains_key(&id)
            && let Some(raw) = span.and_then(|s| hir.foreign_imports.get(&s)).cloned()
        {
            hir.foreign_types.insert(id, raw);
        }
    }

    pub(super) fn has_declared_signature(&self, name: &str) -> bool {
        let hir = self.expr_types.resolution();
        self.env.lookup_def_span(name).is_none_or(|span| {
            hir.functions.get(name) == Some(&span) || hir.imports.contains_key(&span)
        })
    }

    pub(super) fn record_alias(&mut self, value: &Expr, span: Span) {
        let ExprKind::Identifier(name) = &value.kind else {
            return;
        };
        let Some(def) = self.env.lookup_def_span(name) else {
            return;
        };
        let hir = self.expr_types.resolution_mut();
        if let Some(boundary) = hir.imports.get(&def).copied() {
            hir.imports.insert(span, boundary);
        }
        if let Some(raw) = hir.foreign_imports.get(&def).cloned() {
            hir.foreign_imports.insert(span, raw);
        }
        if hir.variadic.contains(&def) {
            hir.variadic.insert(span);
        }
        if let Some(symbol) = hir.references.get(&value.id).copied() {
            let target = hir.aliases.get(&def).copied().unwrap_or(CallableId(symbol));
            hir.aliases.insert(span, target);
        }
    }

    pub(super) fn record_call(
        &mut self,
        expr: &Expr,
        callee: &Expr,
        args: &[Arg],
        result: &Type,
        piped: bool,
    ) {
        let signature = self.expr_types.get(&callee.id).cloned();
        let foreign_overload = self.selected_probes.remove(&callee.id);
        let hir = self.expr_types.resolution_mut();
        if self.foreign_constructs.contains(&callee.id) {
            hir.constructors.insert(
                expr.id,
                crate::hir::Constructor::Foreign { construct: true },
            );
        }
        let mut boundary = Boundary::Native;
        let target = if let Some(id) = hir.dispatch.get(&callee.id).and_then(|d| d.callable) {
            id
        } else if let ExprKind::Identifier(name) = &callee.kind {
            let span = self.env.lookup_def_span(name);
            let symbol = hir.binding(name, span);
            hir.references.insert(callee.id, symbol);
            if let Some(plan) = span.and_then(|s| hir.imports.get(&s)) {
                boundary = *plan;
            }
            span.and_then(|s| hir.aliases.get(&s))
                .copied()
                .unwrap_or(CallableId(symbol))
        } else {
            let name = match &callee.kind {
                ExprKind::Member { field, .. } => field.as_str(),
                _ => "<expression>",
            };
            CallableId(hir.binding(name, Some(callee.span)))
        };
        if foreign_overload.is_some() || matches!(signature.as_deref(), Some(Type::Foreign { .. }))
        {
            boundary = Boundary::Foreign;
        }
        let receiver = usize::from(
            hir.dispatch
                .get(&callee.id)
                .is_some_and(|d| d.receiver_argument),
        );
        let mut arguments = self
            .argument_slots
            .remove(&callee.id)
            .unwrap_or_else(|| (0..args.len()).map(Argument::Source).collect());
        if receiver != 0 {
            for slot in &mut arguments {
                if let Argument::Source(index) = slot {
                    *index += 1;
                }
            }
            // Slot validation reserves an implicit prefix for both pipes and receivers.
            if arguments.first() == Some(&Argument::Pipe) {
                arguments[0] = Argument::Source(0);
            } else {
                arguments.insert(0, Argument::Source(0));
            }
        }
        if piped {
            for slot in &mut arguments {
                if let Argument::Source(index) = slot
                    && *index >= receiver
                {
                    let (Arg::Positional(value) | Arg::Named { value, .. }) =
                        &args[*index - receiver];
                    if matches!(value.kind, ExprKind::Placeholder) {
                        *slot = Argument::Pipe;
                    }
                }
            }
            if !arguments.contains(&Argument::Pipe) {
                arguments.insert(0, Argument::Pipe);
            }
        }
        hir.calls.insert(
            expr.id,
            ResolvedCall {
                target,
                callee: callee.id,
                span: expr.span,
                signature,
                result: Arc::new(result.clone()),
                arguments,
                boundary,
                foreign_overload,
            },
        );
    }
}
