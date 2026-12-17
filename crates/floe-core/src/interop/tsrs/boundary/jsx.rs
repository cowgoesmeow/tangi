//! Ask TypeScript about imported components whose props cannot be flattened
//! into Floe records (notably refs, children and overloaded callbacks).
use std::collections::HashMap;
use std::path::Path;

use crate::diagnostic::Diagnostic;
use crate::interop::native::Project;
use crate::parser::ast::{ExprKind, JsxChild, JsxElement, JsxElementKind, JsxProp, Program};
use crate::resolve::{ResolvedImports, TsconfigPaths};
use crate::walk::walk_item;

use super::{Imports, Plan, render};

pub(in crate::interop::tsrs) fn check(
    root: &Path,
    native: &mut Option<Project>,
    program: &Program,
    resolved: &HashMap<String, ResolvedImports>,
    dir: &Path,
    paths: &TsconfigPaths,
) -> Vec<Diagnostic> {
    let mut has_jsx = false;
    crate::walk::walk_program(program, &mut |expr| {
        has_jsx |= matches!(expr.kind, ExprKind::Jsx(_))
    });
    if !has_jsx {
        return Vec::new();
    }
    let mut plan = Plan::default();
    let Some(imports) = plan.collect_imports(program, resolved, dir, paths) else {
        return Vec::new();
    };
    plan.regions.clear();
    let Some(bindings) = plan.declare_module(program, &imports) else {
        return Vec::new();
    };
    for (index, item) in program.items.iter().enumerate() {
        let mut scope = None;
        walk_item(item, &mut |expr| {
            let ExprKind::Jsx(element) = &expr.kind else {
                return;
            };
            if scope.is_none() {
                let start = plan.source.len();
                scope = plan.open_scope(&item.kind, index, &imports);
                if let Some(names) = &mut scope {
                    names.extend_from_slice(&bindings);
                } else {
                    plan.source.truncate(start);
                }
            }
            if let Some(names) = &scope {
                plan.check_element(element, names, &imports);
            }
        });
        if scope.is_some() {
            plan.source.push_str("}\n");
        }
    }
    let Some((_, span)) = plan.regions.first() else {
        return Vec::new();
    };
    let file = dir.join(".floe-foreign.tsx");
    let problems = Project::acquire(native, root)
        .and_then(|project| project.snapshot(&file, &plan.source)?.diagnostics());
    match problems {
        Err(message) => vec![Diagnostic::error(message, *span).with_code("E059")],
        Ok(problems) => problems
            .into_iter()
            .filter_map(|problem| {
                let (_, span) = plan
                    .regions
                    .iter()
                    .find(|(range, _)| range.contains(&problem.start))?;
                Some(
                    Diagnostic::error(problem.message, *span)
                        .with_code(format!("TS{}", problem.code)),
                )
            })
            .collect(),
    }
}

impl Plan<'_> {
    fn check_element(&mut self, element: &JsxElement, scope: &[&str], imports: &Imports<'_>) {
        let children = match &element.kind {
            JsxElementKind::Element { name, children, .. } => {
                if imports.contains_key(name.as_str()) {
                    let start = self.source.len();
                    let count = self.regions.len();
                    if self.render_element(element, scope).is_some() {
                        self.source.push_str(";\n");
                        return;
                    }
                    // A local binding or unsupported expression needs the ordinary
                    // JSX checker. Never invent a value for a missing binding.
                    self.source.truncate(start);
                    self.regions.truncate(count);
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
