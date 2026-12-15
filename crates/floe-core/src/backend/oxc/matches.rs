use oxc_allocator::CloneIn;
use oxc_ast::ast::{Expression, Statement};
use oxc_span::Span;
use oxc_syntax::operator::{BinaryOperator, LogicalOperator};

use super::{Emitter, Result, span};
use crate::checker::Type;
use crate::parser::ast::{LiteralPattern, Pattern, PatternKind, TypedExpr, TypedMatchArm};
use crate::type_layout::{self, VariantLayout};

impl<'a> Emitter<'a, '_> {
    pub(super) fn match_expr(
        &mut self,
        subject: &TypedExpr,
        arms: &[TypedMatchArm],
        at: Span,
    ) -> Result<Expression<'a>> {
        if crate::checker::body_has_promise_await(subject)
            || arms.iter().any(|arm| {
                arm.guard
                    .as_ref()
                    .is_some_and(crate::checker::body_has_promise_await)
                    || crate::checker::body_has_promise_await(&arm.body)
            })
        {
            return self.unsupported(subject.span, "await inside match expression");
        }
        // '$' is not a Floe identifier character; each IIFE owns its capture.
        let capture = "$floeMatch";
        let value = self.expr(subject)?;
        let mut statements = self.ast.vec();
        statements.push(self.match_binding(at, capture, value));
        for arm in arms {
            let mut body = self.ast.vec();
            let condition = self.match_pattern(
                self.ident(at, capture),
                &subject.ty,
                &arm.pattern,
                &mut body,
            )?;
            let value = self.expr(&arm.body)?;
            let returned = self.ast.statement_return(span(arm.body.span), Some(value));
            if let Some(guard) = &arm.guard {
                let test = self.expr(guard)?;
                body.push(self.ast.statement_if(span(arm.span), test, returned, None));
            } else {
                body.push(returned);
            }
            statements.push(self.ast.statement_if(
                span(arm.span),
                condition,
                self.ast.statement_block(span(arm.span), body),
                None,
            ));
        }
        statements.push(self.throw_error(at, "Non-exhaustive match"));
        Ok(self.iife(at, statements))
    }

    fn match_binding(&self, at: Span, name: &str, value: Expression<'a>) -> Statement<'a> {
        self.constant(at, name, None, value).into()
    }

    fn match_field(&self, at: Span, object: Expression<'a>, name: &str) -> Expression<'a> {
        self.ast
            .member_expression_computed(
                at,
                object,
                self.ast
                    .expression_string_literal(at, self.text(name), None),
                false,
            )
            .into()
    }

    fn match_literal(&self, literal: &LiteralPattern, pattern: &Pattern) -> Result<Expression<'a>> {
        let at = span(pattern.span);
        Ok(match literal {
            LiteralPattern::Bool(value) => self.ast.expression_boolean_literal(at, *value),
            LiteralPattern::String(value) => {
                self.ast
                    .expression_string_literal(at, self.text(value), None)
            }
            LiteralPattern::Number(raw) => self.number(pattern.span, raw)?,
        })
    }

    fn match_pattern(
        &mut self,
        value: Expression<'a>,
        ty: &Type,
        pattern: &Pattern,
        bindings: &mut oxc_allocator::Vec<'a, Statement<'a>>,
    ) -> Result<Expression<'a>> {
        let at = span(pattern.span);
        match &pattern.kind {
            PatternKind::Wildcard => Ok(self.ast.expression_boolean_literal(at, true)),
            PatternKind::Binding(name) => {
                bindings.push(self.match_binding(at, name, value));
                Ok(self.ast.expression_boolean_literal(at, true))
            }
            PatternKind::Literal(literal) => Ok(self.ast.expression_binary(
                at,
                value,
                BinaryOperator::StrictEquality,
                self.match_literal(literal, pattern)?,
            )),
            PatternKind::Range { start, end } => {
                let lower = self.ast.expression_binary(
                    at,
                    value.clone_in(self.ast.allocator),
                    BinaryOperator::GreaterEqualThan,
                    self.match_literal(start, pattern)?,
                );
                let upper = self.ast.expression_binary(
                    at,
                    value,
                    BinaryOperator::LessEqualThan,
                    self.match_literal(end, pattern)?,
                );
                Ok(self
                    .ast
                    .expression_logical(at, lower, LogicalOperator::And, upper))
            }
            PatternKind::Variant { name, fields } => {
                let layout = type_layout::variant_layout_for(ty, name);
                let mut condition = self.discriminant(at, &value, &layout, name);
                let resolved = ty.resolved();
                let field_types = match &resolved {
                    Type::Union { variants, .. } => variants
                        .iter()
                        .find(|(variant, _)| variant == name)
                        .map(|(_, fields)| fields),
                    _ => None,
                };
                for (index, field_name, nested) in fields.entries() {
                    let field = match layout {
                        VariantLayout::OptionSome => value.clone_in(self.ast.allocator),
                        VariantLayout::OptionNone => {
                            return self.unsupported(pattern.span, "None payload pattern");
                        }
                        VariantLayout::Ok => self.match_field(
                            at,
                            value.clone_in(self.ast.allocator),
                            type_layout::VALUE_FIELD,
                        ),
                        VariantLayout::Err => self.match_field(
                            at,
                            value.clone_in(self.ast.allocator),
                            type_layout::ERROR_FIELD,
                        ),
                        VariantLayout::Tagged => {
                            let positional;
                            let key = if let Some(name) = field_name {
                                name
                            } else {
                                positional =
                                    type_layout::positional_field_name(index, fields.len());
                                &positional
                            };
                            self.match_field(at, value.clone_in(self.ast.allocator), key)
                        }
                    };
                    let field_ty = field_types.and_then(|types| types.get(index));
                    if matches!(nested.kind, PatternKind::Variant { .. }) && field_ty.is_none() {
                        return self.unsupported(
                            nested.span,
                            "nested variant pattern without payload type",
                        );
                    }
                    let nested_condition = self.match_pattern(
                        field,
                        field_ty.unwrap_or(&Type::Unknown),
                        nested,
                        bindings,
                    )?;
                    condition = self.ast.expression_logical(
                        at,
                        condition,
                        LogicalOperator::And,
                        nested_condition,
                    );
                }
                Ok(condition)
            }
            PatternKind::Record { .. }
            | PatternKind::Tuple(_)
            | PatternKind::Array { .. }
            | PatternKind::StringPattern { .. } => {
                self.unsupported(pattern.span, "destructuring match pattern")
            }
        }
    }

    fn discriminant(
        &self,
        at: Span,
        value: &Expression<'a>,
        layout: &VariantLayout,
        name: &str,
    ) -> Expression<'a> {
        let copy = || value.clone_in(self.ast.allocator);
        let (left, op, right) = match layout {
            VariantLayout::OptionSome => (
                copy(),
                BinaryOperator::Inequality,
                self.ast.expression_null_literal(at),
            ),
            VariantLayout::OptionNone => (
                copy(),
                BinaryOperator::Equality,
                self.ast.expression_null_literal(at),
            ),
            VariantLayout::Ok | VariantLayout::Err => (
                self.match_field(at, copy(), type_layout::OK_FIELD),
                BinaryOperator::StrictEquality,
                self.ast
                    .expression_boolean_literal(at, matches!(layout, VariantLayout::Ok)),
            ),
            VariantLayout::Tagged => (
                self.match_field(at, copy(), type_layout::TAG_FIELD),
                BinaryOperator::StrictEquality,
                self.ast
                    .expression_string_literal(at, self.text(name), None),
            ),
        };
        self.ast.expression_binary(at, left, op, right)
    }
}
