//! Lower checked operations without copying their expression trees. Each plan is
//! keyed by the original expression (the stage for pipes); operands index the
//! source tree, so their spans and types survive permutation and capture.

pub(crate) mod capture_names;
pub(crate) mod matches;
pub(crate) mod returns;

use std::collections::HashMap;

use crate::hir::{Argument, Resolution};
use crate::lexer::span::Span;
use crate::parser::ast::{Arg, Expr, ExprId, ExprKind, TypedArg, TypedExpr, TypedProgram};
use crate::walk;

pub(crate) struct Lowering {
    pub matches: matches::Matches,
    pub returns: returns::Returns,
    pub calls: HashMap<ExprId, Invocation>,
    pub optimizations: crate::optimizer::Plan,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Target {
    Direct,
    Static,
    Trait,
    Intrinsic,
    Parse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub(crate) enum Input {
    Pipe,
    Callee,
    Argument(usize),
    Hole(usize),
    Default,
}

#[derive(Debug)]
pub(crate) struct Invocation {
    pub span: Span,
    pub target: Target,
    /// Bind each input once, in this order, before producing a closure or calling.
    pub bindings: Vec<Input>,
    /// Physical argument order, after evaluation. Holes retain source order.
    pub slots: Vec<Input>,
}

impl Lowering {
    pub fn new(program: &TypedProgram) -> Self {
        let mut calls = HashMap::new();
        walk::walk_program(program, &mut |expr| {
            // Preorder: an explicit stage call is already lowered with its pipe input.
            let (stage, pipe) = match &expr.kind {
                ExprKind::Pipe { left, right } => (right.as_ref(), Some(left.as_ref())),
                ExprKind::Call { .. } => (expr, None),
                _ => return,
            };
            if stage.id != ExprId::SYNTHETIC {
                calls.entry(stage.id).or_insert_with(|| {
                    let plan = Invocation::lower(&program.resolution, stage, pipe);
                    debug_assert!(plan.valid(stage));
                    plan
                });
            }
        });
        Self {
            matches: matches::Matches::new(program),
            returns: returns::Returns::new(program),
            calls,
            optimizations: crate::optimizer::Plan::new(program),
        }
    }
}

pub(crate) fn value<T>(arg: &Arg<T>) -> &Expr<T> {
    let (Arg::Named { value, .. } | Arg::Positional(value)) = arg;
    value
}

fn literal<T>(expr: &Expr<T>) -> bool {
    matches!(
        expr.kind,
        ExprKind::Number(_)
            | ExprKind::String(_)
            | ExprKind::Bool(_)
            | ExprKind::Null
            | ExprKind::Unit
    )
}

// Uncaptured operands move into generated continuation/placeholder scopes.
// Keep source bindings in that namespace outside those scopes.
fn capture_name(name: &str) -> bool {
    matches!(name, "$pipe" | "$fn")
        || ["$arg", "$hole"].iter().any(|prefix| {
            name.strip_prefix(prefix).is_some_and(|suffix| {
                !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit())
            })
        })
}

/// Only local immutable bindings and primitive literals can be read again
/// or later without observing a different value. Imports are live bindings;
/// members and indexes may invoke getters.
pub(crate) fn stable_operand<T>(hir: &Resolution, expr: &Expr<T>) -> bool {
    match &expr.kind {
        ExprKind::Number(_) | ExprKind::String(_) | ExprKind::Bool(_) | ExprKind::Null => true,
        ExprKind::Identifier(name) if capture_name(name) => false,
        ExprKind::Identifier(_) => hir.stable_local(expr.id),
        _ => false,
    }
}

// Leave callback literals inline so the surrounding call context types their parameters.
fn stable(hir: &Resolution, expr: &TypedExpr) -> bool {
    matches!(
        expr.kind,
        ExprKind::Arrow { .. } | ExprKind::DotShorthand { .. } | ExprKind::Unit
    ) || match &expr.kind {
        ExprKind::Identifier(_) => {
            stable_operand(hir, expr)
                || hir
                    .references
                    .get(&expr.id)
                    .is_some_and(|id| hir.declaration(*id).module == crate::hir::Module::Prelude)
        }
        _ => literal(expr),
    }
}

impl Target {
    pub(crate) fn captures_partial_argument<T>(self, hir: &Resolution, expr: &Expr<T>) -> bool {
        !matches!(expr.kind, ExprKind::Placeholder)
            && !literal(expr)
            && !(matches!(self, Self::Direct | Self::Static) && stable_operand(hir, expr))
    }
}

impl Invocation {
    /// Captures form a strict subsequence of source evaluation order. Slots
    /// may reorder or reuse a capture but cannot refer to a nonexistent input.
    fn valid(&self, stage: &TypedExpr) -> bool {
        let arity = match &stage.kind {
            ExprKind::Call { args, .. } => args.len(),
            _ => 0,
        };
        let mut previous = None;
        for binding in &self.bindings {
            let position = match *binding {
                Input::Pipe => 0,
                Input::Callee => 1,
                Input::Argument(i) if i < arity => i + 2,
                _ => return false,
            };
            if previous.is_some_and(|last| last >= position) {
                return false;
            }
            previous = Some(position);
        }
        self.slots.iter().all(|slot| match *slot {
            Input::Argument(i) | Input::Hole(i) => i < arity,
            Input::Pipe | Input::Default => true,
            Input::Callee => false,
        })
    }

    pub(crate) fn target<T>(hir: &Resolution, stage: &Expr<T>, callee: &Expr<T>) -> Target {
        if let Some(dispatch) = hir.dispatch.get(&callee.id) {
            if dispatch.stdlib {
                Target::Intrinsic
            } else if dispatch.trait_name.is_some() {
                Target::Trait
            } else {
                Target::Static
            }
        } else if matches!(&stage.kind, ExprKind::Parse { value, .. } if matches!(value.kind, ExprKind::Placeholder))
        {
            Target::Parse
        } else {
            Target::Direct
        }
    }
    pub fn intrinsic_receiver<'a>(
        hir: &Resolution,
        callee: &'a TypedExpr,
    ) -> Option<&'a TypedExpr> {
        if let ExprKind::Member { object, .. } = &callee.kind
            && hir
                .dispatch
                .get(&callee.id)
                .is_some_and(|d| d.stdlib && d.receiver_argument)
        {
            return Some(object);
        }
        None
    }

    pub fn lower(hir: &Resolution, stage: &TypedExpr, pipe: Option<&TypedExpr>) -> Self {
        let (callee, args): (_, &[TypedArg]) = match &stage.kind {
            ExprKind::Call { callee, args, .. } => (callee.as_ref(), args),
            _ => (stage, &[]),
        };
        let call = hir.calls.get(&stage.id);
        let target = Self::target(hir, stage, callee);
        let pipe = pipe.or_else(|| Self::intrinsic_receiver(hir, callee));
        let source = |i: usize| {
            if matches!(value(&args[i]).kind, ExprKind::Placeholder) {
                if pipe.is_some() {
                    Input::Pipe
                } else {
                    Input::Hole(i)
                }
            } else {
                Input::Argument(i)
            }
        };
        // Plain positional calls omit trailing defaults. Only labels can
        // leave a gap that needs an explicit absent value.
        let mut slots: Vec<_> = if let Some(call) = call
            && args.iter().any(|a| matches!(a, Arg::Named { .. }))
        {
            call.arguments
                .iter()
                .map(|slot| match *slot {
                    Argument::Pipe => Input::Pipe,
                    Argument::Default => Input::Default,
                    Argument::Source(i) => source(i),
                })
                .collect()
        } else {
            (0..args.len()).map(source).collect()
        };
        while slots.last() == Some(&Input::Default) {
            slots.pop();
        }
        if pipe.is_some() && !slots.contains(&Input::Pipe) {
            slots.insert(0, Input::Pipe);
        }
        let partial = slots.iter().any(|s| matches!(s, Input::Hole(_)));
        let reordered = !slots
            .iter()
            .filter_map(|s| match s {
                Input::Argument(i) => Some(*i),
                _ => None,
            })
            .is_sorted();
        let mut bindings = Vec::new();
        if let Some(left) = pipe {
            // Moving a pipe past immutable leading reads does not change
            // evaluation. Getters, live imports and mutable reads still require
            // the pipe to run before evaluating the invocation.
            let pipe_index = slots.iter().position(|slot| *slot == Input::Pipe);
            let moved = pipe_index.is_none_or(|index| {
                slots[index + 1..].contains(&Input::Pipe)
                    || slots[..index].iter().any(|slot| match slot {
                        Input::Argument(i) => !stable_operand(hir, value(&args[*i])),
                        Input::Default => false,
                        _ => true,
                    })
            });
            let dynamic = target == Target::Direct && !stable(hir, callee);
            if (dynamic || moved || reordered || target == Target::Intrinsic) && !stable(hir, left)
            {
                bindings.push(Input::Pipe);
            }
        }
        // A pipe capture introduces a synchronous continuation. If a later
        // argument awaits, evaluate the callee and effectful arguments in
        // source order outside that continuation.
        let capture_call = !bindings.is_empty()
            && target == Target::Direct
            && args
                .iter()
                .any(|arg| crate::checker::body_has_promise_await(value(arg)));
        if target == Target::Direct
            && ((partial && !stable_operand(hir, callee))
                || capture_call
                || (reordered && !stable(hir, callee)))
        {
            bindings.push(Input::Callee);
        }
        for (i, arg) in args.iter().enumerate() {
            let expr = value(arg);
            if (partial && target.captures_partial_argument(hir, expr))
                || ((reordered || capture_call || target == Target::Intrinsic)
                    && !matches!(expr.kind, ExprKind::Placeholder)
                    && !stable(hir, expr))
            {
                bindings.push(Input::Argument(i));
            }
        }
        Self {
            span: stage.span,
            target,
            slots,
            bindings,
        }
    }
}
