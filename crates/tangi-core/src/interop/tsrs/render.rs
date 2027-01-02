use std::collections::HashMap;
use std::fmt::Write;
use std::ops::Range;

use crate::lexer::span::Span;
use crate::parser::ast::{Arg, Expr, ExprId, ExprKind};

use super::probe_gen::type_expr_to_ts;

/// Both the TS probe and its projected signature must see arguments in
/// runtime order. Borrow the pipe input, preserving all original source IDs.
#[derive(Clone, Copy)]
pub(super) struct Arguments<'a> {
    args: &'a [Arg],
    input: Option<&'a Expr>,
}

impl<'a> Arguments<'a> {
    pub(super) fn new(args: &'a [Arg], input: Option<&'a Expr>) -> Option<Self> {
        args.iter()
            .all(|arg| matches!(arg, Arg::Positional(_)))
            .then_some(Self { args, input })
    }

    pub(super) fn iter(self) -> impl Iterator<Item = &'a Expr> {
        let prefix = self.input.filter(|_| {
            !self.args.iter().any(
                |arg| matches!(arg, Arg::Positional(e) if matches!(e.kind, ExprKind::Placeholder)),
            )
        });
        prefix.into_iter().chain(self.args.iter().map(move |arg| {
            let Arg::Positional(e) = arg else {
                unreachable!()
            };
            if matches!(e.kind, ExprKind::Placeholder) {
                self.input.unwrap_or(e)
            } else {
                e
            }
        }))
    }
}

pub(super) fn render_type_args(out: &mut String, type_args: &[crate::parser::ast::TypeExpr]) {
    if !type_args.is_empty() {
        out.push('<');
        for ty in type_args {
            out.push_str(&type_expr_to_ts(ty));
            out.push(',');
        }
        out.pop();
        out.push('>');
    }
}

pub(super) fn render(
    out: &mut String,
    expr: &Expr,
    scope: &[&str],
    nested: &mut HashMap<ExprId, usize>,
    regions: &mut Vec<(Range<usize>, Span)>,
) -> Option<()> {
    render_variants(out, expr, scope, nested, regions, &[], &mut None)
}

pub(super) fn render_variants(
    out: &mut String,
    expr: &Expr,
    scope: &[&str],
    nested: &mut HashMap<ExprId, usize>,
    regions: &mut Vec<(Range<usize>, Span)>,
    unit_variants: &[&str],
    bound_args: &mut Option<&mut HashMap<ExprId, Range<usize>>>,
) -> Option<()> {
    let start = out.len();
    match &expr.kind {
        ExprKind::Unary {
            op: crate::parser::ast::UnaryOp::New,
            operand,
        } => {
            out.push_str("new ");
            render_variants(
                out,
                operand,
                scope,
                nested,
                regions,
                unit_variants,
                bound_args,
            )?;
        }
        ExprKind::Unary {
            op: crate::parser::ast::UnaryOp::Optional,
            operand,
        } => {
            render_variants(
                out,
                operand,
                scope,
                nested,
                regions,
                unit_variants,
                bound_args,
            )?;
            out.push_str("?.");
        }
        ExprKind::Unary { op, operand }
            if matches!(
                op,
                crate::parser::ast::UnaryOp::Neg | crate::parser::ast::UnaryOp::Not
            ) =>
        {
            out.push(if *op == crate::parser::ast::UnaryOp::Neg {
                '-'
            } else {
                '!'
            });
            render_variants(
                out,
                operand,
                scope,
                nested,
                regions,
                unit_variants,
                bound_args,
            )?;
        }
        ExprKind::Unary {
            op: crate::parser::ast::UnaryOp::Readonly,
            operand,
        } => {
            let literal = matches!(operand.kind, ExprKind::Array(_) | ExprKind::Object(_));
            out.push_str(if literal {
                "("
            } else {
                "globalThis.Object.freeze("
            });
            render_variants(
                out,
                operand,
                scope,
                nested,
                regions,
                unit_variants,
                bound_args,
            )?;
            if literal {
                out.push_str(" as const");
            }
            out.push(')');
        }
        ExprKind::Unit => out.push_str("undefined"),
        ExprKind::Unwrap(inner) => render_variants(
            out,
            inner,
            scope,
            nested,
            regions,
            unit_variants,
            bound_args,
        )?,
        ExprKind::Grouped(inner) => {
            out.push('(');
            render_variants(
                out,
                inner,
                scope,
                nested,
                regions,
                unit_variants,
                bound_args,
            )?;
            out.push(')');
        }
        ExprKind::Identifier(name) if scope.contains(&name.as_str()) => out.push_str(name),
        ExprKind::Identifier(name) if name == crate::type_layout::VARIANT_NONE => {
            out.push_str("undefined")
        }
        ExprKind::Construct {
            type_name,
            args,
            spread: None,
            ..
        } if args.is_empty() && unit_variants.contains(&type_name.rsplit('.').next()?) => {
            let tag = crate::type_layout::TAG_FIELD;
            let name = serde_json::to_string(type_name.rsplit('.').next()?).ok()?;
            write!(out, "{{ {tag}: {name} }}").ok()?;
        }
        ExprKind::Call { args, .. }
        | ExprKind::Construct {
            args,
            spread: None,
            syntax: crate::parser::ast::ConstructSyntax::Paren,
            ..
        } => {
            // Native signature selection fills this same-width prefix.
            out.push_str("    ");
            match &expr.kind {
                ExprKind::Call {
                    callee, type_args, ..
                } => {
                    render_variants(
                        out,
                        callee,
                        scope,
                        nested,
                        regions,
                        unit_variants,
                        bound_args,
                    )?;
                    render_type_args(out, type_args);
                }
                ExprKind::Construct { type_name, .. }
                    if scope.contains(&type_name.split('.').next()?) =>
                {
                    out.push_str(type_name)
                }
                ExprKind::Construct { type_name, .. }
                    if type_name == crate::type_layout::VARIANT_SOME =>
                {
                    let [Arg::Positional(value)] = args.as_slice() else {
                        return None;
                    };
                    return render_variants(
                        out,
                        value,
                        scope,
                        nested,
                        regions,
                        unit_variants,
                        bound_args,
                    );
                }
                _ => return None,
            }
            out.push('(');
            for arg in args {
                let Arg::Positional(arg) = arg else {
                    return None;
                };
                // Recursive rendering records the most specific source origin.
                render_argument(out, arg, scope, nested, regions, unit_variants, bound_args)?;
                out.push(',');
            }
            out.push(')');
            nested.insert(expr.id, out.len());
        }
        ExprKind::Number(n) => out.push_str(n),
        ExprKind::Null => out.push_str("null"),
        ExprKind::String(s) => out.push_str(&serde_json::to_string(s).ok()?),
        ExprKind::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        ExprKind::Member { object, field } => {
            render_variants(
                out,
                object,
                scope,
                nested,
                regions,
                unit_variants,
                bound_args,
            )?;
            if !matches!(
                &object.kind,
                ExprKind::Unary {
                    op: crate::parser::ast::UnaryOp::Optional,
                    ..
                }
            ) {
                out.push('.');
            }
            out.push_str(field);
        }
        ExprKind::Index { object, index } => {
            render_variants(
                out,
                object,
                scope,
                nested,
                regions,
                unit_variants,
                bound_args,
            )?;
            out.push('[');
            render_variants(
                out,
                index,
                scope,
                nested,
                regions,
                unit_variants,
                bound_args,
            )?;
            out.push(']');
        }
        ExprKind::Binary { left, op, right } => {
            out.push('(');
            render_variants(out, left, scope, nested, regions, unit_variants, bound_args)?;
            write!(out, " {} ", crate::codegen::binop_str(*op)).ok()?;
            render_variants(
                out,
                right,
                scope,
                nested,
                regions,
                unit_variants,
                bound_args,
            )?;
            out.push(')');
        }
        ExprKind::Array(elements) => {
            out.push('[');
            for e in elements {
                render_variants(out, e, scope, nested, regions, unit_variants, bound_args)?;
                out.push(',');
            }
            out.push(']');
        }
        ExprKind::Object(fields) => {
            render_object(
                out,
                fields,
                scope,
                nested,
                regions,
                unit_variants,
                bound_args,
            )?;
        }
        ExprKind::Arrow {
            async_fn: false,
            params,
            body,
        } => {
            render_callback(
                out,
                (params, body),
                scope,
                nested,
                regions,
                unit_variants,
                bound_args,
            )?;
        }
        _ => return None,
    }
    regions.push((start..out.len(), expr.span));
    Some(())
}

/// Reserve a fixed-width wrapper slot for every argument, including arguments
/// rendered inside nested calls. Retries change typing without re-evaluation.
pub(super) fn render_argument(
    out: &mut String,
    expr: &Expr,
    scope: &[&str],
    nested: &mut HashMap<ExprId, usize>,
    regions: &mut Vec<(Range<usize>, Span)>,
    unit_variants: &[&str],
    bound_args: &mut Option<&mut HashMap<ExprId, Range<usize>>>,
) -> Option<()> {
    if bound_args.is_none() {
        return render_variants(out, expr, scope, nested, regions, unit_variants, bound_args);
    }
    let start = out.len();
    out.push_str("             "); // $w + u32 + (
    render_variants(out, expr, scope, nested, regions, unit_variants, bound_args)?;
    out.push(' ');
    if let Some(ranges) = bound_args.as_deref_mut() {
        ranges.insert(expr.id, start..out.len());
    }
    regions.push((start..out.len(), expr.span));
    Some(())
}

pub(super) fn ungrouped(mut expr: &Expr) -> &Expr {
    while let ExprKind::Grouped(inner) = &expr.kind {
        expr = inner;
    }
    expr
}

fn render_object(
    out: &mut String,
    fields: &[(String, Expr)],
    scope: &[&str],
    nested: &mut HashMap<ExprId, usize>,
    regions: &mut Vec<(Range<usize>, Span)>,
    unit_variants: &[&str],
    bound_args: &mut Option<&mut HashMap<ExprId, Range<usize>>>,
) -> Option<()> {
    out.push('{');
    for (key, e) in fields {
        let start = out.len();
        if let ExprKind::Spread(inner) = &e.kind {
            out.push_str("...");
            render_variants(
                out,
                inner,
                scope,
                nested,
                regions,
                unit_variants,
                bound_args,
            )?;
        } else {
            write!(out, "{}:", serde_json::to_string(key).ok()?).ok()?;
            render_variants(out, e, scope, nested, regions, unit_variants, bound_args)?;
        }
        // Only None needs a second range for optional-key omission.
        // Other key diagnostics belong to the object, not its value.
        let e = ungrouped(e);
        if matches!(&e.kind, ExprKind::Identifier(name) if name == crate::type_layout::VARIANT_NONE)
        {
            regions.push((start..out.len(), e.span));
        }
        out.push(',');
    }
    out.push('}');
    Some(())
}

fn render_callback(
    out: &mut String,
    (params, body): (&[crate::parser::ast::Param], &Expr),
    scope: &[&str],
    nested: &mut HashMap<ExprId, usize>,
    regions: &mut Vec<(Range<usize>, Span)>,
    unit_variants: &[&str],
    bound_args: &mut Option<&mut HashMap<ExprId, Range<usize>>>,
) -> Option<()> {
    let mut inner = scope.to_vec();
    out.push('(');
    for p in params {
        if p.default.is_some() || p.destructure.is_some() {
            return None;
        }
        inner.push(&p.name);
        out.push_str(&p.name);
        if let Some(ty) = &p.type_ann {
            out.push(':');
            out.push_str(&type_expr_to_ts(ty));
        }
        out.push(',');
    }
    // Keep contextual return typing: a temporary widens discriminant literals
    // before overload selection and generic inference can use the callback.
    out.push_str(")=>(");
    render_variants(
        out,
        body,
        &inner,
        nested,
        regions,
        unit_variants,
        bound_args,
    )?;
    out.push(')');
    Some(())
}
