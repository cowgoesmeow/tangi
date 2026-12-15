use oxc_allocator::Box;
use oxc_ast::{
    NONE,
    ast::{
        Declaration, FormalParameterKind, TSSignature, TSTupleElement, TSType, TSTypeName,
        TSTypeOperatorOperator, TSTypeParameterDeclaration, TSTypeQueryExprName,
    },
};
use oxc_span::Span;

use crate::parser::ast::{
    RecordEntry, TypeDef, TypeExprKind, TypeParam, TypedRecordField, TypedTypeDecl, TypedTypeExpr,
};
use crate::type_layout;

use super::{Emitter, Result, span};

impl<'a> Emitter<'a, '_> {
    pub(super) fn ty(&mut self, ty: &TypedTypeExpr) -> Result<TSType<'a>> {
        let s = span(ty.span);
        Ok(match &ty.kind {
            TypeExprKind::Named {
                name, type_args, ..
            } => self.named_type(ty, name, type_args)?,
            TypeExprKind::Record(fields) => self.record_type(fields)?,
            TypeExprKind::Function {
                params,
                return_type,
            } => {
                let mut items = self.ast.vec();
                for (i, param) in params.iter().enumerate() {
                    let ps = span(param.span);
                    let generated;
                    let name = if let Some(name) = &param.label {
                        name
                    } else {
                        generated = format!("_p{i}");
                        &generated
                    };
                    let annotation = self.ty(&param.type_ann)?;
                    items.push(self.ast.formal_parameter(
                        ps,
                        self.ast.vec(),
                        self.binding(ps, name),
                        Some(self.ast.alloc_ts_type_annotation(ps, annotation)),
                        NONE,
                        false,
                        None,
                        false,
                        false,
                    ));
                }
                let params = self.ast.alloc_formal_parameters(
                    s,
                    FormalParameterKind::Signature,
                    items,
                    NONE,
                );
                let ret = self.ty(return_type)?;
                self.ast.ts_type_function_type(
                    s,
                    NONE,
                    NONE,
                    params,
                    self.ast.alloc_ts_type_annotation(s, ret),
                )
            }
            TypeExprKind::Array(inner) => {
                let inner = self.ty(inner)?;
                self.ast.ts_type_array_type(s, inner)
            }
            TypeExprKind::Tuple(types) => {
                let mut elements = self.ast.vec();
                for ty in types {
                    elements.push(TSTupleElement::from(self.ty(ty)?));
                }
                let tuple = self.ast.ts_type_tuple_type(s, elements);
                self.ast
                    .ts_type_type_operator_type(s, TSTypeOperatorOperator::Readonly, tuple)
            }
            TypeExprKind::TypeOf(name) => {
                let query = match self.type_name(s, name) {
                    TSTypeName::IdentifierReference(id) => {
                        TSTypeQueryExprName::IdentifierReference(id)
                    }
                    TSTypeName::QualifiedName(name) => TSTypeQueryExprName::QualifiedName(name),
                    TSTypeName::ThisExpression(_) => unreachable!(),
                };
                self.ast.ts_type_type_query(s, query, NONE)
            }
            TypeExprKind::Intersection(types) => {
                let mut parts = self.ast.vec();
                for ty in types {
                    parts.push(self.ty(ty)?);
                }
                self.type_intersection(s, parts)
            }
            TypeExprKind::StringLiteral(value) => self.string_type(s, value),
        })
    }

    fn named_type(
        &mut self,
        ty: &TypedTypeExpr,
        name: &str,
        type_args: &[TypedTypeExpr],
    ) -> Result<TSType<'a>> {
        let s = span(ty.span);
        Ok(match name {
            "Option" | "Settable" => {
                let mut types = self.ast.vec();
                types.push(self.type_arg(type_args, 0)?);
                types.push(self.ast.ts_type_null_keyword(s));
                types.push(self.ast.ts_type_undefined_keyword(s));
                self.ast.ts_type_union_type(s, types)
            }
            "Result" => {
                let mut types = self.ast.vec();
                for (index, ok, field) in [
                    (0, true, type_layout::VALUE_FIELD),
                    (1, false, type_layout::ERROR_FIELD),
                ] {
                    let mut members = self.ast.vec();
                    let literal = self.ast.ts_literal_boolean_literal(s, ok);
                    let flag = self.ast.ts_type_literal_type(s, literal);
                    members.push(self.type_property(s, type_layout::OK_FIELD, flag, false));
                    let value = self.type_arg(type_args, index)?;
                    members.push(self.type_property(s, field, value, false));
                    types.push(self.ast.ts_type_type_literal(s, members));
                }
                self.ast.ts_type_union_type(s, types)
            }
            "()" | "void" => self.ast.ts_type_void_keyword(s),
            "number" => self.ast.ts_type_number_keyword(s),
            "string" => self.ast.ts_type_string_keyword(s),
            "boolean" => self.ast.ts_type_boolean_keyword(s),
            "unknown" => self.ast.ts_type_unknown_keyword(s),
            "never" => self.ast.ts_type_never_keyword(s),
            "undefined" => self.ast.ts_type_undefined_keyword(s),
            "null" => self.ast.ts_type_null_keyword(s),
            "any" => self.ast.ts_type_any_keyword(s),
            "object" => self.ast.ts_type_object_keyword(s),
            "bigint" => self.ast.ts_type_big_int_keyword(s),
            "symbol" => self.ast.ts_type_symbol_keyword(s),
            "OneOf" | "Intersect" => {
                let mut types = self.ast.vec();
                for arg in type_args {
                    types.push(self.ty(arg)?);
                }
                if name == "OneOf" {
                    self.type_union(s, types)
                } else {
                    self.type_intersection(s, types)
                }
            }
            "JSX.Element" => {
                return self.unsupported(ty.span, "JSX types in the native-only backend");
            }
            _ => {
                let args = if type_args.is_empty() {
                    None
                } else {
                    let mut args = self.ast.vec();
                    for arg in type_args {
                        args.push(self.ty(arg)?);
                    }
                    Some(self.ast.alloc_ts_type_parameter_instantiation(s, args))
                };
                self.ast
                    .ts_type_type_reference(s, self.type_name(s, name), args)
            }
        })
    }

    pub(super) fn type_decl(&mut self, decl: &TypedTypeDecl, s: Span) -> Result<Declaration<'a>> {
        let annotation = match &decl.def {
            TypeDef::Alias(ty) => self.ty(ty)?,
            TypeDef::Record(entries) => {
                let mut parts = self.ast.vec();
                let mut members = self.ast.vec();
                for entry in entries {
                    match entry {
                        RecordEntry::Field(field) => {
                            let ty = self.ty(&field.type_ann)?;
                            members.push(self.type_property(
                                span(field.span),
                                &field.name,
                                ty,
                                field.default.is_some(),
                            ));
                        }
                        RecordEntry::Spread(spread) => parts.push(match &spread.type_expr {
                            Some(ty) => self.ty(ty)?,
                            None => self.ast.ts_type_type_reference(
                                span(spread.span),
                                self.type_name(span(spread.span), &spread.type_name),
                                NONE,
                            ),
                        }),
                    }
                }
                if !members.is_empty() || parts.is_empty() {
                    parts.push(self.ast.ts_type_type_literal(s, members));
                }
                self.type_intersection(s, parts)
            }
            TypeDef::Union(variants) => {
                let mut types = self.ast.vec();
                for variant in variants {
                    let vs = span(variant.span);
                    let mut members = self.ast.vec();
                    members.push(self.type_property(
                        vs,
                        type_layout::TAG_FIELD,
                        self.string_type(vs, &variant.name),
                        false,
                    ));
                    for (i, field) in variant.fields.iter().enumerate() {
                        let generated;
                        let name = if let Some(name) = &field.name {
                            name
                        } else {
                            generated = type_layout::positional_field_name(i, variant.fields.len());
                            &generated
                        };
                        let ty = self.ty(&field.type_ann)?;
                        members.push(self.type_property(span(field.span), name, ty, false));
                    }
                    types.push(self.ast.ts_type_type_literal(vs, members));
                }
                self.type_union(s, types)
            }
            TypeDef::StringLiteralUnion(values) => {
                let mut types = self.ast.vec();
                for value in values {
                    types.push(self.string_type(s, value));
                }
                self.type_union(s, types)
            }
        };
        let mut params = self.ast.vec();
        for name in &decl.type_params {
            params.push(self.ast.ts_type_parameter(
                s,
                self.ast.binding_identifier(s, self.local(name)),
                None,
                None,
                false,
                false,
                false,
            ));
        }
        let params = if params.is_empty() {
            None
        } else {
            Some(self.ast.alloc_ts_type_parameter_declaration(s, params))
        };
        Ok(self.ast.declaration_ts_type_alias(
            s,
            self.ast.binding_identifier(s, self.local(&decl.name)),
            params,
            annotation,
            false,
        ))
    }

    pub(super) fn type_params(
        &self,
        s: Span,
        params: &[TypeParam],
    ) -> Option<Box<'a, TSTypeParameterDeclaration<'a>>> {
        if params.is_empty() {
            return None;
        }
        let mut items = self.ast.vec();
        for param in params {
            let constraint = if param.bounds.is_empty() {
                None
            } else {
                let mut bounds = self.ast.vec();
                for bound in &param.bounds {
                    bounds.push(
                        self.ast
                            .ts_type_type_reference(s, self.type_name(s, bound), NONE),
                    );
                }
                Some(self.type_intersection(s, bounds))
            };
            items.push(self.ast.ts_type_parameter(
                s,
                self.ast.binding_identifier(s, self.local(&param.name)),
                constraint,
                None,
                false,
                false,
                false,
            ));
        }
        Some(self.ast.alloc_ts_type_parameter_declaration(s, items))
    }

    fn type_arg(&mut self, args: &[TypedTypeExpr], index: usize) -> Result<TSType<'a>> {
        match args.get(index) {
            Some(ty) => self.ty(ty),
            None => Ok(self.ast.ts_type_unknown_keyword(Span::default())),
        }
    }

    fn type_name(&self, s: Span, name: &str) -> TSTypeName<'a> {
        let mut parts = name.split('.');
        let mut result = self
            .ast
            .ts_type_name_identifier_reference(s, self.local(parts.next().unwrap_or(name)));
        for part in parts {
            result = self.ast.ts_type_name_qualified_name(
                s,
                result,
                self.ast.identifier_name(s, self.text(part)),
            );
        }
        result
    }

    fn type_property(
        &self,
        s: Span,
        name: &str,
        ty: TSType<'a>,
        optional: bool,
    ) -> TSSignature<'a> {
        self.ast.ts_signature_property_signature(
            s,
            false,
            optional,
            false,
            self.key(s, name),
            Some(self.ast.alloc_ts_type_annotation(s, ty)),
        )
    }

    fn string_type(&self, s: Span, value: &str) -> TSType<'a> {
        self.ast.ts_type_literal_type(
            s,
            self.ast
                .ts_literal_string_literal(s, self.text(value), None),
        )
    }

    fn record_type(&mut self, fields: &[TypedRecordField]) -> Result<TSType<'a>> {
        let mut members = self.ast.vec();
        for field in fields {
            let ty = self.ty(&field.type_ann)?;
            members.push(self.type_property(
                span(field.span),
                &field.name,
                ty,
                field.default.is_some(),
            ));
        }
        Ok(self.ast.ts_type_type_literal(Span::default(), members))
    }

    fn type_union(&self, s: Span, mut types: oxc_allocator::Vec<'a, TSType<'a>>) -> TSType<'a> {
        match types.len() {
            0 => self.ast.ts_type_never_keyword(s),
            1 => types.remove(0),
            _ => self.ast.ts_type_union_type(s, types),
        }
    }

    fn type_intersection(
        &self,
        s: Span,
        mut types: oxc_allocator::Vec<'a, TSType<'a>>,
    ) -> TSType<'a> {
        match types.len() {
            0 => self.ast.ts_type_unknown_keyword(s),
            1 => types.remove(0),
            _ => self.ast.ts_type_intersection_type(s, types),
        }
    }
}
