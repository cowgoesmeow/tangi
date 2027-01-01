//! Ordered, typed execution regions. A region borrows its already checked inputs;
//! local numbers refer to evaluation order, not source ExprIds or argument slots.
//! Keep the region inside the statement that requested its result: moving it out
//! of a short circuit, a catch or a closure would change observable behavior.
use crate::hir::Resolution;
use crate::lexer::span::Span;
use crate::lowering::{Input, Invocation, Lowering, Target, value};
use crate::parser::ast::{ExprKind, ItemKind, TypedExpr, TypedProgram};
use serde::Serialize;

/// Named arguments are evaluated in source order but passed in signature
/// order. Borrow both views; the callee is local zero and is read first.
pub(crate) struct OrderedCall<'a> {
    callee: &'a TypedExpr,
    args: &'a [crate::parser::ast::TypedArg],
    pub slots: &'a [Input],
}

impl<'a> OrderedCall<'a> {
    pub fn lower(expr: &'a TypedExpr, hir: &Resolution, plans: &'a Lowering) -> Option<Self> {
        let ExprKind::Call {
            callee,
            args,
            type_args,
        } = &expr.kind
        else {
            return None;
        };
        let plan = plans.calls.get(&expr.id)?;
        // Keep receivers, foreign adapters and contextually typed callbacks
        // in their original expression context.
        if plan.target != Target::Direct
            || plan.bindings.is_empty()
            || !matches!(callee.kind, ExprKind::Identifier(_))
            || !type_args.is_empty()
            || hir.foreign_types.contains_key(&callee.id)
            || hir.constructors.contains_key(&expr.id)
            || plans.optimizations.replacements.contains_key(&expr.id)
            || !args.iter().all(|arg| value(arg).ty.is_primitive())
            || !plan
                .slots
                .iter()
                .all(|slot| matches!(slot, Input::Argument(_) | Input::Default))
            || plan
                .slots
                .iter()
                .filter_map(|s| match s {
                    Input::Argument(i) => Some(i),
                    _ => None,
                })
                .is_sorted()
        {
            return None;
        }
        Some(Self {
            callee,
            args,
            slots: &plan.slots,
        })
    }

    pub fn inputs(&self) -> impl Iterator<Item = &'a TypedExpr> + '_ {
        std::iter::once(self.callee).chain(self.args.iter().map(value))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct Local(pub usize);

#[derive(Clone, Copy, Debug, Serialize)]
pub(crate) enum Exit {
    Read(Local),
    Invoke(Local),
}

#[derive(Debug, Serialize)]
pub(crate) enum Branch {
    Present { test: Local, yes: Exit, no: Exit },
}

#[derive(Debug)]
pub(crate) struct Region<'a> {
    pub origin: Span,
    pub inputs: [&'a TypedExpr; 2],
    pub branch: Branch,
}

impl<'a> Region<'a> {
    pub fn lower(expr: &'a TypedExpr, hir: &Resolution, plans: &Lowering) -> Option<Self> {
        let (stage, pipe) = match &expr.kind {
            ExprKind::Pipe { left, right } => (right.as_ref(), Some(left.as_ref())),
            ExprKind::Call { .. } => (expr, None),
            _ => return None,
        };
        let plan = plans.calls.get(&stage.id)?;
        if plan.target != Target::Intrinsic || plan.bindings.is_empty() {
            return None;
        }
        let ExprKind::Call { callee, args, .. } = &stage.kind else {
            return None;
        };
        let dispatch = hir.dispatch.get(&callee.id)?;
        if dispatch.receiver != "Option" || dispatch.lift.input || dispatch.lift.callback {
            return None;
        }
        let fallback = match dispatch.method.as_str() {
            "unwrapOr" | "or" => Exit::Read,
            "unwrapOrElse" | "orElse" => Exit::Invoke,
            _ => return None,
        };
        let pipe = pipe.or_else(|| Invocation::intrinsic_receiver(hir, callee));
        let inputs = match (pipe, args.as_slice()) {
            (Some(source), [default]) => [source, value(default)],
            (None, [first, second]) => [value(first), value(second)],
            _ => return None,
        };
        let local = |slot| match slot {
            Input::Pipe if pipe.is_some() => Some(Local(0)),
            Input::Argument(i) if i < args.len() => Some(Local(i + usize::from(pipe.is_some()))),
            _ => None,
        };
        let &[first, second] = plan.slots.as_slice() else {
            return None;
        };
        let test = local(first)?;
        let other = local(second)?;
        if test == other
            || inputs
                .iter()
                .any(|e| matches!(e.kind, ExprKind::Placeholder))
        {
            return None;
        }
        // A pure callback literal can stay in its contextual typing position.
        if crate::lowering::stable_operand(hir, inputs[other.0])
            || matches!(inputs[other.0].kind, ExprKind::Arrow { .. })
        {
            return None;
        }
        let region = Self {
            origin: expr.span,
            inputs,
            branch: Branch::Present {
                test,
                yes: Exit::Read(test),
                no: fallback(other),
            },
        };
        debug_assert!(region.valid());
        Some(region)
    }

    fn valid(&self) -> bool {
        let Branch::Present { test, yes, no } = self.branch;
        let (Exit::Read(other) | Exit::Invoke(other)) = no;
        test.0 < self.inputs.len()
            && other.0 < self.inputs.len()
            && test != other
            && matches!(yes, Exit::Read(id) if id == test)
    }
}

/// Developer-facing dump, separate from the stable repair protocol. Operands
/// retain source ranges so diagnostics can point through named argument moves.
pub fn inspect(program: &TypedProgram, function: Option<&str>) -> Option<serde_json::Value> {
    let plans = Lowering::new(program);
    let mut bodies = Vec::new();
    for item in &program.items {
        let ItemKind::Function(decl) = &item.kind else {
            continue;
        };
        if function.is_some_and(|name| name != decl.name) {
            continue;
        }
        let mut operations = Vec::new();
        crate::walk::walk_expr(&decl.body, &mut |expr| {
            let mut op = serde_json::json!({"origin": expr.span, "type": expr.ty.to_string()});
            op["effect"] = match &expr.kind {
                ExprKind::Throw(_) => "throw",
                ExprKind::Try { .. } => "handler",
                ExprKind::Member { field, .. } if field == "await" => "suspend",
                ExprKind::Member { .. } | ExprKind::Index { .. } => "read-or-getter",
                ExprKind::Call { .. } | ExprKind::Construct { .. } | ExprKind::Pipe { .. } => {
                    "unknown"
                }
                _ => "control",
            }
            .into();
            if let Some(region) = Region::lower(expr, &program.resolution, &plans) {
                op["origin"] = serde_json::json!(region.origin);
                op["op"] = "branch".into();
                op["locals"] = region
                    .inputs
                    .iter()
                    .map(|input| {
                        serde_json::json!({
                            "type": input.ty.to_string(), "origin": input.span,
                        })
                    })
                    .collect();
                op["branch"] = serde_json::json!(region.branch);
            } else if let Some(call) = plans.calls.get(&expr.id) {
                op["op"] = format!("{:?}", call.target).into();
                op["bindings"] = serde_json::json!(call.bindings);
                op["slots"] = serde_json::json!(call.slots);
                if let Some(ordered) = OrderedCall::lower(expr, &program.resolution, &plans) {
                    op["locals"] = ordered
                        .inputs()
                        .map(|input| {
                            serde_json::json!({
                                "type": input.ty.to_string(), "origin": input.span,
                            })
                        })
                        .collect();
                }
            } else {
                op["op"] = match &expr.kind {
                    ExprKind::Throw(_) => "throw",
                    ExprKind::Try { .. } => "try",
                    ExprKind::Collect(_) => "collect",
                    ExprKind::If { .. } => "if",
                    ExprKind::Match { .. } => "match",
                    ExprKind::Unwrap(_) => "propagate",
                    ExprKind::Member { field, .. } if field == "await" => "await",
                    ExprKind::Member { .. } | ExprKind::Index { .. } => "read",
                    ExprKind::Construct { .. } => "construct",
                    ExprKind::Block(_) => "block",
                    _ => return,
                }
                .into();
            }
            operations.push(op);
        });
        bodies.push(serde_json::json!({"function": decl.name, "operations": operations}));
    }
    if function.is_some() && bodies.is_empty() {
        return None;
    }
    Some(serde_json::json!({"bodies": bodies}))
}
