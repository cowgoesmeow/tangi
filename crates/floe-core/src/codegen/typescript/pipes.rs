use crate::parser::ast::{Arg, ExprKind, TypedArg, TypedExpr};
use crate::pretty::{self, Document};

use super::super::has_placeholder_arg;
use super::generator::TypeScriptGenerator;

impl<'a> TypeScriptGenerator<'a> {
    // ── Pipe Lowering ────────────────────────────────────────────

    pub(super) fn try_emit_stdlib_call(
        &mut self,
        callee: &TypedExpr,
        args: &[TypedArg],
    ) -> Option<String> {
        let dispatch = self.ctx.resolution.dispatch.get(&callee.id)?;
        if !dispatch.stdlib {
            return None;
        }
        let template = self
            .ctx
            .stdlib
            .lookup(&dispatch.receiver, &dispatch.method)?
            .codegen;
        let arg_strings = self.emit_arg_strings(args);
        Some(self.apply_stdlib_template(template, &arg_strings))
    }

    fn try_emit_stdlib_pipe(
        &mut self,
        left: &TypedExpr,
        callee: &TypedExpr,
        extra_args: &[TypedArg],
    ) -> Option<String> {
        let dispatch = self.ctx.resolution.dispatch.get(&callee.id)?;
        if !dispatch.stdlib {
            return None;
        }
        let template = self
            .ctx
            .stdlib
            .lookup(&dispatch.receiver, &dispatch.method)?
            .codegen;
        let left_str = self.emit_expr_string(left);
        let mut arg_strings = vec![left_str];
        arg_strings.extend(self.emit_arg_strings(extra_args));
        Some(self.apply_stdlib_template(template, &arg_strings))
    }

    fn for_block_fn_for(&self, callee: &TypedExpr) -> Option<String> {
        let dispatch = self.ctx.resolution.dispatch.get(&callee.id)?;
        if dispatch.stdlib || dispatch.trait_name.is_some() {
            return None;
        }
        let entry = self
            .ctx
            .for_block_fns
            .get(&(dispatch.receiver.clone(), dispatch.method.clone()))?;
        Some(entry.emitted_name(&self.import_aliases))
    }

    fn try_emit_for_block_pipe(
        &mut self,
        left: &TypedExpr,
        callee: &TypedExpr,
        args: &[TypedArg],
    ) -> Option<Document> {
        let name = self.for_block_fn_for(callee)?;
        let mut docs = vec![pretty::str(&name), pretty::str("(")];
        docs.push(self.emit_expr(left));
        if !args.is_empty() {
            docs.push(pretty::str(", "));
            docs.push(self.emit_args(args));
        }
        docs.push(pretty::str(")"));
        Some(pretty::concat(docs))
    }

    fn try_emit_trait_bounded_pipe(
        &mut self,
        left: &TypedExpr,
        callee: &TypedExpr,
        args: &[TypedArg],
    ) -> Option<Document> {
        let dispatch = self.ctx.resolution.dispatch.get(&callee.id)?;
        dispatch.trait_name.as_ref()?;
        Some(pretty::concat([
            self.emit_expr(left),
            pretty::str("."),
            pretty::str(&dispatch.method),
            pretty::str("("),
            self.emit_args(args),
            pretty::str(")"),
        ]))
    }

    #[allow(clippy::too_many_lines)]
    pub(super) fn emit_pipe(&mut self, left: &TypedExpr, right: &TypedExpr) -> Document {
        match &right.kind {
            ExprKind::Call {
                callee,
                type_args,
                args,
            } if !has_placeholder_arg(args) => {
                if let Some(output) = self.try_emit_stdlib_pipe(left, callee, args) {
                    return pretty::str(output);
                }
                if let Some(doc) = self.try_emit_trait_bounded_pipe(left, callee, args) {
                    return doc;
                }
                if let Some(doc) = self.try_emit_for_block_pipe(left, callee, args) {
                    return doc;
                }
                // Fall through to normal call
                let callee_alias = if let ExprKind::Identifier(name) = &callee.kind {
                    self.import_aliases.get(name.as_str()).cloned()
                } else {
                    None
                };
                let callee_doc = if let Some(alias) = callee_alias {
                    pretty::str(alias)
                } else {
                    self.emit_expr(callee)
                };
                let mut docs = vec![callee_doc, self.emit_type_args(type_args), pretty::str("(")];
                docs.push(self.emit_expr(left));
                if !args.is_empty() {
                    docs.push(pretty::str(", "));
                    docs.push(self.emit_args(args));
                }
                docs.push(pretty::str(")"));
                pretty::concat(docs)
            }
            ExprKind::Member { .. } => {
                if let Some(output) = self.try_emit_stdlib_pipe(left, right, &[]) {
                    return pretty::str(output);
                }
                if let Some(doc) = self.try_emit_for_block_pipe(left, right, &[]) {
                    return doc;
                }
                pretty::concat([
                    self.emit_expr(right),
                    pretty::str("("),
                    self.emit_expr(left),
                    pretty::str(")"),
                ])
            }
            ExprKind::Call {
                callee,
                type_args,
                args,
            } if has_placeholder_arg(args) => {
                let mut docs = vec![
                    self.emit_expr(callee),
                    self.emit_type_args(type_args),
                    pretty::str("("),
                ];
                for (i, arg) in args.iter().enumerate() {
                    if i > 0 {
                        docs.push(pretty::str(", "));
                    }
                    match arg {
                        Arg::Positional(expr) if matches!(expr.kind, ExprKind::Placeholder) => {
                            docs.push(self.emit_expr(left));
                        }
                        Arg::Positional(expr) => docs.push(self.emit_expr(expr)),
                        Arg::Named { value, .. } => {
                            if matches!(value.kind, ExprKind::Placeholder) {
                                docs.push(self.emit_expr(left));
                            } else {
                                docs.push(self.emit_expr(value));
                            }
                        }
                    }
                }
                docs.push(pretty::str(")"));
                pretty::concat(docs)
            }
            ExprKind::Parse { type_arg, value } if matches!(value.kind, ExprKind::Placeholder) => {
                // Carry the type the checker gave `parse<T>` onto the
                // rebuilt node. `emit_parse` reads it to decide what to
                // validate, so a synthetic `Unknown` here would emit no
                // checks at all. See #1521.
                let substituted = TypedExpr::synthetic_with_type(
                    ExprKind::Parse {
                        type_arg: type_arg.clone(),
                        value: Box::new(left.clone()),
                    },
                    right.ty.clone(),
                    right.span,
                );
                self.emit_expr(&substituted)
            }
            ExprKind::Identifier(name) => {
                if let Some(output) = self.try_emit_stdlib_pipe(left, right, &[]) {
                    return pretty::str(output);
                }
                if let Some(doc) = self.try_emit_trait_bounded_pipe(left, right, &[]) {
                    return doc;
                }
                if let Some(mangled) = self.for_block_fn_for(right) {
                    return pretty::concat([
                        pretty::str(&mangled),
                        pretty::str("("),
                        self.emit_expr(left),
                        pretty::str(")"),
                    ]);
                }
                let alias = self.import_aliases.get(name.as_str()).cloned();
                let callee_doc = if let Some(alias) = alias {
                    pretty::str(alias)
                } else {
                    self.emit_expr(right)
                };
                pretty::concat([
                    callee_doc,
                    pretty::str("("),
                    self.emit_expr(left),
                    pretty::str(")"),
                ])
            }
            _ => pretty::concat([
                self.emit_expr(right),
                pretty::str("("),
                self.emit_expr(left),
                pretty::str(")"),
            ]),
        }
    }
}
