use crate::parser::ast::{ConstBinding, ExprId, ExprKind, ItemKind, TypedExpr, TypedItem};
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


pub(super) fn needs_statements(expr: &TypedExpr) -> bool {
    match &expr.kind {
        ExprKind::Grouped(inner) => needs_statements(inner),
        ExprKind::Block(items) => match items.as_slice() {
            [item] => !matches!(&item.kind, ItemKind::Expr(inner) if !needs_statements(inner)),
            _ => true,
        },
        ExprKind::If { branches, otherwise } => {
            branches.iter().any(|b| needs_statements(&b.body)) || needs_statements(otherwise)
        }
        ExprKind::Todo | ExprKind::Unreachable => true,
        _ => false,
    }
}

fn shadows(expr: &TypedExpr, name: &str) -> bool {
    let mut found = false;
    crate::walk::walk_expr(expr, &mut |node| {
        if let ExprKind::Block(items) = &node.kind {
            found |= items.iter().any(|item| match &item.kind {
                ItemKind::Const(decl) => match &decl.binding {
                    ConstBinding::Name(bound) => bound == name,
                    ConstBinding::Tuple(names) => names.iter().any(|n| n == name),
                    ConstBinding::Object(fields) => fields.iter().any(|f| f.bound_name() == name),
                },
                ItemKind::Function(function) => function.name == name,
                _ => false,
            });
        }
    });
    found
}

impl TypeScriptGenerator<'_> {
    // Lift at a complete local initializer only. This never moves an argument,
    // a short-circuit operand or a default across another evaluation. Keep the
    // original binding outside the branch scope when a local shadows it.
    fn local_initializer(&mut self, item: &TypedItem) -> Option<Document> {
        let ItemKind::Const(decl) = &item.kind else { return None };
        let ConstBinding::Name(name) = &decl.binding else { return None };
        if decl.exported || !needs_statements(&decl.value) || shadows(&decl.value, name) {
            return None;
        }
        let ty = match &decl.type_ann {
            Some(ty) => self.emit_type_expr(ty),
            None => pretty::str(self.callback_input(&decl.value.ty)?),
        };
        Some(pretty::concat([
            pretty::str(format!("let {name}: ")), ty, pretty::str(";"), pretty::line(),
            self.emit_to(&decl.value, Destination::Assign(name)),
        ]))
    }

    fn emit_branch(&mut self, body: &TypedExpr, dest: Destination<'_>) -> Document {
        let branch = self.emit_to(body, dest);
        if matches!(body.kind, ExprKind::Block(_)) {
            branch
        } else {
            Self::function_block(None, pretty::concat([pretty::line(), branch]))
        }
    }

    pub(super) fn emit_to(&mut self, expr: &TypedExpr, dest: Destination<'_>) -> Document {
        use Destination::{Assign, Condition, Discard, Expression, Return};
        match dest {
            Expression => return self.emit_expr(expr),
            Condition => return pretty::concat([pretty::str("("), self.emit_expr(expr), pretty::str(")")]),
            _ => {}
        }
        if let Assign(name) = dest && needs_statements(expr) && shadows(expr, name) {
            let temp = self.fresh_capture_name();
            return pretty::concat([
                pretty::str(format!("let {temp};")), pretty::line(), self.emit_to(expr, Assign(&temp)),
                pretty::line(), pretty::str(format!("{name} = {temp};")),
            ]);
        }
        let doc = match &expr.kind {
            ExprKind::If { branches, otherwise }
                if matches!(dest, Discard) || needs_statements(expr) => {
                let mut docs = Vec::new();
                for branch in branches {
                    docs.extend([
                        pretty::str("if "), self.emit_to(&branch.condition, Condition), pretty::str(" "),
                        self.emit_branch(&branch.body, dest), pretty::str(" else "),
                    ]);
                }
                docs.push(self.emit_branch(otherwise, dest));
                pretty::concat(docs)
            }
            ExprKind::Match { subject, arms } if matches!(dest, Return)
                && !matches!(arms.as_slice(), [arm] if arm.pattern.span.is_empty()) => {
                self.emit_return_match(subject, arms)
            }
            ExprKind::Grouped(inner) if needs_statements(inner) => return self.emit_to(inner, dest),
            ExprKind::Block(items) => Self::function_block(None, self.emit_items_to(items, dest)),
            ExprKind::Todo => pretty::str("throw new Error(\"not implemented\");"),
            ExprKind::Unreachable => pretty::str("throw new Error(\"unreachable\");"),
            _ => {
                let value = self.emit_to(expr, Expression);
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
            docs.push(self.local_initializer(item).unwrap_or_else(|| self.emit_item(item)));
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
