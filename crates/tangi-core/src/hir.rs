//! Checker decisions for one module. IDs are local to this analysis, never cache keys.
pub(crate) mod codec;
pub mod constructors;
pub use constructors::Constructor;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use crate::checker::{Dispatch, Type};
use crate::lexer::span::Span;
use crate::parser::ast::{ExprId, ForBlock, ItemKind, Program, TypeDecl, TypeDef};
use crate::resolve::ResolvedImports;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SymbolId(usize);
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TypeId(pub SymbolId);
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CallableId(pub SymbolId);
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct VariantId {
    pub owner: TypeId,
    pub index: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Module {
    Local,
    Source(PathBuf),
    External(String),
    Prelude,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Declaration {
    pub module: Module,
    pub name: String,
    pub span: Option<Span>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Boundary {
    Native,
    Foreign,
}

/// The argument index is in source order. Slots are in declaration order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Argument {
    Source(usize),
    Pipe,
    Default,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedCall {
    pub target: CallableId,
    pub callee: ExprId,
    pub span: Span,
    pub signature: Option<Arc<Type>>,
    /// Before application of the Tangi effect plan.
    pub result: Arc<Type>,
    pub arguments: Vec<Argument>,
    pub boundary: Boundary,
    /// Key of the actual TSRS call expression selected, including its literal fingerprint.
    pub foreign_overload: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OverloadCandidate {
    pub declaration_span: Span,
    pub signature: String,
    pub selected: bool,
    pub rejection: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OverloadCall {
    pub callee_span: Span,
    pub candidates: Vec<OverloadCandidate>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Resolution {
    pub(crate) unstable_bindings: std::collections::HashSet<Span>,
    /// Presentation-only sensitivity retained when marked fields are stored in locals.
    pub(crate) sensitive_exprs: std::collections::HashSet<ExprId>,
    /// Validated generator shapes, including imported aliases, keyed by parameter span.
    pub(crate) property_schemas: HashMap<Span, String>,
    pub references: HashMap<ExprId, SymbolId>,
    pub(crate) reflection: HashMap<ExprId, (String, bool)>,
    pub(crate) codecs: HashMap<ExprId, codec::CodecPlan>,
    pub constructors: HashMap<ExprId, Constructor>,
    pub calls: HashMap<ExprId, ResolvedCall>,
    pub dispatch: HashMap<ExprId, Dispatch>,
    pub selected_overloads: HashMap<ExprId, Vec<Span>>,
    pub overload_calls: HashMap<ExprId, OverloadCall>,
    /// Source spelling of rigid function parameters used by contextual callbacks.
    pub(crate) generic_names: HashMap<u64, String>,
    /// Checked annotations for parameters omitted in source, keyed by their binding span.
    pub(crate) inferred_params: HashMap<Span, crate::parser::ast::TypeExpr>,
    pub(crate) inferred_generics: HashMap<ExprId, Vec<crate::parser::ast::TypeParam>>,
    pub(crate) inferred_returns: HashMap<ExprId, crate::parser::ast::TypeExpr>,
    /// Promise-annotated functions whose body is a payload rather than an existing promise.
    pub(crate) implicit_async: std::collections::HashSet<ExprId>,
    pub(crate) inferred_async_overloads: std::collections::HashSet<ExprId>,
    /// Public API types can differ even when the expression types are unchanged.
    pub(crate) public_returns: HashMap<ExprId, Arc<Type>>,
    pub(crate) overloads: HashMap<ExprId, crate::checker::overload::DispatchSignature>,
    pub(crate) pending_type_args: HashMap<ExprId, (Span, Vec<Type>, Option<String>)>,
    pub(crate) generic_scopes: HashMap<String, HashMap<u64, String>>,
    pub(crate) completed_type_args: HashMap<ExprId, Vec<crate::parser::ast::TypeExpr>>,
    pub(crate) callback_hints: std::collections::HashSet<ExprId>,
    /// Tuple output context without narrowing contextually inferred callback inputs.
    pub(crate) tuple_callback_returns: std::collections::HashSet<ExprId>,
    pub(crate) validators: HashMap<ExprId, Type>,
    pub foreign_types: HashMap<ExprId, crate::interop::TsType>,
    pub(crate) foreign_imports: HashMap<Span, crate::interop::TsType>,
    declarations: Vec<Arc<Declaration>>,
    symbols: HashMap<Arc<Declaration>, SymbolId>,
    bindings: HashMap<Span, HashMap<String, SymbolId>>,
    types: HashMap<String, TypeId>,
    variants: HashMap<TypeId, Vec<(String, Span)>>,
    methods: HashMap<String, HashMap<String, CallableId>>,
    pub(crate) factory_names: HashMap<String, String>,
    pub(crate) constructor_factories: std::collections::HashSet<String>,
    pub(crate) variadic: std::collections::HashSet<Span>,
    pub(crate) imports: HashMap<Span, Boundary>,
    pub(crate) aliases: HashMap<Span, CallableId>,
    pub(crate) functions: HashMap<String, Span>,
}

impl Resolution {
    pub(crate) fn stable_local(&self, id: ExprId) -> bool {
        self.references.get(&id).is_some_and(|symbol| {
            let declaration = self.declaration(*symbol);
            declaration.module == Module::Local
                && declaration.span.is_some_and(|span| {
                    !self.imports.contains_key(&span) && !self.unstable_bindings.contains(&span)
                })
        })
    }

    pub fn declaration(&self, id: SymbolId) -> &Declaration {
        &self.declarations[id.0]
    }

    pub fn named_type(&self, name: &str) -> Option<TypeId> {
        self.types.get(name).copied()
    }

    pub fn variant(&self, owner: &str, name: &str) -> Option<VariantId> {
        let owner = self.named_type(owner)?;
        let index = self
            .variants
            .get(&owner)?
            .iter()
            .position(|(n, _)| n == name)?;
        Some(VariantId { owner, index })
    }

    pub fn variant_span(&self, id: VariantId) -> Span {
        self.variants[&id.owner][id.index].1
    }

    pub fn method(&self, receiver: &str, name: &str) -> Option<CallableId> {
        self.methods.get(receiver)?.get(name).copied()
    }

    fn intern(&mut self, module: Module, name: &str, span: Option<Span>) -> SymbolId {
        let decl = Arc::new(Declaration {
            module,
            name: name.into(),
            span,
        });
        let id = SymbolId(self.declarations.len());
        *self.symbols.entry(decl.clone()).or_insert_with(|| {
            self.declarations.push(decl);
            id
        })
    }

    pub(crate) fn binding(&mut self, name: &str, span: Option<Span>) -> SymbolId {
        let Some(span) = span else {
            return self.intern(Module::Prelude, name, None);
        };
        if let Some(id) = self.bindings.get(&span).and_then(|names| names.get(name)) {
            return *id;
        }
        let id = self.intern(Module::Local, name, Some(span));
        self.bindings
            .entry(span)
            .or_default()
            .insert(name.into(), id);
        id
    }

    fn register_type(&mut self, decl: &TypeDecl, module: Module, span: Option<Span>) {
        let id = TypeId(self.intern(module, &decl.name, span));
        self.types.insert(decl.name.clone(), id);
        if matches!(decl.def, TypeDef::Record(_)) {
            let factory = if decl.opaque {
                format!("__tangi_construct${}", decl.name)
            } else {
                decl.name.clone()
            };
            self.constructor_factories.insert(factory.clone());
            self.factory_names.insert(decl.name.clone(), factory);
        }
        if let TypeDef::Union(variants) = &decl.def {
            self.variants
                .entry(id)
                .or_insert_with(|| variants.iter().map(|v| (v.name.clone(), v.span)).collect());
        }
    }

    fn register_methods(&mut self, block: &ForBlock, module: &Module) {
        let Some(receiver) = block.type_name.base_name() else {
            return;
        };
        if block.trait_name.is_some() && matches!(module, Module::Local) {
            self.factory_names
                .entry(receiver.clone())
                .or_insert_with(|| format!("{receiver}__make"));
        }
        for f in &block.functions {
            let id = CallableId(self.intern(module.clone(), &f.name, Some(block.span)));
            self.functions.insert(f.name.clone(), block.span);
            self.methods
                .entry(receiver.clone())
                .or_default()
                .insert(f.name.clone(), id);
        }
    }
    fn register_imported_methods(
        &mut self,
        source: &ResolvedImports,
        block: &ForBlock,
        module: &Module,
    ) {
        self.register_methods(block, module);
        if let Some(written) = block.type_name.base_name() {
            let identity = source.receiver_identity(&written);
            if identity != written
                && let Some(methods) = self.methods.get(&written).cloned()
            {
                self.methods.insert(identity.to_owned(), methods);
            }
        }
    }

    pub(crate) fn index(&mut self, program: &Program, imports: &HashMap<String, ResolvedImports>) {
        // Follow source order, not HashMap iteration order. Import aliases retain
        // their local definition spans but point to the exporting declaration.
        for item in &program.items {
            let ItemKind::Import(import) = &item.kind else {
                continue;
            };
            let source = imports.get(&import.source);
            let origin = |name: &str| {
                if let Some((path, span)) = source.and_then(|m| m.origins.get(name)) {
                    (Module::Source(path.clone()), Some(*span))
                } else if source.is_some() {
                    (Module::Source(import.source.clone().into()), None)
                } else {
                    (Module::External(import.source.clone()), None)
                }
            };
            if let Some(source) = source {
                for decl in &source.type_decls {
                    let (module, span) = origin(&decl.name);
                    self.register_type(decl, module, span);
                }
                for block in &source.for_blocks {
                    self.register_imported_methods(
                        source,
                        block,
                        &origin(&block.type_name.base_name().unwrap_or_default()).0,
                    );
                }
            }
            if let Some(source) = source {
                for spec in &import.specifiers {
                    if source.struct_constructors.contains(&spec.name) {
                        let local = spec.alias.as_ref().unwrap_or(&spec.name);
                        let factory = format!("__tangi_constructor${local}");
                        self.constructor_factories.insert(factory.clone());
                        self.factory_names.insert(local.clone(), factory);
                        continue;
                    }
                    if source.record_factories.contains_key(&spec.name) {
                        let local = spec.alias.as_ref().unwrap_or(&spec.name);
                        self.factory_names
                            .insert(local.clone(), format!("{local}__make"));
                    }
                }
            }
            let mut bind = |name: &str, local: &str, span| {
                let (module, def) = origin(name);
                let id = self.intern(module, name, def);
                self.bindings
                    .entry(span)
                    .or_default()
                    .insert(local.into(), id);
                let boundary = if source.is_some() {
                    Boundary::Native
                } else {
                    Boundary::Foreign
                };
                self.imports.insert(span, boundary);
                if source.is_some_and(|m| m.type_decls.iter().any(|t| t.name == name)) {
                    self.types.insert(local.to_owned(), TypeId(id));
                }
            };
            if let Some(local) = &import.default_import {
                bind("default", local, item.span);
            }
            for spec in &import.specifiers {
                bind(
                    &spec.name,
                    spec.alias.as_deref().unwrap_or(&spec.name),
                    spec.span,
                );
            }
        }
        for item in &program.items {
            match &item.kind {
                ItemKind::TypeDecl(t) => self.register_type(t, Module::Local, Some(item.span)),
                ItemKind::ForBlock(block) => self.register_methods(block, &Module::Local),
                ItemKind::Function(f) => {
                    self.binding(&f.name, Some(item.span));
                    self.functions.insert(f.name.clone(), item.span);
                }
                _ => {}
            }
        }
        let declarations: HashMap<_, _> = program
            .items
            .iter()
            .filter_map(|item| {
                if let ItemKind::TypeDecl(decl) = &item.kind {
                    Some((decl.name.clone(), decl.def.clone()))
                } else {
                    None
                }
            })
            .collect();
        for name in declarations.keys() {
            if let Some(factory) = crate::record_resolution::factory(
                name,
                |name| declarations.get(name).cloned(),
                &self.factory_names,
            ) {
                self.factory_names.insert(name.clone(), factory);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Argument, Boundary, Module};
    use crate::analyse::analyse_module;
    use crate::checker::Type;
    use crate::codegen::Codegen;

    #[test]
    fn aliased_calls_share_the_export_but_not_its_shadow() {
        let module = analyse_module(
            r#"
import { read as load } from "io"
const copy = load
const first = load(1)
const second = copy(2)
fn useLocal(load: (number) -> number): number { load(3) }
"#,
            Default::default(),
        );
        let hir = &module.program.resolution;
        let mut calls: Vec<_> = hir.calls.values().collect();
        calls.sort_by_key(|call| call.span.start);
        assert_eq!(calls.len(), 3, "{:?}", module.diagnostics);
        assert_eq!(calls[0].target, calls[1].target);
        let export = hir.declaration(calls[0].target.0);
        assert_eq!(export.name, "read");
        assert_eq!(export.module, Module::External("io".into()));
        assert_eq!(calls[0].boundary, Boundary::Foreign);
        assert_eq!(calls[1].boundary, Boundary::Foreign);
        assert_ne!(calls[1].target, calls[2].target);
        assert_eq!(calls[2].boundary, Boundary::Native);
        assert_eq!(hir.declaration(calls[2].target.0).span.unwrap().line, 6);
    }

    #[test]
    fn named_call_retains_source_slots_and_default_scope() {
        let module = analyse_module(
            r#"
fn choose(a: number, b: number = a, c: string = ""): number { a + b }
export const x = choose(c: "last", a: 2)
"#,
            Default::default(),
        );
        let call = module
            .program
            .resolution
            .calls
            .values()
            .next()
            .expect("call");
        assert_eq!(
            call.arguments,
            [Argument::Source(1), Argument::Default, Argument::Source(0)]
        );
        assert_eq!(call.result.as_ref(), &Type::Number);
        let output = Codegen::new().preview_lowering(&module.program);
        assert!(
            output.code.contains(r#"choose(2, undefined, "last")"#),
            "{:?}",
            module.diagnostics
        );
    }

    #[test]
    fn recovery_retains_other_bindings_without_publishing_a_partial_module() {
        let module = analyse_module(
            "export const n = 1\nexport const broken = missing(2)",
            Default::default(),
        );
        assert_eq!(module.name_types["n"], "1");
        assert!(!module.program.recovery.is_empty());
        let output = Codegen::new().preview_lowering(&module.program);
        assert!(output.code.is_empty());
        assert!(
            output
                .diagnostics
                .iter()
                .any(|d| d.code.as_deref() == Some("E059"))
        );
    }
}
