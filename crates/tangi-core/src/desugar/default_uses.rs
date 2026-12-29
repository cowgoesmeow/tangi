use std::collections::{HashMap, HashSet};

use crate::parser::ast::{Expr, ExprKind, ItemKind, Program, TypeDef};
use crate::resolve::ResolvedImports;
use crate::walk;

/// Determine which producer thunks desugaring will introduce, without copying
/// or expanding the expression tree. Explicit fields and spreads need no thunk.
pub(crate) fn imported_default_uses(
    program: &Program,
    imports: &HashMap<String, ResolvedImports>,
) -> HashSet<String> {
    let definitions = super::default_type_defs(program, imports);
    let mut analysis = DefaultUses {
        definitions: &definitions,
        visited: HashSet::new(),
        used: HashSet::new(),
    };
    walk::walk_program(program, &mut |expr| analysis.visit_node(expr));
    // Exported declarations emit thunk bodies even if this module never
    // constructs the record itself. Those bodies can use imported defaults.
    for item in &program.items {
        if let ItemKind::TypeDecl(decl) = &item.kind
            && decl.exported
            && let Some(fields) = analysis.fields(&decl.name)
        {
            for field in fields {
                if let Some(value) = field.default {
                    crate::codegen::collect_value_names_from_expr(&value, &mut analysis.used);
                    analysis.visit(&value);
                }
            }
        }
        let functions = match &item.kind {
            ItemKind::Function(function) => std::slice::from_ref(function),
            ItemKind::ForBlock(block) => block.functions.as_slice(),
            _ => &[],
        };
        for function in functions {
            for parameter in &function.params {
                if let Some(value) = &parameter.default {
                    analysis.visit(value);
                }
            }
        }
    }
    analysis.used
}

struct DefaultUses<'a> {
    definitions: &'a HashMap<String, (Vec<String>, TypeDef)>,
    visited: HashSet<(String, String)>,
    used: HashSet<String>,
}

impl DefaultUses<'_> {
    fn fields(&self, name: &str) -> Option<Vec<crate::parser::ast::RecordField>> {
        crate::record_resolution::fields_for_emission(name, |name| {
            self.definitions.get(name).cloned()
        })
    }

    fn visit(&mut self, expr: &Expr) {
        walk::walk_expr(expr, &mut |node| self.visit_node(node));
    }

    fn visit_node(&mut self, expr: &Expr) {
        match &expr.kind {
            ExprKind::Identifier(name) if name.starts_with("__tangi_defaults$") => {
                self.used.insert(name.clone());
            }
            ExprKind::Construct {
                type_name,
                args,
                spread: None,
                ..
            } => {
                let Some(fields) = self.fields(type_name) else {
                    return;
                };
                // A nested constructor can supply a different subset of
                // fields. Each omitted initializer contributes its edges once.
                for field in fields {
                    if super::omitted_default(&field, args)
                        && let Some(value) = &field.default
                        && self.visited.insert((type_name.clone(), field.name))
                    {
                        self.visit(value);
                    }
                }
            }
            _ => {}
        }
    }
}
