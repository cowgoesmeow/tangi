use std::collections::HashMap;
use std::fmt::Write;
use std::ops::Range;

use crate::lexer::span::Span;
use crate::parser::ast::{Arg, Expr, ExprId, ExprKind};

use super::probe_gen::type_expr_to_ts;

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
    render_variants(out, expr, scope, nested, regions, &[])
}

pub(super) fn render_variants(
    out: &mut String,
    expr: &Expr,
    scope: &[&str],
    nested: &mut HashMap<ExprId, usize>,
    regions: &mut Vec<(Range<usize>, Span)>,
    unit_variants: &[&str],
) -> Option<()> {
    render_inputs(out, expr, scope, nested, regions, unit_variants, false)
}

pub(super) fn render_inputs(
    out: &mut String,
    expr: &Expr,
    scope: &[&str],
    nested: &mut HashMap<ExprId, usize>,
    regions: &mut Vec<(Range<usize>, Span)>,
    unit_variants: &[&str],
    boundary: bool,
) -> Option<()> {
    let start = out.len();
    match &expr.kind {
        ExprKind::Unwrap(inner) => render_inputs(out, inner, scope, nested, regions, unit_variants, boundary)?,
        ExprKind::Identifier(name) if scope.contains(&name.as_str()) => out.push_str(name),
        // Boundary None has no null/undefined wire representation until the
        // selected formal is known. Other probes must retain strict undefined.
        ExprKind::Identifier(name) if name == crate::type_layout::VARIANT_NONE => {
            out.push_str(if boundary { "$out(undefined)" } else { "undefined" })
        }
        ExprKind::Construct { type_name, args, spread: None, .. }
            if args.is_empty() && unit_variants.contains(&type_name.as_str()) =>
        {
            write!(out, "{{ {}: {} }}", crate::type_layout::TAG_FIELD,
                serde_json::to_string(type_name).ok()?).ok()?;
        }
        ExprKind::Call { args, .. }
        | ExprKind::Construct {
            args,
            spread: None,
            syntax: crate::parser::ast::ConstructSyntax::Paren,
            ..
        } => {
            match &expr.kind {
                ExprKind::Call {
                    callee, type_args, ..
                } => {
                    render_inputs(out, callee, scope, nested, regions, unit_variants, boundary)?;
                    render_type_args(out, type_args);
                }
                ExprKind::Construct { type_name, .. } if scope.contains(&type_name.as_str()) => {
                    out.push_str(type_name)
                }
                ExprKind::Construct { type_name, .. }
                    if type_name == crate::type_layout::VARIANT_SOME =>
                {
                    let [Arg::Positional(value)] = args.as_slice() else {
                        return None;
                    };
                    return render_inputs(out, value, scope, nested, regions, unit_variants, boundary);
                }
                _ => return None,
            }
            out.push('(');
            for arg in args {
                let Arg::Positional(arg) = arg else {
                    return None;
                };
                // Recursive rendering records the most specific source origin.
                render_inputs(out, arg, scope, nested, regions, unit_variants, boundary)?;
                out.push(',');
            }
            out.push(')');
            nested.insert(expr.id, out.len());
        }
        ExprKind::Number(n) => out.push_str(n),
        ExprKind::String(s) => out.push_str(&serde_json::to_string(s).ok()?),
        ExprKind::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        ExprKind::Member { object, field } => {
            render_inputs(out, object, scope, nested, regions, unit_variants, boundary)?;
            out.push('.');
            out.push_str(field);
        }
        ExprKind::Binary { left, op, right } => {
            out.push('(');
            render_inputs(out, left, scope, nested, regions, unit_variants, boundary)?;
            write!(out, " {} ", crate::codegen::binop_str(*op)).ok()?;
            render_inputs(out, right, scope, nested, regions, unit_variants, boundary)?;
            out.push(')');
        }
        ExprKind::Array(elements) => {
            out.push('[');
            for e in elements {
                render_inputs(out, e, scope, nested, regions, unit_variants, boundary)?;
                out.push(',');
            }
            out.push(']');
        }
        ExprKind::Object(fields) => {
            out.push('{');
            for (key, e) in fields {
                write!(out, "{}:", serde_json::to_string(key).ok()?).ok()?;
                render_inputs(out, e, scope, nested, regions, unit_variants, boundary)?;
                out.push(',');
            }
            out.push('}');
        }
        ExprKind::Arrow {
            async_fn: false,
            params,
            body,
        } => {
            render_callback(out, params, body, scope, nested, regions, unit_variants)?;
        }
        _ => return None,
    }
    regions.push((start..out.len(), expr.span));
    Some(())
}

fn render_callback(
    out: &mut String,
    params: &[crate::parser::ast::Param],
    body: &Expr,
    scope: &[&str],
    nested: &mut HashMap<ExprId, usize>,
    regions: &mut Vec<(Range<usize>, Span)>,
    unit_variants: &[&str],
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
    render_variants(out, body, &inner, nested, regions, unit_variants)?;
    out.push(')');
    Some(())
}
