use super::generator::TypeScriptGenerator;
use crate::checker::Type;
use crate::parser::ast::{TypeDef, TypedTypeDecl};
use crate::pretty::{self, Document};
use std::collections::HashMap;

impl TypeScriptGenerator<'_> {
    pub(super) fn replay_mutation(&self, owner: &str, value: &str) -> String {
        let options = self.ctx.type_attrs[owner]
            .patch
            .as_ref()
            .expect("checked patch");
        let fields = crate::record_resolution::fields_for_emission(owner, |name| {
            self.ctx.type_defs.get(name).map(|def| {
                (
                    self.ctx.decl_params.get(name).cloned().unwrap_or_default(),
                    def.clone(),
                )
            })
        })
        .expect("checked record shape");
        let entries = fields
            .iter()
            .filter(|field| {
                !options
                    .only
                    .as_ref()
                    .is_some_and(|only| !only.contains(&field.name))
                    && !options
                        .skip
                        .as_ref()
                        .is_some_and(|skip| skip.contains(&field.name))
            })
            .map(|field| {
                let key = serde_json::to_string(&field.name).expect("field string");
                let access = format!("{value}[{key}]");
                let annotation = Self::field_annotation(&field.type_ann).0;
                let payload = if options.nested.contains(&field.name) {
                    self.replay_mutation(
                        &annotation.base_name().expect("checked nested record"),
                        &access,
                    )
                } else {
                    access
                };
                format!("[{key}]: {payload}")
            })
            .collect::<Vec<_>>()
            .join(", ");
        format!("({{ {entries} }})")
    }

    pub(super) fn emit_enum_eq(&mut self, decl: &TypedTypeDecl) -> Document {
        if !decl.attrs.eq {
            return pretty::nil();
        }
        let params = if decl.type_params.is_empty() {
            String::new()
        } else {
            format!("<{}>", decl.type_params.join(", "))
        };
        let owner = format!("{}{params}", decl.name);
        let body = self.compare_definition(
            &Type::Named(decl.name.clone()),
            &decl.def,
            "a",
            "b",
            true,
            &mut HashMap::new(),
        );
        pretty::str(format!(
            "eq: function{params}(a: {owner}, b: {owner}): boolean {{ return {body}; }},"
        ))
    }

    pub(super) fn emit_derived_decl(&mut self, decl: &TypedTypeDecl) -> Document {
        if (!decl.attrs.eq && decl.attrs.patch.is_none())
            || (!decl.opaque && matches!(decl.def, TypeDef::Union(_)))
        {
            return pretty::nil();
        }
        let name = &decl.name;
        let params = if decl.type_params.is_empty() {
            String::new()
        } else {
            format!("<{}>", decl.type_params.join(", "))
        };
        let owner = format!("{name}{params}");
        let export = if decl.exported || decl.internal {
            "export "
        } else {
            ""
        };
        let mut out = String::new();
        let ty_owner = Type::Named(name.clone());
        if decl.attrs.eq {
            // Compare this declaration's data, but honor Eq on each child.
            let body =
                self.compare_definition(&ty_owner, &decl.def, "a", "b", true, &mut HashMap::new());
            if decl.opaque {
                let cast = if decl.exported {
                    format!(" as unknown as ${name}Representation{params}")
                } else {
                    String::new()
                };
                out.push_str(&format!("{export}namespace {name} {{ export function eq{params}(left: {owner}, right: {owner}): boolean {{ const a = left{cast}; const b = right{cast}; return {body}; }} }}\n"));
            } else {
                out.push_str(&format!("{name}.eq = function{params}(a: {owner}, b: {owner}): boolean {{ return {body}; }};\n"));
            }
        }
        if let Some(options) = &decl.attrs.patch {
            let all_fields = crate::record_resolution::fields_for_emission(name, |owner| {
                self.ctx.type_defs.get(owner).map(|def| {
                    (
                        self.ctx.decl_params.get(owner).cloned().unwrap_or_default(),
                        def.clone(),
                    )
                })
            })
            .expect("checked record shape");
            let fields: Vec<_> = all_fields
                .iter()
                .filter(|f| {
                    !options
                        .only
                        .as_ref()
                        .is_some_and(|only| !only.contains(&f.name))
                        && !options
                            .skip
                            .as_ref()
                            .is_some_and(|skip| skip.contains(&f.name))
                })
                .collect();
            out.push_str(&format!(
                "{export}namespace {name} {{\n  export type Mutation{params} = {{\n"
            ));
            for field in &fields {
                let key = serde_json::to_string(&field.name).expect("field string");
                let nested = options.nested.contains(&field.name);
                let annotation = Self::field_annotation(&field.type_ann).0;
                let field_ty = self.emit_type_expr(annotation);
                let mut ty = Self::doc_to_string(&field_ty);
                if nested {
                    if let crate::parser::ast::TypeExprKind::Named {
                        name, type_args, ..
                    } = &annotation.kind
                    {
                        ty = format!(
                            "{name}.Mutation{}",
                            Self::doc_to_string(&self.emit_type_args(type_args))
                        );
                    }
                }
                out.push_str(&format!("    {key}?: {ty};\n"));
            }
            out.push_str("  };\n");
            out.push_str(&format!("  export type Changes{params} = {{\n"));
            for field in &fields {
                let key = serde_json::to_string(&field.name).expect("field string");
                let ty = Self::doc_to_string(
                    &self.emit_type_expr(Self::field_annotation(&field.type_ann).0),
                );
                out.push_str(&format!("    {key}?: {{ before: {ty}; after: {ty} }};\n"));
            }
            out.push_str("  };\n}\n");
            out.push_str(&format!("{name}.diff = function{params}(a: {owner}, b: {owner}): {name}.Changes{params} {{\n    const changes: {name}.Changes{params} = globalThis.Object.create(null);\n"));
            for (index, field) in fields.iter().enumerate() {
                let key = serde_json::to_string(&field.name).expect("field string");
                let left = format!("before{index}");
                let right = format!("after{index}");
                out.push_str(&format!(
                    "    const {left} = a[{key}], {right} = b[{key}];\n"
                ));
                let ty = self
                    .ctx
                    .pattern_field_type(&ty_owner, Self::field_annotation(&field.type_ann).0);
                let same = self.derived_compare(&ty, &left, &right, false);
                let entry =
                    self.history_entry(field, options.nested.contains(&field.name), &left, &right);
                out.push_str(&format!("    if (!({same})) changes[{key}] = {entry};\n"));
            }
            out.push_str("    return changes;\n};\n");
            let apply = self.fresh_capture_name();
            out.push_str(&format!("function {apply}{params}(a: {owner}, changes: {name}.Mutation{params}, history?: {name}.Changes{params}): {owner} {{\n    let result: {{ -readonly [K in keyof {owner}]: {owner}[K] }} = a;\n"));
            for (index, field) in fields.iter().enumerate() {
                let key = serde_json::to_string(&field.name).expect("field string");
                let ty = self
                    .ctx
                    .pattern_field_type(&ty_owner, Self::field_annotation(&field.type_ann).0);
                out.push_str(&format!("    if (globalThis.Object.prototype.hasOwnProperty.call(changes, {key})) {{\n    const change{index} = changes[{key}];\n"));
                let optional = ty.is_option();
                if !optional {
                    out.push_str(&format!("    if (change{index} === undefined) throw new globalThis.TypeError('Cannot clear required field ' + {key});\n"));
                }
                out.push_str(&format!("    const before{index} = a[{key}];\n"));
                let replacement = if options.nested.contains(&field.name) {
                    format!(
                        "{}.patch(before{index}, change{index})",
                        Self::field_annotation(&field.type_ann)
                            .0
                            .base_name()
                            .expect("checked nested record")
                    )
                } else {
                    format!("change{index}")
                };
                let field_type = Self::doc_to_string(
                    &self.emit_type_expr(Self::field_annotation(&field.type_ann).0),
                );
                out.push_str(&format!(
                    "      const value{index} = ({replacement}) as {field_type};\n"
                ));
                let same = self.derived_compare(
                    &ty,
                    &format!("before{index}"),
                    &format!("value{index}"),
                    false,
                );
                let entry = self.history_entry(
                    field,
                    options.nested.contains(&field.name),
                    &format!("before{index}"),
                    &format!("value{index}"),
                );
                out.push_str(&format!("      if (!({same})) {{\n        if (result === a) result = {{ ...a }};\n        if (history) history[{key}] = {entry};\n"));
                if optional {
                    out.push_str(&format!(
                        "        if (value{index} === undefined) delete result[{key}]; else "
                    ));
                }
                out.push_str(&format!(
                    "result[{key}] = value{index};\n      }}\n    }}\n"
                ));
            }
            out.push_str("    return result;\n}\n");
            // An omitted `constructor` otherwise inherits Object.constructor's
            // Function type in TypeScript. Check only the supplied mutation keys,
            // without widening the declared field's value type.
            let (patch_params, mutation_type, mutation_value) = if fields
                .iter()
                .any(|field| field.name == "constructor")
            {
                let mutation = self.fresh_capture_name();
                let key = self.fresh_capture_name();
                let mut generics = decl.type_params.clone();
                generics.push(format!("{mutation} extends object"));
                (
                    format!("<{}>", generics.join(", ")),
                    format!(
                        "{mutation} & {{ [{key} in keyof {mutation}]: {key} extends keyof {name}.Mutation{params} ? Required<{name}.Mutation{params}>[{key}] : never }}"
                    ),
                    // The mapped parameter checks own keys. The internal reader
                    // also tests hasOwnProperty before indexing the mutation.
                    format!("mutation as unknown as {name}.Mutation{params}"),
                )
            } else {
                (
                    params.clone(),
                    format!("{name}.Mutation{params}"),
                    "mutation".to_owned(),
                )
            };
            out.push_str(&format!("{name}.patch = function{patch_params}(a: {owner}, mutation: {mutation_type}): {owner} {{ return {apply}(a, {mutation_value}); }};\n"));
            out.push_str(&format!("{name}.patchWithChanges = function{patch_params}(a: {owner}, mutation: {mutation_type}): {{ value: {owner}; changes: {name}.Changes{params} }} {{ const changes: {name}.Changes{params} = globalThis.Object.create(null); const value = {apply}(a, {mutation_value}, changes); return {{ value, changes }}; }};\n"));
        }
        pretty::str(out)
    }

    fn history_entry(
        &mut self,
        field: &crate::parser::ast::TypedRecordField,
        nested: bool,
        before: &str,
        after: &str,
    ) -> String {
        let pair = format!("{{ before: {before}, after: {after} }}");
        if !nested {
            return pair;
        }
        let annotation = Self::field_annotation(&field.type_ann).0;
        let owner = annotation.base_name().expect("checked nested record");
        let ty = Self::doc_to_string(&self.emit_type_expr(annotation));
        let mutation = self.replay_mutation(&owner, "value");
        // Keep complete before/after snapshots while retaining the owner's
        // selected nested shape for replay, including absent optional fields.
        // Symbols survive pick/compose without becoming history field keys.
        format!(
            "globalThis.Object.assign({pair}, {{ [globalThis.Symbol.for('tangi.mutation.replay')]: (value: {ty}) => {mutation} }})"
        )
    }

    pub(super) fn derived_compare(
        &mut self,
        ty: &Type,
        left: &str,
        right: &str,
        custom: bool,
    ) -> String {
        self.compare_typed(ty, left, right, custom, &mut HashMap::new())
    }

    fn compare_typed(
        &mut self,
        ty: &Type,
        left: &str,
        right: &str,
        custom: bool,
        active: &mut HashMap<String, String>,
    ) -> String {
        let ty = ty.resolved();
        if let Some(inner) = ty.option_inner() {
            let body = self.compare_typed(inner, left, right, custom, active);
            return format!(
                "({left} === {right} || ({left} !== undefined && {right} !== undefined && {body}))"
            );
        }
        match &ty {
            Type::Applied { name, args }
                if matches!(name.as_str(), "Readonly" | "__ReadonlyField") && args.len() == 1 =>
            {
                self.compare_typed(&args[0], left, right, custom, active)
            }
            Type::Named(name) | Type::Applied { name, .. } | Type::Opaque { name, .. } => {
                if custom
                    && (self.ctx.type_attrs.get(name).is_some_and(|attrs| attrs.eq)
                        || self
                            .ctx
                            .for_block_fns
                            .contains_key(&(name.clone(), "eq".to_owned())))
                {
                    let binding = self.ctx.type_binding(name);
                    return format!("{binding}.eq({left}, {right})");
                }
                if let Some(function) = active.get(name) {
                    return format!("{function}({left}, {right})");
                }
                if let Some(def) = self.ctx.type_defs.get(name).cloned() {
                    let function = format!("$eq{}", active.len());
                    active.insert(name.clone(), function.clone());
                    let parameter_a = format!("$a{}", active.len());
                    let parameter_b = format!("$b{}", active.len());
                    let body = self.compare_definition(
                        &ty,
                        &def,
                        &parameter_a,
                        &parameter_b,
                        custom,
                        active,
                    );
                    active.remove(name);
                    // The operands provide the exact specialization, including
                    // imported aliases and recursive generic arguments.
                    return format!(
                        "(function {function}({parameter_a}: typeof {left}, {parameter_b}: typeof {left}): boolean {{ return {body}; }})({left}, {right})"
                    );
                }
                format!("{left} === {right}")
            }
            Type::Array(inner) => {
                let item = self.fresh_capture_name();
                let index = self.fresh_capture_name();
                let body =
                    self.compare_typed(inner, &item, &format!("{right}[{index}]"), custom, active);
                format!(
                    "({left} === {right} || ({left}.length === {right}.length && {left}.every(({item}, {index}) => ({index} in {right}) && {body}) && {right}.every((_, {index}) => {index} in {left})))"
                )
            }
            Type::Map { value, .. } => {
                let key = self.fresh_capture_name();
                let value_name = self.fresh_capture_name();
                let other = self.fresh_capture_name();
                let body = self.compare_typed(value, &value_name, &other, custom, active);
                format!(
                    "({left} === {right} || ({left}.size === {right}.size && Array.from({left}).every(([{key}, {value_name}]) => {{ if (!{right}.has({key})) return false; const {other} = {right}.get({key})!; return {body}; }})))"
                )
            }
            Type::Set { .. } => format!(
                "({left} === {right} || ({left}.size === {right}.size && Array.from({left}).every($v => {right}.has($v))))"
            ),
            Type::Record(fields) => {
                let parts: Vec<_> = fields
                    .iter()
                    .map(|(key, ty)| {
                        let key = serde_json::to_string(key).expect("field string");
                        self.compare_typed(
                            ty,
                            &format!("{left}[{key}]"),
                            &format!("{right}[{key}]"),
                            custom,
                            active,
                        )
                    })
                    .collect();
                format!(
                    "({})",
                    if parts.is_empty() {
                        "true".to_owned()
                    } else {
                        parts.join(" && ")
                    }
                )
            }
            Type::Tuple(parts) => {
                let parts: Vec<_> = parts
                    .iter()
                    .enumerate()
                    .map(|(index, ty)| {
                        self.compare_typed(
                            ty,
                            &format!("{left}[{index}]"),
                            &format!("{right}[{index}]"),
                            custom,
                            active,
                        )
                    })
                    .collect();
                format!(
                    "({})",
                    if parts.is_empty() {
                        "true".to_owned()
                    } else {
                        parts.join(" && ")
                    }
                )
            }
            Type::Union { .. } if ty.is_result() => {
                let ok = self.compare_typed(
                    ty.result_ok().expect("Result payload"),
                    &format!("{left}.value"),
                    &format!("{right}.value"),
                    custom,
                    active,
                );
                let err = self.compare_typed(
                    ty.result_err().expect("Result error"),
                    &format!("{left}.error"),
                    &format!("{right}.error"),
                    custom,
                    active,
                );
                format!(
                    "({left} === {right} || ({left}.ok ? ({right}.ok && {ok}) : (!{right}.ok && {err})))"
                )
            }
            Type::Union { name, .. } => {
                if let Some(def) = self.ctx.type_defs.get(name).cloned() {
                    self.compare_definition(&ty, &def, left, right, custom, active)
                } else {
                    format!("{left} === {right}")
                }
            }
            Type::Settable(inner) => {
                let body = self.compare_typed(inner, left, right, custom, active);
                format!("({left} === {right} || ({left} != null && {right} != null && {body}))")
            }
            _ => format!("{left} === {right}"),
        }
    }

    fn compare_definition(
        &mut self,
        owner: &Type,
        def: &crate::parser::ast::TypedTypeDef,
        left: &str,
        right: &str,
        custom: bool,
        active: &mut HashMap<String, String>,
    ) -> String {
        match def {
            TypeDef::Record(_) => {
                let fields = match owner {
                    Type::Named(name) | Type::Applied { name, .. } | Type::Opaque { name, .. } => {
                        crate::record_resolution::fields_for_emission(name, |owner| {
                            self.ctx.type_defs.get(owner).map(|def| {
                                (
                                    self.ctx.decl_params.get(owner).cloned().unwrap_or_default(),
                                    def.clone(),
                                )
                            })
                        })
                        .expect("checked record shape")
                    }
                    _ => def.record_fields().cloned().collect(),
                };
                let parts: Vec<_> = fields
                    .iter()
                    .map(|field| {
                        let key = serde_json::to_string(&field.name).expect("field string");
                        let ty = self.ctx.pattern_field_type(owner, &field.type_ann);
                        self.compare_typed(
                            &ty,
                            &format!("{left}[{key}]"),
                            &format!("{right}[{key}]"),
                            custom,
                            active,
                        )
                    })
                    .collect();
                format!(
                    "({left} === {right} || ({}))",
                    if parts.is_empty() {
                        "true".to_owned()
                    } else {
                        parts.join(" && ")
                    }
                )
            }
            TypeDef::Alias(target) => {
                let ty = self.ctx.pattern_field_type(owner, target);
                self.compare_typed(&ty, left, right, custom, active)
            }
            TypeDef::Union(variants) => {
                let mut cases = String::new();
                for variant in variants {
                    let tag = serde_json::to_string(&variant.name).expect("variant string");
                    let parts: Vec<_> = variant
                        .fields
                        .iter()
                        .enumerate()
                        .map(|(index, field)| {
                            let key = field.name.clone().unwrap_or_else(|| {
                                crate::type_layout::positional_field_name(
                                    index,
                                    variant.fields.len(),
                                )
                            });
                            let key = serde_json::to_string(&key).expect("field string");
                            let ty = self.ctx.pattern_field_type(owner, &field.type_ann);
                            self.compare_typed(
                                &ty,
                                &format!("{left}[{key}]"),
                                &format!("{right}[{key}]"),
                                custom,
                                active,
                            )
                        })
                        .collect();
                    cases.push_str(&format!(
                        "if ({left}.__tag === {tag} && {right}.__tag === {tag}) return {};",
                        if parts.is_empty() {
                            "true".to_owned()
                        } else {
                            parts.join(" && ")
                        }
                    ));
                }
                format!("({left} === {right} || (() => {{ {cases} return false; }})())")
            }
            TypeDef::StringLiteralUnion(_) => format!("{left} === {right}"),
        }
    }
}
