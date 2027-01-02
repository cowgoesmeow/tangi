use oxc_allocator::Allocator;
use oxc_ast::{
    AstBuilder, NONE,
    ast::{Argument, BinaryOperator, Expression},
};
use oxc_codegen::Codegen;
use oxc_span::Span;

use super::generator::TypeScriptGenerator;
use crate::lowering::Input;
use crate::mir::{Branch, Exit, Local, OrderedCall, Region};
use crate::parser::ast::{ExprKind, TypedExpr};
use crate::pretty::{self, Document};

impl TypeScriptGenerator<'_> {
    /// Both operands are evaluated eagerly, in source order. Calling a captured
    /// fallback as a local (rather than a member) deliberately strips `this`.
    pub(super) fn statement_region(
        &mut self,
        expr: &TypedExpr,
        before: &mut Vec<Document>,
    ) -> Option<Document> {
        if crate::lowering::returns::has_loops(expr) {
            let plan = self
                .ctx
                .lowering
                .returns
                .plan(expr)
                .expect("loop statement plan");
            before.push(self.emit_return_plan(&plan));
            return Some(self.emit_expr(&plan.value));
        }
        let ctx = self.ctx;
        let region = Region::lower(expr, &ctx.resolution, &ctx.lowering);
        let call = if region.is_none() {
            Some(OrderedCall::lower(expr, &ctx.resolution, &ctx.lowering)?)
        } else {
            None
        };
        if !crate::optimizer::options().enabled {
            crate::optimizer::record(
                expr.span,
                "ordered-capture",
                "skipped",
                "disabled",
                "Optimizations are disabled; keep the expression-local capture.",
            );
            return None;
        }
        let mut bind = |input: &TypedExpr| {
            let name = self.fresh_capture_name();
            // A lifted [] loses its contextual type. Give the immutable
            // temporary the empty tuple type instead of TS's evolving any[].
            let annotation = if matches!(&input.kind, ExprKind::Array(items) if items.is_empty()) {
                ": []"
            } else {
                ""
            };
            before.extend([
                pretty::str(format!("const {name}{annotation} = ")),
                self.emit_expr(input),
                pretty::str(";"),
                pretty::line(),
            ]);
            name
        };
        let arena = Allocator::default();
        let ast = AstBuilder::new(&arena);
        let span = Span::new(expr.span.start as u32, expr.span.end as u32);
        let branch_names;
        let call_names;
        let expression = if let Some(region) = region {
            branch_names = region.inputs.map(bind);
            branch(ast, span, &branch_names, &region.branch)
        } else {
            let call = call?;
            call_names = call.inputs().map(&mut bind).collect::<Vec<_>>();
            let local = |i: usize| ast.expression_identifier(span, call_names[i].as_str());
            let arguments = ast.vec_from_iter(call.slots.iter().map(|slot| {
                Argument::from(match *slot {
                    Input::Argument(i) => local(i + 1),
                    Input::Default => ast.void_0(span),
                    _ => unreachable!("ordered direct call has only source slots and defaults"),
                })
            }));
            ast.expression_call(span, local(0), NONE, arguments, false)
        };
        crate::optimizer::record(
            expr.span,
            "ordered-capture",
            "applied",
            "statement-region",
            "Evaluate operands once in source order, without a tuple or continuation.",
        );
        let mut printer = Codegen::new();
        printer.print_expression(&expression);
        Some(pretty::concat([
            Document::Origin(Some(expr.span)),
            pretty::str(printer.into_source_text()),
            Document::Origin(None),
        ]))
    }
}

fn branch<'a>(
    ast: AstBuilder<'a>,
    span: Span,
    names: &'a [String; 2],
    branch: &Branch,
) -> Expression<'a> {
    let local = |Local(i)| ast.expression_identifier(span, names[i].as_str());
    let exit = |exit| match exit {
        Exit::Read(id) => local(id),
        Exit::Invoke(id) => ast.expression_call(span, local(id), NONE, ast.vec(), false),
    };
    let Branch::Present { test, yes, no } = *branch;
    let condition = ast.expression_binary(
        span,
        local(test),
        BinaryOperator::StrictInequality,
        ast.void_0(span),
    );
    ast.expression_conditional(span, condition, exit(yes), exit(no))
}
