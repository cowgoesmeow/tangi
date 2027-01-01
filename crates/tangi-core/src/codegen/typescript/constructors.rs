use super::generator::TypeScriptGenerator;
use crate::parser::ast::{RecordEntry, TypeDef, TypeExprKind, TypedTypeDecl, TypedTypeExpr};
use crate::pretty::{self, Document};

impl TypeScriptGenerator<'_> {
    pub(super) fn field_annotation(field: &TypedTypeExpr) -> (&TypedTypeExpr, bool) {
        if let TypeExprKind::Named {
            name, type_args, ..
        } = &field.kind
            && name == "__ReadonlyField"
            && let [inner] = type_args.as_slice()
        {
            return (inner, true);
        }
        (field, false)
    }

    pub(super) fn optional_field(&self, annotation: &TypedTypeExpr) -> bool {
        self.ctx
            .pattern_field_type(&crate::checker::Type::Unknown, annotation)
            .is_option()
    }

    pub(super) fn emit_struct_constructor(&mut self, decl: &TypedTypeDecl) -> Document {
        let entries = match &decl.def {
            TypeDef::Record(entries) => entries.as_slice(),
            TypeDef::Alias(_)
                if !decl.opaque
                    && self
                        .ctx
                        .resolution
                        .factory_names
                        .get(&decl.name)
                        .is_some_and(|factory| {
                            self.ctx.resolution.constructor_factories.contains(factory)
                                && !factory.starts_with("__tangi_construct$")
                        }) =>
            {
                &[]
            }
            _ => return pretty::str(""),
        };
        let has_spreads = entries
            .iter()
            .any(|entry| matches!(entry, RecordEntry::Spread(_)));
        let expanded = if has_spreads || matches!(decl.def, TypeDef::Alias(_)) {
            crate::record_resolution::fields_for_emission(&decl.name, |name| {
                self.ctx.type_defs.get(name).map(|def| {
                    (
                        self.ctx.decl_params.get(name).cloned().unwrap_or_default(),
                        def.clone(),
                    )
                })
            })
        } else {
            None
        };
        if matches!(decl.def, TypeDef::Alias(_)) && expanded.is_none() {
            return pretty::str("");
        }
        let foreign_spread = has_spreads && expanded.is_none();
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
        let export = if decl.exported && !decl.opaque {
            "export "
        } else {
            ""
        };
        let params = if decl.type_params.is_empty() {
            String::new()
        } else {
            format!("<{}>", decl.type_params.join(", "))
        };
        let input = if foreign_spread {
            let defaults = fields
                .iter()
                .filter(|field| field.default.is_some())
                .map(|field| serde_json::to_string(&field.name).expect("field name"))
                .collect::<Vec<_>>()
                .join(" | ");
            pretty::str(if defaults.is_empty() {
                format!("{}{params}", decl.name)
            } else {
                format!(
                    "Omit<{}{params}, {defaults}> & Partial<Pick<{}{params}, {defaults}>>",
                    decl.name, decl.name
                )
            })
        } else {
            let mut input = vec![pretty::str("{\n")];
            for field in &fields {
                let (annotation, _) = Self::field_annotation(&field.type_ann);
                input.push(pretty::str(super::expression::property_key(&field.name)));
                input.push(pretty::str(
                    if field.default.is_some() || self.optional_field(annotation) {
                        "?: "
                    } else {
                        ": "
                    },
                ));
                input.push(self.emit_type_expr(annotation));
                input.push(pretty::str(";\n"));
            }
            input.push(pretty::str("}"));
            pretty::concat(input)
        };
        if let TypeDef::Alias(target) = &decl.def {
            let mut docs = vec![pretty::str(format!(
                "{export}function {}{params}($input: {}.Input{params}{}) {{ return ",
                decl.name,
                decl.name,
                if fields.iter().all(|field| field.default.is_some()) {
                    " = {}"
                } else {
                    ""
                }
            ))];
            if let crate::parser::ast::TypeExprKind::Named {
                name, type_args, ..
            } = &target.kind
            {
                let constructor = if self.ctx.local_type_declarations.contains(name) {
                    name
                } else {
                    self.ctx.resolution.factory_names.get(name).unwrap_or(name)
                };
                if self
                    .ctx
                    .type_attrs
                    .get(name)
                    .is_some_and(|attrs| attrs.class.is_some())
                {
                    docs.push(pretty::str("new "));
                }
                docs.push(pretty::str(constructor));
                if !type_args.is_empty() {
                    docs.push(pretty::str("<"));
                    for (index, argument) in type_args.iter().enumerate() {
                        if index != 0 {
                            docs.push(pretty::str(", "));
                        }
                        docs.push(self.emit_type_expr(argument));
                    }
                    docs.push(pretty::str(">"));
                }
            } else {
                unreachable!("constructible aliases have a named struct target");
            }
            docs.push(pretty::str("($input); }\n"));
            docs.push(pretty::str(format!(
                "{export}namespace {} {{ export type Input{params} = ",
                decl.name
            )));
            docs.push(input);
            docs.push(pretty::str("; }"));
            return pretty::concat(docs);
        }
        let name = if decl.opaque {
            format!("__tangi_construct${}", decl.name)
        } else {
            decl.name.clone()
        };
        let trait_factory = self.ctx.trait_impl_blocks.contains_key(&decl.name);
        let return_type = if trait_factory {
            String::new()
        } else {
            format!(": {}{params}", decl.name)
        };
        let mut docs = vec![pretty::str(format!(
            "{export}function {name}{params}($input: "
        ))];
        docs.push(if decl.opaque {
            input.clone()
        } else {
            pretty::str(format!("{}.Input{params}", decl.name))
        });
        let initial = if foreign_spread { "{...$input}" } else { "{}" };
        let storage_type = if decl.opaque && decl.exported {
            format!("${}Representation", decl.name)
        } else {
            decl.name.clone()
        };
        // Only initialization may write readonly fields. Keep the public return
        // type intact and erase the modifier on the local accumulator alone.
        let storage_type = if fields
            .iter()
            .any(|field| Self::field_annotation(&field.type_ann).1)
        {
            format!(
                "{{ -readonly [K in keyof {storage_type}{params}]: {storage_type}{params}[K] }}"
            )
        } else {
            format!("{storage_type}{params}")
        };
        docs.push(pretty::str(format!(
            "{}){return_type} {{\nconst self = {initial} as {storage_type};\n",
            if fields.iter().all(|field| field.default.is_some()) && !foreign_spread {
                " = {}"
            } else {
                ""
            },
        )));
        for field in &fields {
            let key = serde_json::to_string(&field.name).expect("field name");
            if field.default.as_ref().is_some_and(|default| {
                matches!(default.kind, crate::parser::ast::ExprKind::Unchanged)
            }) {
                docs.push(pretty::str(format!(
                    "if ($input[{key}] !== undefined) self[{key}] = $input[{key}]!;\n"
                )));
                continue;
            }
            let optional = self.optional_field(Self::field_annotation(&field.type_ann).0);
            if optional && field.default.is_none() {
                docs.push(pretty::str(format!(
                    "if (Object.prototype.hasOwnProperty.call($input, {key})) {{ const $value = $input[{key}]; if ($value !== undefined) self[{key}] = $value; }}\n"
                )));
                continue;
            }
            docs.push(pretty::str(format!("self[{key}] = ")));
            if let Some(default) = &field.default {
                docs.push(pretty::str(format!(
                    "Object.prototype.hasOwnProperty.call($input, {key}) ? $input[{key}]! : "
                )));
                let (declarations, body) =
                    self.in_projection_scope(|generator| generator.emit_expr(default));
                if let Some(declarations) = declarations {
                    docs.push(pretty::str("(() => { "));
                    docs.push(declarations);
                    docs.push(pretty::str("return "));
                    docs.push(body);
                    docs.push(pretty::str("; })()"));
                } else {
                    docs.push(body);
                }
            } else {
                docs.push(pretty::str(format!("$input[{key}]")));
            }
            docs.push(pretty::str(";\n"));
            if optional {
                docs.push(pretty::str(format!(
                    "if (self[{key}] === undefined) delete self[{key}];\n"
                )));
            }
        }
        let initialized = if decl.opaque {
            format!("self as unknown as {}{params}", decl.name)
        } else {
            "self".to_owned()
        };
        docs.push(pretty::str(if trait_factory {
            format!("return {}__make({initialized});\n}}", decl.name)
        } else {
            format!("return {initialized};\n}}")
        }));
        if !decl.opaque {
            docs.push(pretty::str(format!(
                "\n{export}namespace {} {{\nexport type Input{params} = ",
                decl.name
            )));
            docs.push(input);
            docs.push(pretty::str(";\n}"));
        }
        pretty::concat(docs)
    }
}
