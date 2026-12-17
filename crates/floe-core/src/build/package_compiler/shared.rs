//! A shared module has one public contract, even when every body checks alone.
use std::collections::HashMap;
use std::sync::Arc;

use crate::analyse::AnalysedModule;
use crate::checker::Type;
use crate::diagnostic::{Diagnostic, Severity};
use crate::environment::Environment;
use crate::parser::ast::{ConstBinding, ItemKind};

#[derive(Default)]
pub(super) struct Exports<'a> {
    first: HashMap<String, (&'a str, Arc<Type>)>,
    pub(super) diagnostics: Vec<Diagnostic>,
}

impl<'a> Exports<'a> {
    pub(super) fn observe(&mut self, module: &AnalysedModule, target: &'a Environment) {
        if module
            .diagnostics
            .iter()
            .any(|d| d.severity == Severity::Error)
        {
            return;
        }
        for item in &module.program.items {
            let mut compare = |name: &str| {
                let Some(ty) = module.name_type_map.get(name) else {
                    return;
                };
                let Some((previous, original)) = self.first.get(name) else {
                    self.first
                        .insert(name.to_owned(), (&target.name, Arc::clone(ty)));
                    return;
                };
                if original != ty {
                    self.diagnostics.push(Diagnostic::error(
                        format!("shared export `{name}` has incompatible types: `{original}` in `{previous}`, `{ty}` in `{}`", target.name),
                        item.span,
                    ).with_code("E_SHARED_EXPORT").with_help("Give this export a common type or move it into a target-specific module."));
                }
            };
            match &item.kind {
                ItemKind::Function(decl) if decl.exported => compare(&decl.name),
                ItemKind::Const(decl) if decl.exported => match &decl.binding {
                    ConstBinding::Name(name) => compare(name),
                    ConstBinding::Object(fields) => {
                        fields.iter().for_each(|field| compare(field.bound_name()))
                    }
                    ConstBinding::Tuple(names) => names.iter().for_each(|name| compare(name)),
                },
                ItemKind::DefaultExport(decl) => compare(&decl.name),
                ItemKind::TypeDecl(decl) if decl.exported => compare(&decl.name),
                ItemKind::ForBlock(block) => {
                    for function in &block.functions {
                        if block.exports(function) {
                            compare(&function.name);
                        }
                    }
                }
                _ => {}
            }
        }
    }
}
