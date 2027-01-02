//! Project only the virtual module's exports. No TSRS arena pointers survive the checker lease.
use std::collections::{HashMap, HashSet};

use tsrs_ast::{Symbol, SymbolFlags};
use tsrs_checker::{Checker, LiteralValue, ObjectFlags, SignatureKind, Type, TypeFlags as F};
use tsrs_core::P;

use super::Snapshot;
use crate::interop::{DtsExport, FunctionParam, GenericParamInfo, ObjectField, TsType};

/// One bounded, owned index per editor. A prefix edit with an unchanged graph
/// neither creates another program nor projects any exported types.
#[derive(Default)]
pub struct LinkedExports {
    key: Option<u64>,
    entries: Vec<(String, String, bool)>,
}

impl LinkedExports {
    pub fn names(
        &mut self,
        root: &std::path::Path,
        specifiers: &[String],
    ) -> Result<&[(String, String, bool)], String> {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut source = String::new();
        for specifier in specifiers {
            source.push_str("import ");
            source.push_str(&serde_json::Value::from(specifier.as_str()).to_string());
            source.push_str(";\n");
        }
        let path = root.join(".tangi-exports.ts");
        let graph = super::source_graph::SourceGraph::collect(&path, &source)?;
        let mut key = DefaultHasher::new();
        path.hash(&mut key);
        source.hash(&mut key);
        graph.fingerprint().hash(&mut key);
        let key = key.finish();
        if self.key != Some(key) {
            let mut project = super::Project::open(root)?;
            let snapshot = project.snapshot_with_graph(&path, &source, graph)?;
            self.entries = snapshot.public_names()?;
            self.key = Some(key);
        }
        Ok(&self.entries)
    }
}

impl Snapshot<'_> {
    fn public_names(&self) -> Result<Vec<(String, String, bool)>, String> {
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
        let mut names = Vec::new();
        for &specifier in file.imports() {
            let Some(module) = checker.get_symbol_at_location_exported(specifier) else {
                continue;
            };
            for binding in checker.get_exports_of_module_exported(module) {
                if binding.name() == "default" {
                    continue;
                }
                let target = checker.skip_alias(binding);
                names.push((
                    specifier.text().to_owned(),
                    binding.name().to_owned(),
                    target.flags().intersects(SymbolFlags::Function),
                ));
            }
        }
        Ok(names)
    }

    /// A named type may reappear after awaiting a local callback or narrowing
    /// a union. Retain its declaration in the same revision as the call probes,
    /// even when the receiver itself was never a foreign call expression.
    pub(crate) fn resolve_imported_types(
        &self,
        exports: &mut HashMap<String, Vec<DtsExport>>,
    ) -> Result<(), String> {
        if exports.is_empty() {
            return Ok(());
        }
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
        let Some(locals) = file.locals() else {
            return Ok(());
        };
        let mut checker = program.get_type_checker(&Default::default());
        for binding in exports.values_mut().flatten() {
            let TsType::Named(local) = &binding.ts_type else {
                continue;
            };
            let Some(alias) = locals.lookup(local) else {
                continue;
            };
            let symbol = checker.skip_alias(alias);
            if !symbol
                .flags()
                .intersects(SymbolFlags::TypeAlias | SymbolFlags::Interface)
                || !checker
                    .get_local_type_parameters_of_class_or_interface_or_type_alias_exported(symbol)
                    .is_empty()
            {
                continue;
            }
            let declared = checker.get_declared_type_of_symbol_exported(symbol);
            let mut view = View::global(&mut checker);
            // An imported annotation describes incoming values, including
            // required and optional fields on nested object aliases.
            view.input = true;
            if let Ok(ty @ (TsType::Object(_) | TsType::Union(_))) = view.project_checked(declared)
            {
                binding.ts_type = ty;
            }
        }
        Ok(())
    }

    pub(crate) fn exports(
        &self,
        defaults: &mut HashMap<String, Vec<GenericParamInfo>>,
        demanded_fields: &HashMap<String, HashSet<String>>,
        mut unresolved: impl FnMut(&str),
        mut unsupported: impl FnMut(&str, &str),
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
            // A resolved JS module may have no declaration symbol. Only
            // report TS2307 when both resolution and ambient lookup fail.
            if !program
                .get_resolved_module_from_module_specifier(file, specifier)
                .is_some_and(|module| module.is_resolved())
                && checker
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
                input: false,
                unsupported: None,
                demanded_fields: demanded_fields.get(export.name()),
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
            let ts_type = view.project(ty, 0);
            if let Some(message) = view.unsupported {
                unsupported(export.name(), &message);
            }
            exports.push(DtsExport {
                name: export.name().into(),
                ts_type,
            });
        }
        Ok(exports)
    }
}

pub(super) struct View<'a> {
    checker: &'a mut Checker,
    locals: Option<P<tsrs_ast::SymbolTable>>,
    remaining: usize,
    input: bool,
    unsupported: Option<String>,
    demanded_fields: Option<&'a HashSet<String>>,
}

impl<'a> View<'a> {
    pub(super) fn project_checked(&mut self, ty: P<Type>) -> Result<TsType, String> {
        let projected = self.project(ty, 0);
        match self.unsupported.take() {
            Some(message) => Err(message),
            None => Ok(projected),
        }
    }

    pub(super) fn global(checker: &'a mut Checker) -> Self {
        Self {
            checker,
            locals: None,
            remaining: 512,
            input: false,
            unsupported: None,
            demanded_fields: None,
        }
    }

    fn defaults(&mut self, symbol: P<Symbol>, out: &mut HashMap<String, Vec<GenericParamInfo>>) {
        // An empty parameter list still identifies a declaration in TS's type
        // namespace (not a runtime constant whose value happens to be literal).
        out.entry(symbol.name().to_owned()).or_default();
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
        if name == Some("Awaited")
            && let Some(alias) = alias
            && alias.symbol()
                == self
                    .checker
                    .get_global_symbol_exported("Awaited", SymbolFlags::Type, None)
            && alias.type_arguments().len() == 1
        {
            return TsType::Generic {
                name: crate::type_layout::TYPE_AWAITED.into(),
                args: self.list(alias.type_arguments(), depth),
            };
        }
        if let (Some(a), Some(n @ ("Dispatch" | "SetStateAction" | "TangiOption" | "Record"))) =
            (alias, name)
        {
            return TsType::Generic {
                name: n.into(),
                args: self.list(a.type_arguments(), depth),
            };
        }
        // A Tangi variant declared in this module is nominal, even when its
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
        if flags.intersects(F::TypeParameter) {
            return name.map_or(TsType::Unknown, |name| TsType::TypeParameter(name.into()));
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
                let length = self
                    .checker
                    .get_properties_of_type_exported(t)
                    .iter()
                    .find(|s| s.name() == "length")
                    .copied()
                    .map(|symbol| self.checker.get_type_of_symbol_exported(symbol));
                if let Err(message) = super::projection::require_fixed_tuple_length(
                    length.is_some_and(|ty| ty.flags().intersects(F::NumberLiteral)),
                ) {
                    self.unsupported = Some(message);
                    return TsType::Unknown;
                }
                let tuple = TsType::Tuple(self.list(args, depth));
                return if super::projection::readonly_sequence(t) {
                    TsType::Generic {
                        name: "Readonly".into(),
                        args: vec![tuple],
                    }
                } else {
                    tuple
                };
            }
            if self.checker.is_array_type_exported(t)
                && let Some(&item) = args.first()
            {
                let element = self.project(item, depth + 1);
                return if super::projection::readonly_sequence(t) {
                    TsType::Generic {
                        name: "ReadonlyArray".into(),
                        args: vec![element],
                    }
                } else {
                    TsType::Array(Box::new(element))
                };
            }
            // Use the reference's actual symbol, not its alias or spelling:
            // local Map interfaces and ReadonlyMap are not mutable stdlib Maps.
            if args.len() == 2
                && t.symbol().is_some()
                && t.symbol()
                    == self
                        .checker
                        .get_global_symbol_exported("Map", SymbolFlags::Type, None)
            {
                let key = self.project(args[0], depth + 1);
                let value = self.project(args[1], depth + 1);
                if map_argument_preserves_representation(&key)
                    && map_argument_preserves_representation(&value)
                {
                    return TsType::StandardMap {
                        key: Box::new(key),
                        value: Box::new(value),
                    };
                }
                // Nullable arguments need exact null/undefined identity, which
                // Tangi Option deliberately does not preserve. Keep the existing
                // structural TS surface rather than admit unsound Map.* calls.
                return self.object_fields(t, None, depth);
            }
            // Preserve a reference alias both at its declaration and at use
            // sites. Feed<T> can hide AsyncIterator's extra default arguments.
            if let (Some(a), Some(n)) = (t.alias(), name)
                && !a.type_arguments().is_empty()
            {
                return TsType::Generic {
                    name: n.into(),
                    args: self.list(a.type_arguments(), depth),
                };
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
        self.structural_object(t, name, depth)
    }

    fn structural_object(&mut self, t: P<Type>, name: Option<&str>, depth: usize) -> TsType {
        if let Some(&sig) = self
            .checker
            .get_signatures_of_type_exported(t, SignatureKind::Call)
            .first()
        {
            let rest = self.checker.has_effective_rest_parameter_exported(sig);
            let output = self.input;
            self.input = !output;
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
            self.input = output;
            let ret = self.checker.get_return_type_of_signature_exported(sig);
            return TsType::Function {
                params,
                return_type: Box::new(self.project(ret, depth + 1)),
            };
        }
        // Record operations only read. Project both mutable and readonly
        // string indexes so a mutable dictionary can flow to a readonly reader.
        let indexes = self.checker.get_index_infos_of_type_exported(t);
        if indexes.len() == 1
            && indexes[0].key_type().flags() == F::String
            && self.checker.get_properties_of_type_exported(t).is_empty()
            && self
                .checker
                .get_signatures_of_type_exported(t, SignatureKind::Construct)
                .is_empty()
        {
            return TsType::Generic {
                name: "Record".into(),
                args: vec![
                    TsType::Primitive("string".into()),
                    self.project(indexes[0].value_type(), depth + 1),
                ],
            };
        }
        // A closed intersection needs structural checking even if its alias
        // is private. Keep its nominal ABI: re-creating the object to convert
        // optional fields would change SDK identity and expose private names.
        if depth > 0
            && let Some(n) = name
            && indexes.is_empty()
            && t.flags().intersects(F::Intersection)
            && t.types()
                .iter()
                .all(|part| part.flags().intersects(F::Object))
            && let TsType::Object(fields) = self.object_fields(t, name, depth)
        {
            return TsType::NamedIntersection {
                name: n.into(),
                fields,
            };
        }
        // Object aliases still carry required-key presence at call boundaries.
        // Keep their nominal wire name while exposing structural field metadata.
        if self.input
            && depth > 0
            && let Some(n) = name
            && t.symbol()
                .is_some_and(|symbol| symbol.flags().intersects(SymbolFlags::TypeLiteral))
            && let TsType::Object(fields) = self.object_fields(t, name, depth)
        {
            return TsType::NamedIntersection {
                name: n.into(),
                fields,
            };
        }
        // A return-only interface need not be explicitly imported by the Tangi
        // caller. Preserve its wire name, but carry its fields so inference
        // does not invent unresolved names such as `PickupInput.counter`.
        // Keep ambient APIs and callback inputs nominal. Expanding e.g.
        // Request here makes it incompatible with the same global Request.
        if !self.input
            && depth > 0
            && let Some(locals) = self.locals
            && let Some(n) = name
            && locals.lookup(n).is_none()
            && let Some(symbol) = t.symbol()
            && symbol.flags().intersects(SymbolFlags::Interface)
            && self
                .checker
                .get_global_symbol_exported(n, SymbolFlags::Type, None)
                != Some(symbol)
            && let TsType::Object(fields) = self.object_fields(t, name, depth)
        {
            return TsType::NamedIntersection {
                name: n.into(),
                fields,
            };
        }
        if depth > 0
            && let Some(n) = name
        {
            return TsType::Named(n.into());
        }
        self.object_fields(t, name, depth)
    }

    fn object_fields(&mut self, t: P<Type>, name: Option<&str>, depth: usize) -> TsType {
        let properties = self.checker.get_properties_of_type_exported(t);
        let demanded_fields = self.demanded_fields.filter(|_| depth == 0);
        let selected_count = demanded_fields.map_or(properties.len(), |fields| {
            properties
                .iter()
                .filter(|s| fields.contains(s.name()))
                .count()
        });
        if selected_count > self.remaining {
            return name.map_or(TsType::Unknown, |n| TsType::Named(n.into()));
        }
        // Project referenced members first: a large sibling must not consume
        // their budget or contribute a diagnostic to an unrelated access.
        let mut fields: Vec<_> = properties
            .iter()
            .filter(|s| demanded_fields.is_none_or(|names| names.contains(s.name())))
            .map(|&s| self.object_field(s, depth))
            .collect();
        if let Some(names) = demanded_fields
            && properties.len() - fields.len() <= self.remaining
        {
            let unsupported = self.unsupported.take();
            fields.extend(
                properties
                    .iter()
                    .filter(|s| !names.contains(s.name()))
                    .map(|&s| self.object_field(s, depth)),
            );
            self.unsupported = unsupported;
        }
        TsType::Object(fields)
    }

    fn object_field(&mut self, symbol: P<Symbol>, depth: usize) -> ObjectField {
        let ty = self.checker.get_type_of_symbol_exported(symbol);
        ObjectField {
            name: symbol.name().into(),
            optional: symbol.flags().intersects(SymbolFlags::Optional),
            ty: self.project(ty, depth + 1),
        }
    }
}

/// Map operations pass keys and values through without boundary conversion.
/// Only expose the native Map identity when wrapping preserves those arguments.
fn map_argument_preserves_representation(ty: &TsType) -> bool {
    match ty {
        TsType::Null
        | TsType::Undefined
        | TsType::NumberLiteral(_)
        | TsType::BooleanLiteral(_)
        | TsType::IndexedAccess { .. }
        | TsType::Unknown
        | TsType::Any
        | TsType::This => false,
        TsType::Array(inner) | TsType::Rest(inner) => map_argument_preserves_representation(inner),
        TsType::Generic { args, .. } | TsType::Tuple(args) => {
            args.iter().all(map_argument_preserves_representation)
        }
        // Object unions can be merged to their common fields at the boundary,
        // which would erase constraints on values written back into this Map.
        TsType::Union(parts) => parts.iter().all(|part| {
            matches!(part, TsType::Primitive(_) | TsType::StringLiteral(_))
                && map_argument_preserves_representation(part)
        }),
        TsType::Object(fields) => fields
            .iter()
            .all(|field| !field.optional && map_argument_preserves_representation(&field.ty)),
        TsType::StandardMap { key, value } => {
            map_argument_preserves_representation(key)
                && map_argument_preserves_representation(value)
        }
        TsType::Function {
            params,
            return_type,
        } => {
            params
                .iter()
                .all(|p| !p.optional && map_argument_preserves_representation(&p.ty))
                && map_argument_preserves_representation(return_type)
        }
        TsType::Primitive(name) => {
            matches!(name.as_str(), "string" | "number" | "boolean" | "void")
        }
        TsType::Named(_)
        | TsType::TangiNamed(_)
        | TsType::TypeParameter(_)
        | TsType::NamedIntersection { .. }
        | TsType::StringLiteral(_) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interop::native::Project;

    #[test]
    fn exports_reject_open_tuples_including_nested_map_arguments() {
        let dir = tempfile::tempdir().unwrap();
        let mut project = Project::open(dir.path()).unwrap();
        let file = dir.path().join("query.ts");
        let exports = project
            .snapshot(
                &file,
                "export declare const rest: [string, ...number[]];\n\
                 export declare const optional: [string, number?];\n\
                 export declare const fixed: readonly [string, number];\n\
                 export declare const empty: [];\n\
                 export declare const restMap: Map<string, [string, ...number[]]>;\n\
                 export declare const optionalMap: Map<string, [string, number?]>;\n\
                 export declare const fixedMap: Map<string, readonly [string, number]>;",
            )
            .unwrap()
            .exports(
                &mut HashMap::new(),
                &HashMap::new(),
                |name| panic!("unresolved {name}"),
                |_, message| assert!(message.contains("typed TypeScript wrapper")),
            )
            .unwrap();
        let ty = |name| &exports.iter().find(|e| e.name == name).unwrap().ts_type;
        assert_eq!(ty("rest"), &TsType::Unknown);
        assert_eq!(ty("optional"), &TsType::Unknown);
        let fixed = TsType::Tuple(vec![
            TsType::Primitive("string".into()),
            TsType::Primitive("number".into()),
        ]);
        assert_eq!(ty("fixed"), &fixed);
        assert_eq!(ty("empty"), &TsType::Tuple(vec![]));
        for name in ["restMap", "optionalMap"] {
            assert!(!matches!(ty(name), TsType::StandardMap { .. }), "{name}");
        }
        assert_eq!(
            ty("fixedMap"),
            &TsType::StandardMap {
                key: Box::new(TsType::Primitive("string".into())),
                value: Box::new(fixed),
            }
        );
    }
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
            .exports(
                &mut defaults,
                &HashMap::new(),
                |name| panic!("unresolved {name}"),
                |name, message| panic!("unsupported {name}: {message}"),
            )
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

    #[test]
    fn alias_arguments_bind_the_awaited_payload() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("sdk.ts"),
            "
            export type Feed<T> = AsyncIterator<T>;
            export declare function readNext<T>(feed: Feed<T>): Promise<T>;
        ",
        )
        .unwrap();
        let mut project = Project::open(dir.path()).unwrap();
        let file = dir.path().join("query.ts");
        let exports = project
            .snapshot(
                &file,
                "import { readNext } from './sdk'; export { readNext as read };",
            )
            .unwrap()
            .exports(
                &mut HashMap::new(),
                &HashMap::new(),
                |name| panic!("unresolved {name}"),
                |name, message| panic!("unsupported {name}: {message}"),
            )
            .unwrap();
        let generic = |name: &str| TsType::Generic {
            name: name.into(),
            args: vec![TsType::Named("T".into())],
        };
        assert_eq!(
            exports[0].ts_type,
            TsType::Function {
                params: vec![FunctionParam {
                    ty: generic("Feed"),
                    optional: false
                }],
                return_type: Box::new(generic("Promise")),
            }
        );
    }
}
