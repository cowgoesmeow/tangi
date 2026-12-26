use crate::parser::ast::{ExprKind, JsxChild, JsxElementKind, JsxProp, TypedExpr, TypedJsxChild, TypedJsxElement};
use crate::pretty::{self, Document};

use super::generator::TypeScriptGenerator;

impl<'a> TypeScriptGenerator<'a> {
    // ── JSX ──────────────────────────────────────────────────────

    pub(super) fn emit_jsx(&mut self, element: &TypedJsxElement) -> Document {
        match &element.kind {
            JsxElementKind::Element {
                name,
                props,
                children,
                self_closing,
            } => {
                let mut docs = vec![pretty::str(format!("<{name}"))];
                for prop in props {
                    docs.push(pretty::str(" "));
                    match prop {
                        JsxProp::Named { name, value, .. } => {
                            docs.push(pretty::str(name));
                            if let Some(value) = value {
                                docs.push(pretty::str("={"));
                                docs.push(self.emit_jsx_expr(value));
                                docs.push(pretty::str("}"));
                            }
                        }
                        JsxProp::Spread { expr, .. } => {
                            docs.push(pretty::str("{..."));
                            docs.push(self.emit_jsx_expr(expr));
                            docs.push(pretty::str("}"));
                        }
                    }
                }
                if *self_closing {
                    docs.push(pretty::str(" />"));
                } else {
                    docs.push(pretty::str(">"));
                    docs.push(self.emit_jsx_children(children));
                    docs.push(pretty::str(format!("</{name}>")));
                }
                pretty::concat(docs)
            }
            JsxElementKind::Fragment { children } => pretty::concat([
                pretty::str("<>"),
                self.emit_jsx_children(children),
                pretty::str("</>"),
            ]),
        }
    }

    fn emit_jsx_expr(&mut self, expr: &TypedExpr) -> Document {
        // Only a match (including a lowered projection) can emit a top-level
        // sequence. Preserve contextual typing for arrays, props and callbacks
        // whose nested expressions happen to capture a value.
        if !matches!(expr.kind, ExprKind::Match { .. }) {
            return self.emit_expr(expr);
        }
        let before = self.projection_bindings.len();
        let body = self.emit_expr(expr);
        if self.projection_bindings.len() == before {
            return body;
        }
        // TS18007 rejects a comma expression directly inside JSX, even in
        // parentheses. A type-only wrapper keeps awaits and evaluation in place.
        pretty::concat([pretty::str("("), body, pretty::str(") satisfies unknown")])
    }

    fn emit_jsx_children(&mut self, children: &[TypedJsxChild]) -> Document {
        let mut docs = Vec::new();
        for child in children {
            match child {
                JsxChild::Text(text) => docs.push(pretty::str(text)),
                JsxChild::Expr(expr) => {
                    docs.push(pretty::str("{"));
                    docs.push(self.emit_jsx_expr(expr));
                    docs.push(pretty::str("}"));
                }
                JsxChild::Element(element) => docs.push(self.emit_jsx(element)),
            }
        }
        pretty::concat(docs)
    }
}
