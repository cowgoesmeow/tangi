use std::collections::{HashMap, HashSet};

use crate::checker::Type;
use crate::parser::ast::{
    ExprId, ExprKind, ForBlock, ItemKind, TypeDef, TypeExprKind, TypedForBlock, TypedProgram,
    TypedTraitDecl, TypedTypeDecl, TypedTypeDef, TypedTypeExpr, file_scope_names,
};
use crate::pretty::{self, Document};
use crate::resolve::ResolvedImports;
use crate::stdlib::StdlibRegistry;
use crate::type_layout;

use super::super::{
    CodegenOutput, DEEP_EQUAL_FN, FnShape, collect_constructor_names, collect_value_used_names,
    for_block_base_type_name, for_block_fn_name, written_annotation_name,
};

// ── Runtime codegen constants ───────────────────────────────────

/// `todo` expression — throws "not implemented" at runtime.
pub(super) const THROW_NOT_IMPLEMENTED: &str =
    "(() => { throw new Error(\"not implemented\"); })()";

/// `unreachable` expression — throws "unreachable" at runtime.
pub(super) const THROW_UNREACHABLE: &str = "(() => { throw new Error(\"unreachable\"); })()";

/// Fallback for non-exhaustive match — throws at runtime.
pub(super) const THROW_NON_EXHAUSTIVE: &str =
    "(() => { throw new Error(\"non-exhaustive match\"); })()";

/// Mock placeholder for function types — throws when called.
pub(super) const THROW_MOCK_FUNCTION: &str = "(() => { throw new Error(\"mock function\"); })";

/// Maximum line width for pretty-printing. The current codegen produces
/// fixed-layout output: groups are built to never break, so the width
/// limit is only a ceiling for `fits()` — setting it to a very large
/// value effectively disables wrapping. Keep it within `isize::MAX`
/// so `limit as isize` in `pretty::render` stays positive.
const PRINT_WIDTH: usize = 1_000_000;

// Keep the existing runtime contract: only undefined is filtered.
pub(super) const FILTER_MAP_HELPER: &str = r#"function $tangiFilterMap<T, U>(array: readonly T[], mapper: (item: T) => U | undefined): U[] {
  const result: U[] = [];
  for (const item of array) {
    const mapped = mapper(item);
    if (mapped !== undefined) result.push(mapped);
  }
  return result;
}

"#;

/// A for-block function, as codegen's file-global name maps hold it.
#[derive(Clone)]
pub(crate) struct ForBlockFn {
    /// The emitted name, `Entry__double`.
    pub mangled: String,
    /// The signature the declaration writes, which the guard compares
    /// against the type the checker resolved at the use site.
    pub shape: FnShape,
}

impl ForBlockFn {
    /// The emitted name, after import aliasing.
    pub(super) fn emitted_name(&self, import_aliases: &HashMap<String, String>) -> String {
        import_aliases
            .get(&self.mangled)
            .cloned()
            .unwrap_or_else(|| self.mangled.clone())
    }
}

/// Read-only type metadata collected during the first pass.
/// Borrowed by the generator — no cloning needed for sub-expressions.
pub(crate) struct TypeContext {
    pub resolution: std::sync::Arc<crate::hir::Resolution>,
    pub lowering: crate::lowering::Lowering,
    pub stdlib: StdlibRegistry,
    /// Every union variant in the file: `variant_name` → (union name, field
    /// names). An empty field list marks a unit variant.
    pub variant_info: HashMap<String, (String, Vec<String>)>,
    pub type_defs: HashMap<String, TypedTypeDef>,
    pub type_attrs: HashMap<String, crate::parser::ast::TypeAttributes<std::sync::Arc<Type>>>,
    imported_type_names: HashMap<String, String>,
    pub local_opaque_types: HashSet<String>,
    pub decl_params: HashMap<String, Vec<String>>,
    pub record_default_helpers: HashMap<String, Vec<crate::parser::ast::TypedRecordField>>,
    pub local_names: HashSet<String>,
    pub local_value_declarations: HashSet<String>,
    pub local_type_declarations: HashSet<String>,
    /// True when the file's own imports bind the name `JSX`. Codegen
    /// writes `type_layout::JSX_TYPE_IMPORT` only when they do not.
    pub imports_jsx: bool,
    pub resolved_imports: HashMap<String, ResolvedImports>,
    pub test_mode: bool,
    pub value_used_names: HashSet<String>,
    pub imported_factories: HashSet<String>,
    pub for_block_fns: HashMap<(String, String), ForBlockFn>,
    pub public_methods: HashMap<String, Vec<(String, String)>>,
    pub for_block_type_names: HashSet<String>,
    pub constructor_used_names: HashSet<String>,
    pub trait_decls: HashMap<String, TypedTraitDecl>,
    pub type_trait_impls: HashMap<String, Vec<String>>,
    pub traits_needing_interface: HashSet<String>,
    /// All local `impl Trait for T { ... }` blocks grouped by the implementing
    /// type name. Used to emit a single `T__make` factory per type that
    /// wires up every trait method, rather than one factory per for-block
    /// (which would collide when a type has multiple trait impls).
    pub trait_impl_blocks: HashMap<String, Vec<TypedForBlock>>,
    pub class_impl_blocks: HashMap<String, Vec<TypedForBlock>>,
    /// Mangled names of every for-block method this file declares itself.
    /// An import must not bring in a name the file already declares, or
    /// TypeScript reports a duplicate identifier.
    pub local_for_block_fn_names: HashSet<String>,
}

impl TypeContext {
    /// Build the type context from a program and resolved imports.
    /// Runs the first pass: collects variant info, local names, trait data, etc.
    pub fn from_program(
        program: &TypedProgram,
        resolved_imports: &HashMap<String, ResolvedImports>,
        test_mode: bool,
    ) -> Self {
        let mut ctx = Self {
            resolution: program.resolution.clone(),
            lowering: crate::lowering::Lowering::new(program),
            stdlib: StdlibRegistry::new(),
            variant_info: HashMap::new(),
            type_defs: HashMap::new(),
            type_attrs: HashMap::new(),
            imported_type_names: HashMap::new(),
            local_opaque_types: HashSet::new(),
            decl_params: HashMap::new(),
            record_default_helpers: HashMap::new(),
            local_names: HashSet::new(),
            local_value_declarations: program
                .items
                .iter()
                .filter_map(|item| match &item.kind {
                    ItemKind::Function(decl) => Some(decl.name.clone()),
                    ItemKind::Const(decl) => match &decl.binding {
                        crate::parser::ast::ConstBinding::Name(name) => Some(name.clone()),
                        _ => None,
                    },
                    _ => None,
                })
                .collect(),
            local_type_declarations: program
                .items
                .iter()
                .filter_map(|item| match &item.kind {
                    ItemKind::TypeDecl(decl) => Some(decl.name.clone()),
                    _ => None,
                })
                .collect(),
            imports_jsx: source_imports_jsx(program),
            resolved_imports: resolved_imports.clone(),
            test_mode,
            value_used_names: collect_value_used_names(program),
            imported_factories: HashSet::new(),
            for_block_fns: HashMap::new(),
            public_methods: HashMap::new(),
            for_block_type_names: HashSet::new(),
            constructor_used_names: collect_constructor_names(program),
            trait_decls: HashMap::new(),
            type_trait_impls: HashMap::new(),
            traits_needing_interface: HashSet::new(),
            trait_impl_blocks: HashMap::new(),
            class_impl_blocks: HashMap::new(),
            local_for_block_fn_names: HashSet::new(),
        };
        crate::walk::walk_program(program, &mut |expr| {
            let (callee, input) = match &expr.kind {
                ExprKind::Call { callee, args, .. } => {
                    (callee.as_ref(), args.first().map(crate::lowering::value))
                }
                ExprKind::Pipe { left, right } => {
                    let callee = match &right.kind {
                        ExprKind::Call { callee, .. } => callee.as_ref(),
                        _ => right.as_ref(),
                    };
                    (callee, Some(left.as_ref()))
                }
                _ => return,
            };
            if ctx
                .resolution
                .dispatch
                .get(&callee.id)
                .is_some_and(|dispatch| {
                    dispatch.receiver == "Option" && dispatch.method == "unwrapOrDefault"
                })
                && let Some(input) = input
                && let Some(inner) = input.ty.option_inner()
            {
                match inner.deep_resolved() {
                    Type::Named(name) | Type::Applied { name, .. } => {
                        ctx.value_used_names.insert(name);
                    }
                    _ => {}
                }
            }
        });

        // Pre-register union variant info and type defs from imported types.
        for imports in resolved_imports.values() {
            for decl in &imports.type_decls {
                let typed = crate::checker::attach_type_decl_shallow(decl);
                ctx.register_union_variants(&typed);
                ctx.type_defs.insert(typed.name.clone(), typed.def.clone());
                ctx.type_attrs.insert(typed.name, typed.attrs);
            }
        }

        // A local definition wins over a stdlib pipe template, and the
        // checker reads the same set, so the two passes agree on which
        // function a bare name in a pipe calls.
        ctx.local_names = file_scope_names(&program.items);
        ctx.register_program_items(program, resolved_imports);

        ctx.register_record_default_helpers(program);
        // Exported thunks can inherit a factory reference through a spread.
        for item in &program.items {
            if let ItemKind::Import(decl) = &item.kind
                && let Some(resolved) = resolved_imports.get(&decl.source)
            {
                for spec in &decl.specifiers {
                    if crate::resolve::runtime::uses_enum_factory(
                        spec,
                        resolved,
                        &ctx.value_used_names,
                    ) {
                        ctx.imported_factories
                            .insert(spec.alias.as_ref().unwrap_or(&spec.name).clone());
                    }
                }
            }
        }
        ctx
    }

    fn register_program_items(
        &mut self,
        program: &TypedProgram,
        resolved_imports: &HashMap<String, ResolvedImports>,
    ) {
        // First pass: collect union variant info, traits, etc.
        for item in &program.items {
            match &item.kind {
                ItemKind::TypeDecl(decl) => {
                    self.register_union_variants(decl);
                    self.type_defs.insert(decl.name.clone(), decl.def.clone());
                    self.type_attrs
                        .insert(decl.name.clone(), decl.attrs.clone());
                    if decl.opaque && decl.exported {
                        self.local_opaque_types.insert(decl.name.clone());
                    }
                }
                ItemKind::Function(decl) => {
                    for tp in &decl.type_params {
                        for bound in &tp.bounds {
                            self.traits_needing_interface.insert(bound.clone());
                        }
                    }
                }
                ItemKind::Import(decl) => {
                    if let Some(resolved) = resolved_imports.get(&decl.source) {
                        for spec in &decl.specifiers {
                            if let Some(declaration) =
                                resolved.record_bindings.get(&spec.name).or_else(|| {
                                    resolved.type_decls.iter().rev().find(|declaration| {
                                        declaration.exported && declaration.name == spec.name
                                    })
                                })
                            {
                                let mut declaration = declaration.clone();
                                declaration.def = crate::desugar::imported_defaults(
                                    &declaration,
                                    spec.alias.as_ref().unwrap_or(&spec.name),
                                    resolved,
                                );
                                let typed = crate::checker::attach_type_decl_shallow(&declaration);
                                let binding = spec.alias.as_ref().unwrap_or(&spec.name);
                                self.register_decl_params(binding, &typed);
                                self.type_defs.insert(binding.clone(), typed.def);
                                self.type_attrs.insert(binding.clone(), typed.attrs);
                                let identity = resolved.receiver_identity(&spec.name);
                                if identity != binding {
                                    self.imported_type_names
                                        .insert(identity.to_owned(), binding.clone());
                                }
                            }
                        }
                        self.register_imported_traits(resolved);
                    }
                }
                ItemKind::ForBlock(block) => {
                    self.register_for_block_fns(block);
                    if block.trait_name.is_none()
                        && let Some(owner) = for_block_base_type_name(&block.type_name)
                    {
                        self.class_impl_blocks
                            .entry(owner.to_owned())
                            .or_default()
                            .push(block.clone());
                    }
                    for func in &block.functions {
                        self.local_for_block_fn_names
                            .insert(for_block_fn_name(&block.type_name, &func.name));
                        if ((func.exported && !func.internal)
                            || block.trait_name.as_deref() == Some("Eq"))
                            && block.trait_name.as_deref().is_none_or(|name| name == "Eq")
                            && let Some(owner) = for_block_base_type_name(&block.type_name)
                        {
                            self.public_methods
                                .entry(owner.to_owned())
                                .or_default()
                                .push((
                                    func.name.clone(),
                                    for_block_fn_name(&block.type_name, &func.name),
                                ));
                        }
                    }
                    if let Some(trait_name) = &block.trait_name
                        && trait_name != "Eq"
                        && let Some(name) = for_block_base_type_name(&block.type_name)
                    {
                        self.type_trait_impls
                            .entry(name.to_string())
                            .or_default()
                            .push(trait_name.clone());
                        self.trait_impl_blocks
                            .entry(name.to_string())
                            .or_default()
                            .push(block.clone());
                    }
                }
                ItemKind::TraitDecl(decl) => {
                    self.trait_decls.insert(decl.name.clone(), decl.clone());
                }
                _ => {}
            }
        }
    }

    fn register_record_default_helpers(&mut self, program: &TypedProgram) {
        for item in &program.items {
            let ItemKind::TypeDecl(decl) = &item.kind else {
                continue;
            };
            if let Some(fields) =
                crate::record_resolution::fields_for_emission(&decl.name, |name| {
                    let def = self.type_defs.get(name)?;
                    let params = self.decl_params.get(name).cloned().unwrap_or_default();
                    Some((params, def.clone()))
                })
            {
                let defaults: Vec<_> = fields
                    .into_iter()
                    .filter(|field| {
                        field.default.as_ref().is_some_and(|value| {
                            !matches!(value.kind, crate::parser::ast::ExprKind::Unchanged)
                        })
                    })
                    .collect();
                for field in &defaults {
                    if let Some(value) = &field.default {
                        super::super::collect_value_names_from_expr(
                            value,
                            &mut self.value_used_names,
                        );
                        super::super::collect_constructors_from_expr(
                            value,
                            &mut self.constructor_used_names,
                        );
                    }
                }
                if decl.exported && !decl.opaque && !defaults.is_empty() {
                    self.record_default_helpers
                        .insert(decl.name.clone(), defaults);
                }
            }
        }
    }

    fn register_imported_traits(&mut self, resolved: &ResolvedImports) {
        for block in &resolved.for_blocks {
            self.register_for_block_fns(block);
            if let Some(written) = for_block_base_type_name(&block.type_name) {
                let identity = resolved.receiver_identity(written);
                if identity != written {
                    for function in &block.functions {
                        if let Some(entry) = self
                            .for_block_fns
                            .get(&(written.to_owned(), function.name.clone()))
                            .cloned()
                        {
                            self.for_block_fns
                                .insert((identity.to_owned(), function.name.clone()), entry);
                        }
                    }
                }
            }
            if let Some(trait_name) = &block.trait_name
                && trait_name != "Eq"
                && let Some(name) = for_block_base_type_name(&block.type_name)
            {
                self.type_trait_impls
                    .entry(name.to_string())
                    .or_default()
                    .push(trait_name.clone());
            }
        }
        for decl in &resolved.trait_decls {
            let typed = crate::checker::attach_trait_decl_shallow(decl);
            self.trait_decls.entry(typed.name.clone()).or_insert(typed);
        }
    }

    pub(super) fn type_binding<'a>(&'a self, name: &'a str) -> &'a str {
        self.imported_type_names.get(name).map_or_else(
            || crate::record_resolution::display_name(name),
            String::as_str,
        )
    }

    fn register_decl_params(&mut self, name: &str, decl: &TypedTypeDecl) {
        if !decl.type_params.is_empty() {
            self.decl_params
                .insert(name.to_owned(), decl.type_params.clone());
        } else {
            self.decl_params.remove(name);
        }
    }

    fn register_union_variants(&mut self, decl: &TypedTypeDecl) {
        self.register_decl_params(&decl.name, decl);
        for operation in ["eq", "diff", "patch", "patchWithChanges"] {
            if (operation == "eq" && !decl.attrs.eq)
                || (operation != "eq" && decl.attrs.patch.is_none())
            {
                continue;
            }
            self.for_block_fns.insert(
                (decl.name.clone(), operation.to_owned()),
                ForBlockFn {
                    mangled: format!("{}.{}", decl.name, operation),
                    shape: FnShape {
                        params: vec![
                            Some(decl.name.clone()),
                            if matches!(operation, "patch" | "patchWithChanges") {
                                None
                            } else {
                                Some(decl.name.clone())
                            },
                        ],
                        ret: match operation {
                            "eq" => Some("boolean".to_owned()),
                            "patch" => Some(decl.name.clone()),
                            _ => None,
                        },
                    },
                },
            );
        }
        if let TypeDef::Union(variants) = &decl.def {
            for variant in variants {
                let field_names: Vec<String> = variant
                    .fields
                    .iter()
                    .enumerate()
                    .map(|(i, f)| {
                        f.name.clone().unwrap_or_else(|| {
                            type_layout::positional_field_name(i, variant.fields.len())
                        })
                    })
                    .collect();
                self.variant_info.insert(
                    format!("{}.{}", decl.name, variant.name),
                    (decl.name.clone(), field_names.clone()),
                );
                self.variant_info
                    .insert(variant.name.clone(), (decl.name.clone(), field_names));
            }
        }
    }

    pub(super) fn register_for_block_fns<T>(&mut self, block: &ForBlock<T>) {
        let Some(type_name) = for_block_base_type_name(&block.type_name).map(str::to_string) else {
            return;
        };
        self.for_block_type_names.insert(type_name.clone());
        for func in &block.functions {
            let shape = FnShape {
                params: func
                    .params
                    .iter()
                    .map(|p| {
                        if p.name == "self" {
                            return Some(type_name.clone());
                        }

                        p.type_ann.as_ref().and_then(written_annotation_name)
                    })
                    .collect(),
                ret: func.return_type.as_ref().and_then(written_annotation_name),
            };
            let entry = ForBlockFn {
                mangled: for_block_fn_name(&block.type_name, &func.name),
                shape,
            };
            self.for_block_fns
                .insert((type_name.clone(), func.name.clone()), entry);
        }
    }

    /// Returns true if the name is used as a for-block type prefix but NOT
    /// as a runtime value (constructor, call, etc).
    pub(super) fn is_for_block_type_only(&self, name: &str) -> bool {
        self.for_block_type_names.contains(name) && !self.constructor_used_names.contains(name)
    }

    /// Find a field's omission contract through local record composition.
    /// Imported declarations may already be flattened; aliases and local
    /// spreads still need following. A visited set bounds malformed cycles.
    pub(super) fn field_has_default(&self, name: &str, field: &str) -> bool {
        crate::record_resolution::fields_for_emission(name, |name| {
            self.type_defs
                .get(name)
                .map(|def| (Vec::new(), def.clone()))
        })
        .is_some_and(|fields| {
            fields
                .iter()
                .any(|declared| declared.name == field && declared.default.is_some())
        })
    }

    pub(super) fn pattern_field_type(&self, owner: &Type, field: &TypedTypeExpr) -> Type {
        let specialize = |owner: &Type, field: &TypedTypeExpr| {
            let ty = crate::parse_validation::expression_type(field);
            if let Type::Applied { name, args } = owner
                && let Some(params) = self.decl_params.get(name)
            {
                crate::checker::substitute_params(&ty, params, args)
            } else {
                ty
            }
        };
        let mut ty = specialize(owner, field);
        // Resolve one alias at a time: each link can reorder its type arguments.
        let mut seen = HashSet::new();
        while let Type::Named(name) | Type::Applied { name, .. } = &ty {
            let Some((key, TypeDef::Alias(target))) = self.type_defs.get_key_value(name) else {
                break;
            };
            if !seen.insert(key) {
                return Type::Unknown;
            }
            ty = specialize(&ty, target);
        }
        ty
    }

    /// The annotation a type name stands for, when the name is an alias.
    ///
    /// `type Id = string` gives back `string`, and `opaque type Pw =
    /// string` gives back `string` too, because both lower to
    /// `TypeDef::Alias`. A record, a tagged union or a string-literal union
    /// declares its own shape, so the answer is `None`. A chain of aliases
    /// walks to its end, and a cycle answers `None` instead of hanging.
    ///
    /// `parse<T>` and `mock<T>` both read this one function, so the two
    /// built-ins cannot part on what a name means. Before #1521 `mock`
    /// followed the chain through `type_defs` and `parse` read the written
    /// name only, so `parse<Id>` validated an alias of `string` as an
    /// object and rejected every valid string at run time.
    pub(super) fn alias_target(&self, name: &str) -> Option<&TypedTypeExpr> {
        let mut seen: HashSet<&str> = HashSet::new();
        let mut current = name;
        let mut target: Option<&TypedTypeExpr> = None;

        loop {
            if !seen.insert(current) {
                return None;
            }
            let Some(TypeDef::Alias(type_expr)) = self.type_defs.get(current) else {
                return target;
            };
            target = Some(type_expr);
            match &type_expr.kind {
                TypeExprKind::Named {
                    name: next,
                    type_args,
                    ..
                } if type_args.is_empty() => current = next,
                _ => return target,
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CaptureContext {
    Expression,
    ControlFlow,
    ConstArgument,
}

pub(super) type CollectReadRestore = (crate::lexer::span::Span, Option<Vec<(String, String)>>);

pub(super) struct CollectScope {
    pub reader: String,
    pub skip: String,
    pub used: bool,
    pub restored: Vec<CollectReadRestore>,
}

/// Mutable emission state for the TypeScript generator.
pub(crate) struct TypeScriptGenerator<'a> {
    pub(super) ctx: &'a TypeContext,
    pub(super) import_aliases: HashMap<String, String>,
    pub(super) current_type_param_bounds: HashMap<String, Vec<String>>,
    pub(super) lexical_class: Option<String>,
    pub(super) needs_deep_equal: bool,
    /// One module-local helper, named against bindings in every nested scope.
    pub(super) filter_map_helper: Option<String>,
    pub(super) property_helper: Option<String>,
    pub(super) generated_property_helper: Option<String>,
    pub(super) model_helper: Option<String>,
    pub(super) record_helper: Option<String>,
    error_constructor: Option<String>,
    pub(super) validation_helpers: std::collections::BTreeMap<String, String>,
    pub(super) has_jsx: bool,
    /// Set when a type annotation emitted the name `JSX.Element`. It
    /// decides whether the file gets `type_layout::JSX_TYPE_IMPORT`.
    pub(super) wrote_jsx_element: bool,
    /// Types whose `{T}__make` factory has already been emitted, so
    /// subsequent trait-impl for-blocks for the same type don't re-emit it.
    pub(super) emitted_factories: HashSet<String>,
    /// Diagnostics raised while emitting. See `CodegenOutput::diagnostics`.
    pub(super) diagnostics: Vec<crate::diagnostic::Diagnostic>,
    /// Expressions that already reported E059. Codegen emits some nodes
    /// more than once, and one expression is one problem.
    pub(super) reported_unemittable: HashSet<ExprId>,
    /// Projection inputs awaiting expression-local use. Each emitted function
    /// owns its declarations, so concurrent calls cannot overwrite one another.
    pub(super) projection_bindings: Vec<String>,
    pub(super) projection_aliases: HashMap<String, String>,
    pub(super) runtime_match_subjects: HashSet<String>,
    pub(super) next_projection_binding: usize,
    pub(super) reserved_capture_names: HashSet<String>,
    pub(super) opaque_projection_bindings: HashSet<String>,
    /// Control-flow captures need to retain their checked contextual shape.
    pub(super) capture_context: CaptureContext,
    /// Checked reads of collect-local bindings, keyed by lexical definition.
    pub(super) collect_reads: HashMap<crate::lexer::span::Span, Vec<(String, String)>>,
    /// Lexical collection scopes own metadata introduced by nested declarations.
    pub(super) collect_scopes: Vec<CollectScope>,
}

impl<'a> TypeScriptGenerator<'a> {
    pub fn new(ctx: &'a TypeContext) -> Self {
        Self {
            ctx,
            import_aliases: HashMap::new(),
            current_type_param_bounds: HashMap::new(),
            lexical_class: None,
            needs_deep_equal: false,
            filter_map_helper: None,
            property_helper: None,
            generated_property_helper: None,
            model_helper: None,
            record_helper: None,
            error_constructor: None,
            validation_helpers: std::collections::BTreeMap::new(),
            has_jsx: false,
            wrote_jsx_element: false,
            emitted_factories: HashSet::new(),
            diagnostics: Vec::new(),
            reported_unemittable: HashSet::new(),
            projection_bindings: Vec::new(),
            projection_aliases: HashMap::new(),
            runtime_match_subjects: HashSet::new(),
            next_projection_binding: 0,
            reserved_capture_names: HashSet::new(),
            opaque_projection_bindings: HashSet::new(),
            capture_context: CaptureContext::Expression,
            collect_reads: HashMap::new(),
            collect_scopes: Vec::new(),
        }
    }

    /// Generate TypeScript from a typed Tangi program.
    pub fn generate(
        &mut self,
        program: &TypedProgram,
        origin: Option<(&str, &str)>,
    ) -> CodegenOutput {
        // Recovery is useful to editors, but no part of an invalid module
        // (including its public declarations) is a production artifact.
        if !program.recovery.is_empty() {
            for &(id, span) in &program.recovery {
                self.report_unemittable(id, span);
            }
            return CodegenOutput {
                code: String::new(),
                has_jsx: false,
                diagnostics: std::mem::take(&mut self.diagnostics),
            };
        }
        self.reserved_capture_names = self.ctx.lowering.returns.reserved_names.clone();
        // Emit TypeScript interfaces for all traits used as generic bounds
        let interface_doc = self.emit_trait_interfaces();
        let has_interfaces = !matches!(&interface_doc, Document::Vec(v) if v.is_empty());

        // Emit first: imports and helpers depend on what the bodies used.
        let items: Vec<_> = program
            .items
            .iter()
            .map(|item| self.emit_item(item))
            .collect();
        let mut prefix = Vec::new();
        if (self.record_helper.is_some()
            || !self.validation_helpers.is_empty()
            || self.error_constructor.is_some()
            || self.filter_map_helper.is_some()
            || self.property_helper.is_some()
            || self.generated_property_helper.is_some()
            || self.model_helper.is_some()
            || !self.projection_bindings.is_empty())
            && !program.items.iter().any(|item| match &item.kind {
                ItemKind::Import(_) | ItemKind::ReExport(_) | ItemKind::DefaultExport(_) => true,
                ItemKind::Const(decl) => decl.exported,
                ItemKind::Function(decl) => decl.exported,
                ItemKind::TypeDecl(decl) => decl.exported,
                ItemKind::ForBlock(block) => block.functions.iter().any(|decl| decl.exported),
                ItemKind::TraitDecl(_)
                | ItemKind::TestBlock(_)
                | ItemKind::Expr(_)
                | ItemKind::Assign { .. } => false,
            })
        {
            // Hoisted helpers and captures must not enter TS's shared script scope.
            prefix.push(pretty::str("export {};\n\n"));
        }
        self.append_runtime_helpers(&mut prefix);
        if has_interfaces {
            prefix.push(interface_doc);
            prefix.push(pretty::str("\n"));
        }
        let prefix = pretty::concat(prefix);
        if let Some((name, source)) = origin {
            let fragments = std::iter::once((program.span, prefix))
                .chain(program.items.iter().map(|item| item.span).zip(items));
            return crate::backend::emit(
                fragments,
                name,
                source,
                self.has_jsx,
                self.needs_jsx_import(),
                std::mem::take(&mut self.diagnostics),
            );
        }
        // In-memory lowering snapshots also cover incomplete editor programs.
        let mut code = Self::doc_to_string(&self.with_jsx_import(prefix));
        for (index, doc) in items.into_iter().enumerate() {
            if index != 0 {
                code.push('\n');
            }
            doc.pretty_print_to(PRINT_WIDTH, &mut code)
                .expect("String cannot fail writes");
            code.push('\n');
        }

        CodegenOutput {
            code,
            has_jsx: self.has_jsx,
            diagnostics: std::mem::take(&mut self.diagnostics),
        }
    }

    fn append_runtime_helpers(&mut self, prefix: &mut Vec<Document>) {
        if let Some(declarations) = self.take_projection_declarations() {
            prefix.push(declarations);
            prefix.push(pretty::str("\n\n"));
        }
        if let Some(name) = &self.record_helper {
            prefix.push(pretty::str(super::abi::record_helper(
                name,
                self.ctx.local_names.contains("globalThis"),
            )));
        }
        if let Some(name) = &self.error_constructor {
            let constructor = if !self.ctx.local_names.contains("globalThis") {
                "globalThis.Error"
            } else if !self.ctx.local_names.contains("Error") {
                "Error"
            } else {
                "TypeError"
            };
            prefix.push(pretty::str(format!("const {name} = {constructor};\n\n")));
        }
        for (checks, name) in std::mem::take(&mut self.validation_helpers) {
            let active = if checks.contains("__active.") {
                "const __active = new WeakSet<object>(); "
            } else {
                ""
            };
            prefix.push(pretty::str(format!(
                "function {name}<T>(__v: unknown) {{ {active}{checks}return {{ ok: true as const, value: __v as T }}; }}\n\n"
            )));
        }
        if self.needs_deep_equal {
            prefix.push(deep_equal_doc());
        }
        for (binding, helper) in [
            (
                &self.generated_property_helper,
                include_str!("property_runtime.ts"),
            ),
            (
                &self.property_helper,
                include_str!("../../stdlib/property.ts.inc"),
            ),
            (
                &self.model_helper,
                include_str!("../../stdlib/model.ts.inc"),
            ),
        ] {
            let Some(name) = binding else { continue };
            let helper = if self.ctx.local_names.contains("globalThis") {
                let error = if self.ctx.local_names.contains("Error") {
                    "TypeError"
                } else {
                    "Error"
                };
                let range = if self.ctx.local_names.contains("RangeError") {
                    error
                } else {
                    "RangeError"
                };
                std::borrow::Cow::Owned(
                    helper
                        .replace("globalThis.Error", error)
                        .replace("globalThis.RangeError", range),
                )
            } else {
                std::borrow::Cow::Borrowed(helper)
            };
            prefix.push(pretty::str(format!("const {name} = {helper};\n\n")));
        }
        if let Some(name) = &self.filter_map_helper {
            prefix.push(pretty::str(
                FILTER_MAP_HELPER.replace("$tangiFilterMap", name),
            ));
        }
    }

    pub(super) fn host_error(&mut self) -> &str {
        if self.reserved_capture_names.contains("globalThis") {
            if self.error_constructor.is_none() {
                self.error_constructor = Some(self.fresh_capture_name());
            }
            self.error_constructor
                .as_deref()
                .expect("allocated constructor alias")
        } else {
            "globalThis.Error"
        }
    }

    pub(super) fn match_failure(&mut self, message: &str) -> Document {
        let constructor = self.host_error();
        pretty::str(format!("throw new {constructor}(\"{message}\");"))
    }

    pub(super) fn fresh_capture_name(&mut self) -> String {
        loop {
            let name = format!("$projection{}", self.next_projection_binding);
            self.next_projection_binding += 1;
            if !self.reserved_capture_names.contains(&name) {
                return name;
            }
        }
    }

    pub(super) fn in_projection_scope(
        &mut self,
        emit: impl FnOnce(&mut Self) -> Document,
    ) -> (Option<Document>, Document) {
        let outer = std::mem::take(&mut self.projection_bindings);
        let body = emit(self);
        let declarations = self.take_projection_declarations();
        self.projection_bindings = outer;
        (declarations, body)
    }

    pub(super) fn take_projection_declarations(&mut self) -> Option<Document> {
        if self.projection_bindings.is_empty() {
            return None;
        }
        let mut declaration = String::from("let ");
        for (index, name) in std::mem::take(&mut self.projection_bindings)
            .into_iter()
            .enumerate()
        {
            if index != 0 {
                declaration.push_str(", ");
            }
            declaration.push_str(&name);
        }
        declaration.push(';');
        Some(pretty::str(declaration))
    }

    /// Parameter defaults have their own evaluation scope and cannot await.
    /// Keep their projection bindings local even when a default reenters itself.
    pub(super) fn emit_parameter_default(
        &mut self,
        expr: &crate::parser::ast::TypedExpr,
    ) -> Document {
        let (declarations, body) = self.in_projection_scope(|this| this.emit_expr(expr));
        let Some(declarations) = declarations else {
            return body;
        };
        pretty::concat([
            pretty::str("(() => { "),
            declarations,
            pretty::str(" return "),
            body,
            pretty::str("; })()"),
        ])
    }

    /// Report an expression codegen cannot emit. The checker already
    /// rejected it, so this diagnostic is the compiler's guarantee that
    /// no broken file leaves without a message (#1493).
    pub(super) fn report_unemittable(&mut self, id: ExprId, span: crate::lexer::span::Span) {
        // One message per expression. Codegen emits some nodes more than
        // once (a match scrutinee reappears in every arm), and the same
        // expression twice would read as two problems.
        //
        // `ExprId` is the identity of an expression in a file, so it is
        // the key. A span is not: two expressions can cover one range,
        // and collapsing those would drop a real problem. Only the
        // checker marks an expression invalid, and it keys
        // `invalid_exprs` by the same real id, so no `ExprId::SYNTHETIC`
        // node ever reaches here.
        if !self.reported_unemittable.insert(id) {
            return;
        }

        self.diagnostics.push(
            crate::diagnostic::Diagnostic::error(
                "cannot emit TypeScript for an expression that failed to type-check",
                span,
            )
            .with_label("codegen has no code for this expression")
            .with_help("fix the error reported for this expression; the emitted file is not usable until then")
            .with_error_code(crate::checker::error_codes::ErrorCode::UnemittableExpression),
        );
    }

    /// True when the file names `JSX.Element` and imports no `JSX` of
    /// its own.
    ///
    /// A Tangi file may import the namespace itself, as
    /// `import { JSX } from "react"`, and that import already
    /// emits a `JSX` binding in type position. A second import of the
    /// same name would be a duplicate identifier, so the written one
    /// wins.
    ///
    /// Only an import can bind that name in type position, so only an
    /// import suppresses this one. See `TypeContext::imports_jsx`.
    fn needs_jsx_import(&self) -> bool {
        self.wrote_jsx_element && !self.ctx.imports_jsx
    }

    /// Put `JSX_TYPE_IMPORT` above `doc` when the file needs it.
    fn with_jsx_import(&self, doc: Document) -> Document {
        if !self.needs_jsx_import() {
            return doc;
        }

        // Every other top-level item ends with a blank line, so the
        // import takes one too. `generate` writes that separator as a
        // second newline.
        pretty::concat([
            pretty::str(format!("{}\n\n", type_layout::JSX_TYPE_IMPORT)),
            doc,
        ])
    }

    /// Render a Document to a String (for embedding in format strings, templates, etc.).
    pub(super) fn doc_to_string(doc: &Document) -> String {
        let mut out = String::new();
        doc.pretty_print_to(PRINT_WIDTH, &mut out)
            .expect("String as fmt::Write never fails");
        out
    }
}

/// True when the source itself imports the name `JSX`.
///
/// A written `import { JSX } from "react"` emits a `JSX`
/// binding the emitted file can name in type position.
///
/// This asks the import list and not `TypeContext::local_names`. That set
/// is the value scope: it also holds functions, consts and for-block
/// methods. A value named `JSX` binds no namespace, so it must not
/// suppress the import. It did, and the emitted file then named
/// `JSX.Element` with nothing to resolve it, which is the TS2503 that
/// #1498 removes.
///
/// A local `type JSX` does not suppress the import either. TypeScript
/// holds an imported namespace and a local type alias in separate
/// declaration spaces, so the two stand together with no diagnostic, and
/// only the import makes `JSX.Element` resolve at all.
fn source_imports_jsx(program: &TypedProgram) -> bool {
    program.items.iter().any(|item| match &item.kind {
        ItemKind::Import(decl) => decl
            .specifiers
            .iter()
            .any(|spec| spec.alias.as_ref().unwrap_or(&spec.name) == type_layout::JSX_NAMESPACE),
        _ => false,
    })
}

/// Structural equality for explicit collection operations.
fn deep_equal_doc() -> Document {
    pretty::str(format!(
        r#"function {DEEP_EQUAL_FN}(a: unknown, b: unknown): boolean {{
  if (a === null || b === null) return a === b;
  if (typeof a !== "object" || typeof b !== "object") return a === b;
  if (Array.isArray(a) || Array.isArray(b)) {{
    if (!Array.isArray(a) || !Array.isArray(b) || a.length !== b.length) return false;
  }}
  if (a instanceof globalThis.Map || b instanceof globalThis.Map) {{
    if (!(a instanceof globalThis.Map && b instanceof globalThis.Map) || a.size !== b.size) return false;
    for (const [key, value] of a) {{
      if (!b.has(key) || !{DEEP_EQUAL_FN}(value, b.get(key))) return false;
    }}
    return true;
  }}
  if (a instanceof globalThis.Set || b instanceof globalThis.Set) {{
    if (!(a instanceof globalThis.Set && b instanceof globalThis.Set) || a.size !== b.size) return false;
    for (const value of a) if (!b.has(value)) return false;
    return true;
  }}
  const keys = Object.keys(a);
  if (keys.length !== Object.keys(b).length) return false;
  return keys.every(k => {{
    if (!Object.prototype.hasOwnProperty.call(b, k)) return false;
    const left = (a as Record<string, unknown>)[k];
    const right = (b as Record<string, unknown>)[k];
    if (typeof left === "function" && typeof right === "function") {{
      const marker = globalThis.Symbol.for("tangi.traitMethod");
      const x = globalThis.Reflect.get(left, marker);
      const y = globalThis.Reflect.get(right, marker);
      if (x?.[0] === a && y?.[0] === b && x[1] === k && y[1] === k && x[2] === y[2]) return true;
    }}
    return {DEEP_EQUAL_FN}(left, right);
  }});
}}

"#
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_defaults_follow_aliases_and_terminate_on_cycles() {
        let program = crate::parser::Parser::new(
            "struct Base { required: Settable<string>, optional: Settable<string> = Unchanged }\n\
             type Alias = Base\n\
             type CycleA = CycleB\n\
             type CycleB = CycleA\n\
             struct Loop { ...Loop, required: Settable<string>, optional: Settable<string> = Unchanged }\n",
        )
        .parse_program()
        .expect("parse metadata fixture");
        let typed = crate::checker::lower_to_typed(
            program,
            &Default::default(),
            &Default::default(),
            &Default::default(),
            &Default::default(),
        );
        let ctx = TypeContext::from_program(&typed, &Default::default(), false);
        assert!(ctx.field_has_default("Alias", "optional"));
        assert!(!ctx.field_has_default("Alias", "required"));
        assert!(!ctx.field_has_default("CycleA", "optional"));
        assert!(ctx.field_has_default("Loop", "optional"));
        assert!(!ctx.field_has_default("Loop", "required"));
        assert!(!ctx.field_has_default("Loop", "missing"));
    }
}
