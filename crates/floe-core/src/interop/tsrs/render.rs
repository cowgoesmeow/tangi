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
    let start = out.len();
    match &expr.kind {
        ExprKind::Unwrap(inner) => {
            render_variants(out, inner, scope, nested, regions, unit_variants)?
        }
        ExprKind::Identifier(name) if scope.contains(&name.as_str()) => out.push_str(name),
        // The boundary planner selects null only when undefined is rejected.
        ExprKind::Identifier(name) if name == crate::type_layout::VARIANT_NONE => {
            out.push_str("undefined")
        }
        ExprKind::Construct {
            type_name,
            args,
            spread: None,
            ..
        } if args.is_empty() && unit_variants.contains(&type_name.as_str()) => {
            write!(
                out,
                "{{ {}: {} }}",
                crate::type_layout::TAG_FIELD,
                serde_json::to_string(type_name).ok()?
            )
            .ok()?;
        }
        ExprKind::Pipe { left, right } => {
            let ExprKind::Call {
                callee,
                type_args,
                args,
            } = &right.kind
            else {
                return None;
            };
            render_variants(out, callee, scope, nested, regions, unit_variants)?;
            render_type_args(out, type_args);
            out.push('(');
            for arg in Arguments::new(args, Some(left))?.iter() {
                render_variants(out, arg, scope, nested, regions, unit_variants)?;
                out.push(',');
            }
            out.push(')');
            nested.insert(right.id, out.len());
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
                    render_variants(out, callee, scope, nested, regions, unit_variants)?;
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
                    return render_variants(out, value, scope, nested, regions, unit_variants);
                }
                _ => return None,
            }
            out.push('(');
            for arg in args {
                let Arg::Positional(arg) = arg else {
                    return None;
                };
                // Recursive rendering records the most specific source origin.
                render_variants(out, arg, scope, nested, regions, unit_variants)?;
                out.push(',');
            }
            out.push(')');
            nested.insert(expr.id, out.len());
        }
        ExprKind::Number(n) => out.push_str(n),
        ExprKind::String(s) => out.push_str(&serde_json::to_string(s).ok()?),
        ExprKind::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        ExprKind::Member { object, field } => {
            render_variants(out, object, scope, nested, regions, unit_variants)?;
            out.push('.');
            out.push_str(field);
        }
        ExprKind::Binary { left, op, right } => {
            out.push('(');
            render_variants(out, left, scope, nested, regions, unit_variants)?;
            write!(out, " {} ", crate::codegen::binop_str(*op)).ok()?;
            render_variants(out, right, scope, nested, regions, unit_variants)?;
            out.push(')');
        }
        ExprKind::Array(elements) => {
            out.push('[');
            for e in elements {
                render_variants(out, e, scope, nested, regions, unit_variants)?;
                out.push(',');
            }
            out.push(']');
        }
        ExprKind::Object(fields) => {
            out.push('{');
            for (key, e) in fields {
                let start = out.len();
                write!(out, "{}:", serde_json::to_string(key).ok()?).ok()?;
                render_variants(out, e, scope, nested, regions, unit_variants)?;
                // Only None needs a second range for optional-key omission.
                // Other key diagnostics belong to the object, not its value.
                if matches!(&e.kind, ExprKind::Identifier(name) if name == crate::type_layout::VARIANT_NONE)
                {
                    regions.push((start..out.len(), e.span));
                }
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
