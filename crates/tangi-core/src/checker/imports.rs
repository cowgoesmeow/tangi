use std::sync::Arc;

use super::{
    Checker, ErrorCode, ForBlock, ImportDecl, ResolvedImports, Span, TraitDecl, Type, TypeExprKind,
    interop,
};

impl Checker {
    #[allow(clippy::too_many_lines, clippy::cognitive_complexity)]
    pub(crate) fn check_import(&mut self, decl: &ImportDecl, item_span: Span) {
        // The package that would type this import is not installed.
        // Which diagnostic that deserves depends on whether the module
        // itself is there.
        //
        // A Node builtin is always there. `node:crypto` resolves at run
        // time with nothing installed, so "cannot find module" is false
        // about it: only its declarations are missing, which is W004.
        // A Bun or Deno project, or any Node project that never adds
        // `@types/node`, still builds (#1465).
        //
        // Anything else is absent, and that is E013. The editor already
        // reported it while `tangi check` warned and exited 0, so the
        // same source gave two answers. Every name from the import then
        // binds to `Type::Error`, which keeps this one diagnostic from
        // turning into a W004 warning at each call site and an
        // "undefined name" error at each other use.
        let install_hint = self
            .missing_npm_packages
            .get(&decl.source)
            .map(|package| interop::packages::install_hint(package));
        let module_is_a_builtin = interop::packages::is_node_builtin(&decl.source);
        let package_missing = install_hint.is_some() && !module_is_a_builtin;
        if let Some(hint) = install_hint {
            if module_is_a_builtin {
                self.emit_warning_with_help(
                    format!("module `\"{}\"` has no type declarations", decl.source),
                    item_span,
                    ErrorCode::UncheckedForeignArguments,
                    "types could not be resolved",
                    hint,
                );
            } else {
                self.emit_error_with_help(
                    format!("cannot find module `\"{}\"`", decl.source),
                    item_span,
                    ErrorCode::PackageNotFound,
                    "package not found",
                    hint,
                );
            }
        }

        // Look up resolved symbols for this import source
        let imports = Arc::clone(&self.resolved_imports);
        let resolved = imports.get(&decl.source);
        use crate::interop::ForeignTypeEngine;
        let has_exports = self.dts_imports.contains_key(&decl.source);

        // Handle default import: `import X from "module"`
        if let Some(ref default_name) = decl.default_import {
            let ty = if package_missing || (self.foreign_query_failed && resolved.is_none()) {
                Type::Error
            } else if has_exports {
                if let Some(raw_type) = self.dts_imports.resolve_export(&decl.source, "default") {
                    self.expr_types
                        .resolution_mut()
                        .foreign_imports
                        .insert(item_span, raw_type.clone());
                    if let interop::TsType::Function { params, .. } = raw_type
                        && params
                            .last()
                            .is_some_and(|p| matches!(p.ty, interop::TsType::Rest(_)))
                    {
                        self.expr_types.resolution_mut().variadic.insert(item_span);
                    }
                    interop::wrap_boundary_type(raw_type)
                } else {
                    Type::foreign(default_name.clone())
                }
            } else {
                Type::foreign(default_name.clone())
            };
            self.env.define_with_span(default_name, ty, item_span);
            self.references.register_definition(default_name, item_span);
            self.unused.defined_sources.insert(
                default_name.clone(),
                format!("import from \"{}\"", decl.source),
            );
            self.unused.imported_names.push((
                default_name.clone(),
                Span {
                    start: 0,
                    end: 0,
                    line: 0,
                    column: 0,
                },
            ));
        }

        for spec in &decl.specifiers {
            let effective_name = spec.alias.as_deref().unwrap_or(&spec.name);
            if let Some(params) = self.dts_generic_params.get(&spec.name).cloned() {
                self.dts_generic_params
                    .insert(effective_name.to_string(), params);
            }
            // Trait imports: plain `import { Display }` now activates
            // every `impl Display for T { ... }` in the import's transitive
            // closure. No separate `import { for Display }` needed.
            if let Some(resolved) = resolved
                && let Some(trait_decl) = resolved.trait_decls.iter().find(|t| t.name == spec.name)
            {
                self.activate_trait_impls(trait_decl, resolved, &decl.source);
                continue;
            }

            // Try to find the actual type from resolved imports
            let ty = if package_missing || (self.foreign_query_failed && resolved.is_none()) {
                Type::Error
            } else if let Some(resolved) = resolved {
                if let Some(ty) = self.lookup_resolved_symbol(&decl.source, &spec.name, resolved) {
                    if let Some(params) = self.imported_fn_type_params.get(&spec.name).cloned() {
                        self.imported_fn_type_params
                            .insert(effective_name.to_string(), params);
                    }
                    if let Some(defaults) = self.fn_generic_defaults.get(&spec.name).cloned() {
                        self.fn_generic_defaults
                            .insert(effective_name.to_string(), defaults);
                    }
                    if let Some(params) = self.fn_inference_params.get(&spec.name).cloned() {
                        self.fn_inference_params
                            .insert(effective_name.to_string(), params);
                    }
                    ty
                } else {
                    self.emit_error(
                        format!(
                            "module \"{}\" has no export named `{}`",
                            decl.source, spec.name
                        ),
                        spec.span,
                        ErrorCode::ExportNotFound,
                        "not found in module",
                    );
                    Type::Error
                }
            } else if has_exports {
                if let Some(raw_type) = self.dts_imports.resolve_export(&decl.source, &spec.name) {
                    self.expr_types
                        .resolution_mut()
                        .foreign_imports
                        .insert(spec.span, raw_type.clone());
                    if let interop::TsType::Function { params, .. } = raw_type {
                        if params
                            .last()
                            .is_some_and(|p| matches!(p.ty, interop::TsType::Rest(_)))
                        {
                            self.expr_types.resolution_mut().variadic.insert(spec.span);
                        }
                        let required = params.iter().filter(|p| !p.optional).count();
                        if required < params.len() {
                            self.fn_required_params
                                .insert(effective_name.to_string(), required);
                        }
                    }
                    let raw_ty = interop::wrap_boundary_type(raw_type);
                    // Hydrate single-letter type params (`T`, `S`, …) into Generic
                    // vars so the imported signature participates in real HM
                    // unification at call sites instead of string-matching by letter.
                    let ty = super::hydrator::hydrate_single_letter_generics(
                        &raw_ty,
                        &mut self.next_var,
                    );
                    // npm imports that resolve to Unknown (unrecognized primitive,
                    // type-only exports, overloaded signatures tsrs can't map)
                    // should fall back to Foreign. They're at an explicit npm
                    // boundary — Foreign produces a warning on call, while Unknown
                    // would produce an error.
                    if matches!(ty, Type::Unknown) {
                        Type::foreign(spec.name.clone())
                    } else {
                        ty
                    }
                } else {
                    self.emit_error(
                        format!(
                            "module \"{}\" has no export named `{}`",
                            decl.source, spec.name
                        ),
                        spec.span,
                        ErrorCode::ExportNotFound,
                        "not found in module",
                    );
                    Type::Error
                }
            } else {
                Type::foreign(spec.name.clone())
            };

            // Check for duplicate import names (#812). We check imported_names
            // rather than the full scope because resolved imports pre-register
            // types before import statements are processed.
            if self
                .unused
                .imported_names
                .iter()
                .any(|(name, _)| name == effective_name)
            {
                self.emit_error(
                    format!("`{effective_name}` is already defined in this scope"),
                    spec.span,
                    ErrorCode::DuplicateDefinition,
                    "already defined",
                );
            }
            if let Some(alias) = &spec.alias
                && let Some(f) = resolved
                    .as_ref()
                    .and_then(|module| module.function_decls.iter().find(|f| f.name == spec.name))
            {
                self.fn_param_names.insert(
                    alias.clone(),
                    f.params.iter().map(|p| p.name.clone()).collect(),
                );
            }
            if let Some(dispatch) = resolved
                .as_ref()
                .and_then(|module| module.function_decls.iter().find(|f| f.name == spec.name))
                .and_then(|f| f.dispatch.as_ref())
            {
                let cases = dispatch
                    .cases
                    .iter()
                    .map(|(key, value)| (self.resolve_type(key), self.resolve_type(value)))
                    .collect();
                self.imported_dispatch.insert(
                    spec.span,
                    super::overload::DispatchSignature {
                        slot: dispatch.slot,
                        cases,
                        contracts: Vec::new(),
                    },
                );
            }
            if let Some(function) = resolved
                .as_ref()
                .and_then(|module| module.function_decls.iter().find(|f| f.name == spec.name))
            {
                self.register_imported_overloads(function, spec.span);
            }
            if let Some(function) = resolved
                .as_ref()
                .and_then(|module| module.function_decls.iter().find(|f| f.name == spec.name))
                && let Some((parameter, target)) = function.predicate.as_deref()
                && let Some(index) = function.params.iter().position(|p| &p.name == parameter)
            {
                self.checked_predicates.insert(
                    effective_name.to_owned(),
                    (spec.span, index, parameter.clone(), target.clone()),
                );
            }
            self.env.define_with_span(effective_name, ty, spec.span);
            self.references
                .register_definition(effective_name, spec.span);
            self.unused.defined_sources.insert(
                effective_name.to_string(),
                format!("import from \"{}\"", decl.source),
            );
            self.unused
                .imported_names
                .push((effective_name.to_string(), spec.span));

            // Missing packages bind to `Type::Error`, not an npm value.
            if resolved.is_none() && !package_missing {
                self.npm_imports.insert(effective_name.to_string());
            }
        }

        // Auto-import for-blocks when importing a type from the same file
        // (importing a type brings its for-block functions from that file)
        if let Some(resolved) = resolved {
            for spec in &decl.specifiers {
                // Check if this specifier is a type in the resolved module
                let is_type = resolved
                    .type_decls
                    .iter()
                    .any(|d| d.exported && d.name == spec.name);
                if is_type {
                    for block in &resolved.for_blocks {
                        let base_type_name = match &block.type_name.kind {
                            TypeExprKind::Named { name, .. } => name.clone(),
                            _ => continue,
                        };
                        if base_type_name == spec.name && block.trait_name.is_none() {
                            self.check_for_block_imported_with_source(block, &decl.source);
                        }
                    }
                    if let Some(constructor) = resolved
                        .for_blocks
                        .iter()
                        .filter(|block| {
                            block.type_name.base_name().as_deref() == Some(spec.name.as_str())
                        })
                        .flat_map(|block| &block.functions)
                        .find(|function| function.name == "constructor")
                        && self
                            .env
                            .lookup_type(spec.alias.as_deref().unwrap_or(&spec.name))
                            .is_some_and(|info| info.attrs.class.is_some())
                    {
                        self.register_class_constructor(
                            spec.alias.as_deref().unwrap_or(&spec.name),
                            constructor,
                        );
                    }
                }
            }

            // Also activate any trait impls from this module whose trait is
            // already in scope. A trait impl lives either with the trait or
            // with the type; importing either makes the impl visible, so we
            // pick up impls from any imported module where the trait has been
            // registered. Deduped against `impl_sources` so the same impl
            // reached via multiple specifiers (trait + type from same module)
            // doesn't double-register.
            for block in resolved.implementations() {
                self.activate_impl_block(block, &decl.source);
            }

            // `import { for X } from "./mod"` — bring in every inherent
            // for-block defined in ./mod for type X. Used for foreign-type
            // inherent extensions where X can't be imported as a value (e.g.
            // `for Array<T>` or `for string`).
            for for_spec in &decl.for_specifiers {
                let mut matched = false;
                for block in &resolved.for_blocks {
                    if block.trait_name.is_some() {
                        continue; // trait impls activate via trait import
                    }
                    let base_type_name = match &block.type_name.kind {
                        TypeExprKind::Named { name, .. } => name.clone(),
                        _ => continue,
                    };
                    if base_type_name == for_spec.type_name {
                        matched = true;
                        // A named type import already activated these methods.
                        if !decl
                            .specifiers
                            .iter()
                            .any(|spec| spec.name == base_type_name)
                        {
                            self.check_for_block_imported_with_source(block, &decl.source);
                        }
                        for func in &block.functions {
                            self.unused.used_names.insert(func.name.clone());
                        }
                    }
                }
                if !matched {
                    self.emit_error_with_help(
                        format!(
                            "module \"{}\" has no `impl {}` extension block",
                            decl.source, for_spec.type_name
                        ),
                        for_spec.span,
                        ErrorCode::ExportNotFound,
                        "no inherent methods defined for this type here",
                        format!(
                            "check that `./{}` defines an `impl {} {{ ... }}` block, or drop the `for {}` specifier",
                            decl.source.trim_start_matches("./"), for_spec.type_name, for_spec.type_name
                        ),
                    );
                }
            }
        }
    }

    /// When a trait is imported, activate every `impl Trait for T { ... }`
    /// block in the imported module's transitive closure. This replaces
    /// the old explicit `import { for Display }` specifier — trait
    /// impls now flow with trait imports.
    fn activate_trait_impls(
        &mut self,
        trait_decl: &TraitDecl,
        resolved: &crate::resolve::ResolvedImports,
        source: &str,
    ) {
        // Register the trait itself so later bound-checks + impl-matching
        // find it.
        self.register_trait_decl(trait_decl);

        for block in resolved.implementations() {
            if block.trait_name.as_deref() == Some(trait_decl.name.as_str()) {
                self.activate_impl_block(block, source);
            }
        }
    }

    /// Shared activation helper that dedupes via `impl_sources` and
    /// emits **E056 DuplicateImpl** when the same `(Type, Trait)` pair
    /// is reachable from two different sources.
    fn activate_impl_block(&mut self, block: &ForBlock, source: &str) {
        let Some(trait_name) = &block.trait_name else {
            return;
        };
        let Some(base) = block.type_name.base_name() else {
            return;
        };
        let key = (base, trait_name.clone());

        match self.impl_sources.get(&key) {
            Some((existing, origin))
                if match &block.origin {
                    Some(path) => origin.as_ref() == Some(path),
                    None => existing == source,
                } =>
            {
                // A direct import and a transitive path can name one declaration.
                return;
            }
            Some((existing, _)) => {
                let (t, tr) = &key;
                let message = if existing == "this module" {
                    format!("`impl {tr} for {t}` is defined here and also imported from `{source}`")
                } else if source == "this module" {
                    format!(
                        "`impl {tr} for {t}` is imported from `{existing}` and also defined here"
                    )
                } else {
                    format!(
                        "`impl {tr} for {t}` is reachable from both `{existing}` and `{source}`"
                    )
                };
                self.emit_error_with_help(
                    message,
                    block.trait_name_span.unwrap_or(block.span),
                    ErrorCode::DuplicateImpl,
                    "trait impl defined by two different modules in scope",
                    "narrow one of the imports so only one impl activates, or remove the duplicate impl",
                );
                return;
            }
            None => {
                self.impl_sources
                    .insert(key, (source.to_string(), block.origin.clone()));
            }
        }

        self.check_for_block_imported_with_source(block, source);
        for func in &block.functions {
            self.unused.used_names.insert(func.name.clone());
        }
    }

    /// Look up a symbol name in resolved imports and return its type.
    /// Returns `None` if the name is not exported by the module.
    pub(crate) fn lookup_resolved_symbol(
        &mut self,
        source: &str,
        name: &str,
        resolved: &ResolvedImports,
    ) -> Option<Type> {
        // Check type declarations
        for decl in &resolved.type_decls {
            if decl.exported && decl.name == name {
                // The type was already registered in the pre-registration pass,
                // so just look it up from the env
                if let Some(ty) = self.env.lookup(name).cloned() {
                    return Some(ty);
                }
                return Some(Type::Named(name.to_string()));
            }
        }

        // Check function declarations
        for func in &resolved.function_decls {
            if func.name == name {
                if let Some(ty) = self.env.lookup(name).cloned() {
                    return Some(ty);
                }
                return Some(Type::Unknown);
            }
        }

        if resolved.const_names.iter().any(|export| export == name) {
            return Some(
                self.imported_const_types
                    .get(source)
                    .and_then(|values| values.get(name))
                    .cloned()
                    .unwrap_or(Type::Unknown),
            );
        }

        // Check trait declarations (traits are registered during pre-registration,
        // but we still need to recognize them here to avoid false ExportNotFound errors)
        for trait_decl in &resolved.trait_decls {
            if trait_decl.name == name {
                return Some(Type::Named(name.to_string()));
            }
        }

        // Not found in resolved module
        None
    }

    /// Register for-block functions from an imported module without checking bodies.
    pub(crate) fn check_for_block_imported_with_source(&mut self, block: &ForBlock, source: &str) {
        if self.register_struct_impl(block, true) {
            return;
        }
        let type_name = match &block.type_name.kind {
            TypeExprKind::Named { name, .. } => name.clone(),
            _ => String::new(),
        };

        // Ensure the for-block's target type is defined before resolving.
        // The type may be foreign (from npm/TS, not defined in Tangi).
        if !type_name.is_empty() && self.env.lookup(&type_name).is_none() {
            self.env
                .define(&type_name, Type::foreign(type_name.clone()));
        }

        let for_type = self.resolve_type(&block.type_name);

        for func in &block.functions {
            let return_type = func
                .return_type
                .as_ref()
                .map(|t| self.resolve_type(t))
                .unwrap_or(Type::Unknown);

            let param_types: Vec<_> = func
                .params
                .iter()
                .map(|p| {
                    if p.name == "self" {
                        for_type.clone()
                    } else {
                        p.type_ann
                            .as_ref()
                            .map(|t| self.resolve_type(t))
                            .unwrap_or(Type::Unknown)
                    }
                })
                .collect();

            let required_params = param_types.len();
            let fn_type = Type::Function {
                params: param_types,
                return_type: Arc::new(return_type),
                required_params,
            };
            self.env.define(&func.name, fn_type.clone());
            self.unused.defined_sources.insert(
                func.name.clone(),
                format!("impl function from \"{source}\""),
            );
            self.for_block_overloads
                .entry(func.name.clone())
                .or_default()
                .push((
                    super::dispatch::receiver_name(&for_type).into_owned(),
                    fn_type,
                ));

            // Track required (non-default) parameter count
            let required_params = func.params.iter().filter(|p| p.default.is_none()).count();
            if required_params < func.params.len() {
                self.fn_required_params
                    .insert(func.name.clone(), required_params);
            }

            // Track parameter names for named argument validation
            self.fn_param_names.insert(
                func.name.clone(),
                func.params.iter().map(|p| p.name.clone()).collect(),
            );
        }
    }
}
