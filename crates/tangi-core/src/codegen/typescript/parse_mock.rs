use crate::checker::Type;
use crate::parser::ast::{
    Arg, RecordEntry, TypeDef, TypeExprKind, TypedArg, TypedExpr, TypedTypeDef, TypedTypeExpr,
};
use crate::pretty::{self, Document};
use crate::type_layout::{ERROR_FIELD, OK_FIELD, TAG_FIELD, VALUE_FIELD};

use super::expression::expr_contains_await;
use super::generator::{THROW_MOCK_FUNCTION, TypeScriptGenerator};

impl<'a> TypeScriptGenerator<'a> {
    // ── Parse<T> Validation Codegen ─────────────────────────────

    /// Use the checker’s finite validator, including any imported definitions.
    pub(super) fn emit_parse(
        &mut self,
        type_arg: &TypedTypeExpr,
        value: &TypedExpr,
        id: crate::parser::ast::ExprId,
    ) -> Document {
        self.emit_validation(type_arg, value, id, false)
    }

    pub(super) fn emit_validation(
        &mut self,
        type_arg: &TypedTypeExpr,
        value: &TypedExpr,
        id: crate::parser::ast::ExprId,
        tail: bool,
    ) -> Document {
        let value_doc = self.emit_expr(value);
        let Some(parsed) = self.ctx.resolution.validators.get(&id) else {
            // Analysis still walks rejected modules for diagnostics. E058
            // already prevents publication; never invent a weaker check.
            return pretty::nil();
        };
        let mut checks = String::new();
        let repeated = self
            .ctx
            .resolution
            .validators
            .values()
            .any(|other| !std::ptr::eq(other, parsed) && other == parsed);
        let binding = if self.reserved_capture_names.contains("__v") && !repeated {
            self.fresh_capture_name()
        } else {
            "__v".to_owned()
        };
        self.emit_parse_checks(&mut checks, &binding, parsed, "");
        let type_doc = self.emit_type_expr(type_arg);
        let type_str = Self::doc_to_string(&type_doc);

        let active = checks.contains("__active.");
        // Share validation code, never validation state. A generic result lets
        // aliases use the same runtime shape without referring to local types
        // in a module-level declaration.
        // A shared declaration costs more than a short primitive check.
        if repeated
            && (active || checks.len() >= 256 || self.reserved_capture_names.contains("__v"))
        {
            let name = if let Some(name) = self.validation_helpers.get(&checks) {
                name.clone()
            } else {
                let name = self.fresh_capture_name();
                self.validation_helpers.insert(checks, name.clone());
                name
            };
            return pretty::concat([
                pretty::str(format!(
                    "{}{name}<{type_str}>(",
                    if tail { "return " } else { "" }
                )),
                value_doc,
                pretty::str(if tail { ");" } else { ")" }),
            ]);
        }
        let (open, close) = if tail {
            ("{", "; }")
        } else if expr_contains_await(value) {
            ("(await (async () => {", "; })())")
        } else {
            ("(() => {", "; })()")
        };

        pretty::concat([
            pretty::str(format!("{open} const {binding} = ")),
            value_doc,
            pretty::str(if active {
                "; { const __active = new WeakSet<object>(); "
            } else {
                "; "
            }),
            pretty::str(checks),
            pretty::str(format!(
                "return {{ {OK_FIELD}: true as const, {VALUE_FIELD}: {binding} as {type_str} }}{}{}",
                if active { "; }" } else { "" },
                close
            )),
        ])
    }

    /// Emit checks for the finite shape accepted by the shared validator planner.
    fn emit_parse_checks(&mut self, out: &mut String, accessor: &str, ty: &Type, path: &str) {
        match &ty.resolved() {
            Type::String => self.emit_typeof_check(out, accessor, "string", path),
            Type::StringLiteral(value) => {
                Self::emit_literal_check(out, accessor, std::slice::from_ref(value));
            }
            Type::Number => self.emit_typeof_check(out, accessor, "number", path),
            Type::Bool => self.emit_typeof_check(out, accessor, "boolean", path),
            Type::Null => {
                out.push_str(&format!("if ({accessor} !== null) return {{ {OK_FIELD}: false as const, {ERROR_FIELD}: new Error(\"Expected null\") }}; "));
            }
            Type::TsUnion(members) if members.contains(&Type::Null) => {
                let inner = members
                    .iter()
                    .find(|ty| !matches!(ty, Type::Null))
                    .expect("validated nullable union");
                out.push_str(&format!("if ({accessor} !== null) {{ "));
                self.emit_parse_checks(out, accessor, inner, path);
                out.push_str("} ");
            }
            Type::TsUnion(members)
                if !members.is_empty()
                    && members.iter().all(|m| matches!(m, Type::StringLiteral(_))) =>
            {
                let values: Vec<_> = members
                    .iter()
                    .filter_map(|m| match m {
                        Type::StringLiteral(value) => Some(value.clone()),
                        _ => None,
                    })
                    .collect();
                Self::emit_literal_check(out, accessor, &values);
            }
            Type::Array(inner) => {
                self.emit_array_check(out, accessor, path);
                Self::emit_cycle_enter(out, accessor);
                let idx_var = format!("__i{}", accessor.len());
                let elem_accessor = format!("{accessor}[{idx_var}]");
                let elem_path = element_path(path, &format!("\" + {idx_var} + \""));
                out.push_str(&format!(
                    "for (let {idx_var} = 0; {idx_var} < {accessor}.length; {idx_var}++) {{ "
                ));
                out.push_str(&format!("if (!Object.prototype.hasOwnProperty.call({accessor}, {idx_var})) return {{ {OK_FIELD}: false as const, {ERROR_FIELD}: new Error(\"Sparse array\") }}; "));
                self.emit_parse_checks(out, &elem_accessor, inner, &elem_path);
                out.push_str("} ");
                out.push_str(&format!("__active.delete({accessor}); "));
            }
            Type::Record(fields) => {
                self.emit_object_check(out, accessor, path);
                Self::emit_cycle_enter(out, accessor);
                for (name, field_ty) in fields {
                    let key = serde_json::to_string(name).expect("field name");
                    let field_accessor = format!("({accessor} as any)[{key}]");
                    let own = format!("Object.prototype.hasOwnProperty.call({accessor}, {key})");
                    if field_ty.option_inner().is_some() || matches!(field_ty, Type::Settable(_)) {
                        out.push_str(&format!("if ({own}) {{ "));
                    } else {
                        out.push_str(&format!("if (!{own}) return {{ {OK_FIELD}: false as const, {ERROR_FIELD}: new Error(\"Missing required field\") }}; "));
                    }
                    self.emit_parse_checks(out, &field_accessor, field_ty, path);
                    if field_ty.option_inner().is_some() || matches!(field_ty, Type::Settable(_)) {
                        out.push_str("} ");
                    }
                }
                out.push_str(&format!("__active.delete({accessor}); "));
            }
            Type::Settable(inner) => {
                out.push_str(&format!(
                    "if ({accessor} !== undefined && {accessor} !== null) {{ "
                ));
                self.emit_parse_checks(out, accessor, inner, path);
                out.push_str("} ");
            }
            resolved @ Type::Union { .. } => {
                if let Some(inner) = resolved.option_inner() {
                    out.push_str(&format!("if ({accessor} !== undefined) {{ "));
                    self.emit_parse_checks(out, accessor, inner, path);
                    out.push_str("} ");
                } else {
                    unreachable!("unsupported union passed parse validation");
                }
            }
            Type::Tuple(members) => {
                // A tuple is an array at run time, with a fixed length.
                self.emit_array_check(out, accessor, path);
                self.emit_length_check(out, accessor, members.len(), path);
                Self::emit_cycle_enter(out, accessor);
                for (index, member) in members.iter().enumerate() {
                    let member_accessor = format!("{accessor}[{index}]");
                    out.push_str(&format!("if (!Object.prototype.hasOwnProperty.call({accessor}, {index})) return {{ {OK_FIELD}: false as const, {ERROR_FIELD}: new Error(\"Sparse tuple\") }}; "));
                    let member_path = element_path(path, &index.to_string());
                    self.emit_parse_checks(out, &member_accessor, member, &member_path);
                }
                out.push_str(&format!("__active.delete({accessor}); "));
            }
            Type::Unknown => {}
            Type::Unit | Type::Undefined => {
                out.push_str(&format!("if ({accessor} !== undefined) return {{ {OK_FIELD}: false as const, {ERROR_FIELD}: new Error(\"Expected undefined\") }}; "));
            }
            Type::Never => {
                out.push_str(&format!("return {{ {OK_FIELD}: false as const, {ERROR_FIELD}: new Error(\"Uninhabited type\") }}; "));
            }
            _ => unreachable!("unsupported type passed parse validation"),
        }
    }

    fn emit_literal_check(out: &mut String, accessor: &str, values: &[String]) {
        let invalid = values
            .iter()
            .map(|value| {
                format!(
                    "{accessor} !== {}",
                    serde_json::to_string(value).expect("literal")
                )
            })
            .collect::<Vec<_>>()
            .join(" && ");
        out.push_str(&format!("if ({invalid}) return {{ {OK_FIELD}: false as const, {ERROR_FIELD}: new Error(\"Invalid literal\") }}; "));
    }

    fn emit_cycle_enter(out: &mut String, accessor: &str) {
        out.push_str(&format!("if (__active.has({accessor})) return {{ {OK_FIELD}: false as const, {ERROR_FIELD}: new Error(\"Cyclic input\") }}; __active.add({accessor}); "));
    }

    #[allow(clippy::unused_self)]
    fn emit_typeof_check(&self, out: &mut String, accessor: &str, expected: &str, path: &str) {
        let err_prefix = error_prefix(path);
        out.push_str(&format!(
            "if (typeof {accessor} !== \"{expected}\") return {{ {OK_FIELD}: false as const, {ERROR_FIELD}: new Error(\"{err_prefix}expected {expected}, got \" + typeof {accessor}) }}; "
        ));
    }

    #[allow(clippy::unused_self)]
    fn emit_object_check(&self, out: &mut String, accessor: &str, path: &str) {
        let err_prefix = error_prefix(path);
        out.push_str(&format!(
            "if (typeof {accessor} !== \"object\" || {accessor} === null || Array.isArray({accessor})) return {{ {OK_FIELD}: false as const, {ERROR_FIELD}: new Error(\"{err_prefix}expected object, got \" + typeof {accessor}) }}; "
        ));
    }

    /// A tuple carries a fixed number of elements, so the length is part
    /// of the shape the checker validated.
    #[allow(clippy::unused_self)]
    fn emit_length_check(&self, out: &mut String, accessor: &str, expected: usize, path: &str) {
        let err_prefix = error_prefix(path);
        out.push_str(&format!(
            "if ({accessor}.length !== {expected}) return {{ {OK_FIELD}: false as const, {ERROR_FIELD}: new Error(\"{err_prefix}expected {expected} elements, got \" + {accessor}.length) }}; "
        ));
    }

    #[allow(clippy::unused_self)]
    fn emit_array_check(&self, out: &mut String, accessor: &str, path: &str) {
        let err_prefix = error_prefix(path);
        out.push_str(&format!(
            "if (!Array.isArray({accessor})) return {{ {OK_FIELD}: false as const, {ERROR_FIELD}: new Error(\"{err_prefix}expected array, got \" + typeof {accessor}) }}; "
        ));
    }

    // ── Mock codegen ─────────────────────────────────────────────

    pub(super) fn emit_mock(
        &mut self,
        type_arg: &TypedTypeExpr,
        overrides: &[TypedArg],
        counter: &mut usize,
    ) -> Document {
        self.emit_mock_for_type(type_arg, overrides, counter, "")
    }

    #[allow(clippy::too_many_lines)]
    fn emit_mock_for_type(
        &mut self,
        type_expr: &TypedTypeExpr,
        overrides: &[TypedArg],
        counter: &mut usize,
        field_name: &str,
    ) -> Document {
        match &type_expr.kind {
            TypeExprKind::Named {
                name, type_args, ..
            } => match name.as_str() {
                "string" => {
                    *counter += 1;
                    let label = if field_name.is_empty() {
                        "string"
                    } else {
                        field_name
                    };
                    pretty::str(format!("\"mock-{label}-{counter}\""))
                }
                "number" => {
                    *counter += 1;
                    pretty::str(format!("{counter}"))
                }
                "boolean" => {
                    let result = if (*counter).is_multiple_of(2) {
                        "true"
                    } else {
                        "false"
                    };
                    *counter += 1;
                    pretty::str(result)
                }
                "Array" => {
                    if let Some(elem_type) = type_args.first() {
                        pretty::concat([
                            pretty::str("["),
                            self.emit_mock_for_type(elem_type, &[], counter, field_name),
                            pretty::str("]"),
                        ])
                    } else {
                        pretty::str("[]")
                    }
                }
                "Option" => {
                    if let Some(inner_type) = type_args.first() {
                        self.emit_mock_for_type(inner_type, &[], counter, field_name)
                    } else {
                        pretty::str("undefined")
                    }
                }
                _ => self.emit_mock_for_name(name, overrides, counter),
            },
            TypeExprKind::Record(fields) => {
                let mut docs = vec![pretty::str("{ ")];
                for (i, field) in fields.iter().enumerate() {
                    if i > 0 {
                        docs.push(pretty::str(", "));
                    }
                    let has_override = overrides.iter().find(|arg| {
                        if let Arg::Named { label, .. } = arg {
                            label == &field.name
                        } else {
                            false
                        }
                    });
                    docs.push(pretty::str(format!("{}: ", field.name)));
                    if let Some(Arg::Named { value, .. }) = has_override {
                        docs.push(self.emit_expr(value));
                    } else {
                        docs.push(self.emit_mock_for_type(
                            &field.type_ann,
                            &[],
                            counter,
                            &field.name,
                        ));
                    }
                }
                docs.push(pretty::str(" }"));
                pretty::concat(docs)
            }
            TypeExprKind::Array(inner) => pretty::concat([
                pretty::str("["),
                self.emit_mock_for_type(inner, &[], counter, field_name),
                pretty::str("]"),
            ]),
            TypeExprKind::Tuple(types) => {
                let mut docs = vec![pretty::str("[")];
                for (i, ty) in types.iter().enumerate() {
                    if i > 0 {
                        docs.push(pretty::str(", "));
                    }
                    docs.push(self.emit_mock_for_type(ty, &[], counter, ""));
                }
                docs.push(pretty::str("]"));
                pretty::concat(docs)
            }
            TypeExprKind::StringLiteral(value) => pretty::str(format!("\"{value}\"")),
            TypeExprKind::Function { .. }
            | TypeExprKind::TypeOf(_)
            | TypeExprKind::Intersection(_) => pretty::str(THROW_MOCK_FUNCTION),
        }
    }

    /// Mock a value for a written type name.
    ///
    /// An alias means whatever its right-hand side means, so this asks
    /// `TypeContext::alias_target` for the chain, the same function
    /// `parse<T>` reads. A name that declares its own shape mocks that
    /// shape, and an unknown name mocks an empty object.
    fn emit_mock_for_name(
        &mut self,
        name: &str,
        overrides: &[TypedArg],
        counter: &mut usize,
    ) -> Document {
        if let Some(target) = self.ctx.alias_target(name).cloned() {
            return self.emit_mock_for_type(&target, overrides, counter, name);
        }
        let Some(type_def) = self.ctx.type_defs.get(name).cloned() else {
            return pretty::str("{}");
        };

        self.emit_mock_for_typedef(&type_def, name, overrides, counter)
    }

    #[allow(clippy::too_many_lines)]
    fn emit_mock_for_typedef(
        &mut self,
        type_def: &TypedTypeDef,
        type_name: &str,
        overrides: &[TypedArg],
        counter: &mut usize,
    ) -> Document {
        match type_def {
            TypeDef::Record(entries) => {
                let mut docs = vec![pretty::str("{ ")];
                let mut first = true;
                for entry in entries {
                    match entry {
                        RecordEntry::Field(field) => {
                            if !first {
                                docs.push(pretty::str(", "));
                            }
                            first = false;
                            let has_override = overrides.iter().find(|arg| {
                                if let Arg::Named { label, .. } = arg {
                                    label == &field.name
                                } else {
                                    false
                                }
                            });
                            docs.push(pretty::str(format!("{}: ", field.name)));
                            if let Some(Arg::Named { value, .. }) = has_override {
                                docs.push(self.emit_expr(value));
                            } else {
                                docs.push(self.emit_mock_for_type(
                                    &field.type_ann,
                                    &[],
                                    counter,
                                    &field.name,
                                ));
                            }
                        }
                        RecordEntry::Spread(spread) => {
                            if let Some(TypeDef::Record(spread_entries)) =
                                self.ctx.type_defs.get(&spread.type_name).cloned()
                            {
                                for spread_entry in &spread_entries {
                                    if let RecordEntry::Field(field) = spread_entry {
                                        if !first {
                                            docs.push(pretty::str(", "));
                                        }
                                        first = false;
                                        let has_override = overrides.iter().find(|arg| {
                                            if let Arg::Named { label, .. } = arg {
                                                label == &field.name
                                            } else {
                                                false
                                            }
                                        });
                                        docs.push(pretty::str(format!("{}: ", field.name)));
                                        if let Some(Arg::Named { value, .. }) = has_override {
                                            docs.push(self.emit_expr(value));
                                        } else {
                                            docs.push(self.emit_mock_for_type(
                                                &field.type_ann,
                                                &[],
                                                counter,
                                                &field.name,
                                            ));
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                docs.push(pretty::str(" }"));
                pretty::concat(docs)
            }
            TypeDef::Union(variants) => {
                if let Some(variant) = variants.first() {
                    if variant.fields.is_empty() {
                        pretty::str(format!("{{ {TAG_FIELD}: \"{}\" as const }}", variant.name))
                    } else {
                        let mut docs = vec![pretty::str(format!(
                            "{{ {TAG_FIELD}: \"{}\" as const",
                            variant.name
                        ))];
                        for field in &variant.fields {
                            let fname = field
                                .name
                                .clone()
                                .unwrap_or_else(|| VALUE_FIELD.to_string());
                            docs.push(pretty::str(format!(", {fname}: ")));
                            docs.push(self.emit_mock_for_type(
                                &field.type_ann,
                                &[],
                                counter,
                                &fname,
                            ));
                        }
                        docs.push(pretty::str(" }"));
                        pretty::concat(docs)
                    }
                } else {
                    pretty::str("{}")
                }
            }
            TypeDef::StringLiteralUnion(variants) => {
                if let Some(first) = variants.first() {
                    pretty::str(format!("\"{first}\""))
                } else {
                    pretty::str("\"\"")
                }
            }
            // `emit_mock_for_name` follows an alias chain before it gets
            // here, so this arm only fires for a definition handed in
            // directly, such as the target of a record spread.
            TypeDef::Alias(type_expr) => {
                self.emit_mock_for_type(type_expr, overrides, counter, type_name)
            }
        }
    }
}

/// The `field 'name': ` prefix an error message carries when the check is
/// nested inside a record or an array. The top level has no prefix.
fn error_prefix(path: &str) -> String {
    if path.is_empty() {
        return String::new();
    }

    format!("{path}: ")
}

/// The path an element reports, built from the path of the array or the
/// tuple that holds it. `index` is already rendered: an array passes the
/// loop variable inside a string concatenation, and a tuple passes a
/// literal position.
fn element_path(path: &str, index: &str) -> String {
    if path.is_empty() {
        return format!("element [{index}]");
    }

    format!("{path} element [{index}]")
}
