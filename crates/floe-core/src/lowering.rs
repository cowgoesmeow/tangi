//! Lower checked operations without copying their expression trees. Each plan is
//! keyed by the original expression (the stage for pipes); operands index the
//! source tree, so their spans and types survive permutation and capture.

pub(crate) mod capture_names;
pub(crate) mod matches;
pub(crate) mod returns;

use std::collections::HashMap;

use crate::hir::{Argument, Boundary, Resolution};
use crate::lexer::span::Span;
use crate::parser::ast::{Arg, ExprId, ExprKind, TypedArg, TypedExpr, TypedProgram};
use crate::walk;

pub(crate) struct Lowering {
    pub matches: matches::Matches,
    pub returns: returns::Returns,
    pub calls: HashMap<ExprId, Invocation>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Target {
    Direct,
    Static,
    Trait,
    Intrinsic,
    Guarded { promise: bool },
    Parse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
                calls
                    .entry(stage.id)
                    .or_insert_with(|| Invocation::lower(&program.resolution, stage, pipe));
            }
        });
        Self {
            matches: matches::Matches::new(program),
            returns: returns::Returns::new(program),
            calls,
        }
    }
}

pub(crate) fn value(arg: &TypedArg) -> &TypedExpr {
    let (Arg::Named { value, .. } | Arg::Positional(value)) = arg;
    value
}

fn literal(expr: &TypedExpr) -> bool {
    matches!(
        expr.kind,
        ExprKind::Number(_) | ExprKind::String(_) | ExprKind::Bool(_) | ExprKind::Null | ExprKind::Unit
    )
}

// Uncaptured operands move into generated continuation/placeholder scopes.
// Keep source bindings in that namespace outside those scopes.
fn capture_name(name: &str) -> bool {
    matches!(name, "$pipe" | "$fn")
        || ["$arg", "$hole"].iter().any(|prefix| {
            name.strip_prefix(prefix)
                .is_some_and(|suffix| !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()))
        })
}

/// Only local immutable bindings and primitive literals can be read again
/// or later without observing a different value. Imports are live bindings;
/// members and indexes may invoke getters.
pub(crate) fn stable_operand(hir: &Resolution, expr: &TypedExpr) -> bool {
    match &expr.kind {
        ExprKind::Number(_) | ExprKind::String(_) | ExprKind::Bool(_) | ExprKind::Null => true,
        ExprKind::Identifier(name) if capture_name(name) => false,
        ExprKind::Identifier(_) => hir
            .references
            .get(&expr.id)
            .map(|symbol| hir.declaration(*symbol))
            .is_some_and(|declaration| {
                declaration.module == crate::hir::Module::Local
                    && declaration
                        .span
                        .is_some_and(|span| {
                            !hir.imports.contains_key(&span)
                                && !hir.unstable_bindings.contains(&span)
                        })
            }),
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
                || hir.references.get(&expr.id).is_some_and(|id| {
                    hir.declaration(*id).module == crate::hir::Module::Prelude
                })
        }
        _ => literal(expr),
    }
}

impl Invocation {
    fn target(hir: &Resolution, stage: &TypedExpr, callee: &TypedExpr) -> Target {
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
            match hir.calls.get(&stage.id).map(|call| call.boundary) {
                Some(Boundary::Catch) => Target::Guarded { promise: false },
                Some(Boundary::CatchPromise) => Target::Guarded { promise: true },
                _ => Target::Direct,
            }
        }
    }
    pub fn intrinsic_receiver<'a>(hir: &Resolution, callee: &'a TypedExpr) -> Option<&'a TypedExpr> {
        if let ExprKind::Member { object, .. } = &callee.kind
            && hir.dispatch.get(&callee.id).is_some_and(|d| d.stdlib && d.receiver_argument)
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
            let dynamic =
                matches!(target, Target::Direct | Target::Guarded { .. }) && !stable(hir, callee);
            if (dynamic || moved || reordered || target == Target::Intrinsic) && !stable(hir, left)
            {
                bindings.push(Input::Pipe);
            }
        }
        // A pipe capture introduces a synchronous continuation. If a later
        // argument awaits, evaluate the callee and effectful arguments in
        // source order outside that continuation.
        let capture_call = !bindings.is_empty()
            && matches!(target, Target::Direct | Target::Guarded { .. })
            && args
                .iter()
                .any(|arg| crate::checker::body_has_promise_await(value(arg)));
        if matches!(target, Target::Direct | Target::Guarded { .. })
            && ((partial && !stable_operand(hir, callee))
                || capture_call
                || (reordered && !stable(hir, callee)))
        {
            bindings.push(Input::Callee);
        }
        for (i, arg) in args.iter().enumerate() {
            let expr = value(arg);
            if !matches!(expr.kind, ExprKind::Placeholder)
                && ((partial
                    && !(matches!(target, Target::Direct | Target::Static)
                        && stable_operand(hir, expr))
                    && !literal(expr))
                    || ((reordered || capture_call || target == Target::Intrinsic)
                        && !stable(hir, expr)))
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
