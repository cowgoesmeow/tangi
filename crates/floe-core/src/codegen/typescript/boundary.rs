use crate::parser::ast::{ExprKind, TypedArg, TypedExpr, TypedTypeExpr};
use crate::pretty::{self, Document};

use super::generator::TypeScriptGenerator;

impl TypeScriptGenerator<'_> {
    /// Capture the reference before evaluating the arguments, then catch only
    /// invocation (and, for promise boundaries, settlement). All source
    /// expressions remain outside the generated catch and its lexical scope.
    pub(super) fn emit_boundary_call(
        &mut self,
        callee: &TypedExpr,
        type_args: &[TypedTypeExpr],
        args: &[TypedArg],
        promise: bool,
    ) -> Document {
        let member = match &callee.kind {
            ExprKind::Member { object, field } => Some((object, Some(field), None)),
            ExprKind::Index { object, index } => Some((object, None, Some(index))),
            _ => None,
        };
        let (parameters, capture, invoke) = if matches!(&callee.kind, ExprKind::Index { .. }) {
            (
                "<O, K extends keyof O, A extends unknown[], R>(receiver: O, key: K, select: (receiver: O, key: K) => (this: O, ...args: A) => R)",
                "const fn = select(receiver, key); ",
                "fn.apply(receiver, args)",
            )
        } else if member.is_some() {
            (
                "<O, A extends unknown[], R>(receiver: O, select: (receiver: O) => (this: O, ...args: A) => R)",
                "const fn = select(receiver); ",
                "fn.apply(receiver, args)",
            )
        } else {
            (
                "<A extends unknown[], R>(fn: (...args: A) => R)",
                "",
                "fn(...args)",
            )
        };
        let async_keyword = if promise { "async " } else { "" };
        let await_keyword = if promise { "await " } else { "" };
        let mut docs = vec![pretty::str(format!(
            "(({parameters} => {{ {capture}return {async_keyword}(...args: A) => {{ try {{ return {{ ok: true as const, value: {await_keyword}{invoke} }}; }} catch (error) {{ return {{ ok: false as const, error: error instanceof Error ? error : new Error(\"Foreign call failed\", {{ cause: error }}) }}; }} }}; }})("
        ))];
        if let Some((object, field, index)) = member {
            docs.push(self.emit_expr(object));
            if let Some(index) = index {
                docs.push(pretty::str(", "));
                docs.push(self.emit_expr(index));
                docs.push(pretty::str(", (receiver, key) => receiver[key]"));
            } else if let Some(field) = field {
                docs.push(pretty::str(format!(", receiver => receiver.{field}")));
            }
            docs.push(self.emit_type_args(type_args));
        } else {
            docs.push(self.emit_expr(callee));
            docs.push(self.emit_type_args(type_args));
        }
        docs.push(pretty::str(")("));
        docs.push(self.emit_args(args));
        docs.push(pretty::str("))"));
        pretty::concat(docs)
    }
}
