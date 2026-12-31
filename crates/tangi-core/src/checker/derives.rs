use std::sync::Arc;

use super::methods::StructMethod;
use super::{Checker, ErrorCode, ItemKind, Program, Span, Type, TypeDef, TypeExpr};

impl Checker {
    pub(super) fn check_derived_patch_inputs(&mut self, program: &Program) {
        fn annotated<'a>(items: &'a [super::Item], output: &mut Vec<(String, &'a super::Expr)>) {
            for item in items {
                if let ItemKind::Const(decl) = &item.kind
                    && let Some(annotation) = &decl.type_ann
                    && let Some(name) = annotation.base_name()
                    && name.ends_with(".Patch")
                {
                    // The owner is borrowed from the annotation rather than a
                    // synthesized name, keeping aliases scoped to the program.
                    if let super::TypeExprKind::Named { name, .. } = &annotation.kind {
                        output.push((
                            name.strip_suffix(".Patch")
                                .expect("checked suffix")
                                .to_owned(),
                            &decl.value,
                        ));
                    }
                }
            }
        }
        let mut inputs = Vec::new();
        annotated(&program.items, &mut inputs);
        crate::walk::walk_program(program, &mut |expr| {
            if let super::ExprKind::Block(items) = &expr.kind {
                annotated(items, &mut inputs);
            }
            if let super::ExprKind::Call { callee, args, .. } = &expr.kind
                && let Some(dispatch) = self.expr_types.resolution().dispatch.get(&callee.id)
                && dispatch.method == "patch"
                && !dispatch.stdlib
                && let Some(super::Arg::Named { value, .. } | super::Arg::Positional(value)) =
                    args.last()
            {
                // Dispatch owns its strings; collect an independent owner below.
                inputs.push((dispatch.receiver.clone(), value));
            }
        });
        for (owner, value) in inputs {
            self.validate_patch_literal(&owner, value);
        }
    }

    fn validate_patch_literal(&mut self, owner: &str, value: &super::Expr) {
        let Some(info) = self.env.lookup_type(owner).cloned() else {
            return;
        };
        let Some(options) = info.attrs.patch else {
            return;
        };
        let super::ExprKind::Object(values) = &value.kind else {
            return;
        };
        for (name, value) in values {
            let Some(field) = info.def.record_fields().find(|field| field.name == *name) else {
                continue;
            };
            if matches!(value.kind, super::ExprKind::Value(_)) {
                self.emit_error(
                    "patch fields use ordinary replacements, not Value(...)",
                    value.span,
                    ErrorCode::TypeMismatch,
                    "remove the Value wrapper",
                );
            }
            let ty = self.resolve_type(&field.type_ann);
            if matches!(value.kind, super::ExprKind::Clear)
                && !self.shadowed_keyword_exprs.contains_key(&value.id)
                && (options.nested.contains(name)
                    || !(ty.is_option()
                        || matches!(ty, Type::Settable(_) | Type::Null)
                        || super::type_resolve::has_explicit_null(&ty)))
            {
                self.emit_error(
                    format!("cannot Clear required patch field `{name}`"),
                    value.span,
                    ErrorCode::TypeMismatch,
                    "replace the value or use Unchanged",
                );
            }
            if options.nested.contains(name)
                && let Some(nested) = field.type_ann.base_name()
            {
                self.validate_patch_literal(&nested, value);
            }
        }
    }

    pub(super) fn register_derived_declarations(&mut self, program: &Program) {
        let mut declarations = Vec::new();
        for item in &program.items {
            match &item.kind {
                ItemKind::TypeDecl(decl) => declarations.push((decl.clone(), item.span)),
                ItemKind::Import(import) => {
                    if let Some(module) = self.resolved_imports.get(&import.source) {
                        for spec in &import.specifiers {
                            if let Some(decl) = module
                                .record_bindings
                                .get(&spec.name)
                                .or_else(|| module.type_decls.iter().find(|d| d.name == spec.name))
                            {
                                let mut decl = decl.clone();
                                decl.name = spec.alias.clone().unwrap_or_else(|| spec.name.clone());
                                declarations.push((decl, item.span));
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        // Install every signature before checking requirements, so declaration order
        // and mutually recursive nominal records do not affect capabilities.
        for (decl, span) in &declarations {
            if !decl.attrs.eq && decl.attrs.patch.is_none() {
                continue;
            }
            self.method_owner_info(&decl.name);
            let outer = std::mem::take(&mut self.active_type_params);
            let generics: Vec<_> = decl
                .type_params
                .iter()
                .map(|name| self.method_param(name))
                .collect();
            let args = decl
                .type_params
                .iter()
                .map(|name| TypeExpr {
                    kind: super::TypeExprKind::Named {
                        name: name.clone(),
                        type_args: vec![],
                        bounds: vec![],
                    },
                    span: *span,
                })
                .collect::<Vec<_>>();
            let owner = self.resolve_named_type(&decl.name, &args, *span);
            if decl.attrs.eq {
                self.install_derived_method(
                    &decl.name,
                    "eq",
                    vec![owner.clone(), owner.clone()],
                    Type::Bool,
                    &generics,
                    *span,
                );
            }
            if decl.attrs.patch.is_some() {
                if decl.opaque {
                    self.emit_error(
                        "Patch would expose the private representation of an opaque record",
                        *span,
                        ErrorCode::TypeMismatch,
                        "expose specific update methods instead",
                    );
                } else if !matches!(decl.def, TypeDef::Record(_)) {
                    self.emit_error(
                        "Patch can only be derived for a record",
                        *span,
                        ErrorCode::TypeMismatch,
                        "derive Patch on a record declaration",
                    );
                } else {
                    let patch = self.derived_patch_type(&decl.name, &args, *span);
                    self.install_derived_method(
                        &decl.name,
                        "diff",
                        vec![owner.clone(), owner.clone()],
                        patch.clone(),
                        &generics,
                        *span,
                    );
                    self.install_derived_method(
                        &decl.name,
                        "patch",
                        vec![owner.clone(), patch],
                        owner,
                        &generics,
                        *span,
                    );
                }
            }
            self.active_type_params = outer;
        }
        for (decl, span) in declarations {
            if !decl.attrs.eq && decl.attrs.patch.is_none() {
                continue;
            }
            let outer = std::mem::take(&mut self.active_type_params);
            for name in &decl.type_params {
                self.method_param(name);
            }
            let fields = self.derive_fields(&decl.name);
            if matches!(decl.def, TypeDef::Record(_)) && fields.is_none() {
                self.emit_error(
                    "cannot derive operations for an open record",
                    span,
                    ErrorCode::TypeMismatch,
                    "declare the fields of the record explicitly",
                );
            }
            let fields = fields.unwrap_or_default();
            if let Some(options) = &decl.attrs.patch {
                for key in options
                    .only
                    .iter()
                    .flatten()
                    .chain(options.skip.iter().flatten())
                    .chain(&options.nested)
                {
                    if !fields.iter().any(|field| field.name == *key) {
                        self.emit_error(
                            format!("unknown patch field `{key}` on `{}`", decl.name),
                            span,
                            ErrorCode::TypeMismatch,
                            "select a declared field",
                        );
                    }
                }
            }
            for field in &fields {
                if (decl.attrs.eq && field.name == "eq")
                    || (decl.attrs.patch.is_some()
                        && matches!(field.name.as_str(), "diff" | "patch"))
                {
                    self.emit_error(
                        format!("field `{}` collides with a derived operation", field.name),
                        field.span,
                        ErrorCode::DuplicateDefinition,
                        "rename the field or remove the derive",
                    );
                }
                let ty = self.resolve_type(&field.type_ann);
                if decl.attrs.eq && !self.derived_eq_comparable(&ty) {
                    self.emit_error(
                        format!("field `{}` does not support Eq", field.name),
                        field.span,
                        ErrorCode::TypeMismatch,
                        "derive Eq or provide a compatible eq implementation for the field type",
                    );
                }
                if let Some(options) = &decl.attrs.patch {
                    if options.nested.contains(&field.name) {
                        let valid = field
                            .type_ann
                            .base_name()
                            .and_then(|name| self.env.lookup_type(&name))
                            .is_some_and(|info| {
                                matches!(info.def, TypeDef::Record(_)) && info.attrs.patch.is_some()
                            });
                        if !valid {
                            self.emit_error(format!("nested patch field `{}` must be a required record deriving Patch", field.name), field.span, ErrorCode::TypeMismatch, "optional records and collections use replacement");
                        }
                        if options
                            .only
                            .as_ref()
                            .is_some_and(|only| !only.contains(&field.name))
                            || options
                                .skip
                                .as_ref()
                                .is_some_and(|skip| skip.contains(&field.name))
                        {
                            self.emit_error(
                                format!("nested patch field `{}` is not selected", field.name),
                                field.span,
                                ErrorCode::TypeMismatch,
                                "include the nested field in the patch selection",
                            );
                        }
                    }
                }
            }
            if decl.attrs.eq {
                if let TypeDef::Union(variants) = &decl.def {
                    for variant in variants {
                        if variant.name == "eq" {
                            self.emit_error(
                                "variant `eq` collides with derived Eq",
                                variant.span,
                                ErrorCode::DuplicateDefinition,
                                "rename the variant",
                            );
                        }
                        for field in &variant.fields {
                            let ty = self.resolve_type(&field.type_ann);
                            if !self.derived_eq_comparable(&ty) {
                                self.emit_error(
                                    "enum payload does not support Eq",
                                    field.span,
                                    ErrorCode::TypeMismatch,
                                    "derive Eq for the payload type",
                                );
                            }
                        }
                    }
                }
            }
            let _ = span;
            self.active_type_params = outer;
        }
    }

    fn install_derived_method(
        &mut self,
        owner: &str,
        name: &str,
        params: Vec<Type>,
        result: Type,
        generics: &[Type],
        span: Span,
    ) {
        let methods = self.struct_methods.entry(name.to_owned()).or_default();
        if methods.contains_key(owner) {
            self.emit_error(
                format!("derived `{owner}.{name}` collides with an existing method"),
                span,
                ErrorCode::DuplicateDefinition,
                "remove the derive or the handwritten operation",
            );
            return;
        }
        methods.insert(
            owner.to_owned(),
            Arc::new(StructMethod {
                signature: Type::Function {
                    required_params: params.len(),
                    params,
                    return_type: Arc::new(result),
                },
                names: vec![
                    "self".to_owned(),
                    if name == "patch" { "changes" } else { "other" }.to_owned(),
                ],
                generics: generics.to_vec(),
                owner_params: generics.len(),
            }),
        );
    }

    fn derive_fields(&self, owner: &str) -> Option<Vec<crate::parser::ast::RecordField>> {
        crate::record_resolution::fields(owner, |name| {
            self.env
                .lookup_type(name)
                .map(|info| (info.type_params.clone(), info.def.clone()))
        })
    }

    pub(super) fn derived_patch_type(
        &mut self,
        owner: &str,
        args: &[TypeExpr],
        span: Span,
    ) -> Type {
        self.patch_fields(owner, args, span, &mut Vec::new())
    }

    fn patch_fields(
        &mut self,
        owner: &str,
        args: &[TypeExpr],
        span: Span,
        stack: &mut Vec<String>,
    ) -> Type {
        if stack.iter().any(|name| name == owner) {
            self.emit_error(
                format!("recursive nested patch on `{owner}`"),
                span,
                ErrorCode::TypeMismatch,
                "replace one of the nested fields as a whole",
            );
            return Type::Error;
        }
        let Some(info) = self.env.lookup_type(owner).cloned() else {
            self.emit_error(
                format!("unknown patch owner `{owner}`"),
                span,
                ErrorCode::TypeMismatch,
                "use a record deriving Patch",
            );
            return Type::Error;
        };
        let Some(options) = info.attrs.patch else {
            self.emit_error(
                format!("`{owner}` does not derive Patch"),
                span,
                ErrorCode::TypeMismatch,
                "add #[derive(Patch)] to the record",
            );
            return Type::Error;
        };
        if args.len() != info.type_params.len() {
            self.emit_error(
                format!("wrong number of type arguments for `{owner}.Patch`"),
                span,
                ErrorCode::TypeMismatch,
                "supply the owner's type arguments",
            );
            return Type::Error;
        }
        let resolved: Vec<_> = args.iter().map(|arg| self.resolve_type(arg)).collect();
        let outer = std::mem::replace(
            &mut self.active_type_params,
            info.type_params.into_iter().zip(resolved).collect(),
        );
        let mut fields = Vec::new();
        stack.push(owner.to_owned());
        for field in self.derive_fields(owner).unwrap_or_default() {
            if options
                .only
                .as_ref()
                .is_some_and(|only| !only.contains(&field.name))
                || options
                    .skip
                    .as_ref()
                    .is_some_and(|skip| skip.contains(&field.name))
            {
                continue;
            }
            let ty = if options.nested.contains(&field.name) {
                if let super::TypeExprKind::Named {
                    name, type_args, ..
                } = &field.type_ann.kind
                {
                    // Only valid required nominal record edges recurse. Invalid
                    // selections are diagnosed separately without expanding cycles.
                    if self.env.lookup_type(name).is_some_and(|i| {
                        matches!(i.def, TypeDef::Record(_)) && i.attrs.patch.is_some()
                    }) {
                        self.patch_fields(name, type_args, field.span, stack)
                    } else {
                        self.resolve_type(&field.type_ann)
                    }
                } else {
                    self.resolve_type(&field.type_ann)
                }
            } else {
                self.resolve_type(&field.type_ann)
            };
            fields.push((field.name.clone(), Type::Settable(Arc::new(ty))));
        }
        stack.pop();
        self.active_type_params = outer;
        Type::Record(fields)
    }

    pub(super) fn derived_eq_comparable(&mut self, ty: &Type) -> bool {
        match ty {
            Type::Number
            | Type::String
            | Type::Bool
            | Type::Null
            | Type::Undefined
            | Type::Unit
            | Type::Never
            | Type::StringLiteral(_)
            | Type::Error
            | Type::Var(_) => true,
            Type::Named(name) | Type::Applied { name, .. } => {
                self.struct_methods
                    .get("eq")
                    .is_some_and(|m| m.contains_key(name))
                    || self
                        .env
                        .lookup_type(name)
                        .is_some_and(|i| i.attrs.eq || i.attrs.brand)
            }
            Type::Opaque { name, .. } => self
                .struct_methods
                .get("eq")
                .is_some_and(|m| m.contains_key(name)),
            Type::Array(inner) | Type::Settable(inner) => self.derived_eq_comparable(inner),
            Type::Map { value, .. } | Type::RecordMap { value, .. } => {
                self.derived_eq_comparable(value)
            }
            Type::Set { .. } => true,
            Type::Tuple(parts) | Type::TsUnion(parts) => {
                parts.iter().all(|part| self.derived_eq_comparable(part))
            }
            Type::Record(fields) => fields.iter().all(|(_, ty)| self.derived_eq_comparable(ty)),
            Type::Union { name, variants } => {
                if matches!(name.as_str(), "Option" | "Result") {
                    variants
                        .iter()
                        .all(|(_, fields)| fields.iter().all(|ty| self.derived_eq_comparable(ty)))
                } else {
                    self.struct_methods
                        .get("eq")
                        .is_some_and(|m| m.contains_key(name))
                }
            }
            Type::Function { .. } | Type::Foreign { .. } | Type::Promise(_) | Type::Unknown => {
                false
            }
        }
    }
}
