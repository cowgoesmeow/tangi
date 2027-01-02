use super::{
    Checker, Diagnostic, ErrorCode, RecordEntry, RecordField, Span, Type, TypeDecl, TypeDef,
    TypeExpr, TypeExprKind, TypeInfo, interop,
};

#[cfg(test)]
mod recursive_alias_tests {
    use super::*;
    use crate::{diagnostic::Severity, parser::Parser, resolve::ResolvedImports};

    fn program(source: &str) -> super::super::Program {
        Parser::new(source).parse_program().expect("valid syntax")
    }

    #[test]
    fn generic_branching_expansion_has_a_structural_budget() {
        for (fields, depth) in [("left: T, right: T", 25), ("a: T, b: T, c: T, d: T", 10)] {
            let mut nested = "number".to_string();
            for _ in 0..depth {
                nested = format!("Branch<{nested}>");
            }
            let ast = program(&format!(
                "type Branch<T> = {{ {fields} }}\nfn identity(value: {nested}): {nested} {{ value }}\nconst bad: number = \"wrong\""
            ));
            let diagnostics = Checker::new().check(&ast);
            assert!(
                diagnostics
                    .iter()
                    .any(|d| d.message.contains("structural complexity budget")),
                "{diagnostics:?}"
            );
            assert!(
                diagnostics
                    .iter()
                    .any(|d| d.message.contains("number") && d.message.contains("wrong")),
                "{diagnostics:?}"
            );
        }
        let ast = program(
            "type Pair<T> = { left: T, right: T }\nfn identity(value: Pair<Pair<Pair<number>>>): Pair<Pair<Pair<number>>> { value }\nconst bad: Pair<number> = { left: \"wrong\", right: 1 }",
        );
        let diagnostics = Checker::new().check(&ast);
        assert!(
            !diagnostics
                .iter()
                .any(|d| d.message.contains("complexity budget")),
            "{diagnostics:?}"
        );
        assert!(
            diagnostics
                .iter()
                .any(|d| d.message.contains("number") && d.message.contains("wrong")),
            "{diagnostics:?}"
        );
    }

    #[test]
    fn generic_record_parameters_are_scoped_and_instantiated() {
        let ast = program(
            "type Box<T> = { value: T }\nconst good: Box<string> = { value: \"ok\" }\nconst bad: Box<number> = { value: \"wrong\" }\nconst leaked: T = 1",
        );
        let diagnostics = Checker::new().check(&ast);
        assert!(
            diagnostics
                .iter()
                .any(|d| d.message.contains("unknown type `T`"))
        );
        assert!(
            diagnostics
                .iter()
                .any(|d| d.message.contains("number") && d.message.contains("wrong"))
        );
        assert!(
            !diagnostics
                .iter()
                .any(|d| d.span.start < 36 && d.severity == Severity::Error),
            "{diagnostics:?}"
        );
    }

    #[test]
    fn recursive_generic_fields_preserve_the_outer_payload_type() {
        let ast = program(
            "struct Node<T> { value: T, children: Array<Node<T>> }\n\
             export fn read(node: Node<string>): string { node.value }\n\
             export fn wrong(node: Node<number>): string { node.value }",
        );
        let diagnostics = Checker::new().check(&ast);
        let errors: Vec<_> = diagnostics
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .collect();
        assert_eq!(errors.len(), 1, "{diagnostics:?}");
        assert!(
            errors[0].span.start >= ast.items[2].span.start,
            "{errors:?}"
        );
        assert!(errors[0].message.contains("number"), "{errors:?}");
    }

    #[test]
    fn recursive_aliases_are_rejected_before_identity_inference() {
        for source in [
            "type Tree = Array<Tree>\nfn identity(x: Tree): Tree { x }",
            "type A = Array<B>\ntype B = A\nfn identity(x: A): A { x }",
            "type Grow<T> = Array<Grow<Array<T>>>\nfn identity(x: Grow<number>): Grow<number> { x }",
            "type Callback = (Callback) -> number",
            "type Tree = { children: Array<Tree> }",
        ] {
            let ast = program(source);
            let diagnostics = Checker::new().check(&ast);
            let errors: Vec<_> = diagnostics
                .iter()
                .filter(|d| d.severity == Severity::Error)
                .collect();
            assert!(!errors.is_empty(), "{source}");
            for error in errors {
                assert_eq!(error.code.as_deref(), Some(ErrorCode::TypeMismatch.code()));
                assert!(error.message.contains("recursive type alias"), "{error:?}");
            }
        }
    }

    #[test]
    fn recursive_alias_diagnostic_anchors_the_rhs() {
        let ast = program("type Tree = Array<Tree>");
        let super::super::ItemKind::TypeDecl(decl) = &ast.items[0].kind else {
            panic!("type declaration");
        };
        let TypeDef::Alias(rhs) = &decl.def else {
            panic!("alias")
        };
        let diagnostics = Checker::new().check(&ast);
        assert_eq!(diagnostics[0].span, rhs.span);
    }

    #[test]
    fn imported_recursive_alias_anchors_the_import_not_foreign_offsets() {
        let dependency = program("export type Tree = Array<Tree>");
        let super::super::ItemKind::TypeDecl(decl) = &dependency.items[0].kind else {
            panic!("type declaration");
        };
        let ast = program(
            "import { Tree as Forest } from \"./tree\"\nfn identity(x: Forest): Forest { x }",
        );
        let mut resolved = ResolvedImports::default();
        resolved.type_decls.push(decl.clone());
        let checker = Checker::with_imports(std::collections::HashMap::from([(
            "./tree".to_string(),
            resolved,
        )]));
        let diagnostics = checker.check(&ast);
        assert_eq!(
            diagnostics[0].code.as_deref(),
            Some(ErrorCode::TypeMismatch.code())
        );
        assert_eq!(diagnostics[0].span, ast.items[0].span);
    }

    #[test]
    fn generic_nesting_and_nominal_recursion_are_not_alias_cycles() {
        for source in [
            "type Identity<T> = T\ntype Nested = Identity<Identity<number>>",
            "type List<T> = Array<T>\ntype Nested = List<List<number>>",
            "struct Node { children: Array<Node> }\ntype Tree = Node",
            "enum Tree { Leaf, Branch(Tree) }",
            "type T = number\ntype Box<T> = Array<T>",
        ] {
            let ast = program(source);
            let mut checker = Checker::new();
            assert!(!checker.reject_recursive_aliases(&ast), "{source}");
            assert!(checker.problems.is_empty(), "{source}");
        }
    }
}

fn alias_references<'a>(ty: &'a TypeExpr, params: &[String], names: &mut Vec<&'a str>) {
    match &ty.kind {
        TypeExprKind::Named {
            name, type_args, ..
        } => {
            if !params.contains(name) {
                names.push(name);
            }
            for arg in type_args {
                alias_references(arg, params, names);
            }
        }
        TypeExprKind::Record(fields) => {
            for field in fields {
                alias_references(&field.type_ann, params, names);
            }
        }
        TypeExprKind::Function {
            params: fields,
            return_type,
            ..
        } => {
            for field in fields {
                alias_references(&field.type_ann, params, names);
            }
            alias_references(return_type, params, names);
        }
        TypeExprKind::Array(inner) => alias_references(inner, params, names),
        TypeExprKind::Tuple(parts) | TypeExprKind::Intersection(parts) => {
            for part in parts {
                alias_references(part, params, names);
            }
        }
        TypeExprKind::StringLiteral(_) | TypeExprKind::TypeOf(_) => {}
    }
}

impl Checker {
    /// Reject transparent cycles before any imported signature or local value
    /// can cause the environment to expand them. Nominal definitions terminate
    /// this graph: recursive records and sums retain their identity.
    pub(crate) fn reject_recursive_aliases(&mut self, program: &super::Program) -> bool {
        use std::collections::{HashMap, HashSet};

        let mut groups = Vec::new();
        // Use the importing statement's span, never a foreign file's offsets.
        for item in &program.items {
            if let super::ItemKind::Import(import) = &item.kind
                && let Some(resolved) = self.resolved_imports.get(&import.source)
            {
                groups.push(
                    resolved
                        .type_decls
                        .iter()
                        .map(|decl| (decl, item.span))
                        .collect::<Vec<_>>(),
                );
            }
        }
        let mut declarations = Vec::new();
        for item in &program.items {
            if let super::ItemKind::TypeDecl(decl) = &item.kind {
                let anchor = match &decl.def {
                    TypeDef::Alias(rhs) => rhs.span,
                    _ => item.span,
                };
                declarations.push((decl, anchor));
            }
        }
        groups.push(declarations);
        let mut errors = Vec::new();
        // Imported modules keep their own type namespace. A local declaration
        // with the same spelling must not hide a cycle in a dependency.
        for declarations in &groups {
            let mut graph = HashMap::new();
            for (decl, _) in declarations {
                let mut edges = Vec::new();
                if let TypeDef::Alias(rhs) = &decl.def {
                    alias_references(rhs, &decl.type_params, &mut edges);
                }
                graph.insert(decl.name.as_str(), edges);
            }
            let mut reported = HashSet::new();
            for (decl, anchor) in declarations {
                if !matches!(decl.def, TypeDef::Alias(_)) {
                    continue;
                }
                let mut pending = graph.get(decl.name.as_str()).cloned().unwrap_or_default();
                let mut seen = HashSet::new();
                while let Some(name) = pending.pop() {
                    if name == decl.name {
                        if reported.insert(decl.name.as_str()) {
                            errors.push((decl.name.clone(), *anchor));
                        }
                        break;
                    }
                    if seen.insert(name)
                        && let Some(edges) = graph.get(name)
                    {
                        pending.extend(edges.iter().copied());
                    }
                }
            }
        }
        let rejected = !errors.is_empty();
        for (name, span) in errors {
            self.emit_error_with_help(
                format!("recursive type alias `{name}` is not supported"),
                span,
                ErrorCode::TypeMismatch,
                "recursive type alias",
                "use a nominal record or sum type to represent recursive data",
            );
        }
        rejected
    }

    #[allow(clippy::too_many_lines)]
    pub(crate) fn register_type_decl(&mut self, decl: &TypeDecl, span: Span) {
        if let Some(base) = decl.attrs.class.as_deref().filter(|base| !base.is_empty()) {
            self.unused
                .used_names
                .insert(base.split('.').next().unwrap_or(base).to_owned());
        }
        // Enforce naming conventions
        if span.start != 0 || span.end != 0 {
            // Only check local declarations (not imports with dummy spans)
            if decl.name.starts_with(char::is_lowercase) {
                self.emit_error_with_help(
                    format!(
                        "type name `{}` must start with an uppercase letter",
                        decl.name
                    ),
                    span,
                    ErrorCode::TypeNameCase,
                    "must be uppercase",
                    format!("rename to `{}`", super::uppercase_initial(&decl.name)),
                );
            }
            // Record field names: uppercase fields are already rejected by the parser
            // (uppercase identifiers are parsed as types/variants, not field names)
            if let TypeDef::Union(variants) = &decl.def {
                for variant in variants {
                    if variant.name.starts_with(char::is_lowercase) {
                        self.problems.push(
                            Diagnostic::error(
                                format!(
                                    "variant name `{}` must start with an uppercase letter",
                                    variant.name
                                ),
                                variant.span,
                            )
                            .with_help(format!(
                                "rename to `{}`",
                                super::uppercase_initial(&variant.name)
                            ))
                            .with_error_code(ErrorCode::TypeNameCase),
                        );
                    }
                }
            }

            // Reject & intersection in record and sum RHSes — it only
            // belongs inside a structural alias (`type X = A & B`) or
            // `Intersect<A, B>`.
            if matches!(decl.def, TypeDef::Record(_) | TypeDef::Union(_)) {
                self.check_no_intersection_in_type_def(&decl.def, span);
            }
        }

        let previous_type_params = std::mem::take(&mut self.active_type_params);
        for name in &decl.type_params {
            self.active_type_params
                .insert(name.clone(), Type::Named(name.clone()));
        }
        // Flatten record spreads into a flat record definition
        let flattened_def = self.flatten_record_spreads(&decl.def, &decl.name);

        let info = TypeInfo {
            attrs: decl.attrs.clone(),
            def: flattened_def.clone(),
            opaque: decl.opaque,
            complete_record_fields: matches!(&decl.def, TypeDef::Record(entries)
                if entries.iter().all(|entry| matches!(entry, RecordEntry::Field(_)))),
            type_params: decl.type_params.clone(),
        };
        self.env.define_type(&decl.name, info);

        match &flattened_def {
            TypeDef::Record(entries) => {
                // If the record has unresolved spreads (foreign generic types),
                // register the probe type in the value namespace so member access
                // resolves through the foreign type system. Plain record type names
                // are not runtime values and stay out of the value namespace.
                let has_unresolved_spreads =
                    entries.iter().any(|e| matches!(e, RecordEntry::Spread(_)));
                if has_unresolved_spreads && let Some(probe_ty) = self.find_type_probe(&decl.name) {
                    self.env.define(&decl.name, probe_ty);
                }

                // Populate __field_ entries for dot-access completions
                for entry in entries {
                    if let RecordEntry::Field(field) = entry {
                        let field_ty = self.resolve_type(&field.type_ann);
                        self.name_types.insert(
                            format!("__field_{}_{}", decl.name, field.name),
                            field_ty.to_string(),
                        );
                    }
                }
            }
            TypeDef::Union(variants) => {
                let var_types: Vec<_> = variants
                    .iter()
                    .map(|v| {
                        let field_types: Vec<_> = v
                            .fields
                            .iter()
                            .map(|f| self.resolve_type(&f.type_ann))
                            .collect();
                        (v.name.clone(), field_types)
                    })
                    .collect();
                let union_type = Type::Union {
                    name: decl.name.clone(),
                    variants: var_types.clone(),
                };
                // Union type names are not runtime values — only variants are.
                // Register each variant constructor and track ambiguity.
                for (vname, _) in &var_types {
                    // Check if this variant name is already defined by another union
                    if let Some(existing) = self.env.lookup(vname)
                        && let Type::Union {
                            name: existing_union,
                            ..
                        } = existing
                        && *existing_union != decl.name
                    {
                        let existing_union = existing_union.clone();
                        let owners = self
                            .ambiguous_variants
                            .entry(vname.clone())
                            .or_insert_with(|| vec![existing_union]);
                        if !owners.contains(&decl.name) {
                            owners.push(decl.name.clone());
                        }
                    }
                    self.env.define(vname, union_type.clone());
                }
            }
            TypeDef::StringLiteralUnion(_) => {
                // String literal union names are not runtime values — nothing to register
                // in the value namespace.
            }
            TypeDef::Alias(type_expr) => {
                // Forward references are not complete until every declaration
                // in the producer scope has been registered.
                let mut ty = if self.registering_types {
                    if let TypeExprKind::Named {
                        name, type_args, ..
                    } = &type_expr.kind
                        && type_args.is_empty()
                    {
                        Type::Named(name.clone())
                    } else {
                        Type::Named(decl.name.clone())
                    }
                } else {
                    self.resolve_type(type_expr)
                };
                // If tsrs resolved a type probe for this alias, use it.
                // This handles conditional/mapped types from npm packages
                // (e.g. VariantProps<T> which uses Extract<...> internally).
                if !crate::record_resolution::is_scoped_alias(&decl.def)
                    && let Some(probe_ty) = self.find_type_probe(&decl.name)
                {
                    ty = probe_ty;
                }
                // A newtype's public name is also its variant constructor.
                // Re-registering the scoped type alias must not replace that
                // value with a type-only Named identity.
                if let Type::Named(owner) = &ty
                    && let Some(existing @ Type::Union { name, .. }) = self.env.lookup(&decl.name)
                    && name == owner
                {
                    ty = existing.clone();
                }
                if self.registering_types {
                    self.env.define(&decl.name, ty);
                } else {
                    self.env.define_type_alias(&decl.name, ty);
                }
            }
        }
        if decl.attrs.brand {
            self.register_brand_constructor(decl);
            if span.end > span.start
                && let Some(signature) = self.env.lookup(&decl.name).cloned()
            {
                self.env.define_with_span(&decl.name, signature, span);
                self.references.register_binding(&decl.name, span);
            }
        }
        self.active_type_params = previous_type_params;
    }

    /// Search dts_imports for a tsrs type probe matching the given type alias name.
    pub(crate) fn find_type_probe(&self, type_name: &str) -> Option<Type> {
        let probe_key = format!("__tprobe_{type_name}");
        for exports in self.dts_imports.values() {
            for export in exports {
                if export.name == probe_key {
                    return Some(interop::wrap_boundary_type(&export.ts_type));
                }
            }
        }
        None
    }

    /// Check that `&` intersection types don't appear in `{ }` type definitions.
    pub(crate) fn check_no_intersection_in_type_def(&mut self, def: &TypeDef, span: Span) {
        fn has_intersection(ty: &TypeExpr) -> bool {
            match &ty.kind {
                TypeExprKind::Intersection(_) => true,
                TypeExprKind::Array(inner) => has_intersection(inner),
                TypeExprKind::Tuple(parts) => parts.iter().any(has_intersection),
                TypeExprKind::Function {
                    params,
                    return_type,
                    ..
                } => {
                    params.iter().any(|p| has_intersection(&p.type_ann))
                        || has_intersection(return_type)
                }
                TypeExprKind::Named { type_args, .. } => type_args.iter().any(has_intersection),
                TypeExprKind::Record(fields) => {
                    fields.iter().any(|f| has_intersection(&f.type_ann))
                }
                _ => false,
            }
        }

        let found = match def {
            TypeDef::Record(entries) => entries
                .iter()
                .filter_map(|e| e.as_field().map(|f| &f.type_ann))
                .any(has_intersection),
            TypeDef::Union(variants) => variants
                .iter()
                .flat_map(|v| v.fields.iter().map(|f| &f.type_ann))
                .any(has_intersection),
            _ => return,
        };

        if found {
            self.problems.push(
                Diagnostic::error(
                    "`&` intersection types cannot be used in `{ }` type definitions".to_string(),
                    span,
                )
                .with_help("use `...Spread` for record composition, or `=` for TS interop types")
                .with_error_code(ErrorCode::InvalidEnumSpread),
            );
        }
    }

    /// Flatten record type spreads (`...OtherType`) into regular fields.
    /// Returns the original `TypeDef` unchanged if it's not a record or has no spreads.
    pub(crate) fn flatten_record_spreads(&mut self, def: &TypeDef, type_name: &str) -> TypeDef {
        let entries = match def {
            TypeDef::Record(entries) => entries,
            other => return other.clone(),
        };

        // Check if there are any spreads at all
        let has_spreads = entries.iter().any(|e| matches!(e, RecordEntry::Spread(_)));
        if !has_spreads {
            return def.clone();
        }

        let mut flat_fields: Vec<RecordField> = Vec::new();
        let mut preserved_spreads: Vec<RecordEntry> = Vec::new();
        let mut seen_names: std::collections::HashMap<String, Span> =
            std::collections::HashMap::new();

        for entry in entries {
            match entry {
                RecordEntry::Field(field) => {
                    if seen_names.contains_key(&field.name) {
                        self.emit_error_with_help(
                            format!(
                                "duplicate field `{}` in record type `{}`",
                                field.name, type_name
                            ),
                            field.span,
                            ErrorCode::DuplicateField,
                            "duplicate field",
                            "field was already defined elsewhere in this record type",
                        );
                    } else {
                        seen_names.insert(field.name.clone(), field.span);
                        flat_fields.push(field.as_ref().clone());
                    }
                }
                RecordEntry::Spread(spread) => {
                    // Look up the referenced type
                    if let Some(info) = self.env.lookup_type(&spread.type_name) {
                        let info = info.clone();
                        match &info.def {
                            TypeDef::Record(spread_entries) => {
                                // Get only the direct fields from the spread target
                                // (which should already be flattened if it was registered first)
                                let spread_fields: Vec<RecordField> = spread_entries
                                    .iter()
                                    .filter_map(|e| e.as_field().cloned())
                                    .collect();
                                for field in &spread_fields {
                                    if seen_names.contains_key(&field.name) {
                                        self.emit_error_with_help(
                                            format!(
                                                    "field `{}` from spread `...{}` conflicts with existing field in `{}`",
                                                    field.name, spread.type_name, type_name
                                                ),
                                            spread.span,
                                            ErrorCode::SpreadFieldConflict,
                                            format!("field `{}` already defined", field.name),
                                            "field was already defined elsewhere in this record type",
                                        );
                                    } else {
                                        seen_names.insert(field.name.clone(), spread.span);
                                        flat_fields.push(field.clone());
                                    }
                                }
                            }
                            TypeDef::Union(_) => {
                                self.emit_error(
                                    format!(
                                        "cannot spread union type `{}` into record type `{}`",
                                        spread.type_name, type_name
                                    ),
                                    spread.span,
                                    ErrorCode::InvalidSpreadType,
                                    "spread target must be a record type",
                                );
                            }
                            TypeDef::Alias(_) | TypeDef::StringLiteralUnion(_) => {
                                // If the alias is a foreign type, preserve the spread for codegen
                                preserved_spreads.push(RecordEntry::Spread(spread.clone()));
                            }
                        }
                    } else if spread.type_expr.is_some() {
                        // Foreign/generic type not in local env — preserve for codegen
                        // (e.g. ...VariantProps<typeof cardVariants>)
                        self.unused.used_names.insert(spread.type_name.clone());
                        preserved_spreads.push(RecordEntry::Spread(spread.clone()));
                    } else {
                        self.emit_error(
                            format!("unknown type `{}` in spread", spread.type_name),
                            spread.span,
                            ErrorCode::UndefinedName,
                            "type not found",
                        );
                    }
                }
            }
        }

        let mut result_entries: Vec<RecordEntry> = preserved_spreads;
        result_entries.extend(
            flat_fields
                .into_iter()
                .map(|f| RecordEntry::Field(Box::new(f))),
        );

        TypeDef::Record(result_entries)
    }

    /// Second-pass validation of type annotations within type declarations.
    /// The first pass (register_type_decl) skips unknown type errors for forward references.
    pub(super) fn validate_struct_default(&mut self, ty: &Type, span: Span) {
        let ty = ty.deep_resolved();
        let name = match &ty {
            Type::Named(name) | Type::Applied { name, .. } => Some(name.as_str()),
            _ => None,
        };
        let eligible = name.is_some_and(|name| {
            self.env
                .lookup_type(name)
                .is_some_and(|info| !info.opaque && !info.attrs.brand)
                && crate::record_resolution::fields(name, |name| {
                    self.env
                        .lookup_type(name)
                        .map(|info| (info.type_params.clone(), info.def.clone()))
                })
                .is_some_and(|fields| fields.iter().all(|field| field.default.is_some()))
        });
        if !eligible {
            self.emit_error(
                format!("`{ty}` has no accessible zero-argument struct constructor"),
                span,
                ErrorCode::TypeMismatch,
                "use unwrapOr or unwrapOrElse with an explicit fallback",
            );
        }
    }

    pub(crate) fn validate_type_decl_annotations(&mut self, decl: &TypeDecl) {
        if !self.validate_record_initializers(decl) {
            return;
        }
        let previous_type_params = std::mem::take(&mut self.active_type_params);
        let previous_alias_parameters = std::mem::replace(
            &mut self.alias_template_parameters,
            if matches!(decl.def, TypeDef::Alias(_)) {
                decl.type_params.clone()
            } else {
                Vec::new()
            },
        );
        for name in &decl.type_params {
            self.active_type_params
                .insert(name.clone(), Type::Named(name.clone()));
        }
        match &decl.def {
            TypeDef::Record(entries) => {
                let expanded = if entries
                    .iter()
                    .any(|entry| matches!(entry, RecordEntry::Spread(_)))
                {
                    crate::record_resolution::fields(&decl.name, |name| {
                        self.env
                            .lookup_type(name)
                            .map(|info| (info.type_params.clone(), info.def.clone()))
                    })
                } else {
                    None
                };
                let fields: Vec<_> = if let Some(fields) = &expanded {
                    fields.iter().collect()
                } else {
                    entries
                        .iter()
                        .filter_map(|entry| match entry {
                            RecordEntry::Field(field) => Some(field.as_ref()),
                            RecordEntry::Spread(_) => None,
                        })
                        .collect()
                };
                self.env.push_scope();
                let mut earlier = Vec::new();
                for field in fields {
                    let field_ty = self.resolve_type(&field.type_ann);
                    if let Some(ref default_expr) = field.default {
                        self.env.define("self", Type::Record(earlier.clone()));
                        let default_ty = self.check_expr(default_expr);
                        if !self.types_compatible(&field_ty, &default_ty) {
                            self.emit_error(
                                format!(
                                    "default value for `{}`: expected `{}`, found `{}`",
                                    field.name, field_ty, default_ty
                                ),
                                field.span,
                                ErrorCode::TypeMismatch,
                                format!("expected `{field_ty}`"),
                            );
                        }
                    }
                    earlier.push((field.name.clone(), field_ty));
                }
                self.env.pop_scope();
            }
            TypeDef::Union(variants) => {
                for variant in variants {
                    for field in &variant.fields {
                        self.resolve_type(&field.type_ann);
                    }
                }
            }
            TypeDef::StringLiteralUnion(_) => {
                // No type annotations to validate
            }
            TypeDef::Alias(type_expr) => {
                let ty = self.resolve_type(type_expr);
                // Publish only checked aliases; registration-time placeholders
                // must never become canonical projections.
                if !decl.attrs.brand && decl.type_params.is_empty() {
                    self.env.define_type_alias(&decl.name, ty);
                }
            }
        }
        self.active_type_params = previous_type_params;
        self.alias_template_parameters = previous_alias_parameters;
    }

    fn validate_record_initializers(&mut self, decl: &TypeDecl) -> bool {
        use crate::record_resolution::InitializerError;
        let result = crate::record_resolution::validate_default_initializers(&decl.name, |name| {
            self.env
                .lookup_type(name)
                .map(|info| (info.type_params.clone(), info.def.clone()))
        });
        match result {
            Ok(()) => true,
            Err(InitializerError::Cycle { field, span }) => {
                self.emit_error(
                    format!("cyclic default initializer for field `{field}`"),
                    span,
                    ErrorCode::TypeMismatch,
                    "recursive construction must supply this field explicitly",
                );
                false
            }
            Err(InitializerError::Limit(span)) => {
                self.report_type_expansion_error(span);
                false
            }
        }
    }
}
