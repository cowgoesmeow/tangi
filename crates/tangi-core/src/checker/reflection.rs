use super::{Checker, ErrorCode, Type};
use crate::parser::ast::{Arg, Expr, ExprKind, TypeDef, TypeExpr, TypeExprKind};

type ReflectedField = (String, bool, bool, bool, bool);

impl Checker {
    pub(super) fn check_reflection(
        &mut self,
        callee: &Expr,
        type_args: &[TypeExpr],
        args: &[Arg],
        call: &Expr,
    ) -> Option<Type> {
        let ExprKind::Member { object, field } = &callee.kind else {
            return None;
        };
        if !matches!(&object.kind, ExprKind::Identifier(name) if name == "Type")
            || !matches!(field.as_str(), "keys" | "values" | "fields" | "is")
            || self.env.has_local_binding("Type")
        {
            return None;
        }
        let predicate = field == "is";
        if type_args.len() != 1 || args.len() != usize::from(predicate) {
            for arg in args {
                self.check_expr(crate::lowering::value(arg));
            }
            self.emit_error(
                format!(
                    "Type.{field} requires one type argument and {} value arguments",
                    usize::from(predicate)
                ),
                call.span,
                ErrorCode::TypeMismatch,
                "invalid reflection arguments",
            );
            return Some(Type::Error);
        }
        for arg in args {
            self.check_expr(crate::lowering::value(arg));
        }
        let ty = self.resolve_type(&type_args[0]);
        let ty = self.reflection_type(ty, 32);
        let result = if predicate {
            primitive_test(&ty).map(|test| (test, Type::Bool))
        } else if field == "values" {
            finite_values(&ty).map(|values| {
                let source = format!(
                    "[{}]",
                    values
                        .iter()
                        .map(literal_source)
                        .collect::<Vec<_>>()
                        .join(", ")
                );
                (source, Type::Tuple(values))
            })
        } else {
            self.reflection_fields(&type_args[0], &ty).map(|fields| {
                let names = fields.iter().map(|(name, _, _, _, _)| name.clone()).collect::<Vec<_>>();
                if field == "keys" {
                    let source = format!("[{}]", names.iter().map(|s| quote(s)).collect::<Vec<_>>().join(", "));
                    (source, Type::Tuple(names.into_iter().map(Type::StringLiteral).collect()))
                } else {
                    let source = format!("[{}]", fields.iter().map(|(name, optional, nullable, readonly, default)| format!(
                        "{{ name: {}, optional: {optional}, nullable: {nullable}, readonly: {readonly}, hasDefault: {default} }}", quote(name)
                    )).collect::<Vec<_>>().join(", "));
                    let element = Type::Record(vec![
                        ("name".into(), literal_union(names)),
                        ("optional".into(), Type::Bool),
                        ("nullable".into(), Type::Bool),
                        ("readonly".into(), Type::Bool),
                        ("hasDefault".into(), Type::Bool),
                    ]);
                    (source, Type::Array(element.into()))
                }
            })
        };
        if let Some((source, result)) = result {
            self.expr_types
                .resolution_mut()
                .reflection
                .insert(call.id, (source, predicate));
            // Reflection creates a fresh literal. Contextualize it like an
            // array literal without widening a tuple already held by a caller.
            match result {
                Type::Tuple(items) if matches!(self.ctx.expected_type, Some(Type::Array(_))) => {
                    Some(Type::Array(member_union(items).into()))
                }
                other => Some(other),
            }
        } else {
            self.emit_error(
                format!(
                    "Type.{field} requires a statically closed {}",
                    if predicate {
                        "primitive or finite literal set"
                    } else if field == "values" {
                        "finite literal set"
                    } else {
                        "record shape"
                    }
                ),
                call.span,
                ErrorCode::TypeMismatch,
                "unsupported reflection target",
            );
            Some(Type::Error)
        }
    }

    fn reflection_type(&mut self, ty: Type, budget: usize) -> Type {
        if budget == 0 {
            return Type::Error;
        }
        if let Type::Named(name) = &ty
            && let Some(info) = self.env.lookup_type(name).cloned()
        {
            if info.opaque || info.attrs.brand {
                return ty;
            }
            match info.def {
                TypeDef::Alias(alias) => {
                    let resolved = self.resolve_type(&alias);
                    return self.reflection_type(resolved, budget - 1);
                }
                TypeDef::StringLiteralUnion(values) => return literal_union(values),
                _ => {}
            }
        }
        ty
    }

    fn reflection_fields(&mut self, target: &TypeExpr, ty: &Type) -> Option<Vec<ReflectedField>> {
        if let Type::Applied { name, args } = ty
            && name == "Readonly"
            && let Some(inner) = args.first()
        {
            let target = match &target.kind {
                TypeExprKind::Named {
                    name, type_args, ..
                } if name == "Readonly" => type_args.first().unwrap_or(target),
                _ => target,
            };
            let inner = self.reflection_type(inner.clone(), 32);
            let inner = self.resolve_named_to_concrete(&inner).unwrap_or(inner);
            let mut fields = self.reflection_fields(target, &inner)?;
            for (_, _, _, readonly, _) in &mut fields {
                *readonly = true;
            }
            return Some(fields);
        }
        if let TypeExprKind::Named {
            name, type_args, ..
        } = &target.kind
            && let Some(info) = self.env.lookup_type(name).cloned()
        {
            if info.opaque || info.attrs.brand {
                return None;
            }
            let fields = crate::record_resolution::fields(name, |owner| {
                self.env
                    .lookup_type(owner)
                    .filter(|info| !info.opaque)
                    .map(|info| (info.type_params.clone(), info.def.clone()))
            });
            if let Some(fields) = fields {
                let parameters = info
                    .type_params
                    .iter()
                    .zip(type_args)
                    .map(|(name, arg)| (name.clone(), self.resolve_type(arg)))
                    .collect::<Vec<_>>();
                let saved = parameters
                    .into_iter()
                    .map(|(name, ty)| {
                        let previous = self.active_type_params.insert(name.clone(), ty);
                        (name, previous)
                    })
                    .collect::<Vec<_>>();
                let result = fields
                    .iter()
                    .map(|field| {
                        let ty = self.resolve_type(&field.type_ann);
                        let (ty, readonly) = reflected_field_type(&ty);
                        (
                            field.name.clone(),
                            ty.is_option(),
                            nullable(ty),
                            readonly,
                            field.default.is_some(),
                        )
                    })
                    .collect();
                for (name, previous) in saved {
                    if let Some(ty) = previous {
                        self.active_type_params.insert(name, ty);
                    } else {
                        self.active_type_params.remove(&name);
                    }
                }
                return Some(result);
            }
        }
        if let Type::Record(fields) = ty {
            return Some(
                fields
                    .iter()
                    .map(|(name, ty)| {
                        let (ty, readonly) = reflected_field_type(ty);
                        (name.clone(), ty.is_option(), nullable(ty), readonly, false)
                    })
                    .collect(),
            );
        }
        None
    }
}

fn reflected_field_type(ty: &Type) -> (&Type, bool) {
    if let Type::Applied { name, args } = ty
        && name == "__ReadonlyField"
        && let Some(inner) = args.first()
    {
        (inner, true)
    } else {
        (ty, false)
    }
}

fn nullable(ty: &Type) -> bool {
    matches!(ty, Type::Null)
        || matches!(ty, Type::TsUnion(parts) if parts.iter().any(nullable))
        || ty.option_inner().is_some_and(nullable)
}

fn finite_values(ty: &Type) -> Option<Vec<Type>> {
    match ty {
        Type::StringLiteral(_) | Type::NumberLiteral(_) | Type::BoolLiteral(_) => {
            Some(vec![ty.clone()])
        }
        Type::Bool => Some(vec![Type::BoolLiteral(true), Type::BoolLiteral(false)]),
        Type::Never => Some(Vec::new()),
        Type::TsUnion(parts) => {
            let mut values = Vec::new();
            for part in parts {
                for value in finite_values(part)? {
                    if !values.contains(&value) {
                        values.push(value);
                    }
                }
            }
            Some(values)
        }
        _ => None,
    }
}

fn literal_union(values: Vec<String>) -> Type {
    member_union(values.into_iter().map(Type::StringLiteral).collect())
}

fn member_union(mut members: Vec<Type>) -> Type {
    match members.len() {
        0 => Type::Never,
        1 => members.pop().unwrap(),
        _ => Type::TsUnion(members),
    }
}

fn primitive_test(ty: &Type) -> Option<String> {
    Some(match ty {
        Type::String => "typeof __value === \"string\"".into(),
        Type::Number => "typeof __value === \"number\"".into(),
        Type::Bool => "typeof __value === \"boolean\"".into(),
        Type::Null => "__value === null".into(),
        Type::Undefined | Type::Unit => "__value === undefined".into(),
        Type::Never => "false".into(),
        Type::StringLiteral(value) => format!("__value === {}", quote(value)),
        Type::NumberLiteral(value) => format!("__value === {value}"),
        Type::BoolLiteral(value) => format!("__value === {value}"),
        Type::Array(inner) if matches!(inner.as_ref(), Type::Unknown) => {
            "globalThis.Array.isArray(__value)".into()
        }
        Type::TsUnion(parts) => {
            let tests = parts
                .iter()
                .map(primitive_test)
                .collect::<Option<Vec<_>>>()?;
            if tests.is_empty() {
                "false".into()
            } else {
                format!("({})", tests.join(" || "))
            }
        }
        _ => return None,
    })
}

fn literal_source(ty: &Type) -> String {
    match ty {
        Type::StringLiteral(value) => quote(value),
        Type::NumberLiteral(value) => value.clone(),
        Type::BoolLiteral(value) => value.to_string(),
        _ => unreachable!("finite_values only returns literal members"),
    }
}

fn quote(value: &str) -> String {
    serde_json::to_string(value).expect("strings serialize")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{diagnostic::Severity, parser::Parser};

    fn analyze(source: &str) -> super::super::ExprTypeMap {
        let program = Parser::new(source).parse_program().unwrap();
        let (diagnostics, types, _, _) = Checker::new().check_full(&program);
        assert!(
            !diagnostics.iter().any(|d| d.severity == Severity::Error),
            "{diagnostics:?}"
        );
        types
    }

    #[test]
    fn catalog_projections_and_reflection_keep_exact_positions() {
        analyze(
            "type Settings = { zebra: \"Z\", alpha: \"A\" }\n\
             export fn keys(): [\"zebra\", \"alpha\"] { Type.keys<Settings>() }\n\
             export fn values(): [\"Z\", \"A\"] { Type.values<Type.Value<Settings>>() }\n\
             export fn key(value: Type.Key<Settings>): Type.Key<Settings> { value }\n\
             export fn element(value: Type.Element<[\"Z\", \"A\"]>): \"Z\" | \"A\" { value }\n\
             export fn indexed(value: Settings[\"zebra\"]): \"Z\" { value }\n\
             export fn projected<K: Type.Key<Settings>>(value: Settings[K]): Settings[K] { value }\n\
             export fn selected(): \"Z\" { projected<\"zebra\">(\"Z\") }\n\
             export fn empty(): {} { {} }\n\
             export fn map(): Map<string, number> { Map.empty<string, number>() }\n\
             export fn set(): Set<string> { Set.empty<string>() }\n\
             export fn inferredMap(): Map<string, number> { Map.empty() }\n\
             export fn inferredSet(): Set<string> { Set.empty() }",
        );
    }

    #[test]
    fn readonly_catalog_shape_preserves_union_field_projections() {
        analyze(
            "struct Metadata { title: string }\n\
             struct Definition { key: string, metadata: Metadata }\n\
             #[satisfies(ReadonlyArray<Definition>)]\n\
             export const catalog = readonly [\n\
                 { key: \"home\", metadata: { title: \"Home\" } },\n\
                 { key: \"settings\", metadata: { title: \"Settings\" } },\n\
             ]\n\
             type Entry = Type.Element<typeof catalog>\n\
             type Key = Entry[\"key\"]\n\
             export fn key(value: Key): \"home\" | \"settings\" { value }",
        );
    }

    #[test]
    fn readonly_catalog_shape_does_not_make_mutable_collections_readonly() {
        let source = "struct Definition { values: Array<number> }\n\
            #[satisfies(ReadonlyArray<Definition>)]\n\
            export const catalog = readonly [{ values: [1, 2] }]";
        let program = Parser::new(source).parse_program().unwrap();
        let diagnostics = Checker::new().check(&program);
        assert!(
            diagnostics
                .iter()
                .any(|diagnostic| diagnostic.severity == Severity::Error
                    && diagnostic.message.contains("does not satisfy"))
        );
    }

    #[test]
    fn empty_payloads_and_structural_dictionary_values_are_checked() {
        analyze(
            "export const empty: Record<string, never> = {}\n\
             export const numeric: Record<string, number> = {}\n\
             export const optional: Option<Record<string, unknown>> = Some({ field: \"value\" })\n\
             export const finite: Record<\"first\" | \"second\", number> = { first: 1, second: 2 }",
        );
        for source in [
            "export const invalid: Record<string, never> = { field: 1 }",
            "export const invalid: Record<string, number> = { field: \"bad\" }",
            "export const invalid: Record<\"required\", number> = {}",
            "export const invalid: Option<Record<string, number>> = Some({ field: \"bad\" })",
        ] {
            let program = Parser::new(source).parse_program().unwrap();
            assert!(
                Checker::new()
                    .check(&program)
                    .iter()
                    .any(|diagnostic| diagnostic.severity == Severity::Error),
                "{source}"
            );
        }
    }

    #[test]
    fn array_runtime_evidence_does_not_claim_element_types() {
        assert_eq!(
            primitive_test(&Type::Array(Type::Unknown.into())).as_deref(),
            Some("globalThis.Array.isArray(__value)")
        );
        assert!(primitive_test(&Type::Array(Type::String.into())).is_none());
    }

    #[test]
    fn catalog_index_rejects_unknown_key() {
        let program = Parser::new(
            "type Settings = { home: string }\nexport fn invalid(value: Settings[\"missing\"]) { value }",
        ).parse_program().unwrap();
        assert!(
            Checker::new()
                .check(&program)
                .iter()
                .any(|diagnostic| diagnostic.severity == Severity::Error
                    && diagnostic.message.contains("indexed type key"))
        );
    }

    #[test]
    fn reflection_preserves_finite_names_and_declared_order() {
        let types = analyze(
            "struct User { zebra: string, alpha: Option<number>, count: number = 1 }\n\
             export fn keys(): Array<\"zebra\" | \"alpha\" | \"count\"> { Type.keys<User>() }\n\
             export fn fields() { Type.fields<User>() }",
        );
        let plans = &types.resolution().reflection;
        assert!(
            plans
                .values()
                .any(|(source, predicate)| !predicate
                    && source == "[\"zebra\", \"alpha\", \"count\"]")
        );
        let fields = plans
            .values()
            .find(|(source, _)| source.contains("hasDefault"))
            .unwrap();
        assert!(fields.0.contains(
            "name: \"alpha\", optional: true, nullable: false, readonly: false, hasDefault: false"
        ));
        assert!(fields.0.contains(
            "name: \"count\", optional: false, nullable: false, readonly: false, hasDefault: true"
        ));
    }

    #[test]
    fn readonly_utility_preserves_field_presence_metadata() {
        let types = analyze(
            "struct User { name: string, age: Option<number> }\n\
             export fn fields() { Type.fields<Readonly<User>>() }",
        );
        let fields = types
            .resolution()
            .reflection
            .values()
            .find(|(source, _)| source.contains("hasDefault"))
            .unwrap();
        assert!(fields.0.contains(
            "name: \"name\", optional: false, nullable: false, readonly: true, hasDefault: false"
        ));
        assert!(fields.0.contains(
            "name: \"age\", optional: true, nullable: false, readonly: true, hasDefault: false"
        ));
    }

    #[test]
    fn declared_readonly_is_field_specific() {
        let types = analyze(
            "struct User { readonly id: number, name: string }\n\
             export fn fields() { Type.fields<User>() }",
        );
        let fields = types
            .resolution()
            .reflection
            .values()
            .find(|(source, _)| source.contains("hasDefault"))
            .unwrap();
        assert!(
            fields
                .0
                .contains("name: \"id\", optional: false, nullable: false, readonly: true")
        );
        assert!(
            fields
                .0
                .contains("name: \"name\", optional: false, nullable: false, readonly: false")
        );
    }

    #[test]
    fn finite_values_and_primitive_tests_are_static() {
        let types = analyze(
            "type Method = \"GET\" | \"POST\"\n\
             export fn methods(): Array<Method> { Type.values<Method>() }\n\
             export fn accepts(value: unknown): boolean { Type.is<Method>(value) }\n\
             export fn numeric(value: unknown): boolean { Type.is<number>(value) }",
        );
        let plans = &types.resolution().reflection;
        assert!(
            plans
                .values()
                .any(|(source, predicate)| !predicate && source == "[\"GET\", \"POST\"]")
        );
        assert!(plans.values().any(|(source, predicate)| *predicate
            && source == "(__value === \"GET\" || __value === \"POST\")"));
        assert!(
            plans
                .values()
                .any(|(source, predicate)| *predicate && source == "typeof __value === \"number\"")
        );
    }

    #[test]
    fn rejects_open_values_structural_guards_and_invalid_arity() {
        for expression in [
            "Type.values<string>()",
            "Type.is<User>(value)",
            "Type.keys<User>(value)",
            "Type.is<number>()",
        ] {
            let source = format!(
                "struct User {{ name: string }}\nexport fn test(value: unknown) {{ {expression} }}"
            );
            let program = Parser::new(&source).parse_program().unwrap();
            let diagnostics = Checker::new().check(&program);
            assert!(
                diagnostics
                    .iter()
                    .any(|d| d.severity == Severity::Error && d.message.contains("Type.")),
                "{diagnostics:?}"
            );
        }
    }

    #[test]
    fn escaping_and_deduplication_preserve_literal_membership() {
        let ty = Type::TsUnion(vec![
            Type::StringLiteral("a\"b".into()),
            Type::StringLiteral("a\"b".into()),
        ]);
        assert_eq!(
            finite_values(&ty).unwrap(),
            vec![Type::StringLiteral("a\"b".into())]
        );
        assert_eq!(
            primitive_test(&ty).unwrap(),
            "(__value === \"a\\\"b\" || __value === \"a\\\"b\")"
        );
    }

    #[test]
    fn numeric_and_boolean_literal_sets_retain_types_and_runtime_values() {
        let types = analyze(
            "type Flag = 1 | 2 | true | false\n\
             export fn values(): Array<Flag> { Type.values<Flag>() }\n\
             export fn accepts(value: unknown): boolean { Type.is<Flag>(value) }",
        );
        let plans = &types.resolution().reflection;
        assert!(
            plans
                .values()
                .any(|(source, predicate)| !predicate && source == "[1, 2, true, false]")
        );
        assert!(plans.values().any(|(source, predicate)| *predicate
            && source
                == "(__value === 1 || __value === 2 || __value === true || __value === false)"));
    }
}
