//! Ask TypeScript about imported components whose props cannot be flattened
//! into Tangi records (notably refs, children and overloaded callbacks).
use crate::parser::ast::{JsxChild, JsxElement, JsxElementKind, JsxProp};

use super::{Imports, Plan, render};

impl Plan<'_> {
    pub(super) fn check_element(
        &mut self,
        element: &JsxElement,
        scope: &[&str],
        imports: &Imports<'_>,
    ) {
        let children = match &element.kind {
            JsxElementKind::Element { name, children, .. } => {
                if imports.contains_key(name.as_str()) {
                    let start = self.source.len();
                    if self
                        .attempt(|plan| plan.render_element(element, scope))
                        .is_some()
                    {
                        self.source.push_str(";\n");
                        self.jsx.push((start..self.source.len(), element.span));
                        return;
                    }
                }
                children
            }
            JsxElementKind::Fragment { children } => children,
        };
        for child in children {
            if let JsxChild::Element(nested) = child {
                self.check_element(nested, scope, imports);
            }
        }
    }

    fn render_element(&mut self, element: &JsxElement, scope: &[&str]) -> Option<()> {
        let start = self.source.len();
        self.source.push('<');
        let (tag, children) = match &element.kind {
            JsxElementKind::Fragment { children } => ("", children),
            JsxElementKind::Element {
                name,
                props,
                children,
                ..
            } => {
                if name.starts_with(char::is_uppercase) && !scope.contains(&name.as_str()) {
                    return None;
                }
                self.source.push_str(name);
                for prop in props {
                    self.source.push(' ');
                    let offset = self.source.len();
                    let JsxProp::Named { name, value, span } = prop else {
                        return None;
                    };
                    self.source.push_str(name);
                    if let Some(value) = value {
                        self.source.push_str("={");
                        render(
                            &mut self.source,
                            value,
                            scope,
                            &mut self.nested,
                            &mut self.regions,
                            &self.unit_variants,
                            &mut Some(&mut self.bound_args),
                        )?;
                        self.source.push('}');
                    }
                    self.regions.push((offset..self.source.len(), *span));
                }
                (name.as_str(), children)
            }
        };
        self.source.push('>');
        for child in children {
            match child {
                JsxChild::Element(nested) => self.render_element(nested, scope)?,
                JsxChild::Text(text) => self.source.push_str(text),
                JsxChild::Expr(expr) => {
                    let offset = self.source.len();
                    self.source.push('{');
                    render(
                        &mut self.source,
                        expr,
                        scope,
                        &mut self.nested,
                        &mut self.regions,
                        &self.unit_variants,
                        &mut Some(&mut self.bound_args),
                    )?;
                    self.source.push('}');
                    self.regions.push((offset..self.source.len(), expr.span));
                }
            }
        }
        self.source.push_str("</");
        self.source.push_str(tag);
        self.source.push('>');
        self.regions.push((start..self.source.len(), element.span));
        Some(())
    }
}
