//! Project only the virtual module's exports. No TSRS arena pointers survive the checker lease.
use std::collections::HashMap;

use tsrs_ast::{Symbol, SymbolFlags};
use tsrs_checker::{Checker, LiteralValue, ObjectFlags, SignatureKind, Type, TypeFlags as F};
use tsrs_core::P;

use super::Snapshot;
use crate::interop::{DtsExport, FunctionParam, GenericParamInfo, ObjectField, TsType};

impl Snapshot<'_> {
    pub(crate) fn exports(
        &self,
        defaults: &mut HashMap<String, Vec<GenericParamInfo>>,
        mut unresolved: impl FnMut(&str),
    ) -> Result<Vec<DtsExport>, String> {
        let data = self
            .session
            .snapshot_data(self.id)
            .map_err(|e| e.to_string())?;
        let program = data
            .get_program(tsrs_project::Handle(self.project))
            .map_err(|e| e.to_string())?;
        let file = program
            .get_source_file(self.file.to_str().ok_or("non-UTF8 virtual path")?)
            .ok_or("TSRS: missing virtual module")?;
        let mut checker = program.get_type_checker(&Default::default());
        let module = file.symbol().ok_or("TSRS: unbound virtual module")?;
        for &specifier in file.imports() {
            if checker
                .get_symbol_at_location_exported(specifier)
                .is_none_or(|s| checker.is_unknown_symbol(s))
            {
                unresolved(specifier.text());
            }
        }
        let symbols = checker.get_exports_of_module_exported(module);
        let mut exports = Vec::with_capacity(symbols.len());
        for export in symbols {
            let symbol = if export.flags().intersects(SymbolFlags::Alias) {
                checker.get_aliased_symbol(export)
            } else {
                export
            };
            let mut view = View {
                checker: &mut checker,
                locals: file.locals(),
                remaining: 512,
            };
            if symbol
                .flags()
                .intersects(SymbolFlags::Class | SymbolFlags::Interface | SymbolFlags::TypeAlias)
            {
                view.defaults(symbol, defaults);
            }
            let ty = if symbol.flags().intersects(SymbolFlags::Value) {
                view.checker.get_type_of_symbol_exported(symbol)
            } else {
                view.checker.get_declared_type_of_symbol_exported(symbol)
            };
            exports.push(DtsExport {
                name: export.name().into(),
                ts_type: view.project(ty, 0),
            });
        }
        Ok(exports)
    }
}

pub(super) struct View<'a> {
    checker: &'a mut Checker,
    locals: Option<P<tsrs_ast::SymbolTable>>,
    remaining: usize,
}

impl<'a> View<'a> {
    pub(super) fn global(checker: &'a mut Checker) -> Self {
        Self {
            checker,
            locals: None,
            remaining: 512,
        }
    }

    fn defaults(&mut self, symbol: P<Symbol>, out: &mut HashMap<String, Vec<GenericParamInfo>>) {
        let params = self
            .checker
            .get_local_type_parameters_of_class_or_interface_or_type_alias_exported(symbol);
        if params.is_empty() {
            return;
        }
        let defs = params
            .into_iter()
            .filter_map(|param| {
                let name = param.symbol()?.name().to_owned();
                let default = self
                    .checker
                    .get_default_from_type_parameter_exported(param)
                    .map(|t| self.project(t, 1));
                Some(GenericParamInfo { name, default })
            })
            .collect();
        out.insert(symbol.name().into(), defs);
    }

    fn list(&mut self, types: &[P<Type>], depth: usize) -> Vec<TsType> {
        types.iter().map(|&t| self.project(t, depth + 1)).collect()
    }

    pub(super) fn project(&mut self, t: P<Type>, depth: usize) -> TsType {
        let flags = t.flags();
        let alias = t.alias();
        let name = alias
            .and_then(|a| a.symbol())
            .or_else(|| {
                t.symbol().filter(|s| {
                    !s.flags()
                        .intersects(SymbolFlags::TypeLiteral | SymbolFlags::ObjectLiteral)
                })
            })
            .map(|s| s.name());
        // Bound recursive library types independently for each queried export.
        if depth >= 10 || self.remaining == 0 {
            return name.map_or(TsType::Unknown, |n| TsType::Named(n.into()));
        }
        self.remaining -= 1;
        if let (Some(a), Some(n @ ("Dispatch" | "SetStateAction" | "FloeOption" | "Record"))) =
            (alias, name)
        {
            return TsType::Generic {
                name: n.into(),
                args: self.list(a.type_arguments(), depth),
            };
        }
        // A Floe variant declared in this module is nominal, even when its
        // TypeScript representation is a union of string literals.
        if flags.intersects(F::Union)
            && let Some(symbol) = alias.and_then(|a| a.symbol())
            && self.locals.and_then(|locals| locals.lookup(symbol.name())) == Some(symbol)
        {
            return TsType::Named(symbol.name().into());
        }
        if flags.intersects(F::Any) {
            return TsType::Any;
        }
        if flags.intersects(F::Undefined) {
            return TsType::Undefined;
        }
        if flags.intersects(F::Null) {
            return TsType::Null;
        }
        for (flag, primitive) in [
            (F::String, "string"),
            (F::Number, "number"),
            (F::Boolean, "boolean"),
            (F::Void, "void"),
            (F::Never, "never"),
            (F::BigInt, "bigint"),
        ] {
            if flags.intersects(flag) {
                return TsType::Primitive(primitive.into());
            }
        }
        if flags.intersects(F::StringLiteral | F::NumberLiteral | F::BooleanLiteral) {
            return match t.as_literal_type().value() {
                Some(LiteralValue::String(s)) => TsType::StringLiteral(s.into()),
                Some(LiteralValue::Number(n)) => TsType::NumberLiteral(n.0),
                Some(LiteralValue::Boolean(b)) => TsType::BooleanLiteral(b),
                _ => TsType::Unknown,
            };
        }
        if flags.intersects(F::Union) {
            return TsType::Union(self.list(t.types(), depth));
        }
        if flags.intersects(F::TypeParameter) && t.as_type_parameter().is_this_type() {
            return TsType::This;
        }
        if flags.intersects(F::IndexedAccess) {
            let access = t.as_indexed_access_type();
            if let (Some(object), Some(index)) = (access.object_type(), access.index_type()) {
                return TsType::IndexedAccess {
                    object: Box::new(self.project(object, depth + 1)),
                    index: Box::new(self.project(index, depth + 1)),
                };
            }
        }
        if !flags.intersects(F::Object | F::Intersection) {
            return name.map_or(TsType::Unknown, |n| TsType::Named(n.into()));
        }
        self.object(t, name, depth)
    }

    fn object(&mut self, t: P<Type>, name: Option<&str>, depth: usize) -> TsType {
        let flags = t.flags();
        if flags.intersects(F::Object) && t.object_flags().intersects(ObjectFlags::Reference) {
            let args = self.checker.get_type_arguments_exported(t);
            if t.is_tuple_type() {
                return TsType::Tuple(self.list(args, depth));
            }
            if self.checker.is_array_type_exported(t)
                && let Some(&item) = args.first()
            {
                return TsType::Array(Box::new(self.project(item, depth + 1)));
            }
            if let Some(n) = name
                && !args.is_empty()
                && (depth > 0 || n == "Promise")
            {
                return TsType::Generic {
                    name: n.into(),
                    args: self.list(args, depth),
                };
            }
        }
        if let Some(&sig) = self
            .checker
            .get_signatures_of_type_exported(t, SignatureKind::Call)
            .first()
        {
            let rest = self.checker.has_effective_rest_parameter_exported(sig);
            let params = sig
                .parameters()
                .iter()
                .enumerate()
                .map(|(i, &s)| {
                    let param = self.checker.get_type_of_symbol_exported(s);
                    let mut ty = self.project(param, depth + 1);
                    if rest
                        && i + 1 == sig.parameters().len()
                        && let TsType::Array(item) = ty
                    {
                        ty = TsType::Rest(item);
                    }
                    FunctionParam {
                        ty,
                        optional: i >= sig.min_argument_count(),
                    }
                })
                .collect();
            let ret = self.checker.get_return_type_of_signature_exported(sig);
            return TsType::Function {
                params,
                return_type: Box::new(self.project(ret, depth + 1)),
            };
        }
        if depth > 0
            && let Some(n) = name
        {
            return TsType::Named(n.into());
        }
        let properties = self.checker.get_properties_of_type_exported(t);
        if properties.len() > self.remaining {
            return name.map_or(TsType::Unknown, |n| TsType::Named(n.into()));
        }
        TsType::Object(
            properties
                .iter()
                .map(|&s| {
                    let ty = self.checker.get_type_of_symbol_exported(s);
                    ObjectField {
                        name: s.name().into(),
                        optional: s.flags().intersects(SymbolFlags::Optional),
                        ty: self.project(ty, depth + 1),
                    }
                })
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interop::native::Project;

    #[test]
    fn reexports_resolve_type_defaults_and_instantiated_callback_intersections() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("sdk.ts"),
            r#"
            export interface Options<T = string> { value: T }
            type Handler<T> = (input: T) => number;
            export declare const run: Handler<boolean>;
        "#,
        )
        .unwrap();
        let mut project = Project::open(dir.path()).unwrap();
        let file = dir.path().join("query.ts");
        let snapshot = project
            .snapshot(
                &file,
                r#"
            import { Options, run } from './sdk';
            export { Options as Settings };
            export declare const config: Options & { callback: typeof run };
        "#,
            )
            .unwrap();
        let mut defaults = HashMap::new();
        let exports = snapshot
            .exports(&mut defaults, |name| panic!("unresolved {name}"))
            .unwrap();
        assert_eq!(
            defaults["Options"][0].default,
            Some(TsType::Primitive("string".into()))
        );
        let config = exports.iter().find(|e| e.name == "config").unwrap();
        let TsType::Object(fields) = &config.ts_type else {
            panic!("{config:?}")
        };
        assert!(
            fields
                .iter()
                .any(|f| f.name == "value" && f.ty == TsType::Primitive("string".into()))
        );
        let callback = fields.iter().find(|f| f.name == "callback").unwrap();
        let TsType::Function {
            params,
            return_type,
        } = &callback.ty
        else {
            panic!("{callback:?}")
        };
        assert_eq!(params[0].ty, TsType::Primitive("boolean".into()));
        assert_eq!(**return_type, TsType::Primitive("number".into()));
    }
}
