use crate::parser::ast::{ExprId, ExprKind, ItemKind, TypedExpr, TypedItem};
use crate::pretty::{self, Document};

use super::generator::TypeScriptGenerator;

/// The caller owns the evaluation point. Only statement destinations may
/// expand into multiple statements; a call argument or short-circuit operand
/// stays inside the original expression.
#[derive(Clone, Copy)]
pub(super) enum Destination<'a> {
    Return,
    Assign(&'a str),
    Discard,
    Condition,
    Expression,
}

impl TypeScriptGenerator<'_> {
    pub(super) fn emit_to(&mut self, expr: &TypedExpr, dest: Destination<'_>) -> Document {
        use Destination::{Assign, Condition, Discard, Expression, Return};
        match dest {
            Expression => return self.emit_expr(expr),
            Condition => return pretty::concat([pretty::str("("), self.emit_expr(expr), pretty::str(")")]),
            _ => {}
        }
        let doc = match &expr.kind {
            ExprKind::Block(items) => Self::function_block(None, self.emit_items_to(items, dest)),
            ExprKind::Todo => pretty::str("throw new Error(\"not implemented\");"),
            ExprKind::Unreachable => pretty::str("throw new Error(\"unreachable\");"),
            _ => {
                let value = self.emit_expr(expr);
                return match dest {
                    Return => pretty::concat([pretty::str("return "), value, pretty::str(";")]),
                    Assign(name) => pretty::concat([pretty::str(format!("{name} = ")), value, pretty::str(";")]),
                    Discard if matches!(expr.kind, ExprKind::Construct { .. } | ExprKind::Object(_))
                        || matches!(self.ctx.resolution.constructors.get(&expr.id),
                            Some(crate::hir::Constructor::Variant { fields, .. }) if fields.is_empty()) =>
                        pretty::concat([pretty::str("("), value, pretty::str(");")]),
                    Discard => pretty::concat([value, pretty::str(";")]),
                    Expression | Condition => unreachable!(),
                };
            }
        };
        if expr.id == ExprId::SYNTHETIC {
            doc
        } else {
            pretty::concat([Document::Origin(Some(expr.span)), doc, Document::Origin(None)])
        }
    }

    pub(super) fn emit_items_to(&mut self, items: &[TypedItem], dest: Destination<'_>) -> Document {
        let mut docs = Vec::new();
        for (index, item) in items.iter().enumerate() {
            docs.push(pretty::line());
            if index + 1 == items.len() && let ItemKind::Expr(value) = &item.kind {
                docs.push(self.emit_to(value, dest));
                return pretty::concat(docs);
            }
            docs.push(self.emit_item(item));
        }
        // A unit block still completes the selected branch. A return must not
        // fall through to a later match arm, even if the last item is a write.
        match dest {
            Destination::Return => docs.extend([pretty::line(), pretty::str("return undefined;")]),
            Destination::Assign(name) => docs.extend([pretty::line(), pretty::str(format!("{name} = undefined;"))]),
            _ => {}
        }
        pretty::concat(docs)
    }
}
