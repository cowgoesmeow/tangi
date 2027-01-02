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
        let context = self.ctx;
        let constructor = context
            .class_impl_blocks
            .get(&decl.name)
            .into_iter()
            .flatten()
            .flat_map(|block| &block.functions)
            .find(|function| function.name == "constructor");
        let inherited = base.is_some() && constructor.is_none();
        for field in &fields {
            docs.push(Document::Origin(Some(field.span)));
            let private = decl.attrs.private_fields.contains(&field.name);
            let initializer = inherited.then_some(field.default.as_ref()).flatten();
            if !private && initializer.is_none() {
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
            } else if private && initializer.is_none() {
                "!: "
            } else {
                ": "
            }));
            docs.push(self.emit_type_expr(annotation));
            if let Some(initializer) = initializer {
                docs.push(pretty::str(format!(
                    " = ((self: {}{generics}) => ",
                    decl.name
                )));
                docs.push(self.emit_class_initializer(initializer));
                docs.push(pretty::str(")(this)"));
            }
            docs.push(Document::Origin(None));
            docs.push(pretty::str(";\n"));
        }
        if let Some(constructor) = constructor {
            docs.push(self.emit_explicit_constructor(decl, constructor, &generics));
        } else if base.is_none() {
            let private_constructor = fields.iter().any(|field| {
                decl.attrs.private_fields.contains(&field.name) && field.default.is_none()
            });
            docs.push(pretty::str(if private_constructor {
                "private constructor($input: { "
            } else {
                "constructor($input: { "
            }));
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
            docs.push(pretty::str("const self = this;\n"));
            for field in &fields {
                let key = serde_json::to_string(&field.name).expect("field name");
                let target = if decl.attrs.private_fields.contains(&field.name) {
                    format!("this.#{}", field.name)
                } else {
                    format!("this[{key}]")
                };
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
        }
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
    fn emit_explicit_constructor(
        &mut self,
        decl: &TypedTypeDecl,
        constructor: &TypedFunctionDecl,
        generics: &str,
    ) -> Document {
        let mut docs = Vec::new();
        for signature in &constructor.overload_signatures {
            docs.push(pretty::str("constructor("));
            docs.push(self.emit_constructor_parameters(signature, true));
            docs.push(pretty::str(");\n"));
        }
        docs.push(pretty::str("constructor("));
        docs.push(self.emit_constructor_parameters(constructor, false));
        docs.push(pretty::str(") {\n"));
        if decl
            .attrs
            .class
            .as_deref()
            .is_some_and(|base| !base.is_empty())
        {
            docs.push(pretty::str(format!(
                "let self!: {}{generics};\n",
                decl.name
            )));
        } else {
            docs.push(pretty::str("const self = this;\n"));
            docs.push(self.emit_constructor_initializers(decl, Some(constructor)));
        }
        docs.push(self.emit_constructor_body(decl, constructor, &constructor.body));
        docs.push(pretty::str("}\n"));
        pretty::concat(docs)
    }

    fn emit_constructor_parameters(
        &mut self,
        constructor: &TypedFunctionDecl,
        signature: bool,
    ) -> Document {
        let mut docs = Vec::new();
        for (index, param) in constructor.params.iter().enumerate() {
            if index != 0 {
                docs.push(pretty::str(", "));
            }
            docs.push(pretty::str(&param.name));
            if signature && param.default.is_some() {
                docs.push(pretty::str("?"));
            }
            if let Some(annotation) = &param.type_ann {
                let (annotation, _) = Self::field_annotation(annotation);
                docs.push(pretty::str(": "));
                docs.push(self.emit_type_expr(annotation));
            }
            if !signature && let Some(default) = &param.default {
                docs.push(pretty::str(" = "));
                docs.push(self.emit_parameter_default(default));
            }
        }
        pretty::concat(docs)
    }

    fn emit_constructor_initializers(
        &mut self,
        decl: &TypedTypeDecl,
        constructor: Option<&TypedFunctionDecl>,
    ) -> Document {
        let mut docs = Vec::new();
        for field in decl.def.record_fields() {
            let binding = constructor.and_then(|constructor| {
                constructor
                    .params
                    .iter()
                    .find(|param| param.field_binding && param.name == field.name)
            });
            if binding.is_none() && field.default.is_none() {
                continue;
            }
            let target = if decl.attrs.private_fields.contains(&field.name) {
                format!("this.#{}", field.name)
            } else {
                format!(
                    "this[{}]",
                    serde_json::to_string(&field.name).expect("field name")
                )
            };
            if let Some(binding) = binding {
                if self.optional_field(Self::field_annotation(&field.type_ann).0) {
                    docs.push(pretty::str(format!(
                        "if ({} !== undefined) {{ {target} = {}; }}\n",
                        binding.name, binding.name
                    )));
                } else {
                    docs.push(pretty::str(format!("{target} = {};\n", binding.name)));
                }
            } else if let Some(default) = &field.default {
                docs.push(pretty::str(format!("{target} = ")));
                docs.push(self.emit_class_initializer(default));
                docs.push(pretty::str(";\n"));
            }
        }
        pretty::concat(docs)
    }

    fn emit_constructor_body(
        &mut self,
        decl: &TypedTypeDecl,
        constructor: &TypedFunctionDecl,
        body: &crate::parser::ast::TypedExpr,
    ) -> Document {
        use crate::parser::ast::{ExprKind, ItemKind};
        let mut docs = Vec::new();
        match &body.kind {
            ExprKind::Block(items) => {
                for item in items {
                    match &item.kind {
                        ItemKind::Expr(expr) => {
                            docs.push(self.emit_constructor_body(decl, constructor, expr))
                        }
                        ItemKind::Assign {
                            place: Some(place),
                            value,
                            ..
                        } if matches!(&place.kind, ExprKind::Member { object, .. }
                                if matches!(&object.kind, ExprKind::Identifier(name) if name == "self")) =>
                        {
                            let ExprKind::Member { field, .. } = &place.kind else {
                                unreachable!()
                            };
                            let target = if decl.attrs.private_fields.contains(field) {
                                format!("this.#{field}")
                            } else {
                                format!(
                                    "this[{}]",
                                    serde_json::to_string(field).expect("field name")
                                )
                            };
                            docs.push(pretty::str(format!("{target} = ")));
                            docs.push(self.emit_expr(value));
                            docs.push(pretty::str(";\n"));
                        }
                        _ => docs.push(self.emit_item(item)),
                    }
                }
            }
            ExprKind::Call { callee, args, .. } if matches!(&callee.kind, ExprKind::Identifier(name) if name == "super") =>
            {
                docs.push(pretty::str("super("));
                docs.push(self.emit_args(args));
                docs.push(pretty::str(");\nself = this;\n"));
                docs.push(self.emit_constructor_initializers(decl, Some(constructor)));
            }
            ExprKind::If {
                branches,
                otherwise,
            } => {
                for (index, branch) in branches.iter().enumerate() {
                    docs.push(pretty::str(if index == 0 { "if (" } else { "else if (" }));
                    docs.push(self.emit_expr(&branch.condition));
                    docs.push(pretty::str(") {\n"));
                    docs.push(self.emit_constructor_body(decl, constructor, &branch.body));
                    docs.push(pretty::str("}\n"));
                }
                docs.push(pretty::str("else {\n"));
                docs.push(self.emit_constructor_body(decl, constructor, otherwise));
                docs.push(pretty::str("}\n"));
            }
            ExprKind::Try {
                body,
                catch,
                finally,
            } => {
                docs.push(pretty::str("try {\n"));
                docs.push(self.emit_constructor_body(decl, constructor, body));
                docs.push(pretty::str("}\n"));
                if let Some((binding, body)) = catch {
                    docs.push(pretty::str(binding.as_ref().map_or_else(
                        || "catch {\n".to_owned(),
                        |binding| format!("catch ({binding}) {{\n"),
                    )));
                    docs.push(self.emit_constructor_body(decl, constructor, body));
                    docs.push(pretty::str("}\n"));
                }
                if let Some(finally) = finally {
                    docs.push(pretty::str("finally {\n"));
                    docs.push(self.emit_constructor_body(decl, constructor, finally));
                    docs.push(pretty::str("}\n"));
                }
            }
            ExprKind::Match { subject, arms } => {
                let name = format!("$constructorMatch{}", body.id.0);
                let matched = format!("{name}Done");
                docs.push(pretty::str(format!("{{ const {name} = ")));
                docs.push(self.emit_expr(subject));
                docs.push(pretty::str(format!(";\nlet {matched} = false;\n")));
                let mut subject = (**subject).clone();
                subject.kind = ExprKind::Identifier(name);
                for arm in arms {
                    let (condition, bindings) = self.emit_pattern(&subject, &arm.pattern);
                    docs.push(pretty::str(format!("if (!{matched} && (")));
                    docs.push(condition);
                    docs.push(pretty::str(")) {\n"));
                    for (binding, value) in bindings {
                        docs.push(pretty::str(format!("const {binding} = {value};\n")));
                    }
                    if let Some(guard) = &arm.guard {
                        docs.push(pretty::str("if ("));
                        docs.push(self.emit_expr(guard));
                        docs.push(pretty::str(") {\n"));
                    }
                    docs.push(pretty::str(format!("{matched} = true;\n")));
                    docs.push(self.emit_constructor_body(decl, constructor, &arm.body));
                    if arm.guard.is_some() {
                        docs.push(pretty::str("}\n"));
                    }
                    docs.push(pretty::str("}\n"));
                }
                docs.push(pretty::str(format!(
                    "if (!{matched}) throw new Error(\"non-exhaustive match\");\n}}\n"
                )));
            }
            ExprKind::Throw(value) => {
                docs.push(pretty::str("throw "));
                docs.push(self.emit_expr(value));
                docs.push(pretty::str(";\n"));
            }
            _ => {
                docs.push(self.emit_expr(body));
                docs.push(pretty::str(";\n"));
            }
        }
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
        if !function.overload_signatures.is_empty() {
            let mut projected = function.clone();
            projected.exported = false;
            if !instance {
                let owner_params = self.ctx.decl_params.get(owner).cloned().unwrap_or_default();
                for signature in &mut projected.overload_signatures {
                    for name in &owner_params {
                        signature.type_params.push(crate::parser::ast::TypeParam {
                            name: name.clone(),
                            bounds: Vec::new(),
                            constraint: None,
                            default: None,
                        });
                    }
                }
            }
            let name = super::expression::property_key(&function.name);
            docs.push(
                self.emit_overload_signatures(
                    &projected,
                    &name,
                    usize::from(instance),
                    if instance { "" } else { "static " },
                )
                .0,
            );
        }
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
