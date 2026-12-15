use oxc_allocator::{Box, Vec};
use oxc_ast::{
    NONE,
    ast::{
        Declaration, Expression, FormalParameterKind, FormalParameters, FunctionBody, FunctionType,
        ImportOrExportKind, Statement, TSTypeAnnotation, VariableDeclarationKind,
    },
};
use oxc_span::Span;
use oxc_syntax::operator::{BinaryOperator, UnaryOperator};

use crate::lexer::span::Span as Origin;
use crate::lowering::returns::Step;
use crate::parser::ast::{
    ConstBinding, ExprKind, ImportDecl, ItemKind, TypeExprKind, TypedExpr, TypedFunctionDecl,
    TypedItem, TypedParam, TypedTypeExpr,
};

use super::{Emitter, Result, reserved, span};

impl<'a> Emitter<'a, '_> {
    pub(super) fn item(
        &mut self,
        item: &TypedItem,
        out: &mut Vec<'a, Statement<'a>>,
    ) -> Result<()> {
        let at = span(item.span);
        let ast = self.ast;
        let (decl, exported, name) = match &item.kind {
            ItemKind::Import(import) => {
                out.push(self.import(item.span, import)?);
                return Ok(());
            }
            ItemKind::TypeDecl(ty) if !ty.opaque => {
                (self.type_decl(ty, at)?, ty.exported, &ty.name)
            }
            ItemKind::Function(f) => (self.function(at, f)?, f.exported, &f.name),
            ItemKind::Const(c) => {
                let ConstBinding::Name(name) = &c.binding else {
                    return self.unsupported(item.span, "destructured bindings");
                };
                let annotation = self.annotation(c.type_ann.as_ref())?;
                let init = self.expr(&c.value)?;
                (self.constant(at, name, annotation, init), c.exported, name)
            }
            ItemKind::DefaultExport(export) => {
                let value = self.ident(span(export.name_span), &export.name);
                out.push(
                    ast.module_declaration_export_default_declaration(at, value.into())
                        .into(),
                );
                return Ok(());
            }
            ItemKind::Expr(expr) => {
                out.push(ast.statement_expression(at, self.expr(expr)?));
                return Ok(());
            }
            ItemKind::TestBlock(_) => return Ok(()),
            ItemKind::ForBlock(_) | ItemKind::TraitDecl(_) => {
                return self.unsupported(item.span, "traits and for blocks");
            }
            ItemKind::TypeDecl(_) => return self.unsupported(item.span, "opaque types"),
            ItemKind::ReExport(_) => return self.unsupported(item.span, "re-exports"),
        };
        if !exported {
            out.push(decl.into());
        } else {
            // Keywords are legal export names, but not local bindings.
            let (decl, specs) = if reserved(name) {
                out.push(decl.into());
                let local = ast.module_export_name_identifier_reference(at, self.local(name));
                let public = ast.module_export_name_identifier_name(at, self.text(name));
                (
                    None,
                    ast.vec1(ast.export_specifier(at, local, public, ImportOrExportKind::Value)),
                )
            } else {
                (Some(decl), ast.vec())
            };
            out.push(
                ast.module_declaration_export_named_declaration(
                    at,
                    decl,
                    specs,
                    None,
                    ImportOrExportKind::Value,
                    NONE,
                )
                .into(),
            );
        }
        Ok(())
    }

    fn import(&self, origin: Origin, import: &ImportDecl) -> Result<Statement<'a>> {
        if !import.for_specifiers.is_empty() {
            return self.unsupported(origin, "for imports");
        }
        let at = span(origin);
        let ast = self.ast;
        let mut specs = ast.vec();
        if let Some(name) = &import.default_import {
            specs.push(ast.import_declaration_specifier_import_default_specifier(
                at,
                ast.binding_identifier(at, self.local(name)),
            ));
        }
        let resolved = self.imports.get(&import.source);
        for spec in &import.specifiers {
            let s = span(spec.span);
            let type_only = resolved.is_some_and(|module| {
                (module.type_decls.iter().any(|t| t.name == spec.name)
                    || module.foreign_type_names.contains(&spec.name))
                    && !module.function_decls.iter().any(|f| f.name == spec.name)
                    && !module.const_names.contains(&spec.name)
            });
            let kind = if type_only {
                ImportOrExportKind::Type
            } else {
                ImportOrExportKind::Value
            };
            let imported = ast.module_export_name_identifier_name(s, self.text(&spec.name));
            let local =
                ast.binding_identifier(s, self.local(spec.alias.as_ref().unwrap_or(&spec.name)));
            specs.push(ast.import_declaration_specifier_import_specifier(s, imported, local, kind));
        }
        let source = ast.string_literal(at, self.text(&import.source), None);
        Ok(ast
            .module_declaration_import_declaration(
                at,
                (!specs.is_empty()).then_some(specs),
                source,
                None,
                NONE,
                ImportOrExportKind::Value,
            )
            .into())
    }

    fn annotation(
        &mut self,
        ty: Option<&TypedTypeExpr>,
    ) -> Result<Option<Box<'a, TSTypeAnnotation<'a>>>> {
        ty.map(|t| Ok(self.ast.alloc_ts_type_annotation(span(t.span), self.ty(t)?)))
            .transpose()
    }

    pub(super) fn constant(
        &self,
        at: Span,
        name: &str,
        ty: Option<Box<'a, TSTypeAnnotation<'a>>>,
        init: Expression<'a>,
    ) -> Declaration<'a> {
        let kind = VariableDeclarationKind::Const;
        let variable =
            self.ast
                .variable_declarator(at, kind, self.binding(at, name), ty, Some(init), false);
        self.ast
            .declaration_variable(at, kind, self.ast.vec1(variable), false)
    }

    pub(super) fn parameters(
        &mut self,
        at: Span,
        params: &[TypedParam],
        kind: FormalParameterKind,
    ) -> Result<FormalParameters<'a>> {
        let ast = self.ast;
        let mut items = ast.vec_with_capacity(params.len());
        for p in params {
            if p.destructure.is_some() {
                return self.unsupported(p.span, "parameter destructuring");
            }
            let s = span(p.span);
            let ty = self.annotation(p.type_ann.as_ref())?;
            let default = p
                .default
                .as_ref()
                .map(|e| self.expr(e).map(|value| ast.alloc(value)))
                .transpose()?;
            items.push(ast.formal_parameter(
                s,
                ast.vec(),
                self.binding(s, &p.name),
                ty,
                default,
                false,
                None,
                false,
                false,
            ));
        }
        Ok(ast.formal_parameters(at, kind, items, NONE))
    }

    fn function(&mut self, at: Span, f: &TypedFunctionDecl) -> Result<Declaration<'a>> {
        let ast = self.ast;
        let params = self.parameters(at, &f.params, FormalParameterKind::FormalParameter)?;
        let generics = self.type_params(at, &f.type_params);
        let mut ret = self.annotation(f.return_type.as_ref())?;
        if f.async_fn
            && let Some(annotation) = ret.take()
        {
            let ty = annotation.unbox();
            let inner = if matches!(&f.return_type, Some(t) if matches!(&t.kind, TypeExprKind::Named { name, .. } if name == "Promise"))
            {
                ty.type_annotation
            } else {
                let args =
                    ast.alloc_ts_type_parameter_instantiation(at, ast.vec1(ty.type_annotation));
                ast.ts_type_type_reference(
                    at,
                    ast.ts_type_name_identifier_reference(at, "Promise"),
                    Some(args),
                )
            };
            ret = Some(ast.alloc_ts_type_annotation(ty.span, inner));
        }
        let body = self.body(&f.body)?;
        Ok(ast.declaration_function(
            at,
            FunctionType::FunctionDeclaration,
            Some(ast.binding_identifier(at, self.local(&f.name))),
            false,
            f.async_fn,
            false,
            generics,
            NONE,
            params,
            ret,
            Some(ast.alloc(body)),
        ))
    }

    pub(super) fn body(&mut self, expr: &TypedExpr) -> Result<FunctionBody<'a>> {
        let ast = self.ast;
        let mut statements = ast.vec();
        if let Some(plan) = self.lowering.returns.plan(expr) {
            for step in &plan.steps {
                self.step(step, &mut statements, expr.span)?;
            }
            statements
                .push(ast.statement_return(span(plan.value.span), Some(self.expr(&plan.value)?)));
        } else if let ExprKind::Block(items) = &expr.kind {
            for (index, item) in items.iter().enumerate() {
                if index + 1 == items.len()
                    && let ItemKind::Expr(value) = &item.kind
                {
                    statements
                        .push(ast.statement_return(span(value.span), Some(self.expr(value)?)));
                } else {
                    self.item(item, &mut statements)?;
                }
            }
        } else {
            statements.push(ast.statement_return(span(expr.span), Some(self.expr(expr)?)));
        }
        Ok(ast.function_body(span(expr.span), ast.vec(), statements))
    }

    fn step(
        &mut self,
        step: &Step,
        out: &mut Vec<'a, Statement<'a>>,
        origin: Origin,
    ) -> Result<()> {
        let ast = self.ast;
        match step {
            Step::Item(item) => self.item(item, out)?,
            Step::Callable { value, .. } if !matches!(value.kind, ExprKind::Identifier(_)) => {
                return self.unsupported(value.span, "captured method receivers");
            }
            Step::Bind { name, value } | Step::Callable { name, value } => {
                let init = self.expr(value)?;
                out.push(self.constant(span(value.span), name, None, init).into());
            }
            Step::Unwrap { name, value } => {
                let at = span(value.span);
                let temp = format!("{name}$result");
                let init = self.expr(value)?;
                out.push(self.constant(at, &temp, None, init).into());
                let reference = || self.ident(at, &temp);
                let (condition, failure, payload) = if value.ty.is_option() {
                    (
                        ast.expression_binary(
                            at,
                            reference(),
                            BinaryOperator::Equality,
                            ast.expression_null_literal(at),
                        ),
                        ast.void_0(at),
                        reference(),
                    )
                } else {
                    let ok = ast.member_expression_static(
                        at,
                        reference(),
                        ast.identifier_name(at, "ok"),
                        false,
                    );
                    let payload = ast.member_expression_static(
                        at,
                        reference(),
                        ast.identifier_name(at, "value"),
                        false,
                    );
                    (
                        ast.expression_unary(at, UnaryOperator::LogicalNot, ok.into()),
                        reference(),
                        payload.into(),
                    )
                };
                out.push(ast.statement_if(
                    at,
                    condition,
                    ast.statement_return(at, Some(failure)),
                    None,
                ));
                out.push(self.constant(at, name, None, payload).into());
            }
            Step::Scope { .. } | Step::ShortCircuit { .. } | Step::Match { .. } => {
                return self.unsupported(origin, "branch-local early returns");
            }
        }
        Ok(())
    }
}
