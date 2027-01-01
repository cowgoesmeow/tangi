//! Discretionary typed plans. Required lowering is always constructed first.
//! No AST rewriting, scope substitution, or speculative effect analysis.
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::checker::Type;
use crate::lexer::span::Span;
use crate::parser::ast::{
    Arg, ExprId, ExprKind, ItemKind, TypedExpr, TypedFunctionDecl, TypedProgram,
};
pub(crate) mod fusion;

#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub enabled: bool,
    pub explain: bool,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            enabled: true,
            explain: false,
        }
    }
}

#[derive(Debug, serde::Serialize)]
pub struct Decision {
    pub optimization: &'static str,
    pub decision: &'static str,
    pub reason: &'static str,
    pub explanation: &'static str,
    pub file: PathBuf,
    pub start: usize,
    pub end: usize,
    /// One-based line and column, matching compiler source spans.
    pub line: usize,
    pub column: usize,
}

#[derive(Debug, serde::Serialize)]
pub struct Report {
    pub version: u32,
    pub decisions: Vec<Decision>,
}

#[derive(Default)]
struct Session {
    options: Options,
    report: Vec<Decision>,
    source: Option<PathBuf>,
    applied: usize,
}
thread_local! { static SESSION: RefCell<Session> = RefCell::default(); }

/// Scope options to one synchronous build; nesting and unwinding restore the caller.
/// Compiler workers must each enter their own scope rather than changing process state.
pub fn with_options<R>(options: Options, build: impl FnOnce() -> R) -> (R, Report) {
    struct Restore(Option<Session>);
    impl Drop for Restore {
        fn drop(&mut self) {
            if let Some(previous) = self.0.take() {
                SESSION.with(|s| *s.borrow_mut() = previous);
            }
        }
    }
    let previous = SESSION.with(|s| {
        std::mem::replace(
            &mut *s.borrow_mut(),
            Session {
                options,
                ..Session::default()
            },
        )
    });
    let _restore = Restore(Some(previous));
    let result = build();
    let mut decisions = SESSION.with(|s| std::mem::take(&mut s.borrow_mut().report));
    decisions.sort_by(|a, b| {
        (
            &a.file,
            a.start,
            a.end,
            a.optimization,
            a.decision,
            a.reason,
        )
            .cmp(&(
                &b.file,
                b.start,
                b.end,
                b.optimization,
                b.decision,
                b.reason,
            ))
    });
    (
        result,
        Report {
            version: 1,
            decisions,
        },
    )
}

pub fn options() -> Options {
    SESSION.with(|s| s.borrow().options)
}

pub(crate) fn applied() -> usize {
    SESSION.with(|s| s.borrow().applied)
}
/// Nondefault builds cannot reuse artifacts or a service with different options.
pub fn requires_fresh_build() -> bool {
    let o = options();
    !o.enabled || o.explain
}

pub(crate) fn with_source<R>(path: &Path, build: impl FnOnce() -> R) -> R {
    if !options().explain {
        return build();
    }
    struct Restore(Option<PathBuf>);
    impl Drop for Restore {
        fn drop(&mut self) {
            SESSION.with(|s| s.borrow_mut().source = self.0.take());
        }
    }
    let previous = SESSION.with(|s| s.borrow_mut().source.replace(path.to_owned()));
    let _restore = Restore(previous);
    build()
}

pub(crate) fn record(
    span: Span,
    optimization: &'static str,
    decision: &'static str,
    reason: &'static str,
    explanation: &'static str,
) {
    SESSION.with(|s| {
        let mut s = s.borrow_mut();
        if decision == "applied" {
            s.applied += 1;
        }
        if !s.options.explain {
            return;
        }
        let file = s.source.clone().unwrap_or_else(|| PathBuf::from("<input>"));
        s.report.push(Decision {
            optimization,
            decision,
            reason,
            explanation,
            file,
            start: span.start,
            end: span.end,
            line: span.line,
            column: span.column,
        });
    });
}

pub(crate) enum Replacement {
    Literal(TypedExpr),
    Argument,
    PrimitiveBody {
        body: TypedExpr,
        params: Vec<String>,
    },
    FusedMaps,
}
#[derive(Default)]
pub(crate) struct Plan {
    pub replacements: HashMap<ExprId, Replacement>,
}

fn primitive(ty: &Type) -> bool {
    matches!(ty, Type::Number | Type::String | Type::Bool | Type::Null)
}
pub(crate) fn leaf(expr: &TypedExpr) -> &TypedExpr {
    if let ExprKind::Block(items) = &expr.kind
        && let [item] = items.as_slice()
        && let ItemKind::Expr(value) = &item.kind
    {
        return leaf(value);
    }
    expr
}
enum Candidate<'a> {
    Literal(&'a TypedExpr),
    Argument,
    PrimitiveBody(&'a TypedExpr),
}

/// Bound body size and exclude calls, captures, branches, allocations, and coercions.
fn primitive_body(
    expr: &TypedExpr,
    params: &[crate::parser::ast::TypedParam],
    program: &TypedProgram,
    budget: &mut usize,
) -> bool {
    if *budget == 0 || !primitive(&expr.ty) {
        return false;
    }
    *budget -= 1;
    match &expr.kind {
        ExprKind::Number(_) | ExprKind::String(_) | ExprKind::Bool(_) | ExprKind::Null => true,
        ExprKind::Identifier(name) => {
            let Some(param) = params.iter().find(|p| &p.name == name) else {
                return false;
            };
            program
                .resolution
                .references
                .get(&expr.id)
                .is_some_and(|id| program.resolution.declaration(*id).span == Some(param.span))
        }
        ExprKind::Grouped(inner) => primitive_body(inner, params, program, budget),
        ExprKind::Unary { operand, .. } => primitive_body(operand, params, program, budget),
        ExprKind::Binary { left, op, right } => {
            !matches!(
                op,
                crate::parser::ast::BinOp::And | crate::parser::ast::BinOp::Or
            ) && primitive_body(left, params, program, budget)
                && primitive_body(right, params, program, budget)
        }
        _ => false,
    }
}

fn candidate<'a>(function: &'a TypedFunctionDecl, program: &TypedProgram) -> Option<Candidate<'a>> {
    if function.async_fn
        || !function.contracts.is_empty()
        || !function.type_params.is_empty()
        || function
            .params
            .iter()
            .any(|p| p.default.is_some() || p.destructure.is_some())
        || program
            .resolution
            .implicit_async
            .contains(&function.body.id)
    {
        return None;
    }
    let body = leaf(&function.body);
    if !primitive(&body.ty) {
        return None;
    }
    match (&body.kind, function.params.as_slice()) {
        (ExprKind::Number(_) | ExprKind::String(_) | ExprKind::Bool(_) | ExprKind::Null, []) => {
            Some(Candidate::Literal(body))
        }
        (ExprKind::Identifier(name), [param]) if name == &param.name => {
            let symbol = program.resolution.references.get(&body.id)?;
            (program.resolution.declaration(*symbol).span == Some(param.span))
                .then_some(Candidate::Argument)
        }
        _ if primitive_body(body, &function.params, program, &mut 12) => {
            Some(Candidate::PrimitiveBody(body))
        }
        _ => None,
    }
}

/// Keep propagation, partials, boundaries and scoped control flow in the required
/// lowering path. Ordinary primitive calls may throw; forwarding one evaluates it
/// once at the original call site and preserves that exception.
fn identity_argument(expr: &TypedExpr) -> bool {
    if !primitive(&expr.ty) {
        return false;
    }
    match &expr.kind {
        ExprKind::Number(_)
        | ExprKind::String(_)
        | ExprKind::Bool(_)
        | ExprKind::Null
        | ExprKind::Identifier(_) => true,
        ExprKind::Unary { operand, .. } => identity_argument(operand),
        ExprKind::Binary { left, right, .. } => identity_argument(left) && identity_argument(right),
        ExprKind::Call { callee, args, .. } if matches!(callee.kind, ExprKind::Identifier(_)) => {
            args.iter()
                .all(|arg| identity_argument(crate::lowering::value(arg)))
        }
        _ => false,
    }
}

impl Plan {
    /// Runs on the normalized, checked tree, outside analysis/editor queries.
    pub fn new(program: &TypedProgram) -> Self {
        let options = options();
        if !options.enabled && !options.explain {
            return Self::default();
        }
        let mut functions = HashMap::new();
        for item in &program.items {
            let ItemKind::Function(function) = &item.kind else {
                continue;
            };
            let replacement = candidate(function, program);
            if function.inline && (replacement.is_none() || !options.enabled) {
                let (reason, explanation) = if !options.enabled {
                    (
                        "OPTIMIZATION_DISABLED",
                        "Discretionary optimization is disabled; required lowering is unchanged.",
                    )
                } else {
                    (
                        "INLINE_SAFETY_NOT_PROVEN",
                        "The body is not a small synchronous capture-free primitive expression; retain effects, cleanup, checks and cache boundaries.",
                    )
                };
                record(item.span, "inline", "skipped", reason, explanation);
            }
            if let Some(span) = program.resolution.functions.get(&function.name) {
                functions.insert(*span, (function, replacement));
            }
        }
        let mut plan = Self::default();
        let mut considered = HashSet::new();
        crate::walk::walk_program(program, &mut |expr| {
            if expr.id == ExprId::SYNTHETIC {
                return;
            }
            if fusion::eligible(expr, program) {
                if options.enabled {
                    plan.replacements.insert(expr.id, Replacement::FusedMaps);
                    record(
                        expr.span,
                        "eager-array-fusion",
                        "applied",
                        "DENSE_PRIMITIVE_MAP_CHAIN",
                        "Fused two intrinsic maps over a fresh dense numeric literal; capture-free primitive callbacks run once per element and no intermediate collection is observable. This is not a measured speedup.",
                    );
                } else {
                    record(
                        expr.span,
                        "eager-array-fusion",
                        "skipped",
                        "OPTIMIZATION_DISABLED",
                        "The map chain is eligible, but discretionary optimization is disabled; required lowering is unchanged.",
                    );
                }
                return;
            }
            // Eager callbacks run stage-by-stage, not element-by-element.
            // Unknown effects and collection observability rule out speculative fusion.
            if options.explain {
                let stage = match &expr.kind {
                    ExprKind::Pipe { left, right } if array_stage(left) => Some(right.as_ref()),
                    ExprKind::Call { args, .. }
                        if args
                            .first()
                            .is_some_and(|arg| array_stage(crate::lowering::value(arg))) =>
                    {
                        Some(expr)
                    }
                    _ => None,
                };
                if let Some(stage) = stage
                    && let ExprKind::Call { callee, .. } = &stage.kind
                    && let ExprKind::Member { field, .. } = &callee.kind
                    && matches!(field.as_str(), "map" | "filter" | "flatMap" | "filterMap")
                {
                    record(
                        expr.span,
                        "eager-array-fusion",
                        "skipped",
                        "EAGER_ARRAY_OBSERVABILITY",
                        "Eager stages retain their collection and callback semantics; equivalence is not proven.",
                    );
                }
            }
            let ExprKind::Call {
                callee,
                args,
                type_args,
            } = &expr.kind
            else {
                return;
            };
            if !matches!(callee.kind, ExprKind::Identifier(_))
                || !program.resolution.stable_local(callee.id)
            {
                return;
            }
            let Some(symbol) = program.resolution.references.get(&callee.id) else {
                return;
            };
            let declaration = program.resolution.declaration(*symbol);
            let Some(span) = declaration.span else {
                return;
            };
            let Some((function, replacement)) = functions.get(&span) else {
                return;
            };
            if options.explain {
                considered.insert(span);
            }
            if !options.enabled {
                record(
                    expr.span,
                    "inline",
                    "skipped",
                    "OPTIMIZATION_DISABLED",
                    "Discretionary optimization is disabled; required lowering is unchanged.",
                );
                return;
            }
            let Some(replacement) = replacement else {
                if function.inline {
                    record(
                        expr.span,
                        "inline",
                        "skipped",
                        "INLINE_SAFETY_NOT_PROVEN",
                        "The call retains effects, cleanup, runtime checks and cache boundaries.",
                    );
                }
                return;
            };
            if !type_args.is_empty()
                || !primitive(&expr.ty)
                || args.len() != function.params.len()
                || args.iter().any(|a| !matches!(a, Arg::Positional(_)))
                || program
                    .resolution
                    .implicit_async
                    .contains(&function.body.id)
            {
                record(
                    expr.span,
                    "inline",
                    "skipped",
                    "CALL_BOUNDARY_REQUIRED",
                    "The call has type, argument, or effect boundaries that cannot be removed by this pass.",
                );
                return;
            }
            let replacement = match replacement {
                Candidate::Literal(value) if value.ty == expr.ty => {
                    Replacement::Literal((*value).clone())
                }
                Candidate::Argument
                    if crate::lowering::value(&args[0]).ty == expr.ty
                        && identity_argument(crate::lowering::value(&args[0])) =>
                {
                    Replacement::Argument
                }
                Candidate::PrimitiveBody(body) if body.ty == expr.ty => {
                    let literals = args.iter().all(|arg| {
                        matches!(
                            crate::lowering::value(arg).kind,
                            ExprKind::Number(_)
                                | ExprKind::String(_)
                                | ExprKind::Bool(_)
                                | ExprKind::Null
                        )
                    });
                    // Even immutable local reads can fail in a temporal dead zone.
                    // Unless operands are literals, retain every read once in order.
                    let mut parameter_order = Vec::new();
                    if !literals {
                        crate::walk::walk_expr(body, &mut |node| {
                            if let ExprKind::Identifier(name) = &node.kind {
                                parameter_order.push(
                                    function
                                        .params
                                        .iter()
                                        .position(|p| &p.name == name)
                                        .expect("checked inline parameter"),
                                );
                            }
                        });
                    }
                    if args.iter().any(|arg| {
                        let value = crate::lowering::value(arg);
                        !primitive(&value.ty)
                            || !crate::lowering::stable_operand(&program.resolution, value)
                    }) || (!literals && !parameter_order.into_iter().eq(0..args.len()))
                    {
                        record(
                            expr.span,
                            "inline",
                            "skipped",
                            "ARGUMENT_EFFECTS_NOT_PROVEN",
                            "Substitution requires literal operands or single-use immutable primitive operands in source order; preserve timing and evaluation counts.",
                        );
                        return;
                    }
                    Replacement::PrimitiveBody {
                        body: (*body).clone(),
                        params: function.params.iter().map(|p| p.name.clone()).collect(),
                    }
                }
                _ => {
                    record(
                        expr.span,
                        "inline",
                        "skipped",
                        "CALL_BOUNDARY_REQUIRED",
                        "The call's result boundary must be retained.",
                    );
                    return;
                }
            };
            plan.replacements.insert(expr.id, replacement);
            record(
                expr.span,
                "inline",
                "applied",
                "TRIVIAL_PRIMITIVE_CALL",
                "Removed a known immutable local primitive call without observable argument duplication or runtime boundary removal. This is a compiler decision, not a measured speedup.",
            );
        });
        if options.enabled && options.explain {
            for (span, (function, replacement)) in &functions {
                if function.inline && replacement.is_some() && !considered.contains(span) {
                    record(
                        *span,
                        "inline",
                        "skipped",
                        "NO_KNOWN_LOCAL_CALL_SITES",
                        "No immutable direct local call site is available; retain the shared function body.",
                    );
                }
            }
        }
        plan
    }
}

fn array_stage(expr: &TypedExpr) -> bool {
    matches!(expr.ty.as_ref(), Type::Array(_))
        && matches!(expr.kind, ExprKind::Call { .. } | ExprKind::Pipe { .. })
}

#[cfg(test)]
mod tests;
