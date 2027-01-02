use std::collections::HashSet;

use crate::checker::Type;
use crate::parser::ast::{
    BinOp, ConstBinding, ExprKind, ImportDecl, ImportSpecifier, ItemKind, ObjectDestructureField,
    ParamDestructure, ReExportDecl, TestStatement, TypeDef, TypeExprKind, TypeParam,
    TypedConstDecl, TypedExpr, TypedForBlock, TypedFunctionDecl, TypedItem, TypedParam,
    TypedRecordEntry, TypedRecordField, TypedRecordSpread, TypedTestBlock, TypedTypeDecl,
    TypedTypeExpr, TypedVariant,
};
use crate::pretty::{self, Document};
use crate::type_layout;
use crate::type_layout::TAG_FIELD;

use super::super::{escape_string, for_block_base_type_name, for_block_fn_name};
use super::control_flow::Destination;
use super::generator::{CaptureContext, TypeScriptGenerator};

impl<'a> TypeScriptGenerator<'a> {
    // ── Items ────────────────────────────────────────────────────

    pub(super) fn emit_item(&mut self, item: &TypedItem) -> Document {
        match &item.kind {
            ItemKind::Import(decl) => self.emit_import(decl),
            ItemKind::ReExport(decl) => self.emit_reexport(decl),
            ItemKind::DefaultExport(decl) => pretty::str(format!(
                "export {{ {} as default }};",
                self.binding_name(&decl.name)
            )),
            ItemKind::Const(decl) => self.emit_const(decl),
            ItemKind::Assign {
                place: Some(place),
                value,
                ..
            } => pretty::concat([
                self.emit_expr(place),
                pretty::str(" = "),
                self.emit_expr(value),
                pretty::str(";"),
            ]),
            ItemKind::Assign { name, value, .. } => {
                self.emit_to(value, Destination::Assign(&self.binding_name(name)))
            }
            ItemKind::Function(decl) if !self.collect_scopes.is_empty() => {
                self.emit_collect_function(item, decl)
            }
            ItemKind::Function(decl) => self.emit_function(decl),
            ItemKind::TypeDecl(decl) => {
                let emitted = self.emit_type_decl(decl);
                if decl.exported
                    && let Some(factory) = self.ctx.resolution.factory_names.get(&decl.name)
                    && *factory != format!("{}__make", decl.name)
                    && *factory != decl.name
                    && (!self.ctx.resolution.constructor_factories.contains(factory)
                        || self.ctx.trait_impl_blocks.contains_key(factory))
                {
                    pretty::concat([
                        emitted,
                        pretty::str(format!(
                            "\nexport {{ {} as {}__make }};",
                            if self.ctx.resolution.constructor_factories.contains(factory) {
                                format!("{factory}__make")
                            } else {
                                factory.clone()
                            },
                            decl.name
                        )),
                    ])
                } else {
                    emitted
                }
            }
            ItemKind::ForBlock(block) => self.emit_for_block(block),
            ItemKind::TraitDecl(_) => pretty::nil(),
            ItemKind::TestBlock(block) => self.emit_test_block(block),
            ItemKind::Expr(expr) => self.emit_to(expr, Destination::Discard),
        }
    }

    // ── Import ───────────────────────────────────────────────────

    /// Escape only identifiers in binding/reference positions. A property or
    /// public export still has the spelling from the source language.
    pub(super) fn binding_name<'n>(&self, name: &'n str) -> std::borrow::Cow<'n, str> {
        if !matches!(
            name,
            "await"
                | "break"
                | "case"
                | "catch"
                | "class"
                | "const"
                | "continue"
                | "debugger"
                | "default"
                | "delete"
                | "do"
                | "else"
                | "enum"
                | "export"
                | "extends"
                | "false"
                | "finally"
                | "for"
                | "function"
                | "if"
                | "implements"
                | "import"
                | "in"
                | "instanceof"
                | "interface"
                | "let"
                | "new"
                | "null"
                | "package"
                | "private"
                | "protected"
                | "public"
                | "return"
                | "static"
                | "super"
                | "switch"
                | "this"
                | "throw"
                | "true"
                | "try"
                | "typeof"
                | "var"
                | "void"
                | "while"
                | "with"
                | "yield"
        ) {
            return name.into();
        }
        let mut local = format!("$raw${name}");
        while self.reserved_capture_names.contains(&local) {
            local.push('$');
        }
        local.into()
    }

    fn emit_import(&mut self, decl: &ImportDecl) -> Document {
        let mut helpers = Vec::new();
        if let Some(module) = self.ctx.resolved_imports.get(&decl.source) {
            let bare = decl.specifiers.is_empty()
                && decl.for_specifiers.is_empty()
                && decl.default_import.is_none();
            for block in &module.for_blocks {
                let Some(receiver) = for_block_base_type_name(&block.type_name) else {
                    continue;
                };
                if block.trait_name.as_deref().is_some_and(|name| name != "Eq")
                    || !module.method_namespaces.contains(receiver)
                {
                    continue;
                }
                if !bare
                    && !decl.specifiers.iter().any(|spec| spec.name == receiver)
                    && !decl
                        .for_specifiers
                        .iter()
                        .any(|spec| spec.type_name == receiver)
                {
                    continue;
                }
                // A parameter may have the same spelling as the imported type.
                // Like default thunks, generated dispatch uses a non-Tangi binding.
                let local = format!("__tangi_methods${receiver}");
                let alias = format!("{receiver} as {local}");
                if !helpers.contains(&alias) {
                    helpers.push(alias);
                }
                for function in &block.functions {
                    self.import_aliases.insert(
                        for_block_fn_name(&block.type_name, &function.name),
                        format!("{local}.{}", function.name),
                    );
                }
            }
        }
        let source = self.emit_source_import(decl);
        let Some(module) = self.ctx.resolved_imports.get(&decl.source) else {
            return source;
        };
        helpers.extend(decl.specifiers.iter().filter_map(|spec| {
            if !module.struct_constructors.contains(&spec.name) {
                return None;
            }
            let local = spec.alias.as_ref().unwrap_or(&spec.name);
            Some(format!("{} as __tangi_constructor${local}", spec.name))
        }));
        helpers.extend(decl.specifiers.iter().filter_map(|spec| {
            let local = spec.alias.as_ref().unwrap_or(&spec.name);
            let helper = crate::desugar::defaults_name(local);
            let used = self.ctx.value_used_names.contains(&helper);
            let binding = module.record_bindings.get(&spec.name).or_else(|| {
                module
                    .type_decls
                    .iter()
                    .rev()
                    .find(|decl| decl.exported && decl.name == spec.name)
            })?;
            if !used || !crate::desugar::has_runtime_defaults(binding, module) {
                return None;
            }
            let exported = crate::desugar::defaults_name(&spec.name);
            Some(if exported == helper {
                helper
            } else {
                format!("{exported} as {helper}")
            })
        }));
        if helpers.is_empty() {
            return source;
        }
        pretty::concat([
            source,
            pretty::str(format!(
                "\nimport {{ {} }} from \"{}\";",
                helpers.join(", "),
                decl.source
            )),
        ])
    }

    fn emit_bare_import(&mut self, decl: &ImportDecl) -> Document {
        if let Some(resolved) = self.ctx.resolved_imports.get(&decl.source) {
            let mut names: Vec<String> = Vec::new();
            for func in &resolved.function_decls {
                if func.exported {
                    names.push(func.name.clone());
                }
            }
            for block in &resolved.for_blocks {
                if block
                    .type_name
                    .base_name()
                    .is_some_and(|name| resolved.method_namespaces.contains(&name))
                {
                    continue;
                }
                for func in &block.functions {
                    if block.exports(func) {
                        names.push(for_block_fn_name(&block.type_name, &func.name));
                    }
                }
            }
            let mut namespaces: Vec<_> = resolved.method_namespaces.iter().cloned().collect();
            namespaces.sort();
            names.extend(namespaces);
            for name in &resolved.const_names {
                names.push(name.clone());
            }
            if names.is_empty() {
                return pretty::str(format!("import \"{}\";", decl.source));
            }
            let specifiers: Vec<String> = names
                .iter()
                .map(|name| {
                    let alias = format!("__{name}");
                    self.import_aliases.insert(name.clone(), alias.clone());
                    format!("{name} as {alias}")
                })
                .collect();
            return pretty::str(format!(
                "import {{ {} }} from \"{}\";",
                specifiers.join(", "),
                decl.source
            ));
        }
        pretty::str(format!("import \"{}\";", decl.source))
    }

    #[allow(clippy::too_many_lines)]
    fn emit_source_import(&mut self, decl: &ImportDecl) -> Document {
        if decl.specifiers.is_empty()
            && decl.for_specifiers.is_empty()
            && decl.default_import.is_none()
        {
            return self.emit_bare_import(decl);
        }
        if crate::resolve::runtime::import_erased(
            decl,
            self.ctx.resolved_imports.get(&decl.source),
            &self.ctx.value_used_names,
        ) {
            let names = decl
                .specifiers
                .iter()
                .map(|spec| {
                    spec.alias.as_ref().map_or_else(
                        || spec.name.clone(),
                        |alias| format!("{} as {alias}", spec.name),
                    )
                })
                .collect::<Vec<_>>()
                .join(", ");
            return pretty::str(format!(
                "import type {{ {names} }} from \"{}\";",
                decl.source
            ));
        }

        let dropped_names = self.trait_import_names(decl);

        let type_only_names: HashSet<String> =
            if let Some(resolved) = self.ctx.resolved_imports.get(&decl.source) {
                decl.specifiers
                    .iter()
                    .filter(|spec| {
                        if resolved.struct_constructors.contains(&spec.name)
                            && self
                                .ctx
                                .local_value_declarations
                                .contains(spec.alias.as_ref().unwrap_or(&spec.name))
                        {
                            return true;
                        }
                        resolved.type_decls.iter().any(|t| t.name == spec.name)
                            && !resolved.struct_constructors.contains(&spec.name)
                            && !resolved
                                .type_decls
                                .iter()
                                .any(|ty| ty.name == spec.name && !ty.opaque && ty.attrs.brand)
                            && !resolved.method_namespaces.contains(&spec.name)
                            && !self
                                .ctx
                                .imported_factories
                                .contains(spec.alias.as_ref().unwrap_or(&spec.name))
                            && !resolved.function_decls.iter().any(|f| f.name == spec.name)
                            && !resolved.const_names.contains(&spec.name)
                    })
                    .map(|spec| spec.name.clone())
                    .collect()
            } else {
                decl.specifiers
                    .iter()
                    .filter(|spec| {
                        let effective = spec.alias.as_ref().unwrap_or(&spec.name);
                        !self.ctx.value_used_names.contains(effective)
                            || self.ctx.is_for_block_type_only(effective)
                    })
                    .map(|spec| spec.name.clone())
                    .collect()
            };

        let kept: Vec<&ImportSpecifier> = decl
            .specifiers
            .iter()
            .filter(|spec| !dropped_names.contains(&spec.name))
            .collect();

        if let Some(ref default_name) = decl.default_import {
            let mut s = format!("import {}", self.binding_name(default_name));
            if !kept.is_empty() {
                s.push_str(", { ");
                let mut first = true;
                for spec in &kept {
                    if !first {
                        s.push_str(", ");
                    }
                    first = false;
                    if type_only_names.contains(&spec.name) {
                        s.push_str("type ");
                    }
                    s.push_str(&spec.name);
                    let local = self.binding_name(spec.alias.as_deref().unwrap_or(&spec.name));
                    if spec.alias.is_some() || local != spec.name {
                        s.push_str(" as ");
                        s.push_str(&local);
                    } else if spec.name == "type" && !type_only_names.contains(&spec.name) {
                        s.push_str(" as type");
                    }
                }
                s.push_str(" }");
            }
            s.push_str(&format!(" from \"{}\";", decl.source));
            return pretty::str(s);
        }

        let mut names: Vec<String> = Vec::new();
        for spec in &kept {
            let mut name = String::new();
            if type_only_names.contains(&spec.name) {
                name.push_str("type ");
            }
            name.push_str(&spec.name);
            let local = self.binding_name(spec.alias.as_deref().unwrap_or(&spec.name));
            if spec.alias.is_some() || local != spec.name {
                name.push_str(" as ");
                name.push_str(&local);
            } else if spec.name == "type" && !type_only_names.contains(&spec.name) {
                // Disambiguate the contextual TypeScript type-only modifier.
                name.push_str(" as type");
            }
            names.push(name);
        }
        if let Some(module) = self.ctx.resolved_imports.get(&decl.source) {
            for spec in &decl.for_specifiers {
                if module.method_namespaces.contains(&spec.type_name)
                    && !names.contains(&spec.type_name)
                {
                    names.push(spec.type_name.clone());
                }
            }
        }
        for name in self
            .resolve_for_import_names(decl)
            .into_iter()
            .chain(self.resolve_type_method_import_names(decl))
            .chain(self.resolve_factory_import_names(decl))
        {
            if self
                .import_aliases
                .get(&name)
                .is_some_and(|target| target.contains('.'))
            {
                continue;
            }
            if !names.contains(&name) {
                names.push(name);
            }
        }

        // Every name the source listed carried no runtime form, so the
        // module still runs for its side effects and binds nothing.
        if names.is_empty() {
            return pretty::str(format!("import \"{}\";", decl.source));
        }

        pretty::str(format!(
            "import {{ {} }} from \"{}\";",
            names.join(", "),
            decl.source
        ))
    }

    // ── Re-export ────────────────────────────────────────────────

    #[allow(clippy::unused_self)]
    fn emit_reexport(&self, decl: &ReExportDecl) -> Document {
        let mut s = String::from("export { ");
        for (i, spec) in decl.specifiers.iter().enumerate() {
            if i > 0 {
                s.push_str(", ");
            }
            if self
                .ctx
                .resolved_imports
                .get(&decl.source)
                .is_some_and(|module| {
                    module
                        .type_decls
                        .iter()
                        .any(|declaration| declaration.name == spec.name)
                        && !module
                            .function_decls
                            .iter()
                            .any(|declaration| declaration.name == spec.name)
                        && !module.const_names.contains(&spec.name)
                        && crate::resolve::runtime::enum_variants(module, &spec.name).is_none()
                        && !module
                            .type_decls
                            .iter()
                            .any(|ty| ty.name == spec.name && ty.attrs.brand && !ty.opaque)
                        && !module.struct_constructors.contains(&spec.name)
                        && !module.for_blocks.iter().any(|block| {
                            block.trait_name.is_none()
                                && for_block_base_type_name(&block.type_name)
                                    == Some(spec.name.as_str())
                                && block
                                    .functions
                                    .iter()
                                    .any(|function| function.exported && !function.internal)
                        })
                })
            {
                s.push_str("type ");
            }
            s.push_str(&spec.name);
            if let Some(alias) = &spec.alias {
                s.push_str(" as ");
                s.push_str(alias);
            }
            if let Some(factory) = self
                .ctx
                .resolved_imports
                .get(&decl.source)
                .and_then(|module| module.record_factories.get(&spec.name))
            {
                s.push_str(&format!(
                    ", {factory} as {}__make",
                    spec.alias.as_ref().unwrap_or(&spec.name)
                ));
            }
            if self
                .ctx
                .resolved_imports
                .get(&decl.source)
                .is_some_and(|module| {
                    module
                        .record_bindings
                        .get(&spec.name)
                        .or_else(|| {
                            module
                                .type_decls
                                .iter()
                                .rev()
                                .find(|binding| binding.exported && binding.name == spec.name)
                        })
                        .is_some_and(|binding| {
                            crate::desugar::has_runtime_defaults(binding, module)
                        })
                })
            {
                let source = crate::desugar::defaults_name(&spec.name);
                let target =
                    crate::desugar::defaults_name(spec.alias.as_ref().unwrap_or(&spec.name));
                s.push_str(&format!(", {source} as {target}"));
            }
        }
        s.push_str(&format!(" }} from \"{}\";", decl.source));
        pretty::str(s)
    }

    // ── Const ────────────────────────────────────────────────────

    fn contains_tuple(ty: &Type) -> bool {
        match ty {
            Type::Tuple(_) => true,
            Type::Array(item) => Self::contains_tuple(item),
            Type::Record(fields) => fields.iter().any(|(_, ty)| Self::contains_tuple(ty)),
            _ => false,
        }
    }

    fn emit_const(&mut self, decl: &TypedConstDecl) -> Document {
        if crate::lowering::returns::has_native_try(&decl.value) {
            let plan = self
                .ctx
                .lowering
                .returns
                .plan(&decl.value)
                .expect("native try plan");
            let statements = self.emit_return_plan(&plan);
            let mut decl = decl.clone();
            decl.value = plan.value;
            return pretty::concat([statements, self.emit_const(&decl)]);
        }
        let mut docs = Vec::new();
        let value = &decl.value;
        let region = self.statement_region(value, &mut docs).or_else(|| {
            // Return position already has its own statement destination. Only
            // an initializer that actually produces a value needs a capture.
            if !super::control_flow::needs_statements(value)
                || matches!(
                    value.kind,
                    ExprKind::Todo | ExprKind::Unreachable | ExprKind::Throw(_)
                )
            {
                return None;
            }
            let name = self.fresh_capture_name();
            let annotation = self
                .callback_input(&value.ty)
                .map(|ty| format!(": {ty}"))
                .unwrap_or_default();
            docs.extend([
                pretty::str(format!("let {name}{annotation};")),
                pretty::line(),
                self.emit_to(value, super::control_flow::Destination::Assign(&name)),
                pretty::line(),
            ]);
            Some(pretty::str(name))
        });
        let alias = match &decl.binding {
            ConstBinding::Name(name) if decl.exported => {
                let local = self.binding_name(name);
                (local != *name).then(|| format!("\nexport {{ {local} as {name} }};"))
            }
            _ => None,
        };
        if decl.exported && alias.is_none() {
            docs.push(pretty::str("export "));
        }
        docs.push(pretty::str(if decl.mutable { "let " } else { "const " }));
        docs.push(self.emit_binding(&decl.binding));
        // TS narrows even explicitly annotated consts to their initializer arm.
        // Tangi keeps the declared union, including absent generic payloads.
        // Check the initializer with `satisfies`, then widen without a runtime
        // wrapper so downstream generic calls infer the same type as Tangi.
        let widen_union = decl.type_ann.is_some()
            && matches!(
                decl.value.ty.as_ref(),
                Type::Union { .. } | Type::Applied { .. } | Type::TsUnion(_)
            );
        if let Some(type_ann) = &decl.type_ann
            && !widen_union
        {
            docs.push(pretty::str(": "));
            docs.push(self.emit_type_expr(type_ann));
        } else if decl.mutable
            && decl.type_ann.is_none()
            && (decl.value.ty.is_string_literal_union()
                || matches!(decl.value.ty.as_ref(), Type::StringLiteral(_)))
        {
            // TS retains a called selector's union even for a writable binding.
            docs.push(pretty::str(": string"));
        } else if decl.mutable
            && decl.type_ann.is_none()
            && Self::contains_tuple(&decl.value.ty)
            && let Some(ty) = self.callback_input(&decl.value.ty)
        {
            // A later assignment may come from a readonly tuple result.
            // `satisfies` alone leaves the initializer's mutable tuple type.
            docs.push(pretty::str(format!(": {ty}")));
        }
        docs.push(pretty::str(" = "));
        if widen_union {
            let annotation = self.emit_type_expr(decl.type_ann.as_ref().expect("annotated union"));
            docs.push(pretty::str("(("));
            docs.push(region.unwrap_or_else(|| self.emit_expr(&decl.value)));
            docs.push(pretty::str(") satisfies "));
            docs.push(annotation.clone());
            docs.push(pretty::str(") as "));
            docs.push(annotation);
        } else {
            // Preserve a fresh tuple's arity at its original inferred binding,
            // before identifiers carry it into arrays and callback inputs.
            let previous = self.capture_context;
            if decl.type_ann.is_none()
                && matches!(decl.value.ty.as_ref(), Type::Tuple(_))
                && previous == CaptureContext::Expression
            {
                self.capture_context = CaptureContext::ControlFlow;
            }
            docs.push(region.unwrap_or_else(|| self.emit_expr(&decl.value)));
            self.capture_context = previous;
        }
        docs.push(pretty::str(";"));
        if let Some(alias) = alias {
            docs.push(pretty::str(alias));
        }
        pretty::concat(docs)
    }

    pub(super) fn emit_binding(&mut self, binding: &ConstBinding) -> Document {
        match binding {
            ConstBinding::Name(name) => pretty::str(self.binding_name(name)),
            ConstBinding::Tuple(names) => pretty::str(format!("[{}]", self.tuple_bindings(names))),
            ConstBinding::Object(fields) => pretty::str(format!(
                "{{ {} }}",
                self.emit_object_destructure_fields(fields)
            )),
        }
    }

    // ── Function ─────────────────────────────────────────────────

    fn emit_function(&mut self, decl: &TypedFunctionDecl) -> Document {
        let local = self.binding_name(&decl.name);
        if decl.exported && local != decl.name {
            let mut private = decl.clone();
            private.exported = false;
            return pretty::concat([
                self.emit_function_named(&private, &local, false),
                pretty::str(format!("\nexport {{ {local} as {} }};", decl.name)),
            ]);
        }
        self.emit_function_named(decl, &local, false)
    }

    fn emit_match_overloads(
        &mut self,
        decl: &TypedFunctionDecl,
        name: &str,
    ) -> (Document, Option<Document>) {
        self.emit_overload_signatures(decl, name, 0, "function ")
    }

    pub(super) fn emit_overload_signatures(
        &mut self,
        decl: &TypedFunctionDecl,
        name: &str,
        skip: usize,
        prefix: &str,
    ) -> (Document, Option<Document>) {
        let mut docs = Vec::new();
        for signature in &decl.overload_signatures {
            if decl.exported {
                docs.push(pretty::str("export "));
            }
            docs.push(pretty::str(format!("{prefix}{name}")));
            if !signature.type_params.is_empty() {
                docs.push(self.emit_type_params(&signature.type_params));
            }
            docs.push(pretty::str("("));
            docs.push(
                self.emit_signature_params(&signature.params[skip.min(signature.params.len())..]),
            );
            docs.push(pretty::str("): "));
            if signature.async_fn {
                docs.push(pretty::str("Promise<"));
            }
            if let Some(result) = &signature.return_type {
                docs.push(self.emit_type_expr(result));
            }
            if signature.async_fn {
                docs.push(pretty::str(">"));
            }
            docs.push(pretty::str(";\n"));
        }
        let Some(mut checked) = self.ctx.resolution.overloads.get(&decl.body.id).cloned() else {
            return (pretty::concat(docs), None);
        };
        for contract in &mut checked.contracts {
            contract.params.drain(..skip.min(contract.params.len()));
            contract.names.drain(..skip.min(contract.names.len()));
            contract.required = contract.required.saturating_sub(skip);
        }
        let result = crate::checker::overload::overload_union(
            checked
                .contracts
                .iter()
                .map(|contract| contract.result.clone())
                .collect(),
        );
        let result = crate::checker::inferred_type_annotation(&result, decl.body.span, &mut |id| {
            self.ctx
                .resolution
                .generic_names
                .get(&id)
                .cloned()
                .unwrap_or_default()
        })
        .map(crate::checker::typed_annotation);
        let shared_generics = decl.overload_signatures.windows(2).all(|pair| {
            let a = &pair[0].type_params;
            let b = &pair[1].type_params;
            a.len() == b.len()
                && a.iter().zip(b).all(|(a, b)| {
                    a.name == b.name
                        && a.bounds == b.bounds
                        && a.constraint
                            .as_ref()
                            .map(crate::parser::ast::type_expr_to_string)
                            == b.constraint
                                .as_ref()
                                .map(crate::parser::ast::type_expr_to_string)
                        && a.default
                            .as_ref()
                            .map(crate::parser::ast::type_expr_to_string)
                            == b.default
                                .as_ref()
                                .map(crate::parser::ast::type_expr_to_string)
                })
        });
        if checked.contracts.len() > 1
            && shared_generics
            && let Some(result) = &result
        {
            // A single varying position can be collapsed into a union.
            // Otherwise retain the union of complete legal argument tuples.
            let first = &checked.contracts[0];
            let rectangular = checked.contracts.iter().all(|contract| {
                contract.params.len() == first.params.len() && contract.required == first.required
            }) && (0..first.params.len())
                .filter(|slot| {
                    checked
                        .contracts
                        .iter()
                        .any(|contract| contract.params[*slot] != first.params[*slot])
                })
                .count()
                <= 1;
            if decl.exported {
                docs.push(pretty::str("export "));
            }
            docs.push(pretty::str(format!("{prefix}{name}")));
            if let Some(signature) = decl.overload_signatures.first()
                && !signature.type_params.is_empty()
            {
                docs.push(self.emit_type_params(&signature.type_params));
            }
            docs.push(pretty::str("("));
            if rectangular {
                let mut params = decl.overload_signatures[0]
                    .params
                    .iter()
                    .skip(skip)
                    .cloned()
                    .collect::<Vec<_>>();
                for (slot, parameter) in params.iter_mut().enumerate() {
                    let ty = crate::checker::overload::overload_union(
                        checked
                            .contracts
                            .iter()
                            .map(|contract| contract.params[slot].clone())
                            .collect(),
                    );
                    parameter.type_ann =
                        crate::checker::inferred_type_annotation(&ty, parameter.span, &mut |id| {
                            self.ctx
                                .resolution
                                .generic_names
                                .get(&id)
                                .cloned()
                                .unwrap_or_default()
                        })
                        .map(crate::checker::typed_annotation);
                }
                docs.push(self.emit_signature_params(&params));
            } else {
                docs.push(pretty::str("...args: "));
                docs.push(self.emit_overload_argument_tuples(decl, skip));
            }
            docs.push(pretty::str("): "));
            docs.push(self.emit_type_expr(result));
            docs.push(pretty::str(";\n"));
        }
        let implementation = result.as_ref().map(|result| self.emit_type_expr(result));
        (pretty::concat(docs), implementation)
    }

    pub(super) fn emit_overload_argument_tuples(
        &mut self,
        decl: &TypedFunctionDecl,
        skip: usize,
    ) -> Document {
        let mut docs = Vec::new();
        for (index, signature) in decl.overload_signatures.iter().enumerate() {
            if index != 0 {
                docs.push(pretty::str(" | "));
            }
            docs.push(pretty::str("["));
            for (slot, parameter) in signature.params.iter().skip(skip).enumerate() {
                if slot != 0 {
                    docs.push(pretty::str(", "));
                }
                if parameter.rest {
                    docs.push(pretty::str("..."));
                }
                docs.push(pretty::str(self.binding_name(&parameter.name)));
                docs.push(pretty::str(
                    if parameter.default.is_some() && !parameter.rest {
                        "?: "
                    } else {
                        ": "
                    },
                ));
                if let Some(ty) = &parameter.type_ann {
                    docs.push(self.emit_type_expr(ty));
                }
            }
            docs.push(pretty::str("]"));
        }
        pretty::concat(docs)
    }

    pub(super) fn emit_function_named(
        &mut self,
        decl: &TypedFunctionDecl,
        name: &str,
        guarded_defaults: bool,
    ) -> Document {
        // Derived function binding: fn name = expr → const name = expr;
        if decl.contracts.is_empty()
            && decl.params.is_empty()
            && decl.return_type.is_none()
            && !matches!(decl.body.kind, ExprKind::Block(_))
        {
            let mut docs = Vec::new();
            if decl.exported {
                docs.push(pretty::str("export "));
            }
            docs.push(pretty::str("const "));
            docs.push(pretty::str(name));
            docs.push(pretty::str(" = "));
            docs.push(self.emit_expr(&decl.body));
            docs.push(pretty::str(";"));
            return pretty::concat(docs);
        }

        let (dispatch, implementation) = if decl.overload {
            let (signatures, result) = self.emit_match_overloads(decl, name);
            (Some(signatures), result)
        } else {
            (None, None)
        };
        let async_overload = self
            .ctx
            .resolution
            .inferred_async_overloads
            .contains(&decl.body.id);
        let mut docs = Vec::new();
        if let Some(overloads) = dispatch {
            docs.push(overloads);
        } else if async_overload {
            docs.push(self.emit_async_adoption_overload(decl, name));
            docs.push(pretty::str("\n"));
        }
        if decl.exported {
            docs.push(pretty::str("export "));
        }
        if decl.async_fn && !guarded_defaults {
            docs.push(pretty::str("async "));
        }
        docs.push(pretty::str("function "));
        docs.push(pretty::str(name));
        if !decl.type_params.is_empty() {
            docs.push(self.emit_type_params(&decl.type_params));
        }
        docs.push(pretty::str("("));
        docs.push(self.emit_params(&decl.params));
        docs.push(pretty::str(")"));

        let is_unit_return = decl.return_type.as_ref().is_some_and(
            |rt| matches!(&rt.kind, TypeExprKind::Named { name, .. } if name == type_layout::TYPE_UNIT),
        );

        if let Some((parameter, target)) = decl.predicate.as_deref() {
            docs.push(pretty::str(format!(
                ": {} is ",
                self.binding_name(parameter)
            )));
            docs.push(self.emit_type_expr(target));
        } else if let Some(result) = implementation {
            // JS indexing infers T even when an empty array returns undefined.
            // Use the checked arm union for the implementation as well.
            docs.push(pretty::str(": "));
            docs.push(result);
        } else if !async_overload && let Some(ret) = &decl.return_type {
            docs.push(pretty::str(": "));
            let needs_promise_wrap = decl.async_fn
                && !matches!(&ret.kind, TypeExprKind::Named { name, type_args, .. } if name == "Promise" && !type_args.is_empty());
            if needs_promise_wrap {
                docs.push(pretty::str("Promise<"));
                docs.push(self.emit_type_expr(ret));
                docs.push(pretty::str(">"));
            } else {
                docs.push(self.emit_type_expr(ret));
            }
        } else if !async_overload
            && (decl.body.ty.is_string_literal_union()
                || matches!(decl.body.ty.as_ref(), Type::StringLiteral(_)))
        {
            docs.push(pretty::str(": "));
            if decl.async_fn {
                docs.push(pretty::str("Promise<"));
            }
            let values = match decl.body.ty.as_ref() {
                Type::StringLiteral(value) => vec![value.as_str()],
                ty => ty.as_string_literal_variants().expect("literal union"),
            };
            docs.push(pretty::str(
                values
                    .into_iter()
                    .map(|value| {
                        serde_json::to_string(value).expect("string literal serialization")
                    })
                    .collect::<Vec<_>>()
                    .join(" | "),
            ));
            if decl.async_fn {
                docs.push(pretty::str(">"));
            }
        }
        if decl.return_type.is_none()
            && matches!(decl.body.ty.as_ref(), Type::Bool | Type::BoolLiteral(_))
        {
            docs.push(pretty::str(if decl.async_fn {
                ": Promise<boolean>"
            } else {
                ": boolean"
            }));
        }

        for tp in &decl.type_params {
            if !tp.bounds.is_empty() {
                self.current_type_param_bounds
                    .insert(tp.name.clone(), tp.bounds.clone());
            }
        }

        docs.push(pretty::str(" "));
        docs.push(self.emit_function_contents(decl, is_unit_return, guarded_defaults));

        self.current_type_param_bounds.clear();
        pretty::concat(docs)
    }

    pub(super) fn emit_function_contents(
        &mut self,
        decl: &TypedFunctionDecl,
        is_unit_return: bool,
        guarded_defaults: bool,
    ) -> Document {
        let context = std::mem::take(&mut self.collect_reads);
        let body = if is_unit_return {
            self.emit_block_expr(&decl.body)
        } else if let Some(ret) = &decl.return_type
            && let Some(body) = self.emit_filter_map_function_body(&decl.body, ret)
        {
            body
        } else {
            self.emit_block_expr_with_return(&decl.body)
        };
        self.collect_reads = context;
        let body = if decl.contracts.is_empty() {
            body
        } else {
            self.emit_contract_body(decl, body)
        };
        if guarded_defaults && decl.async_fn {
            pretty::concat([
                pretty::str("{ return (async () => "),
                body,
                pretty::str(")(); }"),
            ])
        } else {
            body
        }
    }

    fn emit_contract_body(&mut self, decl: &TypedFunctionDecl, body: Document) -> Document {
        use crate::parser::ast::ContractKind;

        let result = self.fresh_capture_name();
        let mut docs = vec![pretty::str("{\n")];
        for contract in &decl.contracts {
            if matches!(
                contract.kind,
                ContractKind::Requires | ContractKind::Invariant
            ) {
                docs.push(self.emit_contract_guard(&decl.name, contract));
            }
        }
        // A separate lexical body keeps local bindings out of the contract scope
        // and funnels every normal completion (including propagation) through one
        // exit. Await before checking the resolved value of an async function.
        docs.push(pretty::str(format!("const {result} = ")));
        docs.push(pretty::str(if decl.async_fn {
            "await (async ()"
        } else {
            "(()"
        }));
        if let Some(ret) = &decl.return_type {
            docs.push(pretty::str(": "));
            let wrap = decl.async_fn
                && !matches!(&ret.kind, TypeExprKind::Named { name, type_args, .. } if name == "Promise" && !type_args.is_empty());
            if wrap {
                docs.push(pretty::str("Promise<"));
            }
            docs.push(self.emit_type_expr(ret));
            if wrap {
                docs.push(pretty::str(">"));
            }
        } else if decl.body.ty.is_string_literal_union()
            || matches!(decl.body.ty.as_ref(), Type::StringLiteral(_))
        {
            docs.push(pretty::str(": "));
            if decl.async_fn {
                docs.push(pretty::str("Promise<"));
            }
            let values = match decl.body.ty.as_ref() {
                Type::StringLiteral(value) => vec![value.as_str()],
                ty => ty.as_string_literal_variants().expect("literal union"),
            };
            docs.push(pretty::str(
                values
                    .into_iter()
                    .map(|value| {
                        serde_json::to_string(value).expect("string literal serialization")
                    })
                    .collect::<Vec<_>>()
                    .join(" | "),
            ));
            if decl.async_fn {
                docs.push(pretty::str(">"));
            }
        }
        docs.push(pretty::str(" => "));
        docs.push(body);
        docs.push(pretty::str(")();\n"));
        for contract in &decl.contracts {
            match contract.kind {
                ContractKind::Ensures => {
                    docs.push(pretty::str(format!("{{ const result = {result};\n")));
                    docs.push(self.emit_contract_guard(&decl.name, contract));
                    docs.push(pretty::str("}\n"));
                }
                ContractKind::Invariant => {
                    docs.push(self.emit_contract_guard(&decl.name, contract))
                }
                ContractKind::Requires => {}
            }
        }
        docs.push(pretty::str(format!("return {result};\n}}")));
        pretty::concat(docs)
    }

    fn emit_contract_guard(
        &mut self,
        function: &str,
        contract: &crate::parser::ast::Contract<std::sync::Arc<crate::checker::Type>>,
    ) -> Document {
        let (declarations, condition) =
            self.in_projection_scope(|generator| generator.emit_expr(&contract.condition));
        let message = match contract.kind {
            crate::parser::ast::ContractKind::Requires => "requires contract failed",
            crate::parser::ast::ContractKind::Ensures => "ensures contract failed",
            crate::parser::ast::ContractKind::Invariant => "invariant contract failed",
        };
        let failure = self.match_failure(&format!(
            "{message} in {function} at {}:{}",
            contract.span.line, contract.span.column
        ));
        pretty::concat([
            declarations.unwrap_or_else(|| pretty::str("")),
            pretty::str("if (!("),
            condition,
            pretty::str(")) { "),
            failure,
            pretty::str(" }\n"),
        ])
    }

    fn emit_signature_params(&mut self, params: &[TypedParam]) -> Document {
        let mut docs = Vec::new();
        let last_required = params.iter().rposition(|param| param.default.is_none());
        for (index, param) in params.iter().enumerate() {
            let optional = param.default.is_some() && last_required.is_none_or(|last| index > last);
            if index != 0 {
                docs.push(pretty::str(", "));
            }
            docs.push(pretty::str(&param.name));
            if optional {
                docs.push(pretty::str("?"));
            }
            if let Some(annotation) = &param.type_ann {
                docs.push(pretty::str(": "));
                let accepts_undefined = param.default.is_some() && !optional;
                if accepts_undefined {
                    docs.push(pretty::str("("));
                }
                docs.push(self.emit_type_expr(annotation));
                if accepts_undefined {
                    docs.push(pretty::str(") | undefined"));
                }
            }
        }
        pretty::concat(docs)
    }

    fn emit_async_adoption_overload(&mut self, decl: &TypedFunctionDecl, name: &str) -> Document {
        let mut docs = Vec::new();
        if decl.exported {
            docs.push(pretty::str("export "));
        }
        docs.push(pretty::str("function "));
        docs.push(pretty::str(name));
        if !decl.type_params.is_empty() {
            docs.push(self.emit_type_params(&decl.type_params));
        }
        docs.push(pretty::str("("));
        docs.push(self.emit_signature_params(&decl.params));
        docs.push(pretty::str("): "));
        docs.push(
            self.emit_type_expr(
                decl.return_type
                    .as_ref()
                    .expect("checked async adoption signature"),
            ),
        );
        docs.push(pretty::str(";"));
        pretty::concat(docs)
    }

    pub(super) fn emit_type_params(&mut self, type_params: &[TypeParam]) -> Document {
        if type_params.is_empty() {
            return pretty::nil();
        }
        let mut s = String::from("<");
        for (i, tp) in type_params.iter().enumerate() {
            if i > 0 {
                s.push_str(", ");
            }
            s.push_str(&tp.name);
            if let Some(constraint) = &tp.constraint {
                s.push_str(" extends ");
                let constraint = crate::checker::typed_annotation(constraint.clone());
                s.push_str(&Self::doc_to_string(&self.emit_type_expr(&constraint)));
            } else if !tp.bounds.is_empty() {
                s.push_str(" extends ");
                s.push_str(&tp.bounds.join(" & "));
            }
            if let Some(default) = &tp.default {
                let default = crate::checker::typed_annotation(default.clone());
                s.push_str(" = ");
                s.push_str(&Self::doc_to_string(&self.emit_type_expr(&default)));
            } else if tp.name.starts_with("$T") {
                s.push_str(" = unknown");
            }
        }
        s.push('>');
        pretty::str(s)
    }

    #[allow(clippy::unused_self)]
    pub(super) fn emit_object_destructure_fields(
        &self,
        fields: &[ObjectDestructureField],
    ) -> String {
        let mut s = String::new();
        for (i, f) in fields.iter().enumerate() {
            if i > 0 {
                s.push_str(", ");
            }
            s.push_str(&f.field);
            let local = self.binding_name(f.bound_name());
            if f.alias.is_some() || local != f.field {
                s.push_str(": ");
                s.push_str(&local);
            }
        }
        s
    }

    fn tuple_bindings(&self, names: &[String]) -> String {
        names
            .iter()
            .map(|name| self.binding_name(name))
            .collect::<Vec<_>>()
            .join(", ")
    }

    pub(super) fn emit_params(&mut self, params: &[TypedParam]) -> Document {
        let mut docs = Vec::new();
        for (i, param) in params.iter().enumerate() {
            if i > 0 {
                docs.push(pretty::str(", "));
            }
            docs.push(self.emit_param(param));
        }
        pretty::concat(docs)
    }

    pub(super) fn emit_param(&mut self, param: &TypedParam) -> Document {
        let mut docs = Vec::new();
        if param.rest {
            docs.push(pretty::str("..."));
        }
        match &param.destructure {
            Some(ParamDestructure::Object(fields)) => {
                docs.push(pretty::str(format!(
                    "{{ {} }}",
                    self.emit_object_destructure_fields(fields)
                )));
            }
            Some(ParamDestructure::Array(fields)) => {
                docs.push(pretty::str(format!("[{}]", self.tuple_bindings(fields))));
            }
            None if param.name == "_" => {
                let mut name = format!("_$discard{}", param.span.start);
                while self.reserved_capture_names.contains(&name) {
                    name.push('_');
                }
                docs.push(pretty::str(name));
                if param.type_ann.is_none() {
                    docs.push(pretty::str(": unknown"));
                }
            }
            None => {
                docs.push(pretty::str(self.binding_name(&param.name)));
            }
        }
        if let Some(type_ann) = &param.type_ann {
            docs.push(pretty::str(": "));
            docs.push(self.emit_type_expr(type_ann));
        }
        if let Some(default) = &param.default {
            docs.push(pretty::str(" = "));
            docs.push(self.emit_parameter_default(default));
        }
        pretty::concat(docs)
    }

    // ── For Blocks ────────────────────────────────────────────────

    fn emit_for_block(&mut self, block: &TypedForBlock) -> Document {
        let mut docs = Vec::new();
        for (i, func) in block.functions.iter().enumerate() {
            if func.name == "constructor"
                && block.type_name.base_name().is_some_and(|owner| {
                    self.ctx
                        .type_attrs
                        .get(&owner)
                        .is_some_and(|attrs| attrs.class.is_some())
                })
            {
                continue;
            }
            if i > 0 {
                docs.push(pretty::str("\n"));
            }
            docs.push(self.emit_for_block_function(block, func));
        }
        if block.trait_name.as_deref().is_some_and(|name| name != "Eq")
            && let Some(name) = for_block_base_type_name(&block.type_name)
            && !self.emitted_factories.contains(name)
        {
            self.emitted_factories.insert(name.to_string());
            docs.push(pretty::str("\n"));
            docs.push(self.emit_trait_impl_factory(name, &block.type_name));
        }
        pretty::concat(docs)
    }

    fn emit_trait_impl_factory(&mut self, type_name: &str, type_expr: &TypedTypeExpr) -> Document {
        // Invariant: the caller only invokes this for type names that were
        // registered in `ctx.trait_impl_blocks` during context construction.
        let blocks = self
            .ctx
            .trait_impl_blocks
            .get(type_name)
            .cloned()
            .unwrap_or_else(|| {
                panic!("emit_trait_impl_factory called for unregistered type {type_name}")
            });

        let factory_name = format!("{type_name}__make");
        let owner_generics = self
            .ctx
            .decl_params
            .get(type_name)
            .filter(|params| !params.is_empty())
            .map(|params| format!("<{}>", params.join(", ")))
            .unwrap_or_default();
        let mut docs = vec![
            pretty::str("export function "),
            pretty::str(&factory_name),
            pretty::str(owner_generics),
            pretty::str("(__data: "),
            self.emit_type_expr(type_expr),
            // Infer the returned data plus bound methods, not just the input type.
            pretty::str(") {"),
        ];

        let inner = vec![pretty::line(), pretty::str("const __record = {")];
        let mut markers = Vec::new();
        let mut local_functions = Vec::new();

        let mut return_inner = Vec::new();
        return_inner.push(pretty::line());
        return_inner.push(pretty::str("...__data,"));

        for block in &blocks {
            for func in &block.functions {
                let non_self_params: Vec<&TypedParam> =
                    func.params.iter().filter(|p| p.name != "self").collect();
                let mangled = for_block_fn_name(&block.type_name, &func.name);

                if !func.overload_signatures.is_empty() {
                    let local = format!("__trait_{}", func.name);
                    let mut contract = func.clone();
                    contract.exported = false;
                    let (signatures, result) =
                        self.emit_overload_signatures(&contract, &local, 1, "function ");
                    local_functions.push(pretty::line());
                    local_functions.push(signatures);
                    local_functions.push(pretty::str(format!("function {local}")));
                    if !func.type_params.is_empty() {
                        local_functions.push(self.emit_type_params(&func.type_params));
                    }
                    local_functions.push(pretty::str("(...__args: "));
                    local_functions.push(self.emit_overload_argument_tuples(func, 1));
                    local_functions.push(pretty::str(")"));
                    if let Some(result) = result {
                        local_functions.push(pretty::str(": "));
                        local_functions.push(result);
                    }
                    local_functions.push(pretty::str(format!(
                        " {{ return {mangled}(__data, ...__args); }}"
                    )));
                    local_functions.push(pretty::line());
                    return_inner.push(pretty::line());
                    return_inner.push(pretty::str(format!("{}: {local},", func.name)));
                } else {
                    return_inner.push(pretty::line());
                    let mut param_parts = Vec::new();
                    for (i, param) in non_self_params.iter().enumerate() {
                        if i > 0 {
                            param_parts.push(", ".to_string());
                        }
                        let mut p = param.name.clone();
                        if let Some(ta) = &param.type_ann {
                            p.push_str(": ");
                            p.push_str(&Self::doc_to_string(&self.emit_type_expr(ta)));
                        }
                        param_parts.push(p);
                    }
                    let call_args = non_self_params
                        .iter()
                        .map(|p| p.name.as_str())
                        .collect::<Vec<_>>();
                    let suffix = if call_args.is_empty() {
                        String::new()
                    } else {
                        format!(", {}", call_args.join(", "))
                    };
                    return_inner.push(pretty::str(format!(
                        "{}: ({}) => {mangled}(__data{suffix}),",
                        func.name,
                        param_parts.join("")
                    )));
                }
                let name = &func.name;
                markers.push(pretty::line());
                markers.push(pretty::str(format!(
                    r#"globalThis.Object.defineProperty(__record.{name}, globalThis.Symbol.for("tangi.traitMethod"), {{ value: [__record, "{name}", {mangled}] }});"#
                )));
            }
        }
        local_functions.extend(inner);
        let mut inner = local_functions;

        inner.push(pretty::nest(2, pretty::concat(return_inner)));
        inner.push(pretty::line());
        inner.push(pretty::str("};"));
        inner.extend(markers);
        inner.push(pretty::line());
        inner.push(pretty::str("return __record;"));

        docs.push(pretty::nest(2, pretty::concat(inner)));
        docs.push(pretty::line());
        docs.push(pretty::str("}"));
        pretty::concat(docs)
    }

    pub(super) fn emit_trait_interfaces(&mut self) -> Document {
        if self.ctx.traits_needing_interface.is_empty() {
            return pretty::nil();
        }

        let trait_names: Vec<String> = self.ctx.traits_needing_interface.iter().cloned().collect();
        let mut docs = Vec::new();

        for trait_name in &trait_names {
            let Some(decl) = self.ctx.trait_decls.get(trait_name).cloned() else {
                continue;
            };

            let mut s = format!("interface {trait_name} {{\n");

            for method in &decl.methods {
                let non_self_params: Vec<&TypedParam> =
                    method.params.iter().filter(|p| p.name != "self").collect();

                s.push_str("  ");
                s.push_str(&method.name);
                let generics = self.emit_type_params(&method.type_params);
                s.push_str(&Self::doc_to_string(&generics));
                s.push('(');
                for (i, param) in non_self_params.iter().enumerate() {
                    if i > 0 {
                        s.push_str(", ");
                    }
                    s.push_str(&param.name);
                    if param.default.is_some() {
                        s.push('?');
                    }
                    if let Some(ta) = &param.type_ann {
                        s.push_str(": ");
                        let type_doc = self.emit_type_expr(ta);
                        s.push_str(&Self::doc_to_string(&type_doc));
                    }
                }
                s.push(')');
                if let Some(rt) = &method.return_type {
                    s.push_str(": ");
                    let type_doc = self.emit_type_expr(rt);
                    s.push_str(&Self::doc_to_string(&type_doc));
                }
                s.push_str(";\n");
            }

            s.push('}');
            docs.push(pretty::str(s));
        }

        pretty::concat(docs)
    }

    fn emit_for_block_function(
        &mut self,
        block: &TypedForBlock,
        func: &TypedFunctionDecl,
    ) -> Document {
        let for_type = &block.type_name;
        let mut docs = Vec::new();
        if !func.overload_signatures.is_empty() {
            let mut projected = func.clone();
            projected.exported = block.exports(func);
            let owner_params = block
                .type_name
                .base_name()
                .and_then(|owner| self.ctx.decl_params.get(&owner))
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .map(|name| crate::parser::ast::TypeParam {
                    name,
                    bounds: Vec::new(),
                    constraint: None,
                    default: None,
                })
                .collect::<Vec<_>>();
            projected.type_params.extend(owner_params.iter().cloned());
            for signature in &mut projected.overload_signatures {
                signature.type_params.extend(owner_params.iter().cloned());
            }
            for signature in &mut projected.overload_signatures {
                for parameter in &mut signature.params {
                    if parameter.name == "self" {
                        parameter.type_ann = Some(block.type_name.clone());
                    }
                }
            }
            for parameter in &mut projected.params {
                if parameter.name == "self" {
                    parameter.type_ann = Some(block.type_name.clone());
                }
            }
            let mangled = for_block_fn_name(&block.type_name, &func.name);
            let class = block.type_name.base_name().is_some_and(|owner| {
                self.ctx
                    .type_attrs
                    .get(&owner)
                    .is_some_and(|attrs| attrs.class.is_some())
            });
            if !class {
                return self.emit_function_named(&projected, &mangled, false);
            }
            let (signatures, result) =
                self.emit_overload_signatures(&projected, &mangled, 0, "function ");
            docs.push(signatures);
            if projected.exported {
                docs.push(pretty::str("export "));
            }
            docs.push(pretty::str(format!("function {mangled}")));
            if !projected.type_params.is_empty() {
                docs.push(self.emit_type_params(&projected.type_params));
            }
            docs.push(pretty::str("(...__args: "));
            docs.push(self.emit_overload_argument_tuples(&projected, 0));
            docs.push(pretty::str(")"));
            if let Some(result) = result {
                docs.push(pretty::str(": "));
                docs.push(result);
            }
            if crate::parser::ast::params_have_self(&func.params) {
                docs.push(pretty::str(format!(
                    " {{ const [self, ...__params] = __args; return self.{}(...__params); }}",
                    func.name
                )));
            } else if let Some(owner) = block.type_name.base_name() {
                docs.push(pretty::str(format!(
                    " {{ return {owner}.{}(...__args); }}",
                    func.name
                )));
            }
            return pretty::concat(docs);
        }
        let owner_params = for_type.base_name().and_then(|owner| {
            matches!(
                self.ctx.type_defs.get(&owner),
                Some(TypeDef::Record(_) | TypeDef::Union(_))
            )
            .then(|| self.ctx.decl_params.get(&owner))
            .flatten()
        });
        let params = func
            .type_params
            .iter()
            .map(|p| p.name.as_str())
            .chain(owner_params.into_iter().flatten().map(String::as_str))
            .collect::<Vec<_>>();
        // The signature exposes JavaScript adoption. TypeScript must infer the
        // implementation body since a bare T is not assignable to Awaited<T>.
        let adoption = func.async_fn && func.return_type.as_ref().is_some_and(|ret| matches!(&ret.kind, TypeExprKind::Named { name, .. } if params.contains(&name.as_str())));
        for overload in [true, false] {
            if overload && !adoption {
                continue;
            }
            if block.exports(func) {
                docs.push(pretty::str("export "));
            }
            if func.async_fn && !overload {
                docs.push(pretty::str("async "));
            }
            docs.push(pretty::str("function "));
            docs.push(pretty::str(for_block_fn_name(for_type, &func.name)));
            if !params.is_empty() {
                docs.push(pretty::str(format!("<{}>", params.join(", "))));
            }
            docs.push(pretty::str("("));

            let mut param_docs = Vec::new();
            for (i, param) in func.params.iter().enumerate() {
                if i > 0 {
                    param_docs.push(pretty::str(", "));
                }
                param_docs.push(pretty::str(&param.name));
                let defaulted = overload && param.default.is_some();
                let positional =
                    defaulted && func.params[i + 1..].iter().any(|p| p.default.is_none());
                if defaulted && !positional {
                    param_docs.push(pretty::str("?"));
                }
                if param.name == "self" {
                    param_docs.push(pretty::str(": "));
                    param_docs.push(self.emit_type_expr(for_type));
                } else if let Some(type_ann) = &param.type_ann {
                    param_docs.push(pretty::str(": "));
                    if positional {
                        param_docs.push(pretty::str("("));
                    }
                    param_docs.push(self.emit_type_expr(type_ann));
                    if positional {
                        param_docs.push(pretty::str(") | undefined"));
                    }
                }
                if !overload && let Some(default) = &param.default {
                    param_docs.push(pretty::str(" = "));
                    param_docs.push(self.emit_parameter_default(default));
                }
            }
            docs.push(pretty::concat(param_docs));
            docs.push(pretty::str(")"));
            if overload && let Some(ret) = &func.return_type {
                docs.push(pretty::str(": Promise<Awaited<"));
                docs.push(self.emit_type_expr(ret));
                docs.push(pretty::str(">>;\n"));
            }
        }

        let is_unit_return = func.return_type.as_ref().is_some_and(
            |rt| matches!(&rt.kind, TypeExprKind::Named { name, .. } if name == type_layout::TYPE_UNIT),
        );

        if !adoption && let Some(ret) = &func.return_type {
            docs.push(pretty::str(": "));
            let needs_promise_wrap = func.async_fn
                && !matches!(&ret.kind, TypeExprKind::Named { name, type_args, .. } if name == "Promise" && !type_args.is_empty());
            if needs_promise_wrap {
                docs.push(pretty::str("Promise<"));
                docs.push(self.emit_type_expr(ret));
                docs.push(pretty::str(">"));
            } else {
                docs.push(self.emit_type_expr(ret));
            }
        }

        docs.push(pretty::str(" "));
        if let Some(owner) = for_type.base_name().filter(|owner| {
            self.ctx
                .type_attrs
                .get(owner)
                .is_some_and(|attrs| attrs.class.is_some())
        }) {
            let instance = crate::parser::ast::params_have_self(&func.params);
            let target = if instance { "self" } else { owner.as_str() };
            let args = func
                .params
                .iter()
                .skip(usize::from(instance))
                .map(|param| param.name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            docs.push(pretty::str(format!(
                "{{ return {target}.{}({args}); }}",
                func.name
            )));
        } else {
            docs.push(self.emit_function_contents(func, is_unit_return, false));
        }

        pretty::concat(docs)
    }

    // ── Test Blocks ──────────────────────────────────────────────

    fn emit_test_block(&mut self, block: &TypedTestBlock) -> Document {
        if !self.ctx.test_mode {
            return pretty::nil();
        }

        let outer_bindings = std::mem::take(&mut self.projection_bindings);
        let mut inner = Vec::new();
        for stmt in &block.body {
            match stmt {
                TestStatement::Assert(expr, span) => {
                    let expr_doc = self.emit_expr(expr);
                    let expr_str = Self::doc_to_string(&expr_doc);
                    let message = format!("assertion failed at byte {}", span.start);
                    let comparison = match &expr.kind {
                        ExprKind::Binary {
                            left,
                            op:
                                op @ (BinOp::Eq
                                | BinOp::NotEq
                                | BinOp::Lt
                                | BinOp::Gt
                                | BinOp::LtEq
                                | BinOp::GtEq),
                            right,
                        } => {
                            let actual = Self::doc_to_string(&self.emit_expr(left));
                            let expected = Self::doc_to_string(&self.emit_expr(right));
                            let condition = Self::doc_to_string(&self.binary(
                                *op,
                                left,
                                right,
                                pretty::str("__tangi_actual"),
                                pretty::str("__tangi_expected"),
                            ));
                            let sensitive = self.ctx.resolution.sensitive_exprs.contains(&expr.id);
                            let actual_view = if sensitive {
                                "\"[REDACTED]\"".into()
                            } else {
                                self.inspection_expr_view("__tangi_actual", left)
                            };
                            let expected_view = if sensitive {
                                "\"[REDACTED]\"".into()
                            } else {
                                self.inspection_expr_view("__tangi_expected", right)
                            };
                            format!(
                                "((__tangi_actual, __tangi_expected) => {{ if (!({condition})) {{ const actual = {actual_view}; const expected = {expected_view}; throw Object.assign(new Error(\"{message}\" + \"; actual=\" + JSON.stringify(actual) + \"; expected=\" + JSON.stringify(expected)), {{ actual, expected }}); }} }})({actual}, {expected});"
                            )
                        }
                        _ => format!("if (!({expr_str})) {{ throw new Error(\"{message}\"); }}"),
                    };
                    inner.push(pretty::line());
                    inner.push(pretty::str(comparison));
                }
                TestStatement::Let(decl, _) => {
                    inner.push(pretty::line());
                    inner.push(self.emit_const(decl));
                }
                TestStatement::Expr(expr) => {
                    inner.push(pretty::line());
                    let expr_doc = self.emit_expr(expr);
                    inner.push(pretty::concat([
                        pretty::str("try { await ("),
                        expr_doc,
                        pretty::str(format!(
                            "); }} catch (cause) {{ throw Object.assign(new Error(String(cause), {{ cause }}), {{ __tangi_statement: {} }}); }}",
                            expr.span.start
                        )),
                    ]));
                }
            }
        }
        let declarations = self.take_projection_declarations();
        self.projection_bindings = outer_bindings;
        let inner = if let Some(declarations) = declarations {
            pretty::concat([pretty::line(), declarations, pretty::concat(inner)])
        } else {
            pretty::concat(inner)
        };

        let (signature, callback) = if block.params.is_empty() {
            (
                "()",
                pretty::concat([
                    pretty::str("async () => {"),
                    pretty::nest(2, inner),
                    pretty::line(),
                    pretty::str("}"),
                ]),
            )
        } else {
            (
                "(seed: number, runs: number)",
                self.emit_property_callback(block, inner),
            )
        };
        pretty::concat([
            pretty::str(format!(
                "(globalThis as unknown as {{ __tangi_register: (name: string, callback: {signature} => Promise<void>) => void }}).__tangi_register(\"{}\", ",
                escape_string(&block.name)
            )),
            callback,
            pretty::str(");"),
        ])
    }

    fn emit_property_callback(&mut self, block: &TypedTestBlock, inner: Document) -> Document {
        if self.generated_property_helper.is_none() {
            self.generated_property_helper = Some(self.fresh_capture_name());
        }
        let schemas = block
            .params
            .iter()
            .map(|p| self.ctx.resolution.property_schemas[&p.span].as_str())
            .collect::<Vec<_>>()
            .join(",");
        let params = block
            .params
            .iter()
            .map(|p| {
                format!(
                    "{}: {}",
                    p.name,
                    Self::doc_to_string(
                        &self
                            .emit_type_expr(p.type_ann.as_ref().expect("typed property parameter"))
                    )
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        let presentation = self.inspection_parameters_view("values", &block.params);
        let helper = self
            .generated_property_helper
            .as_deref()
            .expect("allocated helper");
        pretty::concat([
            pretty::str(format!("{helper}([{schemas}], async ({params}) => {{")),
            pretty::nest(2, inner),
            pretty::line(),
            pretty::str(format!("}}, (values: unknown[]) => {presentation})")),
        ])
    }

    // ── Type Declarations ────────────────────────────────────────

    pub(super) fn emit_variant_factory(
        &mut self,
        owner: &str,
        params: &[String],
        variant: &TypedVariant,
    ) -> Document {
        let mut docs = Vec::new();
        if !params.is_empty() {
            // TypeScript printers can strip a trailing comma, making <T> ambiguous in TSX.
            let trailing = if params.len() == 1 {
                " extends unknown"
            } else {
                ""
            };
            docs.push(pretty::str(format!("<{}{trailing}>", params.join(", "))));
        }
        docs.push(pretty::str("("));
        for (index, field) in variant.fields.iter().enumerate() {
            if index > 0 {
                docs.push(pretty::str(", "));
            }
            docs.push(pretty::str(format!("arg{index}: ")));
            docs.push(self.emit_type_expr(&field.type_ann));
        }
        docs.push(pretty::str(format!("): {owner}")));
        if !params.is_empty() {
            docs.push(pretty::str(format!("<{}>", params.join(", "))));
        }
        docs.push(pretty::str(format!(
            " => ({{ {TAG_FIELD}: \"{}\"",
            variant.name
        )));
        for (index, field) in variant.fields.iter().enumerate() {
            let name = field
                .name
                .clone()
                .unwrap_or_else(|| type_layout::positional_field_name(index, variant.fields.len()));
            docs.push(pretty::str(format!(
                ", {}: arg{index}",
                super::expression::property_key(&name)
            )));
        }
        docs.push(pretty::str(" })"));
        pretty::concat(docs)
    }

    fn emit_type_decl(&mut self, decl: &TypedTypeDecl) -> Document {
        if decl.attrs.class.is_some() {
            return self.emit_class_decl(decl);
        }
        let mut docs = vec![if decl.attrs.brand {
            self.emit_brand_decl(decl)
        } else if decl.opaque && decl.exported {
            self.emit_opaque_decl(decl)
        } else {
            self.emit_type_definition(decl)
        }];
        if matches!(decl.def, TypeDef::Record(_))
            || (!decl.opaque
                && !decl.attrs.brand
                && matches!(decl.def, TypeDef::Alias(_))
                && self
                    .ctx
                    .resolution
                    .factory_names
                    .get(&decl.name)
                    .is_some_and(|factory| {
                        self.ctx.resolution.constructor_factories.contains(factory)
                            && !factory.starts_with("__tangi_construct$")
                    }))
        {
            docs.push(pretty::line());
            docs.push(self.emit_struct_constructor(decl));
        }
        self.emit_type_members(decl, &mut docs);
        if decl.attrs.eq || decl.attrs.patch.is_some() {
            docs.push(pretty::line());
            docs.push(self.emit_derived_decl(decl));
        }
        pretty::concat(docs)
    }

    fn emit_type_definition(&mut self, decl: &TypedTypeDecl) -> Document {
        let mut docs = Vec::new();
        if decl.exported {
            docs.push(pretty::str("export "));
        }
        docs.push(pretty::str("type "));
        docs.push(pretty::str(&decl.name));

        if !decl.type_params.is_empty() {
            let params = decl.type_params.join(", ");
            docs.push(pretty::str(format!("<{params}>")));
        }

        docs.push(pretty::str(" = "));

        match &decl.def {
            TypeDef::Record(entries) => docs.push(self.emit_record_type_entries(entries)),
            TypeDef::Union(variants) => docs.push(self.emit_union_type(variants)),
            TypeDef::StringLiteralUnion(variants) => {
                docs.push(self.emit_string_literal_union_type(variants))
            }
            TypeDef::Alias(type_expr) => docs.push(self.emit_type_expr(type_expr)),
        }

        docs.push(pretty::str(";"));
        pretty::concat(docs)
    }

    fn emit_type_members(&mut self, decl: &TypedTypeDecl, docs: &mut Vec<Document>) {
        let ctx = self.ctx;
        if decl.exported && matches!(decl.def, TypeDef::Record(_)) && !decl.opaque {
            if let Some(methods) = ctx.public_methods.get(&decl.name) {
                // A namespace binding cannot be named `new`. Export aliases
                // for the static surface and assign the same methods at runtime.
                docs.push(pretty::str(format!(
                    "\nexport declare namespace {} {{",
                    decl.name
                )));
                for (method, implementation) in methods {
                    docs.push(pretty::str(format!("\n  const ${method}: typeof {implementation}; export {{ ${method} as {method} }};")));
                }
                docs.push(pretty::str(format!(
                    "\n}}\nglobalThis.Object.assign({}, {{",
                    decl.name
                )));
                for (method, implementation) in methods {
                    docs.push(pretty::str(format!("\n  {method}: {implementation},")));
                }
                docs.push(pretty::str("\n});"));
            }
        }
        if (decl.exported || decl.attrs.eq)
            && !decl.opaque
            && let TypeDef::Union(variants) = &decl.def
        {
            let export = if decl.exported { "export " } else { "" };
            docs.push(pretty::str(format!("\n{export}const {} = {{", decl.name)));
            if decl.attrs.eq {
                docs.push(self.emit_enum_eq(decl));
            }
            for variant in variants {
                docs.push(pretty::str(format!("\n  {}: ", variant.name)));
                if variant.fields.is_empty() {
                    docs.push(pretty::str(format!(
                        "{{ {TAG_FIELD}: \"{}\" }} as const,",
                        variant.name
                    )));
                    continue;
                }
                docs.push(self.emit_variant_factory(&decl.name, &decl.type_params, variant));
                docs.push(pretty::str(","));
            }
            if let Some(methods) = ctx.public_methods.get(&decl.name) {
                for (method, implementation) in methods {
                    docs.push(pretty::str(format!("\n  {method}: {implementation},")));
                }
            }
            docs.push(pretty::str("\n};"));
        }
        if let Some(fields) = ctx.record_default_helpers.get(&decl.name) {
            docs.push(pretty::str(format!(
                "\nexport const {} = {{",
                crate::desugar::defaults_name(&decl.name)
            )));
            for field in fields {
                let Some(value) = &field.default else {
                    continue;
                };
                let (declarations, body) =
                    self.in_projection_scope(|generator| generator.emit_expr(value));
                let parameters = if crate::desugar::default_uses_self(value) {
                    let generics = if decl.type_params.is_empty() {
                        String::new()
                    } else {
                        format!("<{}>", decl.type_params.join(", "))
                    };
                    format!("{generics}(self: {}{generics})", decl.name)
                } else {
                    "()".to_owned()
                };
                docs.push(pretty::str(format!(
                    "\n  {}: {parameters} => {{ ",
                    super::expression::property_key(&field.name)
                )));
                if let Some(declarations) = declarations {
                    docs.push(declarations);
                }
                docs.push(pretty::str("return "));
                docs.push(body);
                docs.push(pretty::str("; },"));
            }
            docs.push(pretty::str("\n};"));
        }
    }

    pub(super) fn emit_record_type_entries(&mut self, entries: &[TypedRecordEntry]) -> Document {
        let spreads: Vec<&TypedRecordSpread> =
            entries.iter().filter_map(|e| e.as_spread()).collect();
        let fields: Vec<&TypedRecordField> = entries.iter().filter_map(|e| e.as_field()).collect();

        let mut docs = Vec::new();
        for (i, spread) in spreads.iter().enumerate() {
            if let Some(type_expr) = &spread.type_expr {
                docs.push(self.emit_type_expr(type_expr));
            } else {
                docs.push(pretty::str(&spread.type_name));
            }
            if !fields.is_empty() || i < spreads.len() - 1 {
                docs.push(pretty::str(" & "));
            }
        }

        if !fields.is_empty() || spreads.is_empty() {
            docs.push(self.emit_record_type_fields(&fields));
        }

        pretty::concat(docs)
    }

    fn emit_record_type_fields(&mut self, fields: &[&TypedRecordField]) -> Document {
        let mut docs = vec![pretty::str("{ ")];
        for (i, field) in fields.iter().enumerate() {
            if i > 0 {
                docs.push(pretty::str("; "));
            }
            let (annotation, readonly) = Self::field_annotation(&field.type_ann);
            if readonly {
                docs.push(pretty::str("readonly "));
            }
            docs.push(pretty::str(&field.name));
            if self.optional_field(annotation)
                || field
                    .default
                    .as_ref()
                    .is_some_and(|default| matches!(default.kind, ExprKind::Unchanged))
            {
                docs.push(pretty::str("?"));
            }
            docs.push(pretty::str(": "));
            docs.push(self.emit_type_expr(annotation));
        }
        docs.push(pretty::str(" }"));
        pretty::concat(docs)
    }

    pub(super) fn emit_record_type(&mut self, fields: &[TypedRecordField]) -> Document {
        let refs: Vec<&TypedRecordField> = fields.iter().collect();
        self.emit_record_type_fields(&refs)
    }

    pub(super) fn emit_union_type(&mut self, variants: &[TypedVariant]) -> Document {
        let mut docs = Vec::new();
        for (i, variant) in variants.iter().enumerate() {
            if i > 0 {
                docs.push(pretty::str(" | "));
            }
            if variant.fields.is_empty() {
                docs.push(pretty::str(format!(
                    "{{ {TAG_FIELD}: \"{}\" }}",
                    variant.name
                )));
            } else {
                let mut s = format!("{{ {TAG_FIELD}: \"{}\"", variant.name);
                for (fi, field) in variant.fields.iter().enumerate() {
                    s.push_str("; ");
                    if let Some(name) = &field.name {
                        s.push_str(name);
                    } else {
                        s.push_str(&type_layout::positional_field_name(
                            fi,
                            variant.fields.len(),
                        ));
                    }
                    s.push_str(": ");
                    let type_doc = self.emit_type_expr(&field.type_ann);
                    s.push_str(&Self::doc_to_string(&type_doc));
                }
                s.push_str(" }");
                docs.push(pretty::str(s));
            }
        }
        pretty::concat(docs)
    }

    #[allow(clippy::unused_self)]
    pub(super) fn emit_string_literal_union_type(&self, variants: &[String]) -> Document {
        let parts: Vec<String> = variants
            .iter()
            .map(|v| format!("\"{}\"", escape_string(v)))
            .collect();
        pretty::str(parts.join(" | "))
    }

    pub(super) fn resolve_for_import_names(&self, decl: &ImportDecl) -> Vec<String> {
        let mut names = Vec::new();
        if let Some(resolved) = self.ctx.resolved_imports.get(&decl.source) {
            for for_spec in &decl.for_specifiers {
                for block in &resolved.for_blocks {
                    // A trait impl arrives through the trait or the type, not
                    // through `for X`. `checker::imports` skips it here too.
                    if block.trait_name.is_some() {
                        continue;
                    }
                    let base_type_name = match &block.type_name.kind {
                        TypeExprKind::Named { name, .. } => name.clone(),
                        _ => continue,
                    };
                    if base_type_name == for_spec.type_name {
                        for func in &block.functions {
                            if block.exports(func) {
                                names.push(for_block_fn_name(&block.type_name, &func.name));
                            }
                        }
                    }
                }
            }
        }
        names
    }

    /// The import specifiers that name a trait.
    ///
    /// A trait has no runtime form and no TypeScript type, so the emitted
    /// import must drop the name. `import { Discountable } from "./types"`
    /// named a member `types.ts` never exports, and TypeScript reported
    /// TS2305 on every such line (#1495).
    ///
    /// The name still does work in Tangi: `checker::imports` activates every
    /// `impl Discountable for T` block in that module. The methods those
    /// blocks emit come in through `resolve_type_method_import_names`.
    pub(super) fn trait_import_names(&self, decl: &ImportDecl) -> HashSet<String> {
        let Some(resolved) = self.ctx.resolved_imports.get(&decl.source) else {
            return HashSet::new();
        };

        decl.specifiers
            .iter()
            .filter(|spec| {
                resolved.trait_decls.iter().any(|t| t.name == spec.name)
                    && !resolved.type_decls.iter().any(|t| t.name == spec.name)
                    && !resolved.function_decls.iter().any(|f| f.name == spec.name)
                    && !resolved.const_names.contains(&spec.name)
            })
            .map(|spec| spec.name.clone())
            .collect()
    }

    /// Methods activated by importing their receiver type or implemented trait.
    /// This includes ordinary for-blocks as well as trait implementations.
    /// A name the file declares itself is left out. TypeScript reports a
    /// duplicate identifier for a local declaration and an import of one
    /// name.
    pub(super) fn resolve_type_method_import_names(&self, decl: &ImportDecl) -> Vec<String> {
        let Some(resolved) = self.ctx.resolved_imports.get(&decl.source) else {
            return Vec::new();
        };

        let mut names: Vec<String> = Vec::new();
        for block in &resolved.for_blocks {
            let Some(type_name) = for_block_base_type_name(&block.type_name) else {
                continue;
            };
            let activated = decl.specifiers.iter().any(|spec| {
                spec.name == type_name || block.trait_name.as_ref() == Some(&spec.name)
            });
            if !activated {
                continue;
            }
            for func in &block.functions {
                let name = for_block_fn_name(&block.type_name, &func.name);
                if self.ctx.local_for_block_fn_names.contains(&name) {
                    continue;
                }
                if !names.contains(&name) {
                    names.push(name);
                }
            }
        }
        names
    }

    /// Factory `__make` functions for imported types that have a trait impl.
    /// The factory lives in the impl module and wraps the data with bound
    /// methods; consumers need it in scope when they construct the type
    /// (via `T(field: value)` syntax) so the returned object carries the
    /// trait methods.
    pub(super) fn resolve_factory_import_names(&self, decl: &ImportDecl) -> Vec<String> {
        let Some(resolved) = self.ctx.resolved_imports.get(&decl.source) else {
            return Vec::new();
        };
        let mut names = Vec::new();
        for spec in &decl.specifiers {
            if let Some(factory) = resolved.record_factories.get(&spec.name) {
                let local = format!("{}__make", spec.alias.as_ref().unwrap_or(&spec.name));
                names.push(if *factory == local {
                    local
                } else {
                    format!("{factory} as {local}")
                });
            }
        }
        names
    }
}

// A temporary without a contextual type widens discriminants before the
// surrounding call or return can check them. Preserve only literal-bearing shapes.
fn needs_literal_context(ty: &Type) -> bool {
    match ty {
        Type::StringLiteral(_) | Type::BoolLiteral(_) | Type::NumberLiteral(_) => true,
        Type::TsUnion(parts) | Type::Tuple(parts) => parts.iter().any(needs_literal_context),
        Type::Record(fields) => fields.iter().any(|(_, field)| needs_literal_context(field)),
        Type::Array(inner) => needs_literal_context(inner),
        _ => false,
    }
}

impl TypeScriptGenerator<'_> {
    fn emit_control_flow_binding(&self, name: &str, ty: &crate::checker::Type) -> Document {
        let annotation = if needs_literal_context(ty) {
            self.callback_input(ty).map(|ty| format!(": {ty}"))
        } else {
            None
        }
        .unwrap_or_default();
        pretty::str(format!("let {name}{annotation};"))
    }

    fn emit_control_flow_capture(
        &mut self,
        name: &str,
        value: &crate::parser::ast::TypedExpr,
    ) -> Document {
        // Lifting an argument removes its call-site context. Keep the checked
        // callable signature on the captured binding.
        let annotation = if matches!(
            value.kind,
            ExprKind::Arrow { .. } | ExprKind::DotShorthand { .. }
        ) || needs_literal_context(&value.ty)
        {
            self.callback_input(&value.ty).map(|ty| format!(": {ty}"))
        } else {
            None
        }
        .unwrap_or_default();
        pretty::concat([
            pretty::str(format!("const {name}{annotation} = ")),
            self.emit_expr(value),
            pretty::str(";"),
        ])
    }

    /// Emit structured control flow in the enclosing function, never an IIFE.
    fn emit_fallible_if(
        &mut self,
        name: &str,
        ty: &crate::checker::Type,
        branches: &[(
            crate::lowering::returns::Plan,
            crate::lowering::returns::Plan,
        )],
        otherwise: &crate::lowering::returns::Plan,
    ) -> Document {
        let label = format!("{name}$if");
        let mut statements = Vec::new();
        // A selected branch exits the labeled block. Keep the chain flat in
        // both the return plan and document tree, including condition plans.
        for (condition, body) in branches {
            statements.extend([
                pretty::line(),
                self.emit_return_plan(condition),
                pretty::str("if ("),
                self.emit_if_body(&condition.value),
                pretty::str(") {"),
                pretty::nest(
                    2,
                    pretty::concat([
                        pretty::line(),
                        self.emit_return_plan(body),
                        pretty::str(format!("{name} = ")),
                        self.emit_if_body(&body.value),
                        pretty::str(format!("; break {label};")),
                    ]),
                ),
                pretty::line(),
                pretty::str("}"),
            ]);
        }
        statements.extend([
            pretty::line(),
            self.emit_return_plan(otherwise),
            pretty::str(format!("{name} = ")),
            self.emit_if_body(&otherwise.value),
            pretty::str(";"),
        ]);
        pretty::concat([
            self.emit_control_flow_binding(name, ty),
            pretty::line(),
            pretty::str(format!("{label}: {{")),
            pretty::nest(2, pretty::concat(statements)),
            pretty::line(),
            pretty::str("}"),
        ])
    }

    /// Consume the final control-flow result directly in the return position.
    /// Nested plans are already lowered: do not feed them back to Returns.
    pub(super) fn emit_return_tail_plan(
        &mut self,
        plan: &crate::lowering::returns::Plan,
    ) -> Document {
        use crate::lowering::returns::Step;
        let outer_context =
            std::mem::replace(&mut self.capture_context, CaptureContext::ControlFlow);
        let tail = plan.steps.last().filter(|step| {
            let (Step::If { name, .. } | Step::Match { name, .. } | Step::Scope { name, .. }) =
                step
            else {
                return false;
            };
            plan.value.id == crate::parser::ast::ExprId::SYNTHETIC
                && matches!(&plan.value.kind, ExprKind::Identifier(value) if value == name)
        });
        let prefix_len = plan.steps.len() - usize::from(tail.is_some());
        let mut docs = Vec::new();
        docs.push(self.emit_return_steps(&plan.steps[..prefix_len]));
        match tail {
            Some(Step::If {
                branches,
                otherwise,
                ..
            }) => {
                self.append_return_tail_branches(branches, otherwise, &mut docs);
            }
            Some(Step::Match { subject, arms, .. }) => {
                for arm in arms {
                    let (condition, bindings) = self.emit_pattern(subject, &arm.original.pattern);
                    let mut body = Vec::new();
                    for (binding, access) in bindings {
                        body.extend([
                            pretty::str(format!("const {binding} = {access};")),
                            pretty::line(),
                        ]);
                    }
                    if let Some(guard) = &arm.guard {
                        body.extend([
                            self.emit_return_plan(guard),
                            pretty::str("if ("),
                            self.emit_expr(&guard.value),
                            pretty::str(") {"),
                            pretty::nest(
                                2,
                                pretty::concat([
                                    pretty::line(),
                                    self.emit_return_tail_plan(&arm.body),
                                ]),
                            ),
                            pretty::line(),
                            pretty::str("}"),
                        ]);
                    } else {
                        body.push(self.emit_return_tail_plan(&arm.body));
                    }
                    if matches!(
                        arm.original.pattern.kind,
                        crate::parser::ast::PatternKind::Wildcard
                            | crate::parser::ast::PatternKind::Binding(_)
                    ) {
                        docs.push(pretty::str("{"));
                    } else {
                        docs.extend([pretty::str("if ("), condition, pretty::str(") {")]);
                    }
                    docs.extend([
                        pretty::nest(2, pretty::concat([pretty::line(), pretty::concat(body)])),
                        pretty::line(),
                        pretty::str("}"),
                        pretty::line(),
                    ]);
                }
                if !arms.last().is_some_and(|arm| {
                    arm.guard.is_none()
                        && matches!(
                            arm.original.pattern.kind,
                            crate::parser::ast::PatternKind::Wildcard
                                | crate::parser::ast::PatternKind::Binding(_)
                        )
                }) {
                    docs.push(self.match_failure("Non-exhaustive match"));
                }
            }
            Some(Step::Scope { body, .. }) => docs.extend([
                pretty::str("{"),
                pretty::nest(
                    2,
                    pretty::concat([pretty::line(), self.emit_return_tail_plan(body)]),
                ),
                pretty::line(),
                pretty::str("}"),
            ]),
            _ => docs.push(self.emit_to(&plan.value, super::control_flow::Destination::Return)),
        }
        self.capture_context = outer_context;
        pretty::concat(docs)
    }

    fn append_return_tail_branches(
        &mut self,
        branches: &[(
            crate::lowering::returns::Plan,
            crate::lowering::returns::Plan,
        )],
        otherwise: &crate::lowering::returns::Plan,
        docs: &mut Vec<Document>,
    ) {
        for (condition, body) in branches {
            docs.extend([
                self.emit_return_plan(condition),
                pretty::str("if ("),
                self.emit_if_body(&condition.value),
                pretty::str(") {"),
                pretty::nest(
                    2,
                    pretty::concat([pretty::line(), self.emit_return_tail_plan(body)]),
                ),
                pretty::line(),
                pretty::str("}"),
                pretty::line(),
            ]);
        }
        docs.push(Self::function_block(
            None,
            pretty::concat([pretty::line(), self.emit_return_tail_plan(otherwise)]),
        ));
    }

    pub(super) fn emit_return_plan(&mut self, plan: &crate::lowering::returns::Plan) -> Document {
        self.emit_return_steps(&plan.steps)
    }

    fn emit_exception_plan_block(
        &mut self,
        plan: &crate::lowering::returns::Plan,
        target: Option<&str>,
    ) -> Document {
        let statements = self.emit_return_plan(plan);
        let dest = target.map_or(
            super::control_flow::Destination::Discard,
            super::control_flow::Destination::Assign,
        );
        let value = self.emit_to(&plan.value, dest);
        Self::function_block(None, pretty::concat([pretty::line(), statements, value]))
    }

    fn emit_return_short_circuit(
        &mut self,
        name: &str,
        left: &TypedExpr,
        op: BinOp,
        right: &crate::lowering::returns::Plan,
        docs: &mut Vec<Document>,
    ) {
        let statements = self.emit_return_plan(right);
        let value = self.emit_expr(&right.value);
        docs.push(pretty::concat([
            pretty::str(format!("let {name} = ")),
            self.emit_expr(left),
            pretty::str(";"),
            pretty::line(),
            pretty::str(format!(
                "if ({}{name}) {{",
                if op == crate::parser::ast::BinOp::Or {
                    "!"
                } else {
                    ""
                }
            )),
            pretty::nest(
                2,
                pretty::concat([
                    pretty::line(),
                    statements,
                    pretty::line(),
                    pretty::str(format!("{name} = ")),
                    value,
                    pretty::str(";"),
                ]),
            ),
            pretty::line(),
            pretty::str("}"),
        ]));
    }

    fn emit_return_try(
        &mut self,
        binding: (&str, &Type),
        body: &crate::lowering::returns::Plan,
        catch: Option<&(Option<String>, crate::lowering::returns::Plan)>,
        finally: Option<&crate::lowering::returns::Plan>,
        docs: &mut Vec<Document>,
    ) {
        let (name, ty) = binding;
        docs.push(self.emit_control_flow_binding(name, ty));
        docs.push(pretty::line());
        docs.push(pretty::str("try "));
        docs.push(self.emit_exception_plan_block(body, Some(name)));
        if let Some((binding, handler)) = catch {
            docs.push(pretty::str(match binding {
                Some(binding) => format!(" catch ({}) ", self.binding_name(binding)),
                None => " catch ".to_owned(),
            }));
            docs.push(self.emit_exception_plan_block(handler, Some(name)));
        }
        if let Some(cleanup) = finally {
            docs.push(pretty::str(" finally "));
            docs.push(self.emit_exception_plan_block(cleanup, None));
        }
    }

    fn emit_return_steps(&mut self, steps: &[crate::lowering::returns::Step]) -> Document {
        use crate::lowering::returns::Step;
        let outer_context =
            std::mem::replace(&mut self.capture_context, CaptureContext::ControlFlow);
        let mut docs = Vec::new();
        for step in steps {
            match step {
                Step::While { condition, body } => {
                    let mut parts = vec![self.emit_return_plan(condition)];
                    parts.extend([
                        pretty::str("if (!("),
                        self.emit_expr(&condition.value),
                        pretty::str(")) break;"),
                        pretty::line(),
                        self.emit_exception_plan_block(body, None),
                    ]);
                    docs.extend([
                        pretty::str("while (true) "),
                        Self::function_block(
                            None,
                            pretty::concat([pretty::line(), pretty::concat(parts)]),
                        ),
                    ]);
                }
                Step::Loop { name, ty, body } => {
                    docs.extend([
                        self.emit_control_flow_binding(name, ty),
                        pretty::line(),
                        pretty::str("while (true) "),
                        self.emit_exception_plan_block(body, None),
                    ]);
                }
                Step::Break { result, value } => {
                    if let Some(result) = result {
                        docs.extend([
                            pretty::str(format!("{result} = ")),
                            self.emit_expr(value),
                            pretty::str(";"),
                            pretty::line(),
                        ]);
                    } else if !matches!(value.kind, ExprKind::Unit) {
                        docs.extend([self.emit_expr(value), pretty::str(";"), pretty::line()]);
                    }
                    docs.push(pretty::str("break;"));
                }
                Step::Continue => docs.push(pretty::str("continue;")),
                Step::For {
                    bindings,
                    iterable,
                    body,
                    is_async,
                } => {
                    let binding = if bindings.len() == 1 {
                        bindings[0].clone()
                    } else {
                        format!("[{}]", bindings.join(", "))
                    };
                    docs.push(pretty::concat([
                        pretty::str(format!(
                            "for {}(const {binding} of ",
                            if *is_async { "await " } else { "" }
                        )),
                        self.emit_expr(iterable),
                        pretty::str(") "),
                        self.emit_exception_plan_block(body, None),
                    ]));
                }
                Step::Bind { name, value } => {
                    docs.push(self.emit_control_flow_capture(name, value));
                }
                Step::Callable {
                    name,
                    value,
                    inputs,
                } => {
                    docs.push(pretty::concat([
                        pretty::str(format!("const {name} = ")),
                        self.emit_callable_inputs(None, value, &[], true, inputs.len(), &|slot| {
                            inputs[slot].as_deref()
                        }),
                        pretty::str(";"),
                    ]));
                }
                Step::Unwrap {
                    name,
                    value,
                    binding,
                } => {
                    self.emit_unwrap(name, binding.as_deref().unwrap_or(name), value, &mut docs);
                }
                Step::Item(item) => docs.push(self.emit_item(item)),
                Step::Try {
                    name,
                    ty,
                    body,
                    catch,
                    finally,
                } => {
                    self.emit_return_try(
                        (name, ty),
                        body,
                        catch.as_ref(),
                        finally.as_deref(),
                        &mut docs,
                    );
                }
                Step::Scope { name, body } => {
                    docs.push(self.emit_return_scope(name, body));
                }
                Step::ShortCircuit {
                    name,
                    left,
                    op,
                    right,
                } => {
                    self.emit_return_short_circuit(name, left, *op, right, &mut docs);
                }
                Step::If {
                    name,
                    ty,
                    branches,
                    otherwise,
                } => {
                    docs.push(self.emit_fallible_if(name, ty, branches, otherwise));
                }
                Step::Match {
                    name,
                    ty,
                    subject,
                    arms,
                } => {
                    self.emit_fallible_match(name, ty, subject, arms, &mut docs);
                }
            }
            docs.push(pretty::line());
        }
        self.capture_context = outer_context;
        pretty::concat(docs)
    }

    fn emit_return_scope(&mut self, name: &str, body: &crate::lowering::returns::Plan) -> Document {
        let statements = self.emit_return_plan(body);
        let value = self.emit_to(&body.value, Destination::Assign(name));
        pretty::concat([
            self.emit_control_flow_binding(name, &body.value.ty),
            pretty::line(),
            pretty::str("{"),
            pretty::nest(
                2,
                pretty::concat([pretty::line(), statements, pretty::line(), value]),
            ),
            pretty::line(),
            pretty::str("}"),
        ])
    }

    fn emit_unwrap(
        &mut self,
        carrier: &str,
        name: &str,
        value: &crate::parser::ast::TypedExpr,
        docs: &mut Vec<Document>,
    ) {
        if value.ty.is_option() {
            docs.push(pretty::concat([
                pretty::str(format!("const {name} = ")),
                self.emit_expr(value),
                pretty::str(";"),
                pretty::line(),
                pretty::str(format!("if ({name} === undefined) return undefined;")),
            ]));
            return;
        }
        // A compiler-owned reference cannot be rebound by a user getter. Other
        // expressions, including source identifiers, must be evaluated once.
        let captured = value.id == crate::parser::ast::ExprId::SYNTHETIC
            && matches!(value.kind, ExprKind::Identifier(_));
        if captured {
            docs.push(pretty::concat([
                pretty::str("if (!"),
                self.emit_expr(value),
                pretty::str(".ok) return "),
                self.emit_expr(value),
                pretty::str(";"),
                pretty::line(),
                pretty::str(format!("const {name} = ")),
                self.emit_expr(value),
                pretty::str(".value;"),
            ]));
        } else {
            let result = format!("{carrier}$result");
            docs.push(pretty::concat([
                pretty::str(format!("const {result} = ")),
                self.emit_expr(value),
                pretty::str(";"),
                pretty::line(),
                pretty::str(format!("if (!{result}.ok) return {result};")),
                pretty::line(),
                pretty::str(format!("const {name} = {result}.value;")),
            ]));
        }
    }

    fn emit_fallible_match(
        &mut self,
        name: &str,
        ty: &crate::checker::Type,
        subject: &crate::parser::ast::TypedExpr,
        arms: &[crate::lowering::returns::Arm],
        docs: &mut Vec<Document>,
    ) {
        let label = format!("{name}$match");
        let mut arm_docs = Vec::new();
        for arm in arms {
            let (condition, bindings) = self.emit_pattern(subject, &arm.original.pattern);
            let mut body = Vec::new();
            for (binding, access) in bindings {
                body.push(pretty::str(format!("const {binding} = {access};")));
                body.push(pretty::line());
            }
            if let Some(guard) = &arm.guard {
                body.push(self.emit_return_plan(guard));
                body.push(pretty::line());
                body.push(pretty::str("if ("));
                body.push(self.emit_expr(&guard.value));
                body.push(pretty::str(") {"));
                body.push(pretty::line());
            }
            body.push(self.emit_return_plan(&arm.body));
            body.push(pretty::line());
            body.push(pretty::str(format!("{name} = ")));
            body.push(self.emit_expr(&arm.body.value));
            body.push(pretty::str(format!("; break {label};")));
            if arm.guard.is_some() {
                body.push(pretty::line());
                body.push(pretty::str("}"));
            }
            arm_docs.push(pretty::line());
            if matches!(
                arm.original.pattern.kind,
                crate::parser::ast::PatternKind::Wildcard
                    | crate::parser::ast::PatternKind::Binding(_)
            ) {
                arm_docs.push(pretty::str("{"));
            } else {
                arm_docs.extend([pretty::str("if ("), condition, pretty::str(") {")]);
            }
            arm_docs.push(pretty::nest(
                2,
                pretty::concat([pretty::line(), pretty::concat(body)]),
            ));
            arm_docs.push(pretty::line());
            arm_docs.push(pretty::str("}"));
        }
        if !arms.last().is_some_and(|arm| {
            arm.guard.is_none()
                && matches!(
                    arm.original.pattern.kind,
                    crate::parser::ast::PatternKind::Wildcard
                        | crate::parser::ast::PatternKind::Binding(_)
                )
        }) {
            arm_docs.push(pretty::line());
            arm_docs.push(self.match_failure("Non-exhaustive match"));
        }
        docs.push(pretty::concat([
            self.emit_control_flow_binding(name, ty),
            pretty::line(),
            pretty::str(format!("{label}: {{")),
            pretty::nest(2, pretty::concat(arm_docs)),
            pretty::line(),
            pretty::str("}"),
        ]));
    }
}
