use std::collections::HashMap;
use std::sync::Arc;

use super::{Checker, ErrorCode, Type};
use crate::hir::codec::{CodecPlan, CodecSchema};
use crate::parser::ast::{Arg, Expr, ExprKind, TypeDef, TypeExpr, TypeExprKind};

struct Schema {
    definitions: Vec<CodecSchema>,
    named: HashMap<String, usize>,
    asynchronous: bool,
}

impl Checker {
    pub(super) fn schema_projection(&mut self, schema: &Type, key: &str) -> Type {
        let mut current = schema.clone();
        for field in ["~standard", "types", key] {
            let ty = current.option_inner().unwrap_or(&current);
            let Type::Record(fields) = self.resolve_type_to_concrete(ty) else {
                // Native schema names can be opaque; the generated indexed
                // access is validated against the original TSRS symbol.
                return Type::Unknown;
            };
            let Some((_, next)) = fields.into_iter().find(|(name, _)| name == field) else {
                return Type::Unknown;
            };
            current = next;
        }
        current
    }

    pub(super) fn check_codec(
        &mut self,
        callee: &Expr,
        targets: &[TypeExpr],
        args: &[Arg],
        call: &Expr,
    ) -> Option<Type> {
        let ExprKind::Member { object, field } = &callee.kind else {
            return None;
        };
        if field == "validate"
            && matches!(&object.kind, ExprKind::Identifier(name) if name == "StandardSchema")
            && !self.env.has_local_binding("StandardSchema")
        {
            let [Arg::Positional(schema), Arg::Positional(input)] = args else {
                self.emit_error(
                    "expected StandardSchema.validate(schema, input)",
                    call.span,
                    ErrorCode::TypeMismatch,
                    "expected two positional arguments",
                );
                return Some(Type::Error);
            };
            if !targets.is_empty() {
                self.emit_error(
                    "StandardSchema.validate infers its output from the schema",
                    call.span,
                    ErrorCode::TypeMismatch,
                    "remove explicit type arguments",
                );
                return Some(Type::Error);
            }
            let schema = self.check_expr(schema);
            self.check_expr(input);
            let output = self.schema_projection(&schema, "output");
            let result = crate::stdlib::standard_validation(output);
            self.record_dispatch(
                callee.id,
                "StandardSchema",
                "validate",
                callee.span,
                true,
                None,
            );
            self.expr_types.insert(
                callee.id,
                Arc::new(Type::Function {
                    params: vec![schema, Type::Unknown],
                    required_params: 2,
                    return_type: Arc::new(result.clone()),
                }),
            );
            return Some(result);
        }
        if field != "derive"
            || !matches!(&object.kind, ExprKind::Identifier(name) if name == "Codec")
            || self.env.has_local_binding("Codec")
        {
            return None;
        }
        let result = self.derive_boundary_codec(targets, args, call);
        Some(match result {
            Ok(ty) => ty,
            Err(message) => {
                self.emit_error(
                    message,
                    call.span,
                    ErrorCode::TypeMismatch,
                    "invalid codec derivation",
                );
                Type::Error
            }
        })
    }

    fn derive_boundary_codec(
        &mut self,
        targets: &[TypeExpr],
        args: &[Arg],
        call: &Expr,
    ) -> Result<Type, String> {
        let [target] = targets else {
            return Err(
                "Codec.derive requires one explicit Mutation<T> or Changes<T> target".into(),
            );
        };
        let TypeExprKind::Named {
            name, type_args, ..
        } = &target.kind
        else {
            return Err("Codec.derive requires Mutation<T> or Changes<T>".into());
        };
        let [inner] = type_args.as_slice() else {
            return Err("Codec.derive requires Mutation<T> or Changes<T>".into());
        };
        let history = match name.as_str() {
            "Mutation" => false,
            "Changes" => true,
            _ => return Err("Codec.derive currently supports Mutation<T> and Changes<T>".into()),
        };
        let plain = codec_plain_format(args, history)?;
        let inner_ty = self.resolve_type(inner);
        let mut fields = self
            .codec_fields(&inner_ty)
            .ok_or_else(|| "codec target must have a statically known record shape".to_owned())?;
        if let TypeExprKind::Named {
            name, type_args, ..
        } = &inner.kind
        {
            let selected = self.derived_patch_type(name, type_args, inner.span);
            let Type::Record(selected) = selected else {
                return Err("codec target must derive Patch".into());
            };
            fields.retain(|(key, _)| selected.iter().any(|(selected, _)| selected == key));
        }
        let mut schema = Schema {
            definitions: Vec::new(),
            named: HashMap::new(),
            asynchronous: false,
        };
        let mut encoded_fields = Vec::new();
        let mut nested_history = std::collections::BTreeMap::new();
        for (key, ty) in &fields {
            let optional = ty.is_option();
            let stored = ty.option_inner().unwrap_or(ty);
            let nested = match &inner_ty {
                Type::Named(owner) | Type::Applied { name: owner, .. } => self
                    .env
                    .lookup_type(owner)
                    .and_then(|info| info.attrs.patch.as_ref())
                    .is_some_and(|options| options.nested.contains(key)),
                _ => false,
            };
            if history && nested {
                let (Type::Named(owner) | Type::Applied { name: owner, .. }) = stored else {
                    return Err(format!("{key}: nested history requires a named record"));
                };
                nested_history.insert(key.clone(), owner.clone());
            }
            let descriptor = if nested && !history {
                self.codec_mutation_schema(stored, key, plain, &mut schema, 128)?
            } else {
                self.codec_schema(stored, key, &mut schema, 128)?
            };
            if plain && optional && nullable_schema(&descriptor, &schema.definitions, 128) {
                return Err(format!(
                    "{key}: plain mutation encoding is ambiguous for Option<T | null>"
                ));
            }
            encoded_fields.push((key.clone(), optional, descriptor));
        }
        self.expr_types.resolution_mut().codecs.insert(
            call.id,
            CodecPlan {
                definitions: schema.definitions,
                fields: encoded_fields,
                nested_history,
                history,
                plain,
                asynchronous: schema.asynchronous,
            },
        );
        let decoded = self.resolve_type(target);
        Ok(codec_interface(decoded, schema.asynchronous))
    }

    fn codec_fields(&mut self, ty: &Type) -> Option<Vec<(String, Type)>> {
        if let Type::Record(fields) = ty {
            return Some(fields.clone());
        }
        let (name, args): (&str, &[Type]) = match ty {
            Type::Named(name) => (name, &[]),
            Type::Applied { name, args } => (name, args),
            _ => return None,
        };
        let info = self.env.lookup_type(name).cloned()?;
        if info.opaque || info.attrs.brand {
            return None;
        }
        let fields = crate::record_resolution::fields(name, |owner| {
            self.env
                .lookup_type(owner)
                .map(|info| (info.type_params.clone(), info.def.clone()))
        })?;
        let saved = self.active_type_params.clone();
        self.active_type_params
            .extend(info.type_params.iter().cloned().zip(args.iter().cloned()));
        let result = fields
            .iter()
            .map(|field| (field.name.clone(), self.resolve_type(&field.type_ann)))
            .collect();
        self.active_type_params = saved;
        Some(result)
    }

    fn codec_mutation_schema(
        &mut self,
        ty: &Type,
        path: &str,
        plain: bool,
        schema: &mut Schema,
        budget: usize,
    ) -> Result<CodecSchema, String> {
        if budget == 0 {
            return Err(format!("{path}: nested mutation expansion is not finite"));
        }
        let fields = self
            .codec_fields(ty)
            .ok_or_else(|| format!("{path}: nested mutation requires a record"))?;
        let (Type::Named(owner) | Type::Applied { name: owner, .. }) = ty else {
            return Err(format!("{path}: nested mutation requires a named record"));
        };
        let options = self
            .env
            .lookup_type(owner)
            .and_then(|info| info.attrs.patch.clone())
            .ok_or_else(|| format!("{path}: nested record must derive Patch"))?;
        let mut result = Vec::new();
        for (key, ty) in fields {
            if options
                .only
                .as_ref()
                .is_some_and(|only| !only.contains(&key))
                || options
                    .skip
                    .as_ref()
                    .is_some_and(|skip| skip.contains(&key))
            {
                continue;
            }
            let optional = ty.is_option();
            let stored = ty.option_inner().unwrap_or(&ty);
            let child = if options.nested.contains(&key) {
                self.codec_mutation_schema(
                    stored,
                    &format!("{path}.{key}"),
                    plain,
                    schema,
                    budget - 1,
                )?
            } else {
                self.codec_schema(stored, &format!("{path}.{key}"), schema, budget - 1)?
            };
            if plain && optional && nullable_schema(&child, &schema.definitions, 128) {
                return Err(format!(
                    "{path}.{key}: plain mutation encoding is ambiguous for Option<T | null>"
                ));
            }
            result.push((key, optional, child));
        }
        Ok(CodecSchema::Mutation(result, plain))
    }

    fn codec_schema(
        &mut self,
        ty: &Type,
        path: &str,
        schema: &mut Schema,
        budget: usize,
    ) -> Result<CodecSchema, String> {
        if budget == 0 {
            return Err(format!("{path}: codec type expansion is not finite"));
        }
        if let Some(inner) = ty.option_inner() {
            return Ok(CodecSchema::Option(Box::new(self.codec_schema(
                inner,
                path,
                schema,
                budget - 1,
            )?)));
        }
        let simple = match ty {
            Type::String => Some("string"),
            Type::Number => Some("number"),
            Type::Bool => Some("boolean"),
            Type::Null => Some("null"),
            _ => None,
        };
        if let Some(simple) = simple {
            return Ok(CodecSchema::Primitive(simple));
        }
        match ty {
            Type::StringLiteral(value) => Ok(CodecSchema::StringLiteral(value.clone())),
            Type::NumberLiteral(value) => Ok(CodecSchema::NumberLiteral(value.clone())),
            Type::BoolLiteral(value) => Ok(CodecSchema::BoolLiteral(*value)),
            Type::Array(inner) => Ok(CodecSchema::Array(Box::new(self.codec_schema(
                inner,
                &format!("{path}[]"),
                schema,
                budget - 1,
            )?))),
            Type::Tuple(parts) | Type::TsUnion(parts) => {
                let children = parts
                    .iter()
                    .enumerate()
                    .map(|(index, part)| {
                        self.codec_schema(part, &format!("{path}[{index}]"), schema, budget - 1)
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(if matches!(ty, Type::Tuple(_)) {
                    CodecSchema::Tuple(children)
                } else {
                    CodecSchema::Union(children)
                })
            }
            Type::Named(name) | Type::Applied { name, .. } => {
                self.codec_named_schema(ty, name, path, schema, budget)
            }
            Type::Record(fields) => self.codec_record_schema(fields, path, schema, budget - 1),
            _ => Err(format!("{path}: no canonical wire encoding for {ty}")),
        }
    }

    fn codec_named_schema(
        &mut self,
        ty: &Type,
        name: &str,
        path: &str,
        schema: &mut Schema,
        budget: usize,
    ) -> Result<CodecSchema, String> {
        let identity = ty.to_string();
        if let Some(index) = schema.named.get(&identity) {
            return Ok(CodecSchema::Ref(*index));
        }
        let Some(info) = self.env.lookup_type(name).cloned() else {
            return Err(format!("{path}: unresolved codec type {name}"));
        };
        if info.opaque {
            return Err(format!(
                "{path}: opaque type {name} requires an explicit codec"
            ));
        }
        let index = schema.definitions.len();
        schema.named.insert(identity, index);
        schema.definitions.push(CodecSchema::Primitive("null"));
        let saved = self.active_type_params.clone();
        if let Type::Applied { args, .. } = ty {
            self.active_type_params
                .extend(info.type_params.iter().cloned().zip(args.iter().cloned()));
        }
        let descriptor = if let TypeDef::Alias(alias) = &info.def {
            let representation = self.resolve_type(alias);
            let child = self.codec_schema(&representation, path, schema, budget - 1)?;
            if info.attrs.brand {
                self.unused.used_names.insert(name.to_owned());
                let (asynchronous, fallible) = match self.env.lookup(name) {
                    Some(Type::Function { return_type, .. }) => match return_type.as_ref() {
                        Type::Promise(inner) => (true, inner.is_result()),
                        other => (false, other.is_result()),
                    },
                    _ => (false, !info.attrs.validators.is_empty()),
                };
                schema.asynchronous |= asynchronous;
                CodecSchema::Brand {
                    representation: Box::new(child),
                    constructor: name.to_owned(),
                    fallible,
                }
            } else {
                child
            }
        } else if let TypeDef::StringLiteralUnion(values) = &info.def {
            CodecSchema::Union(
                values
                    .iter()
                    .cloned()
                    .map(CodecSchema::StringLiteral)
                    .collect(),
            )
        } else {
            let fields = self
                .codec_fields(ty)
                .ok_or_else(|| format!("{path}: unsupported codec type {name}"))?;
            self.codec_record_schema(&fields, path, schema, budget - 1)?
        };
        self.active_type_params = saved;
        schema.definitions[index] = descriptor;
        Ok(CodecSchema::Ref(index))
    }

    fn codec_record_schema(
        &mut self,
        fields: &[(String, Type)],
        path: &str,
        schema: &mut Schema,
        budget: usize,
    ) -> Result<CodecSchema, String> {
        let fields = fields
            .iter()
            .map(|(key, ty)| {
                let child = self.codec_schema(ty, &format!("{path}.{key}"), schema, budget)?;
                Ok((key.clone(), child))
            })
            .collect::<Result<Vec<_>, String>>()?;
        Ok(CodecSchema::Record(fields))
    }
}

fn codec_plain_format(args: &[Arg], history: bool) -> Result<bool, String> {
    let value = match args {
        [] => return Ok(false),
        [Arg::Named { label, value }] if label == "format" => value,
        [Arg::Positional(options)] => {
            let ExprKind::Object(fields) = &options.kind else {
                return Err(
                    "codec options must be a static object with format: \"plain\" or \"tagged\""
                        .into(),
                );
            };
            if fields.len() != 1 || fields[0].0 != "format" {
                return Err("unknown codec option; expected format".into());
            }
            &fields[0].1
        }
        _ => return Err("Codec.derive accepts at most one options object".into()),
    };
    match &value.kind {
        ExprKind::String(value) if value == "plain" && !history => Ok(true),
        ExprKind::String(value) if value == "tagged" => Ok(false),
        _ => Err("format must be \"tagged\", or \"plain\" for Mutation<T>".into()),
    }
}

fn codec_interface(decoded: Type, asynchronous: bool) -> Type {
    let issue = Type::Record(vec![
        (
            "path".into(),
            Type::Array(Arc::new(Type::TsUnion(vec![Type::String, Type::Number]))),
        ),
        ("code".into(), Type::String),
        ("message".into(), Type::String),
    ]);
    let failure = Type::Record(vec![("issues".into(), Type::Array(Arc::new(issue)))]);
    let result = Type::result_of(decoded.clone(), failure);
    let decode_return = if asynchronous {
        Type::Promise(Arc::new(result))
    } else {
        result
    };
    Type::Record(vec![
        (
            "decode".into(),
            Type::Function {
                params: vec![Type::Unknown],
                required_params: 1,
                return_type: Arc::new(decode_return),
            },
        ),
        (
            "encode".into(),
            Type::Function {
                params: vec![decoded],
                required_params: 1,
                return_type: Arc::new(Type::Unknown),
            },
        ),
    ])
}

fn nullable_schema(schema: &CodecSchema, definitions: &[CodecSchema], budget: usize) -> bool {
    if budget == 0 {
        return false;
    }
    match schema {
        CodecSchema::Primitive("null") => true,
        CodecSchema::Ref(index) => nullable_schema(&definitions[*index], definitions, budget - 1),
        CodecSchema::Union(parts) => parts
            .iter()
            .any(|part| nullable_schema(part, definitions, budget - 1)),
        CodecSchema::Brand { representation, .. } => {
            nullable_schema(representation, definitions, budget - 1)
        }
        _ => false,
    }
}
