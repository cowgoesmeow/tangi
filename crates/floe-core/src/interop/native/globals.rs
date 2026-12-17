//! Ambient names come from TSRS's global scope, not from walking every lib file.
use std::collections::HashSet;

use tsrs_ast::{Symbol, SymbolFlags as Flags};
use tsrs_checker::{Checker, Type, TypeFlags};
use tsrs_core::P;

use super::{Project, exports::View};
use crate::interop::{TsType, ambient::AmbientDeclarations, wrap_boundary_type};

impl Project {
    pub(crate) fn globals(
        &mut self,
        source: Option<&str>,
        queried: bool,
    ) -> Result<AmbientDeclarations, String> {
        // Reuse the import program (including its global augmentations), but
        // never leak another file's imports into an import-free document.
        if !queried {
            let file = self.root.join(".floe-globals.ts");
            if self.current.as_ref().is_none_or(|r| r.file != file) {
                self.snapshot(&file, "export {};")?;
            }
        }
        let revision = self.current.as_ref().ok_or("TSRS: missing global scope")?;
        let data = self
            .session
            .snapshot_data(revision.id)
            .map_err(|e| e.to_string())?;
        let program = data
            .get_program(tsrs_project::Handle(revision.project))
            .map_err(|e| e.to_string())?;
        let mut checker = program.get_type_checker(&Default::default());
        let meaning = Flags::Value | Flags::Type | Flags::Namespace;
        let mut scope = Scope {
            checker: &mut checker,
            output: AmbientDeclarations::default(),
            seen: HashSet::new(),
        };
        if let Some(text) = source {
            // An over-approximation is enough: only actual checker symbols are
            // registered. Include type annotations and identifiers in recovery trees.
            let mut names = HashSet::new();
            for name in text.split(|c: char| !c.is_alphanumeric() && c != '_' && c != '$') {
                if name.is_empty() || !names.insert(name) {
                    continue;
                }
                if let Some(symbol) = scope
                    .checker
                    .get_global_symbol_exported(name, meaning, None)
                {
                    scope.register(symbol, "");
                }
            }
        } else {
            let file = program
                .get_source_file(revision.file.to_str().ok_or("non-UTF8 virtual path")?)
                .ok_or("TSRS: missing globals module")?;
            for symbol in scope
                .checker
                .get_symbols_in_scope_exported(file.as_node(), meaning)
            {
                scope.register(symbol, "");
            }
        }
        Ok(scope.output)
    }
}

struct Scope<'a> {
    checker: &'a mut Checker,
    output: AmbientDeclarations,
    seen: HashSet<P<Symbol>>,
}

impl Scope<'_> {
    fn register(&mut self, symbol: P<Symbol>, prefix: &str) {
        if symbol.declarations().is_empty() || !self.seen.insert(symbol) {
            return;
        }
        let flags = symbol.flags();
        let name = symbol.name();
        let qualified = if prefix.is_empty() {
            name.to_owned()
        } else {
            format!("{prefix}.{name}")
        };
        if flags.intersects(Flags::Module) && !name.starts_with('"') {
            self.output.namespaces.insert(qualified.clone());
            for member in self.checker.get_exports_of_module_exported(symbol) {
                if member.flags().intersects(Flags::Type | Flags::Module) {
                    self.register(member, &qualified);
                }
            }
        }
        if flags.intersects(Flags::Type) {
            let ty = self.checker.get_declared_type_of_symbol_exported(symbol);
            let wrapped = wrap_boundary_type(&View::global(self.checker).project(ty, 0));
            if !prefix.is_empty() {
                self.output
                    .types
                    .entry(name.into())
                    .or_insert_with(|| wrapped.clone());
            }
            self.output.types.insert(qualified, wrapped);
        }
        if prefix.is_empty() && flags.intersects(Flags::Value) {
            let ty = self.checker.get_type_of_symbol_exported(symbol);
            let projected = self.value(ty);
            self.output
                .globals
                .push((name.into(), wrap_boundary_type(&projected)));
        }
    }

    fn value(&mut self, ty: P<Type>) -> TsType {
        // `window: Window & typeof globalThis` references every global. Keep
        // the named interface rather than materialising the entire universe.
        let direct = if ty.flags().intersects(TypeFlags::Intersection) {
            ty.types()
                .iter()
                .copied()
                .find(|t| t.symbol().is_some_and(|s| s.name() == "globalThis"))
                .and_then(|_| {
                    ty.types().iter().copied().find(|t| {
                        t.symbol()
                            .is_some_and(|s| s.flags().intersects(Flags::Interface))
                    })
                })
                .unwrap_or(ty)
        } else {
            ty
        };
        if let Some(symbol) = direct.symbol()
            && symbol.flags().intersects(Flags::Interface)
        {
            self.register(symbol, "");
        }
        View::global(self.checker).project(direct, 1)
    }
}
