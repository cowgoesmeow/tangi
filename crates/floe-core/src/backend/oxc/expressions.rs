use oxc_allocator::Vec;
use oxc_ast::{
    NONE,
    ast::{Expression, FormalParameterKind, ObjectPropertyKind, PropertyKind, Statement},
};
use oxc_span::Span;
use oxc_syntax::{
    number::NumberBase,
    operator::{BinaryOperator, LogicalOperator, UnaryOperator},
};

use crate::hir::Constructor;
use crate::lexer::span::Span as Origin;
use crate::lowering::{Input, Target, value};
use crate::parser::ast::{Arg, BinOp, ExprKind, TypedArg, TypedExpr, TypedTypeExpr, UnaryOp};
use crate::type_layout::{ERROR_FIELD, OK_FIELD, TAG_FIELD, VALUE_FIELD};

use super::{Emitter, Result, span};

impl<'a> Emitter<'a, '_> {
    pub(super) fn expr(&mut self, expr: &TypedExpr) -> Result<Expression<'a>> {
        let at = span(expr.span);
        let ast = self.ast;
        if let Some(constructor) = self.program.resolution.constructors.get(&expr.id) {
            return self.construct(expr, constructor);
        }
        Ok(match &expr.kind {
            ExprKind::Number(raw) => self.number(expr.span, raw)?,
            ExprKind::String(s) => ast.expression_string_literal(at, self.text(s), None),
            ExprKind::Bool(v) => ast.expression_boolean_literal(at, *v),
            ExprKind::Identifier(name) if name == "null" => ast.expression_null_literal(at),
            ExprKind::Identifier(name) => self.ident(at, name),
            ExprKind::Unit => ast.void_0(at),
            ExprKind::Grouped(inner) | ExprKind::Value(inner) => self.expr(inner)?,
            ExprKind::Unary { op, operand } => {
                let op = match op {
                    UnaryOp::Neg => UnaryOperator::UnaryNegation,
                    UnaryOp::Not => UnaryOperator::LogicalNot,
                };
                ast.expression_unary(at, op, self.expr(operand)?)
            }
            ExprKind::Binary { op, left, right } => self.binary(expr.span, *op, left, right)?,
            ExprKind::Member { object, field } => ast
                .member_expression_static(
                    at,
                    self.expr(object)?,
                    ast.identifier_name(at, self.text(field)),
                    false,
                )
                .into(),
            ExprKind::Index { object, index } => ast
                .member_expression_computed(at, self.expr(object)?, self.expr(index)?, false)
                .into(),
            ExprKind::Object(fields) => {
                let mut properties = ast.vec_with_capacity(fields.len());
                for (field, value) in fields {
                    let init = self.expr(value)?;
                    properties.push(self.property(span(value.span), field, init));
                }
                ast.expression_object(at, properties)
            }
            ExprKind::Array(values) | ExprKind::Tuple(values) => {
                let mut elements = ast.vec_with_capacity(values.len());
                for elem in values {
                    elements.push(match &elem.kind {
                        ExprKind::Spread(inner) => ast.array_expression_element_spread_element(
                            span(elem.span),
                            self.expr(inner)?,
                        ),
                        _ => self.expr(elem)?.into(),
                    });
                }
                let array = ast.expression_array(at, elements);
                if matches!(expr.kind, ExprKind::Tuple(_)) {
                    self.as_const(at, array)
                } else {
                    array
                }
            }
            ExprKind::Match { subject, arms } => self.match_expr(subject, arms, at)?,
            ExprKind::Call { .. } => self.call(expr, None)?,
            ExprKind::Pipe { left, right } => self.call(right, Some(left))?,
            ExprKind::Arrow {
                params,
                body,
                async_fn,
            } => {
                let params =
                    self.parameters(at, params, FormalParameterKind::ArrowFormalParameters)?;
                ast.expression_arrow_function(
                    at,
                    false,
                    *async_fn,
                    NONE,
                    params,
                    NONE,
                    self.body(body)?,
                )
            }
            ExprKind::Block(_) if !crate::checker::body_has_promise_await(expr) => {
                let body = self.body(expr)?;
                self.iife(at, body.statements)
            }
            ExprKind::Todo | ExprKind::Unreachable => {
                let message = if matches!(expr.kind, ExprKind::Todo) {
                    "not implemented"
                } else {
                    "unreachable"
                };
                self.iife(at, ast.vec1(self.throw_error(at, message)))
            }
            ExprKind::Jsx(_) => return self.unsupported(expr.span, "JSX"),
            ExprKind::Collect(_) => return self.unsupported(expr.span, "collect blocks"),
            ExprKind::Parse { .. } => return self.unsupported(expr.span, "runtime validation"),
            ExprKind::Invalid => return self.unsupported(expr.span, "invalid expressions"),
            _ => return self.unsupported(expr.span, "this expression"),
        })
    }

    pub(super) fn number(&self, origin: Origin, raw: &str) -> Result<Expression<'a>> {
        let compact;
        let digits = if raw.contains('_') {
            compact = raw.replace('_', "");
            &compact
        } else {
            raw
        };
        let radix = match digits.as_bytes() {
            [b'0', b'x' | b'X', ..] => 16,
            [b'0', b'o' | b'O', ..] => 8,
            [b'0', b'b' | b'B', ..] => 2,
            _ => 10,
        };
        let value = if radix == 10 {
            digits.parse::<f64>().ok()
        } else {
            digits[2..].chars().try_fold(0.0, |acc, c| {
                Some(acc * f64::from(radix) + f64::from(c.to_digit(radix)?))
            })
        };
        match value {
            Some(n) => {
                Ok(self
                    .ast
                    .expression_numeric_literal(span(origin), n, None, NumberBase::Decimal))
            }
            None => self.unsupported(origin, "this numeric literal"),
        }
    }

    fn comparable(&mut self, expr: &TypedExpr) -> Result<Expression<'a>> {
        if expr.ty.is_primitive() {
            return self.expr(expr);
        }
        if expr
            .ty
            .option_inner()
            .is_some_and(crate::checker::Type::is_primitive)
        {
            // Both foreign null and undefined denote None. Coalesce evaluates once
            // and keeps false, 0 and the empty string distinct from absence.
            let at = span(expr.span);
            let value = self.expr(expr)?;
            return Ok(self.ast.expression_logical(
                at,
                value,
                LogicalOperator::Coalesce,
                self.ast.void_0(at),
            ));
        }
        self.unsupported(expr.span, "structural equality")
    }

    fn binary(
        &mut self,
        origin: Origin,
        op: BinOp,
        left: &TypedExpr,
        right: &TypedExpr,
    ) -> Result<Expression<'a>> {
        let at = span(origin);
        let (left, right) = if matches!(op, BinOp::Eq | BinOp::NotEq) {
            (self.comparable(left)?, self.comparable(right)?)
        } else {
            (self.expr(left)?, self.expr(right)?)
        };
        let operator = match op {
            BinOp::Add => BinaryOperator::Addition,
            BinOp::Sub => BinaryOperator::Subtraction,
            BinOp::Mul => BinaryOperator::Multiplication,
            BinOp::Div => BinaryOperator::Division,
            BinOp::Mod => BinaryOperator::Remainder,
            BinOp::Eq => BinaryOperator::StrictEquality,
            BinOp::NotEq => BinaryOperator::StrictInequality,
            BinOp::Lt => BinaryOperator::LessThan,
            BinOp::Gt => BinaryOperator::GreaterThan,
            BinOp::LtEq => BinaryOperator::LessEqualThan,
            BinOp::GtEq => BinaryOperator::GreaterEqualThan,
            BinOp::And | BinOp::Or => {
                let op = if op == BinOp::And {
                    LogicalOperator::And
                } else {
                    LogicalOperator::Or
                };
                return Ok(self.ast.expression_logical(at, left, op, right));
            }
        };
        Ok(self.ast.expression_binary(at, left, operator, right))
    }

    fn as_const(&self, at: Span, value: Expression<'a>) -> Expression<'a> {
        let ty = self.ast.ts_type_type_reference(
            at,
            self.ast.ts_type_name_identifier_reference(at, "const"),
            NONE,
        );
        self.ast.expression_ts_as(at, value, ty)
    }

    fn property(&self, at: Span, name: &str, value: Expression<'a>) -> ObjectPropertyKind<'a> {
        // A non-computed __proto__ would mutate the prototype instead of defining a field.
        let computed = name == "__proto__";
        let key = if computed {
            self.ast
                .expression_string_literal(at, "__proto__", None)
                .into()
        } else {
            self.key(at, name)
        };
        self.ast.object_property_kind_object_property(
            at,
            PropertyKind::Init,
            key,
            value,
            false,
            false,
            computed,
        )
    }

    fn construct(&mut self, expr: &TypedExpr, constructor: &Constructor) -> Result<Expression<'a>> {
        let origin = expr.span;
        let (spread, args): (_, &[TypedArg]) = match &expr.kind {
            ExprKind::Construct { spread, args, .. } => (spread.as_deref(), args),
            ExprKind::Call { args, .. } => (None, args),
            _ => (None, &[]),
        };
        let ast = self.ast;
        let at = span(origin);
        let mut fields = ast.vec();
        let names = match constructor {
            Constructor::None => return Ok(ast.void_0(at)),
            Constructor::Some | Constructor::Ok | Constructor::Err => {
                let [arg] = args else {
                    return self.unsupported(origin, "constructor references");
                };
                let payload = self.expr(value(arg))?;
                if matches!(constructor, Constructor::Some) {
                    return Ok(payload);
                }
                let ok = matches!(constructor, Constructor::Ok);
                fields.push(self.property(
                    at,
                    OK_FIELD,
                    self.as_const(at, ast.expression_boolean_literal(at, ok)),
                ));
                fields.push(self.property(at, if ok { VALUE_FIELD } else { ERROR_FIELD }, payload));
                return Ok(ast.expression_object(at, fields));
            }
            Constructor::Variant {
                tag, fields: names, ..
            } => {
                if names.len() != args.len() {
                    return self.unsupported(origin, "variant constructor references");
                }
                let tag = ast.expression_string_literal(at, self.text(tag), None);
                fields.push(self.property(at, TAG_FIELD, self.as_const(at, tag)));
                names.as_slice()
            }
            Constructor::Record { factory: false, .. } => &[],
            Constructor::Record { factory: true, .. } | Constructor::Foreign { .. } => {
                return self.unsupported(origin, "factory and foreign constructors");
            }
        };
        if let Some(base) = spread {
            fields
                .push(ast.object_property_kind_spread_property(span(base.span), self.expr(base)?));
        }
        for (i, arg) in args.iter().enumerate() {
            let name = match arg {
                Arg::Named { label, .. } => label,
                Arg::Positional(_) => match names.get(i) {
                    Some(name) => name,
                    None => return self.unsupported(origin, "unnamed record fields"),
                },
            };
            let expr = value(arg);
            if !matches!(expr.kind, ExprKind::Unchanged) {
                let init = self.expr(expr)?;
                fields.push(self.property(span(expr.span), name, init));
            }
        }
        Ok(ast.expression_object(at, fields))
    }

    fn call(&mut self, stage: &TypedExpr, pipe: Option<&TypedExpr>) -> Result<Expression<'a>> {
        let ast = self.ast;
        let at = span(stage.span);
        let Some(plan) = self.lowering.calls.get(&stage.id) else {
            return self.unsupported(stage.span, "unresolved calls");
        };
        let (callee, args, types): (_, &[TypedArg], &[TypedTypeExpr]) = match &stage.kind {
            ExprKind::Call {
                callee,
                args,
                type_args,
            } => (callee.as_ref(), args, type_args),
            _ => (stage, &[], &[]),
        };
        match plan.target {
            Target::Direct => {}
            Target::Intrinsic
                if self
                    .program
                    .resolution
                    .dispatch
                    .get(&callee.id)
                    .is_some_and(|d| d.receiver == "Promise" && d.method == "await") =>
            {
                if let Some(input) = pipe.or_else(|| args.first().map(value)) {
                    return Ok(ast.expression_await(at, self.expr(input)?));
                }
                return self.unsupported(stage.span, "missing await input");
            }
            Target::Guarded { .. } => {
                return self.unsupported(stage.span, "untrusted foreign calls");
            }
            _ => return self.unsupported(stage.span, "this dispatch target"),
        }
        if plan.slots.iter().any(|slot| matches!(slot, Input::Hole(_))) {
            return self.unsupported(stage.span, "partial application");
        }
        let mut bindings = ast.vec();
        if !plan.bindings.is_empty()
            && (crate::checker::body_has_promise_await(stage)
                || pipe.is_some_and(crate::checker::body_has_promise_await))
        {
            return self.unsupported(stage.span, "await in reordered calls");
        }
        for input in &plan.bindings {
            let (name, operand) = match input {
                Input::Pipe => ("$pipe".into(), pipe),
                Input::Argument(i) => (format!("$arg{i}"), Some(value(&args[*i]))),
                _ => return self.unsupported(stage.span, "dynamic callee capture"),
            };
            let Some(operand) = operand else {
                return self.unsupported(stage.span, "missing pipe input");
            };
            let init = self.expr(operand)?;
            bindings.push(self.constant(span(operand.span), &name, None, init).into());
        }
        let target = self.expr(callee)?;
        let mut arguments = ast.vec_with_capacity(plan.slots.len());
        for input in &plan.slots {
            let captured = plan.bindings.contains(input);
            let arg = match *input {
                Input::Pipe if captured => self.ident(at, "$pipe"),
                Input::Pipe => match pipe {
                    Some(expr) => self.expr(expr)?,
                    None => return self.unsupported(stage.span, "missing pipe input"),
                },
                Input::Argument(i) if captured => self.ident(at, &format!("$arg{i}")),
                Input::Argument(i) => self.expr(value(&args[i]))?,
                Input::Default => ast.void_0(at),
                _ => return self.unsupported(stage.span, "this argument slot"),
            };
            arguments.push(arg.into());
        }
        let type_args = if types.is_empty() {
            None
        } else {
            let mut params = ast.vec();
            for ty in types {
                params.push(self.ty(ty)?);
            }
            Some(ast.alloc_ts_type_parameter_instantiation(at, params))
        };
        let call = ast.expression_call(at, target, type_args, arguments, false);
        if bindings.is_empty() {
            return Ok(call);
        }
        bindings.push(ast.statement_return(at, Some(call)));
        Ok(self.iife(at, bindings))
    }

    pub(super) fn throw_error(&self, at: Span, message: &'static str) -> Statement<'a> {
        let ast = self.ast;
        let args = ast.vec1(ast.expression_string_literal(at, message, None).into());
        ast.statement_throw(
            at,
            ast.expression_new(at, self.ident(at, "Error"), NONE, args),
        )
    }

    pub(super) fn iife(&self, at: Span, statements: Vec<'a, Statement<'a>>) -> Expression<'a> {
        let ast = self.ast;
        let params = ast.formal_parameters(
            at,
            FormalParameterKind::ArrowFormalParameters,
            ast.vec(),
            NONE,
        );
        let body = ast.function_body(at, ast.vec(), statements);
        let arrow = ast.expression_arrow_function(at, false, false, NONE, params, NONE, body);
        ast.expression_call(at, arrow, NONE, ast.vec(), false)
    }
}
