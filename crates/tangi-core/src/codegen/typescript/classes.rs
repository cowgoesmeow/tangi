use super::generator::TypeScriptGenerator;
use crate::parser::ast::{TypedFunctionDecl, TypedTypeDecl};
use crate::pretty::{self, Document};

impl TypeScriptGenerator<'_> {
    pub(super) fn emit_class_decl(&mut self, decl: &TypedTypeDecl) -> Document {
        let outer_class = self.lexical_class.replace(decl.name.clone());
        let export = if decl.exported { "export " } else { "" };
        let generics = if decl.type_params.is_empty() {
            String::new()
        } else {
            format!("<{}>", decl.type_params.join(", "))
        };
        let base = decl.attrs.class.as_deref().filter(|base| !base.is_empty());
        let mut docs = vec![pretty::str(format!(
            "{export}class {}{generics}",
            decl.name
        ))];
        if let Some(base) = base {
            docs.push(pretty::str(format!(" extends {base}")));
        }
        if !decl.attrs.satisfies.is_empty() {
            docs.push(pretty::str(format!(
                " implements {}",
                decl.attrs.satisfies.join(", ")
            )));
        }
        docs.push(pretty::str(" {\n"));
        let fields: Vec<_> = decl.def.record_fields().collect();
        for field in &fields {
            docs.push(Document::Origin(Some(field.span)));
            let private = decl.attrs.private_fields.contains(&field.name);
            if !private {
                docs.push(pretty::str("declare "));
            }
            let (annotation, readonly) = Self::field_annotation(&field.type_ann);
            if readonly {
                docs.push(pretty::str("readonly "));
            }
            docs.push(pretty::str(if private {
                format!("#{}", field.name)
            } else {
                super::expression::property_key(&field.name).into_owned()
            }));
            docs.push(pretty::str(if self.optional_field(annotation) {
                "?: "
            } else if private {
                "!: "
            } else {
                ": "
            }));
            docs.push(self.emit_type_expr(annotation));
            docs.push(Document::Origin(None));
            docs.push(pretty::str(";\n"));
        }
        let private_constructor = fields.iter().any(|field| {
            decl.attrs.private_fields.contains(&field.name) && field.default.is_none()
        });
        docs.push(pretty::str(if private_constructor {
            "private constructor($input: "
        } else {
            "constructor($input: "
        }));
        docs.push(pretty::str("{ "));
        for field in &fields {
            let (annotation, _) = Self::field_annotation(&field.type_ann);
            docs.push(pretty::str(super::expression::property_key(&field.name)));
            docs.push(pretty::str(
                if field.default.is_some() || self.optional_field(annotation) {
                    "?: "
                } else {
                    ": "
                },
            ));
            docs.push(self.emit_type_expr(annotation));
            docs.push(pretty::str("; "));
        }
        docs.push(pretty::str(
            if fields.iter().all(|field| {
                field.default.is_some()
                    || self.optional_field(Self::field_annotation(&field.type_ann).0)
            }) {
                "} = {}) {\n"
            } else {
                "}) {\n"
            },
        ));
        let context = self.ctx;
        let constructor = context
            .class_impl_blocks
            .get(&decl.name)
            .into_iter()
            .flatten()
            .flat_map(|block| &block.functions)
            .find(|function| function.name == "constructor");
        if base.is_some() {
            if let Some(constructor) = constructor {
                for (index, param) in constructor.params.iter().enumerate() {
                    let field = fields
                        .iter()
                        .find(|field| field.name == param.name)
                        .expect("checked constructor field");
                    let key = serde_json::to_string(&field.name).expect("field name");
                    docs.push(pretty::str(format!("const $base${index} = ")));
                    if let Some(default) = &field.default {
                        docs.push(pretty::str(format!("Object.prototype.hasOwnProperty.call($input, {key}) ? $input[{key}]! : ")));
                        docs.push(self.emit_class_initializer(default));
                    } else {
                        docs.push(pretty::str(format!("$input[{key}]")));
                    }
                    docs.push(pretty::str(";\n"));
                }
                if let Some(args) = crate::parser::ast::constructor_super_args(&constructor.body) {
                    docs.push(pretty::str("super(...(("));
                    for (index, param) in constructor.params.iter().enumerate() {
                        if index != 0 {
                            docs.push(pretty::str(", "));
                        }
                        docs.push(pretty::str(format!("{}: typeof $base${index}", param.name)));
                    }
                    docs.push(pretty::str(") => ["));
                    for (index, arg) in args.iter().enumerate() {
                        if index != 0 {
                            docs.push(pretty::str(", "));
                        }
                        docs.push(self.emit_expr(crate::lowering::value(arg)));
                    }
                    docs.push(pretty::str("] as const)("));
                    for index in 0..constructor.params.len() {
                        if index != 0 {
                            docs.push(pretty::str(", "));
                        }
                        docs.push(pretty::str(format!("$base${index}")));
                    }
                    docs.push(pretty::str("));\n"));
                }
            } else {
                docs.push(pretty::str("super();\n"));
            }
        }
        docs.push(pretty::str("const self = this;\n"));
        for field in &fields {
            let key = serde_json::to_string(&field.name).expect("field name");
            let target = if decl.attrs.private_fields.contains(&field.name) {
                format!("this.#{}", field.name)
            } else {
                format!("this[{key}]")
            };
            if let Some(index) = constructor.and_then(|constructor| {
                constructor
                    .params
                    .iter()
                    .position(|param| param.name == field.name)
            }) {
                if self.optional_field(Self::field_annotation(&field.type_ann).0) {
                    docs.push(pretty::str(format!(
                        "if ($base${index} !== undefined) {target} = $base${index};\n"
                    )));
                } else {
                    docs.push(pretty::str(format!("{target} = $base${index};\n")));
                }
                continue;
            }
            if field.default.is_none()
                && self.optional_field(Self::field_annotation(&field.type_ann).0)
            {
                docs.push(pretty::str(format!(
                    "if ($input[{key}] !== undefined) {target} = $input[{key}];\n"
                )));
                continue;
            }
            docs.push(pretty::str(format!("{target} = ")));
            if let Some(default) = &field.default {
                docs.push(pretty::str(format!(
                    "Object.prototype.hasOwnProperty.call($input, {key}) ? $input[{key}]! : "
                )));
                docs.push(self.emit_class_initializer(default));
            } else {
                docs.push(pretty::str(format!("$input[{key}]")));
            }
            docs.push(pretty::str(";\n"));
        }
        docs.push(pretty::str("}\n"));
        if let Some(blocks) = self.ctx.class_impl_blocks.get(&decl.name) {
            for block in blocks {
                for function in &block.functions {
                    if function.name != "constructor" {
                        docs.push(Document::Origin(Some(block.span)));
                        docs.push(self.emit_class_method(function, &decl.name, &generics));
                        docs.push(Document::Origin(None));
                    }
                }
            }
        }
        docs.push(pretty::str("}"));
        docs.push(pretty::str(format!(
            "\n{export}namespace {} {{ export type Input{generics} = {{ ",
            decl.name
        )));
        for field in &fields {
            if decl.attrs.private_fields.contains(&field.name) {
                continue;
            }
            let (annotation, _) = Self::field_annotation(&field.type_ann);
            docs.push(pretty::str(super::expression::property_key(&field.name)));
            docs.push(pretty::str(
                if field.default.is_some() || self.optional_field(annotation) {
                    "?: "
                } else {
                    ": "
                },
            ));
            docs.push(self.emit_type_expr(annotation));
            docs.push(pretty::str("; "));
        }
        docs.push(pretty::str("}; }"));
        self.lexical_class = outer_class;
        pretty::concat(docs)
    }

    fn emit_class_initializer(&mut self, value: &crate::parser::ast::TypedExpr) -> Document {
        let (declarations, body) = self.in_projection_scope(|generator| generator.emit_expr(value));
        if let Some(declarations) = declarations {
            pretty::concat([
                pretty::str("(() => { "),
                declarations,
                pretty::str("return "),
                body,
                pretty::str("; })()"),
            ])
        } else {
            body
        }
    }

    fn emit_class_method(
        &mut self,
        function: &TypedFunctionDecl,
        owner: &str,
        owner_generics: &str,
    ) -> Document {
        let instance = crate::parser::ast::params_have_self(&function.params);
        let mut docs = Vec::new();
        if !instance {
            docs.push(pretty::str("static "));
        }
        if function.async_fn {
            docs.push(pretty::str("async "));
        }
        docs.push(pretty::str(super::expression::property_key(&function.name)));
        let generics: Vec<_> = function
            .type_params
            .iter()
            .map(|param| param.name.as_str())
            .chain(
                (!instance)
                    .then(|| self.ctx.decl_params.get(owner))
                    .flatten()
                    .into_iter()
                    .flatten()
                    .map(String::as_str),
            )
            .collect();
        if !generics.is_empty() {
            docs.push(pretty::str(format!("<{}>", generics.join(", "))));
        }
        docs.push(pretty::str("("));
        for (index, param) in function
            .params
            .iter()
            .skip(usize::from(instance))
            .enumerate()
        {
            if index != 0 {
                docs.push(pretty::str(", "));
            }
            docs.push(pretty::str(&param.name));
            if let Some(annotation) = &param.type_ann {
                docs.push(pretty::str(": "));
                docs.push(self.emit_type_expr(annotation));
            }
            if let Some(default) = &param.default {
                docs.push(pretty::str(" = "));
                docs.push(self.emit_parameter_default(default));
            }
        }
        docs.push(pretty::str(")"));
        if let Some((parameter, target)) = function.predicate.as_deref() {
            docs.push(pretty::str(format!(": {parameter} is ")));
            docs.push(self.emit_type_expr(target));
        } else if let Some(result) = &function.return_type {
            docs.push(pretty::str(if function.async_fn {
                ": Promise<"
            } else {
                ": "
            }));
            docs.push(self.emit_type_expr(result));
            if function.async_fn {
                docs.push(pretty::str(">"));
            }
        }
        if instance {
            docs.push(pretty::str(format!(
                " {{ return ({}(self: {owner}{owner_generics}) => ",
                if function.async_fn { "async " } else { "" }
            )));
            docs.push(self.emit_function_contents(function, false, false));
            docs.push(pretty::str(")(this); }\n"));
        } else {
            docs.push(pretty::str(" "));
            docs.push(self.emit_function_contents(function, false, false));
            docs.push(pretty::str("\n"));
        }
        pretty::concat(docs)
    }
}
