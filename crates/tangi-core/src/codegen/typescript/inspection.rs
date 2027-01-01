use std::collections::{BTreeMap, HashMap, HashSet};

use super::generator::{TypeContext, TypeScriptGenerator};
use crate::checker::Type;
use crate::lexer::span::Span;
use crate::parser::ast::{RecordEntry, TypeDef, TypeExprKind, TypedExpr, TypedTypeExpr};
use crate::pretty::{self, Document};
use serde_json::{Value, json};

struct Schemas<'a> {
    ctx: &'a TypeContext,
    definitions: BTreeMap<String, Value>,
    active: HashSet<String>,
}

fn hidden() -> Value {
    json!({"kind": "redact"})
}
fn primitive() -> Value {
    json!({"kind": "primitive"})
}

impl Schemas<'_> {
    fn named(&mut self, name: &str, args: Vec<Value>) -> Value {
        let ctx = self.ctx;
        if self
            .ctx
            .type_attrs
            .get(name)
            .is_some_and(|attrs| attrs.sensitive)
        {
            return hidden();
        }
        let key = format!(
            "{name}:{}",
            serde_json::to_string(&args).expect("schema serialization")
        );
        if !self.definitions.contains_key(&key) {
            // Polymorphic recursion may keep changing the type arguments. Do not
            // expand an unbounded family of schemas just to print a value.
            if !self.active.insert(name.to_owned()) {
                return hidden();
            }
            self.definitions.insert(key.clone(), hidden());
            let parameters = ctx
                .decl_params
                .get(name)
                .into_iter()
                .flatten()
                .cloned()
                .zip(args)
                .collect();
            let schema = match ctx.type_defs.get(name) {
                Some(TypeDef::Record(entries)) => {
                    let mut fields = Vec::new();
                    for entry in entries {
                        match entry {
                            RecordEntry::Field(field) => fields.push(json!([
                                field.name,
                                if field.sensitive {
                                    hidden()
                                } else {
                                    self.annotation(&field.type_ann, &parameters)
                                }
                            ])),
                            RecordEntry::Spread(spread) => {
                                let schema = match &spread.type_expr {
                                    Some(annotation) => self.annotation(annotation, &parameters),
                                    None => self.named(&spread.type_name, Vec::new()),
                                };
                                let definition = if schema["kind"] == "ref" {
                                    schema["name"]
                                        .as_str()
                                        .and_then(|name| self.definitions.get(name))
                                } else {
                                    Some(&schema)
                                };
                                if let Some(inherited) =
                                    definition.and_then(|schema| schema["fields"].as_array())
                                {
                                    fields.extend(inherited.iter().cloned());
                                }
                            }
                        }
                    }
                    json!({"kind": "record", "fields": fields})
                }
                Some(TypeDef::Alias(annotation)) => self.annotation(annotation, &parameters),
                Some(TypeDef::StringLiteralUnion(_)) => primitive(),
                Some(TypeDef::Union(variants)) => {
                    let mut schemas = serde_json::Map::new();
                    for variant in variants {
                        let mut fields = vec![json!(["__tag", primitive()])];
                        for (index, field) in variant.fields.iter().enumerate() {
                            let key = field.name.clone().unwrap_or_else(|| {
                                if variant.fields.len() == 1 {
                                    "value".into()
                                } else {
                                    format!("_{index}")
                                }
                            });
                            fields
                                .push(json!([key, self.annotation(&field.type_ann, &parameters)]));
                        }
                        schemas.insert(
                            variant.name.clone(),
                            json!({"kind":"record", "fields": fields}),
                        );
                    }
                    json!({"kind": "union", "variants": schemas})
                }
                None => hidden(),
            };
            self.definitions.insert(key.clone(), schema);
            self.active.remove(name);
        }
        json!({"kind": "ref", "name": key})
    }

    fn annotation(
        &mut self,
        annotation: &TypedTypeExpr,
        parameters: &HashMap<String, Value>,
    ) -> Value {
        match &annotation.kind {
            TypeExprKind::Named {
                name, type_args, ..
            } => {
                if let Some(schema) = parameters.get(name) {
                    return schema.clone();
                }
                let args: Vec<_> = type_args
                    .iter()
                    .map(|arg| self.annotation(arg, parameters))
                    .collect();
                match name.as_str() {
                    "string" | "number" | "boolean" | "bool" | "null" | "undefined" => primitive(),
                    "Array" | "Option" | "Set" if args.len() == 1 => {
                        json!({"kind": match name.as_str() { "Array" => "array", "Option" => "option", _ => "set" }, "item": args[0]})
                    }
                    "Map" if args.len() == 2 => json!({"kind":"map", "items":args}),
                    "Record" if args.len() == 2 => json!({"kind":"dictionary", "items":args}),
                    "Result" if args.len() == 2 => json!({"kind":"result", "items":args}),
                    _ => self.named(name, args),
                }
            }
            TypeExprKind::Array(item) => {
                json!({"kind":"array", "item":self.annotation(item, parameters)})
            }
            TypeExprKind::Tuple(items) => {
                json!({"kind":"tuple", "items":items.iter().map(|item| self.annotation(item, parameters)).collect::<Vec<_>>()})
            }
            TypeExprKind::Record(fields) => {
                json!({"kind":"record", "fields": fields.iter().map(|field| json!([field.name, if field.sensitive { hidden() } else { self.annotation(&field.type_ann, parameters) }])).collect::<Vec<_>>()})
            }
            TypeExprKind::StringLiteral(_) => primitive(),
            _ => hidden(),
        }
    }

    fn ty(&mut self, ty: &Type) -> Value {
        match ty.resolved() {
            Type::Named(name) | Type::Opaque { name, .. } => self.named(&name, Vec::new()),
            Type::Applied { name, args } => {
                let args = args.iter().map(|arg| self.ty(arg)).collect();
                self.named(&name, args)
            }
            Type::Number
            | Type::String
            | Type::StringLiteral(_)
            | Type::NumberLiteral(_)
            | Type::BoolLiteral(_)
            | Type::Bool
            | Type::Null
            | Type::Undefined
            | Type::Unit => primitive(),
            Type::Array(item) => json!({"kind":"array", "item":self.ty(&item)}),
            Type::Tuple(items) => {
                json!({"kind":"tuple", "items":items.iter().map(|item| self.ty(item)).collect::<Vec<_>>()})
            }
            Type::Record(fields) => {
                json!({"kind":"record", "fields":fields.iter().map(|(name, ty)| json!([name, self.ty(ty)])).collect::<Vec<_>>()})
            }
            Type::Set { element } => json!({"kind":"set", "item":self.ty(&element)}),
            Type::Map { key, value } => {
                json!({"kind":"map", "items":[self.ty(&key), self.ty(&value)]})
            }
            Type::RecordMap { key, value } => {
                json!({"kind":"dictionary", "items":[self.ty(&key), self.ty(&value)]})
            }
            Type::Union { .. } if ty.is_option() => {
                json!({"kind":"option", "item": self.ty(ty.option_inner().expect("option"))})
            }
            Type::Union { .. } if ty.is_result() => {
                json!({"kind":"result", "items":[self.ty(ty.result_ok().expect("result")), self.ty(ty.result_err().expect("result"))]})
            }
            Type::Union { name, .. } => self.named(&name, Vec::new()),
            _ => hidden(),
        }
    }
}

impl TypeScriptGenerator<'_> {
    pub(super) fn inspection_view(&self, value: &str, ty: &Type) -> String {
        let mut schemas = Schemas {
            ctx: self.ctx,
            definitions: BTreeMap::new(),
            active: HashSet::new(),
        };
        let root = schemas.ty(ty);
        format!(
            "{}({value}, {root}, {})",
            include_str!("inspection_runtime.ts"),
            serde_json::to_string(&schemas.definitions).expect("schema serialization")
        )
    }

    pub(super) fn inspection_adapter(&mut self, ty: &Type, span: Span) -> String {
        let binding = self.fresh_capture_name();
        let view = self.inspection_view(&binding, ty);
        format!(
            "(<T,>({binding}: T): T => {{ globalThis.console.debug(\"Debug.inspect at {}:{}\", {view}); return {binding}; }})",
            span.line, span.column
        )
    }

    pub(super) fn inspection_expr_adapter(&mut self, input: &TypedExpr, span: Span) -> String {
        let binding = self.fresh_capture_name();
        let view = self.inspection_expr_view(&binding, input);
        format!(
            "(<T,>({binding}: T): T => {{ globalThis.console.debug(\"Debug.inspect at {}:{}\", {view}); return {binding}; }})",
            span.line, span.column
        )
    }

    pub(super) fn inspection_expr_view(&self, value: &str, expr: &TypedExpr) -> String {
        if self.ctx.resolution.sensitive_exprs.contains(&expr.id) {
            "\"[REDACTED]\"".into()
        } else {
            self.inspection_view(value, &expr.ty)
        }
    }

    pub(super) fn inspection_parameters_view(
        &self,
        value: &str,
        parameters: &[crate::parser::ast::TypedParam],
    ) -> String {
        let mut schemas = Schemas {
            ctx: self.ctx,
            definitions: BTreeMap::new(),
            active: HashSet::new(),
        };
        let items: Vec<_> = parameters
            .iter()
            .map(|parameter| {
                parameter
                    .type_ann
                    .as_ref()
                    .map_or_else(hidden, |annotation| {
                        schemas.annotation(annotation, &HashMap::new())
                    })
            })
            .collect();
        let root = json!({"kind":"tuple", "items":items});
        format!(
            "{}({value}, {root}, {})",
            include_str!("inspection_runtime.ts"),
            serde_json::to_string(&schemas.definitions).expect("schema serialization")
        )
    }

    pub(super) fn emit_inspect(&mut self, input: &TypedExpr, span: Span) -> Document {
        let binding = self.fresh_capture_name();
        let view = self.inspection_expr_view(&binding, input);
        let value = self.emit_expr(input);
        pretty::concat([
            pretty::str(format!(
                "(<T,>({binding}: T): T => {{ globalThis.console.debug(\"Debug.inspect at {}:{}\", {view}); return {binding}; }})(",
                span.line, span.column
            )),
            value,
            pretty::str(")"),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn emit(source: &str, tests: bool) -> String {
        let program = crate::parser::Parser::new(source)
            .parse_program()
            .expect("parse");
        let (diagnostics, types, invalid, shadowed) =
            crate::checker::Checker::new().check_full(&program);
        assert!(
            !diagnostics
                .iter()
                .any(|diagnostic| diagnostic.severity == crate::diagnostic::Severity::Error),
            "{diagnostics:?}"
        );
        let typed = crate::checker::lower_to_typed(
            program,
            &types,
            &invalid,
            &shadowed,
            &Default::default(),
        );
        let generator = crate::codegen::Codegen::new();
        let generator = if tests {
            generator.with_test_mode()
        } else {
            generator
        };
        let output = generator.preview_lowering(&typed);
        assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
        output.code
    }

    fn run(code: String, assertions: &str) {
        let directory = tempfile::tempdir().expect("temporary directory");
        let path = directory.path().join("inspection.ts");
        std::fs::write(&path, format!("{code}\n{assertions}")).expect("write fixture");
        let output = std::process::Command::new("bun")
            .arg(path)
            .output()
            .expect("bun");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn inspect_snapshots_nested_values_without_exposing_secrets_or_extra_fields() {
        let source = r#"
            type Profile = { name: string, #[sensitive] password: string }
            type Group = { member: Profile, members: Array<Profile> }
            export fn direct(value: Group): Group { Debug.inspect(value) }
            export fn piped(value: Group): Group { value |> Debug.inspect }
            export fn stored(value: Profile): string {
                const password = value.password
                Debug.inspect(password)
            }
            export fn nested(value: Profile) {
                const wrapper = { password: value.password }
                Debug.inspect(wrapper)
            }
        "#;
        run(
            emit(source, false),
            r#"
            const logs: unknown[][] = [];
            globalThis.console.debug = (...args) => { logs.push(args); };
            const profile = { name: "Ada", password: "private-token", extra: "hidden-extra" };
            const group = { member: profile, members: [profile], extra: "hidden-extra" };
            if (direct(group) !== group || piped(group) !== group) throw Error("identity");
            if (stored(profile) !== "private-token") throw Error("stored identity");
            const wrapper = nested(profile);
            if (wrapper.password !== "private-token") throw Error("nested identity");
            profile.name = "Changed";
            profile.password = "rotated-token";
            const shown = JSON.stringify(logs);
            if (logs.length !== 4 || !shown.includes("Ada") || !shown.includes("[REDACTED]") ||
                shown.includes("private-token") || shown.includes("hidden-extra") ||
                shown.includes("rotated-token") || shown.includes("Changed"))
                throw Error("unsafe inspection: " + shown);
        "#,
        );
    }

    #[test]
    fn inspect_evaluates_once_and_does_not_invoke_public_getters() {
        let source = r#"
            type Profile = { name: string, #[sensitive] password: string }
            export fn inspectOnce(make: () -> Profile): Profile { Debug.inspect(make()) }
        "#;
        run(
            emit(source, false),
            r#"
            let calls = 0;
            const profile = { get name(): string { throw Error("getter invoked"); }, password: "secret" };
            let shown: unknown;
            globalThis.console.debug = (_location, value) => { shown = value; };
            if (inspectOnce(() => { calls++; return profile; }) !== profile || calls !== 1)
                throw Error("evaluation count");
            if (JSON.stringify(shown).includes("secret")) throw Error("leak");
        "#,
        );
    }

    #[test]
    fn generated_property_diagnostics_redact_original_shrunk_and_asserted_values() {
        let source = r#"
            type Profile = { name: string, #[sensitive] password: string }
            property "redacted" (value: Profile) {
                assert value.password == "never-match-secret"
            }
        "#;
        let code = emit(source, true);
        run(
            format!(
                "let property: ((seed: number, runs: number) => Promise<void>) | undefined;\n(globalThis as any).__tangi_register = (_name: string, callback: typeof property) => {{ property = callback; }};\n{code}"
            ),
            r#"
            try { await property!(1, 1); throw Error("expected failure"); }
            catch (error) {
                const shown = String(error) + JSON.stringify(error);
                if (!shown.includes("[REDACTED]") || shown.includes("never-match-secret"))
                    throw Error("unsafe diagnostic: " + shown);
            }
        "#,
        );
    }

    #[test]
    fn generic_sensitive_records_keep_public_fields_and_redact_stored_payloads() {
        let source = r#"
            type Box<T> = { value: T, #[sensitive] token: string }
            export fn inspectBox(value: Box<number>): Box<number> { Debug.inspect(value) }
            export fn inspectToken(value: Box<number>): string {
                const token = value.token
                Debug.inspect(token)
            }
        "#;
        run(
            emit(source, false),
            r#"
            const logs: unknown[][] = [];
            globalThis.console.debug = (...args) => { logs.push(args); };
            const value = { value: 42, token: "generic-secret" };
            if (inspectBox(value) !== value || inspectToken(value) !== "generic-secret")
                throw Error("identity");
            const shown = JSON.stringify(logs);
            if (shown.includes("generic-secret") || !shown.includes("42") || !shown.includes("[REDACTED]"))
                throw Error("unsafe generic inspection: " + shown);
        "#,
        );
    }

    #[test]
    fn schemas_follow_sensitive_type_metadata_and_stop_polymorphic_recursion() {
        let source = r#"
            #[sensitive]
            brand Password = string
            struct Node<T> { value: T, next: Option<Node<Array<T>>> }
            export fn inspectPassword(value: Password): Password { Debug.inspect(value) }
            export fn inspectNode(value: Node<Password>): Node<Password> { Debug.inspect(value) }
        "#;
        let program = crate::parser::Parser::new(source)
            .parse_program()
            .expect("parse");
        let (diagnostics, types, invalid, shadowed) =
            crate::checker::Checker::new().check_full(&program);
        assert!(
            !diagnostics
                .iter()
                .any(|diagnostic| diagnostic.severity == crate::diagnostic::Severity::Error),
            "{diagnostics:?}"
        );
        let typed = crate::checker::lower_to_typed(
            program,
            &types,
            &invalid,
            &shadowed,
            &Default::default(),
        );
        let context = TypeContext::from_program(&typed, &Default::default(), false);
        let generator = TypeScriptGenerator::new(&context);
        let view = generator.inspection_view(
            "value",
            &Type::Applied {
                name: "Node".into(),
                args: vec![Type::Named("Password".into())].into(),
            },
        );
        let directory = tempfile::tempdir().expect("temporary directory");
        let path = directory.path().join("recursive.ts");
        std::fs::write(&path, format!(r#"
            const value = {{ value: "private-token", next: {{ value: ["private-token"], next: undefined }} }};
            const shown = JSON.stringify({view});
            if (shown.includes("private-token") || !shown.includes("[REDACTED]")) throw Error(shown);
        "#)).expect("write fixture");
        let output = std::process::Command::new("bun")
            .arg(path)
            .output()
            .expect("bun");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn inspect_redacts_sensitive_spreads_through_aliases_bindings_and_nesting() {
        let source = r#"
            struct User { name: string, #[sensitive] password: string }
            type Alias = User
            type Profile = { name: string, #[sensitive] password: string }
            type Box<T> = { value: T, #[sensitive] token: string }
            export fn spread(user: Alias) { Debug.inspect({ ...user }) }
            export fn reused(user: Alias) {
                const copy = { ...user }
                const alias = copy
                Debug.inspect(alias)
                Debug.inspect(alias.password)
                Debug.inspect({ ...alias })
                Debug.inspect({ nested: { ...alias } })
                alias |> Debug.inspect
            }
            export fn structural(profile: Profile) {
                const copy = { ...profile }
                Debug.inspect(copy)
            }
            export fn generic(box: Box<number>) { Debug.inspect({ ...box }) }
            export fn publicName(user: User) { Debug.inspect({ name: user.name }) }
        "#;
        run(
            emit(source, false),
            r#"
            const logs: unknown[][] = [];
            globalThis.console.debug = (...args) => { logs.push(args); };
            const user = { name: "Ada", password: "spread-secret" };
            const direct = spread(user);
            if (direct.password !== "spread-secret" || direct === user) throw Error("spread identity");
            if (reused(user).password !== "spread-secret") throw Error("binding identity");
            if (structural(user).password !== "spread-secret") throw Error("alias identity");
            if (generic({ value: 42, token: "generic-secret" }).value !== 42) throw Error("generic identity");
            const shown = JSON.stringify(logs);
            if (logs.length !== 8 || shown.includes("spread-secret") ||
                shown.includes("generic-secret") || !shown.includes("[REDACTED]"))
                throw Error("unsafe spread inspection: " + shown);
            publicName(user);
            if (JSON.stringify(logs[8]).includes("[REDACTED]") || !JSON.stringify(logs[8]).includes("Ada"))
                throw Error("public projection redacted");
        "#,
        );
    }
}
