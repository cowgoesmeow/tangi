use super::generator::TypeScriptGenerator;
use crate::checker::Type;
use crate::parser::ast::{TypeDef, TypedTypeDecl};
use crate::pretty::{self, Document};

impl TypeScriptGenerator<'_> {
    pub(super) fn emit_projection_string(
        &mut self,
        expr: &crate::parser::ast::TypedExpr,
    ) -> String {
        if expr.id == crate::parser::ast::ExprId::SYNTHETIC
            && let crate::parser::ast::ExprKind::Identifier(name) = &expr.kind
            && self.opaque_projection_bindings.contains(name)
        {
            return name.clone();
        }
        let value = self.emit_expr_string(expr);
        match self.opaque_representation_name(expr.ty.as_ref()) {
            Some(representation) => format!("({value} as unknown as {representation})"),
            None => value,
        }
    }

    pub(super) fn opaque_public_name(&self, ty: &Type) -> Option<String> {
        let (name, args) = match ty {
            Type::Named(name) | Type::Union { name, .. } => (name, &[][..]),
            Type::Applied { name, args } => (name, args.as_ref()),
            _ => return None,
        };
        if !self.ctx.local_opaque_types.contains(name) {
            return None;
        }
        let arguments = if args.is_empty() {
            String::new()
        } else {
            format!(
                "<{}>",
                args.iter()
                    .map(super::pipes::intrinsic_parameter)
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        Some(format!("{name}{arguments}"))
    }

    pub(super) fn opaque_representation_name(&self, ty: &Type) -> Option<String> {
        let (name, args) = match ty {
            Type::Named(name) | Type::Union { name, .. } => (name, &[][..]),
            Type::Applied { name, args } => (name, args.as_ref()),
            _ => return None,
        };
        if !self.ctx.local_opaque_types.contains(name) {
            return None;
        }
        let arguments = if args.is_empty() {
            String::new()
        } else {
            format!(
                "<{}>",
                args.iter()
                    .map(super::pipes::intrinsic_parameter)
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        Some(format!("${name}Representation{arguments}"))
    }

    fn emit_private_representation(&mut self, decl: &TypedTypeDecl) -> Document {
        let parameters = if decl.type_params.is_empty() {
            String::new()
        } else {
            format!("<{}>", decl.type_params.join(", "))
        };
        let mut docs = vec![pretty::str(format!(
            "type ${}Representation{parameters} = ",
            decl.name
        ))];
        docs.push(match &decl.def {
            TypeDef::Alias(alias) => self.emit_type_expr(alias),
            TypeDef::Record(fields) => self.emit_record_type_entries(fields),
            TypeDef::Union(variants) => self.emit_union_type(variants),
            TypeDef::StringLiteralUnion(variants) => self.emit_string_literal_union_type(variants),
        });
        docs.push(pretty::str(";\n"));
        pretty::concat(docs)
    }

    pub(super) fn emit_brand_decl(&mut self, decl: &TypedTypeDecl) -> Document {
        let TypeDef::Alias(representation) = &decl.def else {
            return pretty::str("");
        };
        let visibility = if decl.exported { "export " } else { "" };
        let parameters = if decl.type_params.is_empty() {
            String::new()
        } else {
            format!("<{}>", decl.type_params.join(", "))
        };
        let name = &decl.name;
        let mut docs = Vec::new();
        if decl.opaque {
            docs.push(self.emit_private_representation(decl));
        }
        docs.push(pretty::str(format!(
            "declare const ${name}Brand: unique symbol;\n{visibility}type {name}{parameters} = "
        )));
        if !decl.opaque {
            docs.push(self.emit_type_expr(representation));
            docs.push(pretty::str(" & "));
        }
        docs.push(pretty::str(format!("{{ readonly [${name}Brand]: ")));
        if decl.type_params.is_empty() {
            docs.push(pretty::str("true"));
        } else {
            docs.push(pretty::str(format!("[{}]", decl.type_params.join(", "))));
        }
        docs.push(pretty::str(" };\n"));
        for (index, validator) in decl.attrs.validators.iter().enumerate() {
            if let crate::parser::ast::ExprKind::Arrow {
                async_fn,
                params,
                body,
            } = &validator.predicate.kind
            {
                let mut params = params.clone();
                for param in &mut params {
                    if param.type_ann.is_none() {
                        param.type_ann = Some(representation.clone());
                    }
                }
                let function = crate::parser::ast::TypedFunctionDecl {
                    inline: false,
                    overload: false,
                    overload_signatures: Vec::new(),
                    signature_only: false,
                    satisfies: Vec::new(),
                    exported: false,
                    internal: false,
                    async_fn: *async_fn,
                    name: format!("${name}Check{index}"),
                    type_params: decl
                        .type_params
                        .iter()
                        .map(|name| crate::parser::ast::TypeParam {
                            name: name.clone(),
                            bounds: Vec::new(),
                            constraint: None,
                            default: None,
                        })
                        .collect(),
                    params,
                    return_type: None,
                    predicate: None,
                    contracts: Vec::new(),
                    body: body.clone(),
                };
                docs.push(self.emit_function_named(&function, &function.name, false));
                docs.push(pretty::str("\n"));
            }
        }
        let asynchronous = decl.attrs.validators.iter().any(|validator| {
            matches!(validator.predicate.ty.as_ref(), Type::Function { return_type, .. }
                if matches!(return_type.as_ref(), Type::Promise(_)))
        });
        // Opaque constructors remain module-private. Public factories are explicit.
        let constructor_visibility = if decl.opaque { "" } else { visibility };
        let constructor_name = if decl.opaque && decl.exported {
            format!("${name}Construct")
        } else {
            name.clone()
        };
        docs.push(pretty::str(format!(
            "{constructor_visibility}{}function {constructor_name}{parameters}($value: ",
            if asynchronous { "async " } else { "" }
        )));
        docs.push(self.emit_type_expr(representation));
        docs.push(pretty::str(") {\n"));
        for (index, validator) in decl.attrs.validators.iter().enumerate() {
            let result = match validator.predicate.ty.as_ref() {
                Type::Function { return_type, .. } => return_type.as_ref(),
                _ => continue,
            };
            let (awaited, result) = match result {
                Type::Promise(inner) => ("await ", inner.as_ref()),
                other => ("", other),
            };
            docs.push(pretty::str(format!("  const $check{index} = {awaited}")));
            if matches!(
                validator.predicate.kind,
                crate::parser::ast::ExprKind::Arrow { .. }
            ) {
                docs.push(pretty::str(format!("${name}Check{index}")));
            } else {
                docs.push(pretty::str("("));
                docs.push(self.emit_expr(&validator.predicate));
                docs.push(pretty::str(")"));
            }
            docs.push(pretty::str("($value);\n"));
            if matches!(result, Type::Bool) {
                let message = validator.message.as_deref().unwrap_or("Validation failed");
                let code = validator.code.as_deref().unwrap_or("validation");
                docs.push(pretty::str(format!("  if (!$check{index}) return {{ ok: false as const, error: {{ path: [] as (string | number)[], message: {}, code: {} }} }};\n",
                    serde_json::to_string(message).unwrap(), serde_json::to_string(code).unwrap())));
            } else {
                docs.push(pretty::str(format!(
                    "  if (!$check{index}.ok) return $check{index};\n"
                )));
            }
        }
        if decl.attrs.validators.is_empty() {
            docs.push(pretty::str(format!(
                "  return $value as unknown as {name}{parameters};\n}}"
            )));
        } else {
            docs.push(pretty::str(format!("  return {{ ok: true as const, value: $value as unknown as {name}{parameters} }};\n}}")));
        }
        docs.push(self.emit_nominal_methods(decl));
        pretty::concat(docs)
    }

    pub(super) fn emit_opaque_decl(&mut self, decl: &TypedTypeDecl) -> Document {
        let parameters = if decl.type_params.is_empty() {
            String::new()
        } else {
            format!("<{}>", decl.type_params.join(", "))
        };
        let name = &decl.name;
        let mut docs = vec![
            self.emit_private_representation(decl),
            pretty::str(format!(
                "declare const ${name}Opaque: unique symbol;\nexport type {name}{parameters} = {{ readonly [${name}Opaque]: "
            )),
        ];
        docs.push(pretty::str(if decl.type_params.is_empty() {
            "true".to_owned()
        } else {
            format!("[{}]", decl.type_params.join(", "))
        }));
        docs.push(pretty::str(" };"));
        docs.push(self.emit_nominal_methods(decl));
        pretty::concat(docs)
    }

    fn emit_nominal_methods(&mut self, decl: &TypedTypeDecl) -> Document {
        let Some(methods) = self.ctx.public_methods.get(&decl.name) else {
            return pretty::str("");
        };
        let visibility = if decl.exported { "export " } else { "" };
        let mut docs = vec![pretty::str(format!(
            "\n{visibility}namespace {} {{",
            decl.name
        ))];
        for (method, implementation) in methods {
            docs.push(pretty::str(format!(
                "\n  export const {method} = {implementation};"
            )));
        }
        docs.push(pretty::str("\n}"));
        pretty::concat(docs)
    }
}
