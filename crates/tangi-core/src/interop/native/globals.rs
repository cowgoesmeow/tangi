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
        // Configured globals use an import-free revision in the same session.
        // Keep the import revision alive for editor handles and exported types.
        if self.environment.is_some() && self.ambient.is_none() {
            let current = self.current.take();
            let shape = self.source_shape.take();
            let dependencies = std::mem::take(&mut self.dependencies);
            let file = self.root.join(".tangi-globals.ts");
            let result = self.snapshot_in_revision(&file, "export {};").map(|_| ());
            self.ambient = self.current.take();
            self.current = current;
            self.source_shape = shape;
            self.dependencies = dependencies;
            result?;
        }
        if self.environment.is_none() && !queried {
            let file = self.root.join(".tangi-globals.ts");
            if self.source_updates_pending || self.current.as_ref().is_none_or(|r| r.file != file) {
                self.snapshot_in_revision(&file, "export {};")?;
            }
        }
        let revision = if self.environment.is_some() {
            self.ambient.as_ref()
        } else {
            self.current.as_ref()
        }
        .ok_or("TSRS: missing global scope")?;
        let data = self
            .session
            .snapshot_data(revision.id)
            .map_err(|e| e.to_string())?;
        let program = data
            .get_program(tsrs_project::Handle(revision.project))
            .map_err(|e| e.to_string())?;
        let mut checker = program.get_type_checker(&Default::default());
        let meaning = Flags::Value | Flags::Type | Flags::Namespace | Flags::Alias;
        let mut scope = Scope {
            checker: &mut checker,
            output: AmbientDeclarations::default(),
            seen: HashSet::new(),
            configured: self.environment.is_some(),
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
        if self.environment.is_some()
            && source.is_some_and(|text| {
                text.split(|c: char| !c.is_alphanumeric() && c != '_' && c != '$')
                    .any(|name| name == "globalThis")
            })
        {
            scope
                .output
                .globals
                .retain(|(name, _)| name != "globalThis");
            let fields = scope.output.globals.clone();
            scope
                .output
                .globals
                .push(("globalThis".into(), crate::checker::Type::Record(fields)));
        }
        Ok(scope.output)
    }
}

struct Scope<'a> {
    checker: &'a mut Checker,
    output: AmbientDeclarations,
    seen: HashSet<P<Symbol>>,
    configured: bool,
}

impl Scope<'_> {
    fn register(&mut self, symbol: P<Symbol>, prefix: &str) {
        if symbol.declarations().is_empty() || !self.seen.insert(symbol) {
            return;
        }
        let name = symbol.name();
        let symbol = if symbol.flags().intersects(Flags::Alias) {
            self.checker.get_aliased_symbol(symbol)
        } else {
            symbol
        };
        let flags = symbol.flags();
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
        let depth = if self.configured
            && direct
                .symbol()
                .is_some_and(|s| s.flags().intersects(Flags::Module))
        {
            0
        } else {
            1
        };
        View::global(self.checker).project(direct, depth)
    }
}
