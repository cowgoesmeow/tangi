//! A deliberately narrow eager-fusion proof: fresh dense numeric literals and
//! two intrinsic maps with synchronous, capture-free primitive unary callbacks.
use crate::checker::Type;
use crate::parser::ast::{Arg, ExprKind, TypedExpr, TypedParam, TypedProgram};

pub(crate) fn ungroup(mut expr: &TypedExpr) -> &TypedExpr {
    while let ExprKind::Grouped(inner) = &expr.kind {
        expr = inner;
    }
    expr
}

/// The source, callback and callee of an explicit data-first or piped map.
pub(crate) fn inputs(expr: &TypedExpr) -> Option<(&TypedExpr, &TypedExpr, &TypedExpr)> {
    match &ungroup(expr).kind {
        ExprKind::Call {
            callee,
            args,
            type_args,
        } if type_args.is_empty() => {
            let [Arg::Positional(source), Arg::Positional(callback)] = args.as_slice() else {
                return None;
            };
            Some((source, callback, callee))
        }
        ExprKind::Pipe { left, right } => {
            let ExprKind::Call {
                callee,
                args,
                type_args,
            } = &ungroup(right).kind
            else {
                return None;
            };
            let [Arg::Positional(callback)] = args.as_slice() else {
                return None;
            };
            type_args
                .is_empty()
                .then_some((left.as_ref(), callback, callee.as_ref()))
        }
        _ => None,
    }
}

pub(crate) fn callback(expr: &TypedExpr) -> Option<(&TypedParam, &TypedExpr)> {
    let ExprKind::Arrow {
        async_fn: false,
        params,
        body,
    } = &ungroup(expr).kind
    else {
        return None;
    };
    let [param] = params.as_slice() else {
        return None;
    };
    if param.default.is_some() || param.destructure.is_some() {
        return None;
    }
    Some((param, super::leaf(body)))
}

fn numeric_literal(expr: &TypedExpr) -> bool {
    match &ungroup(expr).kind {
        ExprKind::Number(_) => true,
        ExprKind::Unary {
            op: crate::parser::ast::UnaryOp::Neg,
            operand,
        } => matches!(ungroup(operand).kind, ExprKind::Number(_)),
        _ => false,
    }
}

fn intrinsic(program: &TypedProgram, callee: &TypedExpr) -> bool {
    program
        .resolution
        .dispatch
        .get(&callee.id)
        .is_some_and(|d| d.stdlib && d.receiver == "Array" && d.method == "map")
}

pub(super) fn eligible(expr: &TypedExpr, program: &TypedProgram) -> bool {
    if !matches!(expr.kind, ExprKind::Call { .. } | ExprKind::Pipe { .. }) {
        return false;
    }
    let Some((inner, second, outer_callee)) = inputs(expr) else {
        return false;
    };
    let Some((source, first, inner_callee)) = inputs(inner) else {
        return false;
    };
    if !intrinsic(program, outer_callee) || !intrinsic(program, inner_callee) {
        return false;
    }
    let ExprKind::Array(elements) = &ungroup(source).kind else {
        return false;
    };
    if !elements.iter().all(numeric_literal) {
        return false;
    }
    for function in [first, second] {
        let Some((param, body)) = callback(function) else {
            return false;
        };
        if !matches!(body.ty.as_ref(), Type::Number)
            || program
                .resolution
                .implicit_async
                .contains(&ungroup(function).id)
            || !super::primitive_body(body, std::slice::from_ref(param), program, &mut 12)
        {
            return false;
        }
    }
    true
}
