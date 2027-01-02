use std::collections::HashMap;

use crate::checker::Type;
use crate::lexer::span::Span;
use crate::parser::ast::{
    Arg, BinOp, ConstBinding, ExprKind, ItemKind, TemplatePart, TypedArg, TypedExpr, TypedItem,
    TypedTemplatePart, UnaryOp,
};
use crate::pretty::{self, Document};
use crate::type_layout::{ERROR_FIELD, OK_FIELD, TAG_FIELD, VALUE_FIELD};

use super::super::{
    DEEP_EQUAL_FN, GlobalName, binop_str, checker_agrees, escape_string, unaryop_str,
};
use super::control_flow::Destination;
use super::generator::{
    CaptureContext, CollectReadRestore, CollectScope, THROW_NOT_IMPLEMENTED, THROW_UNREACHABLE,
    TypeScriptGenerator,
};

impl<'a> TypeScriptGenerator<'a> {
    // ── Expressions ──────────────────────────────────────────────

    // Intrinsics can expand from a source call into a comparison or conditional.
    // Preserve the call's original binding strength when it is itself an operand.
    fn emit_operand(&mut self, expr: &TypedExpr) -> Document {
        let value = self.emit_expr(expr);
        let stage = match &expr.kind {
            ExprKind::Pipe { right, .. } => right.as_ref(),
            ExprKind::Call { .. } => expr,
            _ => return value,
        };
        if self
            .ctx
            .lowering
            .calls
            .get(&stage.id)
            .is_some_and(|call| call.target == crate::lowering::Target::Intrinsic)
        {
            pretty::concat([pretty::str("("), value, pretty::str(")")])
        } else {
            value
        }
    }

    pub(super) fn binary(
        &mut self,
        op: BinOp,
        left: &TypedExpr,
        right: &TypedExpr,
        a: Document,
        b: Document,
    ) -> Document {
        match op {
            BinOp::Is => {
                let name = crate::runtime_narrowing::target_name(right)
                    .expect("checked runtime test target");
                if let Some(kind) = crate::runtime_narrowing::primitive_typeof(&name) {
                    pretty::concat([
                        pretty::str("(typeof ("),
                        a,
                        pretty::str(format!(") === \"{kind}\")")),
                    ])
                } else if name == "null" {
                    pretty::concat([pretty::str("(("), a, pretty::str(") === null)")])
                } else if name == "Array<unknown>" {
                    pretty::concat([
                        pretty::str("globalThis.Array.isArray("),
                        a,
                        pretty::str(")"),
                    ])
                } else {
                    pretty::concat([
                        pretty::str("(("),
                        a,
                        pretty::str(") instanceof "),
                        b,
                        pretty::str(")"),
                    ])
                }
            }
            BinOp::Eq | BinOp::NotEq => {
                use crate::checker::Type;
                if matches!(left.ty.as_ref(), Type::Null) || matches!(right.ty.as_ref(), Type::Null)
                {
                    return pretty::concat([
                        pretty::str("(("),
                        a,
                        pretty::str(format!(") {} (", binop_str(op))),
                        b,
                        pretty::str("))"),
                    ]);
                }
                let primitive = match (left.ty.as_ref(), right.ty.as_ref()) {
                    (Type::Number, Type::Number) => Some("number"),
                    (Type::String, Type::String) => Some("string"),
                    (Type::Bool, Type::Bool) => Some("boolean"),
                    _ => None,
                };
                if let Some(ty) = primitive {
                    // Widen one operand so strict TS accepts disjoint literals.
                    return pretty::concat([
                        pretty::str("((("),
                        a,
                        pretty::str(format!(") as {ty}) {} (", binop_str(op))),
                        b,
                        pretty::str("))"),
                    ]);
                }
                self.equality(op, a, b)
            }
            _ => pretty::concat([a, pretty::str(format!(" {} ", binop_str(op))), b]),
        }
    }

    pub(super) fn emit_expr(&mut self, expr: &TypedExpr) -> Document {
        let value = self.emit_expr_at(expr, false);
        if let Some(public_type) = self.opaque_public_name(expr.ty.as_ref()) {
            pretty::concat([
                pretty::str("("),
                value,
                pretty::str(format!(" as unknown as {public_type})")),
            ])
        } else {
            value
        }
    }

    pub(super) fn emit_jsx_expr(&mut self, expr: &TypedExpr) -> Document {
        self.emit_expr_at(expr, true)
    }

    /// Only primitive, capture-free bodies admitted by the typed optimizer reach here.
    fn emit_optimized_body(
        &mut self,
        body: &TypedExpr,
        args: &[TypedArg],
        params: &[String],
    ) -> Document {
        let value = match &body.kind {
            ExprKind::Grouped(inner) => self.emit_optimized_body(inner, args, params),
            ExprKind::Identifier(name) => {
                let index = params
                    .iter()
                    .position(|param| param == name)
                    .expect("checked inline parameter");
                self.emit_expr(crate::lowering::value(&args[index]))
            }
            ExprKind::Binary { left, op, right } => {
                let a = self.emit_optimized_body(left, args, params);
                let b = self.emit_optimized_body(right, args, params);
                self.binary(*op, left, right, a, b)
            }
            ExprKind::Unary { op, operand } => {
                let value = self.emit_optimized_body(operand, args, params);
                pretty::concat([pretty::str(unaryop_str(*op)), value])
            }
            _ => self.emit_expr(body),
        };
        pretty::concat([
            Document::Origin(Some(body.span)),
            pretty::str("("),
            value,
            pretty::str(")"),
            Document::Origin(None),
        ])
    }

    fn emit_fused_maps(&mut self, expr: &TypedExpr) -> Document {
        let (inner, second, _) = crate::optimizer::fusion::inputs(expr).expect("checked outer map");
        let (source, first, _) =
            crate::optimizer::fusion::inputs(inner).expect("checked inner map");
        let (first_param, first_body) =
            crate::optimizer::fusion::callback(first).expect("checked first callback");
        let (second_param, second_body) =
            crate::optimizer::fusion::callback(second).expect("checked second callback");
        let argument = |name: &str| {
            Arg::Positional(TypedExpr {
                id: crate::parser::ast::ExprId::SYNTHETIC,
                kind: ExprKind::Identifier(name.to_owned()),
                ty: first_body.ty.clone(),
                span: expr.span,
            })
        };
        let first = self.emit_optimized_body(
            first_body,
            &[argument("$tangiItem")],
            &[first_param.name.clone()],
        );
        let second = self.emit_optimized_body(
            second_body,
            &[argument("$tangiMapped")],
            &[second_param.name.clone()],
        );
        let source = self.emit_expr(source);
        pretty::concat([
            pretty::str("("),
            source,
            pretty::str(").map(($tangiItem: number): number => { const $tangiMapped = "),
            first,
            pretty::str("; return "),
            second,
            pretty::str("; })"),
        ])
    }

    #[allow(clippy::too_many_lines)]
    #[allow(clippy::cognitive_complexity)]
    fn emit_expr_at(&mut self, expr: &TypedExpr, jsx_root: bool) -> Document {
        let ctx = self.ctx;
        if matches!(
            expr.kind,
            ExprKind::Object(_) | ExprKind::Array(_) | ExprKind::Tuple(_)
        ) && crate::optimizer::options().explain
        {
            crate::optimizer::record(
                expr.span,
                "static-literal",
                if crate::optimizer::options().enabled {
                    "preserved"
                } else {
                    "skipped"
                },
                "direct-literal",
                "Keep the literal visible to static consumers without a runtime wrapper.",
            );
        }
        if let Some(plan) = ctx.resolution.codecs.get(&expr.id) {
            return pretty::str(super::codec::emit(self, plan));
        }
        if let Some((source, predicate)) = ctx.resolution.reflection.get(&expr.id) {
            if *predicate {
                let ExprKind::Call { args, .. } = &expr.kind else {
                    unreachable!()
                };
                return pretty::concat([
                    pretty::str(format!("((__value: unknown) => {source})(")),
                    self.emit_expr(crate::lowering::value(&args[0])),
                    pretty::str(")"),
                ]);
            }
            if let ExprKind::Call { callee, .. } = &expr.kind
                && matches!(&callee.kind, ExprKind::Member { field, .. } if matches!(field.as_str(), "keys" | "values"))
            {
                return pretty::str(format!("({source} as {source})"));
            }
            return pretty::str(source.clone());
        }
        if let Some(replacement) = ctx.lowering.optimizations.replacements.get(&expr.id) {
            let value = match replacement {
                crate::optimizer::Replacement::FusedMaps => self.emit_fused_maps(expr),
                crate::optimizer::Replacement::Literal(value) => self.emit_expr(value),
                crate::optimizer::Replacement::Argument => {
                    let ExprKind::Call { args, .. } = &expr.kind else {
                        unreachable!()
                    };
                    self.emit_expr(crate::lowering::value(&args[0]))
                }
                crate::optimizer::Replacement::PrimitiveBody { body, params } => {
                    let ExprKind::Call { args, .. } = &expr.kind else {
                        unreachable!()
                    };
                    self.emit_optimized_body(body, args, params)
                }
            };
            return pretty::concat([
                Document::Origin(Some(expr.span)),
                pretty::str("("),
                value,
                pretty::str(")"),
                Document::Origin(None),
            ]);
        }
        // A checked stdlib callback is an unbound, data-first adapter, not
        // a property on the native JavaScript constructor.
        if matches!(expr.kind, ExprKind::Member { .. })
            && let crate::checker::Type::Function {
                params,
                return_type,
                ..
            } = expr.ty.as_ref()
            && let Some(dispatch) = self.ctx.resolution.dispatch.get(&expr.id)
            && dispatch.stdlib
            && let Some(function) = self.ctx.stdlib.lookup(&dispatch.receiver, &dispatch.method)
        {
            if function.module == "Debug" && function.name == "inspect" {
                return pretty::str(self.inspection_adapter(
                    params.first().unwrap_or(&crate::checker::Type::Unknown),
                    expr.span,
                ));
            }
            let template = function.codegen;
            let names: Vec<_> = (0..params.len()).map(|i| format!("$tangiArg{i}")).collect();
            let declarations: Vec<_> = params
                .iter()
                .zip(&names)
                .map(|(ty, name)| {
                    let ty = self
                        .callback_input(ty)
                        .unwrap_or_else(|| super::pipes::intrinsic_parameter(&ty.deep_resolved()));
                    format!("{name}: {ty}")
                })
                .collect();
            let body = if dispatch.method == "eq"
                && matches!(dispatch.receiver.as_str(), "Array" | "Map" | "Set")
                && let Some(ty) = params.first()
                && names.len() == 2
            {
                self.derived_compare(ty, &names[0], &names[1], true)
            } else {
                self.apply_stdlib_template(template, &names)
            };
            let result = self
                .callback_input(return_type)
                .unwrap_or_else(|| super::pipes::intrinsic_parameter(&return_type.deep_resolved()));
            return pretty::str(format!(
                "(({}): {result} => ({body}))",
                declarations.join(", ")
            ));
        }
        if matches!(expr.kind, ExprKind::Arrow { .. }) && !self.collect_reads.is_empty() {
            // Validate captures while creating a closure, inside the item's
            // recovery boundary. A returned/callback closure must never throw
            // a private collection sentinel after that boundary has ended.
            let reads = self.collect_read_dependencies(expr);
            if !reads.is_empty() {
                let context = std::mem::take(&mut self.collect_reads);
                let mut closure = self.emit_expr_at(expr, jsx_root);
                self.collect_reads = context;
                if matches!(expr.kind, ExprKind::Arrow { async_fn: true, .. }) {
                    let skips = self.collect_recovery_scopes(&reads);
                    let observe = Self::observe_collect_producer("fn(...args)", &skips);
                    closure = pretty::concat([
                        pretty::str(format!(
                            "(<A extends unknown[], T>(fn: (...args: A) => Promise<T>) => (...args: A) => {{ {observe} }})("
                        )),
                        closure,
                        pretty::str(")"),
                    ]);
                }
                for (ready, reader) in reads {
                    closure = pretty::concat([
                        pretty::str(format!("{reader}({ready}, () => ")),
                        closure,
                        pretty::str(")"),
                    ]);
                }
                return closure;
            }
        }
        let body = match &expr.kind {
            ExprKind::Number(n) => pretty::str(n),
            ExprKind::String(s) => pretty::str(format!("\"{}\"", escape_string(s))),
            ExprKind::TemplateLiteral(parts) => self.emit_template(None, parts),
            ExprKind::TaggedTemplate { tag, parts } => self.emit_template(Some(tag), parts),
            ExprKind::Bool(b) => pretty::str(if *b { "true" } else { "false" }),
            ExprKind::Identifier(name) => {
                let mut value = self.emit_identifier(name, &expr.ty, expr.id);
                if self.runtime_match_subjects.contains(name)
                    && let Some(target) = self.callback_input(&expr.ty)
                {
                    value = pretty::concat([
                        pretty::str("("),
                        value,
                        pretty::str(format!(" as {target})")),
                    ]);
                }
                for (ready, reader) in self.collect_reference_reads(expr) {
                    value = pretty::concat([
                        pretty::str(format!("{reader}({ready}, () => ")),
                        value,
                        pretty::str(")"),
                    ]);
                }
                value
            }
            ExprKind::Placeholder => pretty::str("_"),

            ExprKind::Binary { left, op, right } => {
                let a = self.emit_operand(left);
                let b = self.emit_operand(right);
                self.binary(*op, left, right, a, b)
            }

            // Adjacent minus signs would be parsed as JavaScript pre-decrement.
            ExprKind::Unary {
                op: UnaryOp::Neg,
                operand,
            } if matches!(
                operand.kind,
                ExprKind::Unary {
                    op: UnaryOp::Neg,
                    ..
                }
            ) =>
            {
                pretty::concat([pretty::str("-("), self.emit_expr(operand), pretty::str(")")])
            }
            // Implication introduces a negation without source parentheses. Keep
            // the entire antecedent under it, including comparisons and ||.
            ExprKind::Unary {
                op: UnaryOp::Not,
                operand,
            } if matches!(
                operand.kind,
                ExprKind::Binary { .. } | ExprKind::If { .. } | ExprKind::Pipe { .. }
            ) =>
            {
                pretty::concat([pretty::str("!("), self.emit_expr(operand), pretty::str(")")])
            }
            ExprKind::Unary {
                op: UnaryOp::New,
                operand,
            } => self.emit_expr(operand),
            ExprKind::Unary {
                op: UnaryOp::Optional,
                operand,
            } => pretty::concat([self.emit_operand(operand), pretty::str("?.")]),
            ExprKind::Unary {
                op: UnaryOp::Readonly,
                operand,
            } => {
                let previous = self.capture_context;
                self.capture_context = CaptureContext::Expression;
                let literal = self.emit_expr(operand);
                self.capture_context = previous;
                pretty::concat([pretty::str("("), literal, pretty::str(" as const)")])
            }
            ExprKind::Unary { op, operand } => {
                pretty::concat([pretty::str(unaryop_str(*op)), self.emit_operand(operand)])
            }

            ExprKind::Pipe { left, right } => self.emit_pipe(left, right),

            ExprKind::Unwrap(_) => {
                unreachable!("function-local unwrap must pass through return lowering")
            }

            ExprKind::Call { callee, args, .. }
                if matches!(&callee.kind, ExprKind::Member { object, field }
                    if field == "literal" && matches!(&object.kind, ExprKind::Identifier(name)
                        if self.ctx.type_attrs.get(name).is_some_and(|attrs| attrs.brand))) =>
            {
                let value = crate::lowering::value(&args[0]);
                let ty = match expr.ty.as_ref() {
                    Type::Named(name) => crate::record_resolution::display_name(name).to_owned(),
                    Type::Applied { name, args } => format!(
                        "{}<{}>",
                        crate::record_resolution::display_name(name),
                        args.iter()
                            .map(super::pipes::intrinsic_parameter)
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                    _ => unreachable!("checked brand literal has a nominal type"),
                };
                pretty::concat([
                    pretty::str("("),
                    self.emit_expr(value),
                    pretty::str(format!(" as unknown as {ty})")),
                ])
            }
            ExprKind::Call { .. } => self.emit_invocation(expr, None),

            ExprKind::Construct {
                type_name,
                spread,
                args,
                ..
            } => self.emit_construct(type_name, spread.as_deref(), args, expr.id),

            ExprKind::Member { object, field } => self
                .emit_resolved_method(expr.id)
                .unwrap_or_else(|| self.emit_member(object, field, &expr.ty)),

            ExprKind::Index { object, index } => {
                let mut receiver = object.as_ref();
                while let ExprKind::Grouped(inner) = &receiver.kind {
                    receiver = inner;
                }
                let previous = self.capture_context;
                if matches!(receiver.kind, ExprKind::Tuple(_)) {
                    self.capture_context = CaptureContext::ControlFlow;
                }
                let object = self.emit_operand(object);
                self.capture_context = previous;
                pretty::concat([
                    object,
                    pretty::str("["),
                    self.emit_expr(index),
                    pretty::str("]"),
                ])
            }

            ExprKind::Arrow {
                async_fn,
                params,
                body,
            } => {
                let mut docs = Vec::new();
                if *async_fn {
                    docs.push(pretty::str("async "));
                }
                docs.push(pretty::str("("));
                if self.ctx.resolution.callback_hints.contains(&expr.id)
                    && let crate::checker::Type::Function { params: inputs, .. } = expr.ty.as_ref()
                {
                    for (i, param) in params.iter().enumerate() {
                        if i > 0 {
                            docs.push(pretty::str(", "));
                        }
                        docs.push(self.emit_param(param));
                        if param.type_ann.is_none()
                            && param.name != "_"
                            && param.default.is_none()
                            && let Some(input) = inputs.get(i)
                            && let Some(name) = self.callback_input(input)
                        {
                            docs.push(pretty::str(format!(": {name}")));
                        }
                    }
                } else {
                    docs.push(self.emit_params(params));
                }
                docs.push(pretty::str(")"));
                if matches!(body.ty.as_ref(), Type::Bool | Type::BoolLiteral(_)) {
                    docs.push(pretty::str(if *async_fn {
                        ": Promise<boolean>"
                    } else {
                        ": boolean"
                    }));
                }
                // Generic inference otherwise widens a tuple literal to an array
                // before a dependent callback gets a chance to constrain it.
                if !async_fn
                    && (self.ctx.resolution.callback_hints.contains(&expr.id)
                        || self
                            .ctx
                            .resolution
                            .tuple_callback_returns
                            .contains(&expr.id))
                    && (matches!(body.ty.as_ref(), crate::checker::Type::Tuple(_))
                        || matches!(body.ty.as_ref(), crate::checker::Type::Applied { name, args }
                            if name == "Readonly" && matches!(args.first(), Some(crate::checker::Type::Tuple(_)))))
                    && let Some(result) = self.callback_input(&body.ty)
                {
                    docs.push(pretty::str(format!(": {result}")));
                }
                docs.push(pretty::str(" => "));
                if matches!(body.kind, ExprKind::Block(_))
                    || super::control_flow::needs_statements(body)
                    || crate::lowering::returns::needs_plan(body)
                {
                    docs.push(self.emit_block_expr_with_return(body));
                } else {
                    let (declarations, body_doc) =
                        self.in_projection_scope(|this| this.emit_expr(body));
                    if declarations.is_some() {
                        docs.push(Self::function_block(
                            declarations,
                            pretty::concat([
                                pretty::line(),
                                pretty::str("return "),
                                body_doc,
                                pretty::str(";"),
                            ]),
                        ));
                    } else {
                        let needs_parens =
                            matches!(body.kind, ExprKind::Construct { .. } | ExprKind::Object(_));
                        if needs_parens {
                            docs.push(pretty::str("("));
                        }
                        docs.push(body_doc);
                        if needs_parens {
                            docs.push(pretty::str(")"));
                        }
                    }
                }
                pretty::concat(docs)
            }

            ExprKind::If {
                branches,
                otherwise,
            } => {
                let mut docs = vec![pretty::str("(")];
                for branch in branches {
                    // Lowering can introduce a ternary even for calls and pipes.
                    // Group the test before appending the outer conditional.
                    docs.extend([
                        self.emit_to(&branch.condition, Destination::Condition),
                        pretty::str(" ? "),
                    ]);
                    docs.push(self.emit_if_body(&branch.body));
                    docs.push(pretty::str(" : "));
                }
                docs.push(self.emit_if_body(otherwise));
                docs.push(pretty::str(")"));
                pretty::concat(docs)
            }
            ExprKind::Match { subject, arms } => self.emit_match(subject, arms, jsx_root),
            ExprKind::Throw(value) => pretty::concat([
                pretty::str("((): never => { throw "),
                self.emit_expr(value),
                pretty::str("; })()"),
            ]),
            ExprKind::Try { .. }
            | ExprKind::While { .. }
            | ExprKind::Loop { .. }
            | ExprKind::Break(_)
            | ExprKind::Continue => {
                let plan = self
                    .ctx
                    .lowering
                    .returns
                    .plan(expr)
                    .expect("native try has a statement plan");
                pretty::concat([
                    pretty::str(if expr_contains_await(expr) {
                        "(await (async () => { "
                    } else {
                        "(() => { "
                    }),
                    self.emit_return_tail_plan(&plan),
                    pretty::str(if expr_contains_await(expr) {
                        " })())"
                    } else {
                        " })()"
                    }),
                ])
            }

            ExprKind::Parse { type_arg, value } => self.emit_parse(type_arg, value, expr.id),

            ExprKind::Mock {
                type_arg,
                overrides,
            } => self.emit_mock(type_arg, overrides, &mut 0),

            ExprKind::Value(inner) => self.emit_expr(inner),
            ExprKind::For { .. } => pretty::concat([
                pretty::str(if expr_contains_await(expr) {
                    "(await (async () => { "
                } else {
                    "(() => { "
                }),
                self.emit_to(expr, Destination::Discard),
                pretty::str(if expr_contains_await(expr) {
                    " })())"
                } else {
                    " })()"
                }),
            ]),
            ExprKind::Clear | ExprKind::Null => pretty::str("null"),
            ExprKind::Unchanged | ExprKind::Unit => pretty::str("undefined"),
            ExprKind::Todo => pretty::str(THROW_NOT_IMPLEMENTED),
            ExprKind::Unreachable => pretty::str(THROW_UNREACHABLE),

            ExprKind::Jsx(element) => {
                self.has_jsx = true;
                self.emit_jsx(element)
            }

            ExprKind::Collect(items) => self.emit_collect_block(items, false),
            ExprKind::Block(items) => self.emit_block_items(items),

            ExprKind::Grouped(inner) => {
                pretty::concat([pretty::str("("), self.emit_expr(inner), pretty::str(")")])
            }

            ExprKind::Array(elements) | ExprKind::Tuple(elements) => {
                // A const inference witness must not turn a fresh mutable
                // array into a readonly tuple. Keep its exact tuple elements
                // through a mutable tuple context, returning the same array.
                let mutable_literal = self.capture_context == CaptureContext::ConstArgument
                    && matches!(expr.kind, ExprKind::Array(_));
                let tuple_context = matches!(expr.kind, ExprKind::Tuple(_));
                let mut docs = vec![pretty::str(if mutable_literal {
                    "(<const T extends unknown[]>(value: [...T]) => value)(["
                } else if tuple_context {
                    "(["
                } else {
                    "["
                })];
                for (i, elem) in elements.iter().enumerate() {
                    if i > 0 {
                        docs.push(pretty::str(", "));
                    }
                    // A tuple stored in an inferred array must retain its
                    // arity before a later callback returns or consumes it.
                    // Keep the const-argument witness intact when present.
                    let previous = self.capture_context;
                    if previous == CaptureContext::Expression
                        && matches!(elem.ty.as_ref(), crate::checker::Type::Tuple(_))
                    {
                        self.capture_context = CaptureContext::ControlFlow;
                    }
                    docs.push(self.emit_expr(elem));
                    self.capture_context = previous;
                }
                docs.push(pretty::str("]"));
                // A tuple-shaped context preserves arity without narrowing
                // mutable bindings to the literal values of their initializer.
                if tuple_context {
                    docs.push(pretty::str(" satisfies ["));
                    for index in 0..elements.len() {
                        if index > 0 {
                            docs.push(pretty::str(", "));
                        }
                        docs.push(pretty::str("unknown"));
                    }
                    docs.push(pretty::str("])"));
                }
                if mutable_literal {
                    docs.push(pretty::str(")"));
                }
                pretty::concat(docs)
            }

            ExprKind::Spread(inner) => pretty::concat([pretty::str("..."), self.emit_expr(inner)]),

            ExprKind::Object(fields) => {
                let mut docs = vec![pretty::str("{ ")];
                for (i, (key, value)) in fields.iter().enumerate() {
                    if i > 0 {
                        docs.push(pretty::str(", "));
                    }
                    if matches!(value.kind, ExprKind::Spread(_)) {
                        docs.push(self.emit_expr(value));
                    } else {
                        docs.push(self.emit_property(key, value));
                    }
                }
                docs.push(pretty::str(" }"));
                pretty::concat(docs)
            }

            ExprKind::DotShorthand { field, predicate } => {
                let parameter = self.fresh_capture_name();
                let input = if self.ctx.resolution.callback_hints.contains(&expr.id)
                    && let crate::checker::Type::Function { params, .. } = expr.ty.as_ref()
                    && let Some(ty) = params.first().and_then(|ty| self.callback_input(ty))
                {
                    pretty::str(format!("({parameter}: {ty}) => "))
                } else {
                    pretty::str(format!("({parameter}) => "))
                };
                let body = match predicate {
                    Some((op, rhs)) => match op {
                        BinOp::Eq | BinOp::NotEq => {
                            let left = pretty::str(format!("{parameter}.{field}"));
                            let right = self.emit_expr(rhs);
                            self.equality(*op, left, right)
                        }
                        _ => pretty::concat([
                            pretty::str(format!("{parameter}.{field}")),
                            pretty::str(format!(" {} ", binop_str(*op))),
                            self.emit_expr(rhs),
                        ]),
                    },
                    None => pretty::str(format!("{parameter}.{field}")),
                };
                pretty::concat([input, body])
            }

            // The checker rejected this expression, so `attach_types`
            // replaced the subtree with `Invalid`. There is no
            // TypeScript that stands for it. Say so as a diagnostic:
            // a marker in the output is not one, and the file used to
            // ship with `undefined` in it and a green check (#1493).
            ExprKind::Invalid => {
                self.report_unemittable(expr.id, expr.span);

                pretty::str("undefined")
            }
        };
        if expr.id != crate::parser::ast::ExprId::SYNTHETIC {
            pretty::concat([
                Document::Origin(Some(expr.span)),
                body,
                Document::Origin(None),
            ])
        } else {
            body
        }
    }

    // ── Construct ────────────────────────────────────────────────

    fn emit_construct(
        &mut self,
        type_name: &str,
        spread: Option<&TypedExpr>,
        args: &[TypedArg],
        id: crate::parser::ast::ExprId,
    ) -> Document {
        let ctx = self.ctx;
        if ctx
            .type_attrs
            .get(type_name)
            .is_some_and(|attrs| attrs.brand)
        {
            return pretty::concat([
                pretty::str(if ctx.local_opaque_types.contains(type_name) {
                    format!("${type_name}Construct(")
                } else {
                    format!("{type_name}(")
                }),
                self.emit_args(args),
                pretty::str(")"),
            ]);
        }
        if args.is_empty()
            && spread.is_none()
            && let Some((owner, name)) = type_name.split_once('.')
        {
            if ctx.imported_factories.contains(owner) {
                return pretty::str(type_name);
            }
            if let Some(crate::parser::ast::TypeDef::Union(variants)) = ctx.type_defs.get(owner)
                && let Some(variant) = variants
                    .iter()
                    .find(|v| v.name == name && !v.fields.is_empty())
            {
                let params = ctx.decl_params.get(owner).map_or(&[][..], Vec::as_slice);
                return self.emit_variant_factory(owner, params, variant);
            }
        }
        if let Some(constructor) = ctx.resolution.constructors.get(&id) {
            use crate::hir::Constructor;
            match constructor {
                Constructor::Some => {
                    return args
                        .first()
                        .map(|arg| match arg {
                            Arg::Positional(value) | Arg::Named { value, .. } => {
                                self.emit_expr(value)
                            }
                        })
                        .unwrap_or_else(|| pretty::str("(value) => value"));
                }
                Constructor::None => return pretty::str("undefined"),
                Constructor::Ok | Constructor::Err => {
                    let ok = matches!(constructor, Constructor::Ok);
                    let field = if ok { VALUE_FIELD } else { ERROR_FIELD };
                    let prefix = format!("{{ {OK_FIELD}: {ok} as const, {field}: ");
                    return if let Some(arg) = args.first() {
                        let value = match arg {
                            Arg::Positional(value) | Arg::Named { value, .. } => {
                                self.emit_expr(value)
                            }
                        };
                        pretty::concat([pretty::str(prefix), value, pretty::str(" }")])
                    } else {
                        pretty::str(format!("(value) => ({prefix}value }})"))
                    };
                }
                Constructor::Variant { tag, fields, .. } => {
                    if args.is_empty() && !fields.is_empty() && spread.is_none() {
                        return self.emit_variant_constructor_fn(tag, fields);
                    }
                    let mut docs = vec![pretty::str(format!("{{ {TAG_FIELD}: \"{tag}\" as const"))];
                    if let Some(value) = spread {
                        docs.push(pretty::str(", ..."));
                        docs.push(self.emit_expr(value));
                    }
                    if !args.is_empty() {
                        docs.push(pretty::str(", "));
                        docs.push(self.emit_construct_fields(args, fields));
                    }
                    docs.push(pretty::str(" }"));
                    return pretty::concat(docs);
                }
                Constructor::Record { factory, .. } => {
                    return self.emit_record(type_name, factory.as_deref(), spread, args);
                }
                Constructor::Foreign { construct } => {
                    let prefix = if *construct { "new " } else { "" };
                    return pretty::concat([
                        pretty::str(format!("{prefix}{type_name}(")),
                        self.emit_args(args),
                        pretty::str(")"),
                    ]);
                }
            }
        }
        self.emit_unresolved_construct(type_name, spread, args)
    }

    fn emit_record(
        &mut self,
        name: &str,
        factory: Option<&str>,
        spread: Option<&TypedExpr>,
        args: &[TypedArg],
    ) -> Document {
        use crate::parser::ast::{RecordEntry, TypeDef};

        let Some(factory) = factory else {
            return self.record_input(name, spread, args);
        };
        if self
            .ctx
            .type_attrs
            .get(name)
            .is_some_and(|attrs| attrs.class.is_some())
        {
            let input = self.record_input(name, spread, args);
            return pretty::concat([
                pretty::str(format!("new {factory}(")),
                input,
                pretty::str(")"),
            ]);
        }

        // Inline small, plain local projections. Materialize the spread first:
        // even overwritten and discarded getters must run in source order.
        if crate::optimizer::options().enabled
            && factory == name
            && self.ctx.local_type_declarations.contains(name)
            && !self.ctx.trait_impl_blocks.contains_key(name)
            && let Some(TypeDef::Record(fields)) = self.ctx.type_defs.get(name)
            && fields.len() <= 4
            && fields.iter().all(|entry| {
                matches!(entry, RecordEntry::Field(f)
                if f.default.is_none() && f.name != "__proto__")
            })
            && (spread.is_some()
                || args.iter().any(|arg| {
                    matches!(arg,
                Arg::Positional(value) if matches!(value.kind, ExprKind::Spread(_)))
                }))
        {
            // A final override of the first declared field can go directly
            // into the result. Still snapshot every spread before evaluating it.
            let (prefix, first) = match (fields.first(), args.split_last()) {
                (Some(RecordEntry::Field(f)), Some((Arg::Named { label, value }, prefix)))
                    if label == &f.name
                        && !self.optional_field(Self::field_annotation(&f.type_ann).0) =>
                {
                    (prefix, Some(value))
                }
                _ => (args, None),
            };
            let temp = self.fresh_capture_name();
            let mut projection = Vec::new();
            for entry in fields.iter().skip(usize::from(first.is_some())) {
                if let RecordEntry::Field(field) = entry {
                    let key = serde_json::to_string(&field.name).expect("field name");
                    if self.optional_field(Self::field_annotation(&field.type_ann).0) {
                        projection.push(format!(
                            "...(Object.prototype.hasOwnProperty.call({temp}, {key}) && {temp}[{key}] !== undefined ? {{ {key}: {temp}[{key}] }} : {{}})"
                        ));
                    } else {
                        projection.push(format!("{key}: {temp}[{key}]"));
                    }
                }
            }
            let open = pretty::str(format!("({temp} = "));
            self.projection_bindings.push(temp);
            let input = self.record_input(name, spread, prefix);
            let mut docs = vec![open, input, pretty::str(", { ")];
            if let Some(value) = first
                && let Some(RecordEntry::Field(field)) = fields.first()
            {
                docs.push(self.emit_property(&field.name, value));
                if !projection.is_empty() {
                    docs.push(pretty::str(", "));
                }
            }
            docs.push(pretty::str(projection.join(", ")));
            docs.push(pretty::str(" })"));
            return pretty::concat(docs);
        }
        let input = self.record_input(name, spread, args);
        pretty::concat([pretty::str(format!("{factory}(")), input, pretty::str(")")])
    }

    fn record_input(
        &mut self,
        name: &str,
        spread: Option<&TypedExpr>,
        args: &[TypedArg],
    ) -> Document {
        let mut docs = vec![pretty::str("{ ")];
        if let Some(value) = spread {
            docs.push(pretty::str("..."));
            docs.push(self.emit_expr(value));
            if !args.is_empty() {
                docs.push(pretty::str(", "));
            }
        }
        docs.push(self.emit_named_fields(args, name));
        docs.push(pretty::str(" }"));
        pretty::concat(docs)
    }

    // Imported defaults have synthetic IDs, not this module's resolution keys.
    fn emit_unresolved_construct(
        &mut self,
        type_name: &str,
        spread: Option<&TypedExpr>,
        args: &[TypedArg],
    ) -> Document {
        // Qualified metadata keys identify the owner; runtime discriminants
        // contain only the variant name, including for copied defaults.
        let tag = type_name.rsplit('.').next().unwrap_or(type_name);
        // Ok(value)
        if type_name == "Ok" && args.len() == 1 && spread.is_none() {
            let val = match &args[0] {
                Arg::Positional(e) | Arg::Named { value: e, .. } => self.emit_expr(e),
            };
            return pretty::concat([
                pretty::str(format!("{{ {OK_FIELD}: true as const, {VALUE_FIELD}: ")),
                val,
                pretty::str(" }"),
            ]);
        }
        // Err(error)
        if type_name == "Err" && args.len() == 1 && spread.is_none() {
            let val = match &args[0] {
                Arg::Positional(e) | Arg::Named { value: e, .. } => self.emit_expr(e),
            };
            return pretty::concat([
                pretty::str(format!("{{ {OK_FIELD}: false as const, {ERROR_FIELD}: ")),
                val,
                pretty::str(" }"),
            ]);
        }
        // Qualified non-unit variant with no args → function value
        if args.is_empty()
            && spread.is_none()
            && let Some(field_names) = self
                .ctx
                .variant_info
                .get(type_name)
                .filter(|(_, f)| !f.is_empty())
                .map(|(_, f)| f.clone())
        {
            return self.emit_variant_constructor_fn(tag, &field_names);
        }

        let variant_field_names = self
            .ctx
            .variant_info
            .get(type_name)
            .map(|(_, fields)| fields.clone());
        let is_variant = variant_field_names.is_some();

        // npm constructor: positional args, unknown type → new Name(args)
        let has_named_args = args.iter().any(|a| {
            matches!(a, Arg::Named { .. })
                || matches!(a, Arg::Positional(e) if matches!(e.kind, ExprKind::Spread(_)))
        });
        let is_known_type = self.ctx.type_defs.contains_key(type_name);
        if !is_variant && !has_named_args && !is_known_type && spread.is_none() {
            let mut docs = vec![
                pretty::str("new "),
                pretty::str(type_name),
                pretty::str("("),
            ];
            for (i, arg) in args.iter().enumerate() {
                if i > 0 {
                    docs.push(pretty::str(", "));
                }
                if let Arg::Positional(e) = arg {
                    docs.push(self.emit_expr(e));
                }
            }
            docs.push(pretty::str(")"));
            return pretty::concat(docs);
        }

        // Types with trait impls use a factory function
        if !is_variant && self.ctx.type_trait_impls.contains_key(type_name) {
            let mut docs = vec![pretty::str(format!("{type_name}__make({{ "))];
            if let Some(spread_expr) = spread {
                docs.push(pretty::str("..."));
                docs.push(self.emit_expr(spread_expr));
                if !args.is_empty() {
                    docs.push(pretty::str(", "));
                }
            }
            docs.push(self.emit_named_fields(args, type_name));
            docs.push(pretty::str(" })"));
            return pretty::concat(docs);
        }

        let mut docs = vec![pretty::str("{ ")];
        if is_variant {
            docs.push(pretty::str(format!("{TAG_FIELD}: \"{tag}\" as const")));
            if !args.is_empty() || spread.is_some() {
                docs.push(pretty::str(", "));
            }
        }
        if let Some(spread_expr) = spread {
            docs.push(pretty::str("..."));
            docs.push(self.emit_expr(spread_expr));
            if !args.is_empty() {
                docs.push(pretty::str(", "));
            }
        }
        if let Some(ref field_names) = variant_field_names {
            docs.push(self.emit_construct_fields(args, field_names));
        } else {
            docs.push(self.emit_named_fields(args, type_name));
        }
        docs.push(pretty::str(" }"));
        pretty::concat(docs)
    }

    // ── Identifiers ─────────────────────────────────────────────

    /// Emit the callable or constructor selected by checking at this use site.
    fn emit_identifier(
        &mut self,
        name: &str,
        _ty: &crate::checker::Type,
        id: crate::parser::ast::ExprId,
    ) -> Document {
        if let Some(emitted_name) = self.projection_aliases.get(name) {
            return pretty::str(emitted_name);
        }
        if matches!(
            self.ctx.resolution.constructors.get(&id),
            Some(crate::hir::Constructor::Foreign { .. })
        ) {
            // A constructor reference is the class value. Invocation owns `new`;
            // constructing here would turn `new C(args)` into `new (new C())(args)`.
            return pretty::str(self.binding_name(name));
        }
        if self.ctx.resolution.constructors.contains_key(&id) {
            return self.emit_construct(name, None, &[], id);
        }
        self.emit_resolved_method(id)
            .unwrap_or_else(|| pretty::str(self.binding_name(name)))
    }
    fn emit_resolved_method(&self, id: crate::parser::ast::ExprId) -> Option<Document> {
        let ctx = self.ctx;
        if let Some(dispatch) = ctx.resolution.dispatch.get(&id)
            && !dispatch.stdlib
            && dispatch.trait_name.is_none()
            && let Some(entry) = ctx
                .for_block_fns
                .get(&(dispatch.receiver.clone(), dispatch.method.clone()))
        {
            return Some(pretty::str(entry.emitted_name(&self.import_aliases)));
        }

        None
    }

    // ── Member Access ───────────────────────────────────────────

    fn emit_member(
        &mut self,
        object: &TypedExpr,
        field: &str,
        ty: &crate::checker::Type,
    ) -> Document {
        if let ExprKind::Unary {
            op: UnaryOp::Optional,
            operand,
        } = &object.kind
        {
            return pretty::concat([
                self.emit_operand(operand),
                pretty::str(format!("?.{field}")),
            ]);
        }
        if matches!(&object.kind, ExprKind::Identifier(name) if name == "self")
            && self
                .lexical_class
                .as_ref()
                .and_then(|owner| self.ctx.type_attrs.get(owner))
                .is_some_and(|attrs| attrs.private_fields.iter().any(|name| name == field))
        {
            return pretty::concat([self.emit_operand(object), pretty::str(format!(".#{field}"))]);
        }
        if let crate::checker::Type::Named(owner)
        | crate::checker::Type::Applied { name: owner, .. } = object.ty.as_ref()
            && self
                .ctx
                .type_attrs
                .get(owner)
                .is_some_and(|attrs| attrs.private_fields.iter().any(|name| name == field))
        {
            return pretty::concat([self.emit_operand(object), pretty::str(format!(".#{field}"))]);
        }
        // For-block function: Entry.toModel → Entry__toModel
        if let ExprKind::Identifier(type_name) = &object.kind
            && let Some(entry) = self
                .ctx
                .for_block_fns
                .get(&(type_name.clone(), field.to_string()))
            && checker_agrees(
                ty,
                &GlobalName::ForBlockFn {
                    shape: &entry.shape,
                },
            )
        {
            return pretty::str(entry.emitted_name(&self.import_aliases));
        }
        // Union variant access: Filter.All → { tag: "All" }
        if let ExprKind::Identifier(type_name) = &object.kind
            && self
                .ctx
                .variant_info
                .get(field)
                .is_some_and(|(union_name, _)| union_name == type_name)
            && checker_agrees(ty, &GlobalName::Variant { union: type_name })
        {
            return pretty::str(format!("{{ {TAG_FIELD}: \"{field}\" as const }}"));
        }
        if let Some(representation) = self.opaque_representation_name(object.ty.as_ref()) {
            return pretty::concat([
                pretty::str("("),
                self.emit_expr(object),
                pretty::str(format!(" as unknown as {representation}).{field}")),
            ]);
        }
        // Tuple index: pair.0 → pair[0]
        if field.chars().all(|c| c.is_ascii_digit()) {
            return pretty::concat([
                self.emit_operand(object),
                pretty::str("["),
                pretty::str(field),
                pretty::str("]"),
            ]);
        }
        pretty::concat([
            self.emit_operand(object),
            pretty::str("."),
            pretty::str(field),
        ])
    }

    pub(super) fn emit_bound_member(&mut self, object: &TypedExpr, field: &str) -> Document {
        pretty::concat([
            pretty::str(
                "(<K extends PropertyKey, O extends Record<K, (...args: never[]) => unknown>>(o: O, key: K) => o[key].bind(o) as O[K])(",
            ),
            self.emit_expr(object),
            pretty::str(format!(", {field:?})")),
        ])
    }

    // ── Stdlib Helpers ─────────────────────────────────────────

    pub(super) fn emit_expr_string(&mut self, expr: &TypedExpr) -> String {
        let doc = self.emit_expr(expr);
        Self::doc_to_string(&doc)
    }

    fn emit_template(&mut self, tag: Option<&TypedExpr>, parts: &[TypedTemplatePart]) -> Document {
        let mut docs = Vec::with_capacity(parts.len() * 3 + 3);
        if let Some(tag) = tag {
            docs.push(self.emit_expr(tag));
        }
        docs.push(pretty::str("`"));
        for part in parts {
            match part {
                TemplatePart::Raw(s) => {
                    if tag.is_some() || (!s.contains(['\\', '`', '\0', '\r']) && !s.contains("${"))
                    {
                        docs.push(pretty::str(s));
                        continue;
                    }
                    let mut escaped = String::with_capacity(s.len());
                    for (offset, ch) in s.char_indices() {
                        if matches!(ch, '\\' | '`')
                            || (ch == '$' && s.as_bytes().get(offset + 1) == Some(&b'{'))
                        {
                            escaped.push('\\');
                        }
                        match ch {
                            '\0' => escaped.push_str("\\x00"),
                            '\r' => escaped.push_str("\\r"),
                            _ => escaped.push(ch),
                        }
                    }
                    docs.push(pretty::str(escaped));
                }
                TemplatePart::Expr(e) => {
                    docs.push(pretty::str("${"));
                    docs.push(self.emit_expr(e));
                    docs.push(pretty::str("}"));
                }
            }
        }
        docs.push(pretty::str("`"));
        pretty::concat(docs)
    }

    pub(super) fn unknown_error_expr(&mut self, value: &str) -> String {
        let error = self.host_error();
        format!(
            "(($value: unknown): InstanceType<typeof {error}> => {{ if ($value instanceof {error}) return $value; let $message: string; try {{ $message = `${{$value}}`; }} catch {{ $message = 'unprintable thrown value'; }} return globalThis.Object.defineProperty(new {error}($message), 'cause', {{ value: $value, writable: true, configurable: true }}); }})({value})"
        )
    }

    pub(super) fn apply_stdlib_template(
        &mut self,
        template: &str,
        arg_strings: &[String],
    ) -> String {
        if template == "$tangiFromUnknown" {
            return self.unknown_error_expr(&arg_strings[0]);
        }
        if template == "$tangiResultOrThrow" {
            let mapper = arg_strings
                .get(1)
                .map_or_else(|| "($error: unknown) => $error".to_owned(), Clone::clone);
            return format!(
                "(<T, E,>($result: {{ ok: true; value: T }} | {{ ok: false; error: E }}, $map: (error: E) => unknown): T => {{ if ($result.ok) return $result.value; throw $map($result.error); }})({}, {mapper})",
                arg_strings[0]
            );
        }
        if template == "$tangiOptionOrThrow" {
            let factory = if let Some(factory) = arg_strings.get(1) {
                factory.clone()
            } else {
                format!("() => new {}('Option.orThrow: None')", self.host_error())
            };
            return format!(
                "(<T,>($value: T | undefined, $factory: () => unknown): T => {{ if ($value !== undefined) return $value; throw $factory(); }})({}, {factory})",
                arg_strings[0]
            );
        }
        for marker in ["$tangiProperty", "$tangiModel"] {
            if !template.starts_with(marker) {
                continue;
            }
            let property = marker == "$tangiProperty";
            let binding = if property {
                &self.property_helper
            } else {
                &self.model_helper
            };
            let name = if let Some(name) = binding {
                name
            } else {
                let fresh = self.fresh_capture_name();
                if property {
                    self.property_helper.insert(fresh)
                } else {
                    self.model_helper.insert(fresh)
                }
            };
            return super::super::expand_codegen_template(
                &template.replacen(marker, name, 1),
                arg_strings,
            );
        }
        if template.contains("$tangiContractError") {
            let template = template.replacen("$tangiContractError", self.host_error(), 1);
            return super::super::expand_codegen_template(&template, arg_strings);
        }
        if template.contains(DEEP_EQUAL_FN) {
            self.needs_deep_equal = true;
        }
        if template.contains("$tangiFilterMap(") {
            let name = self.filter_map_helper.get_or_insert_with(|| {
                let mut index = 0;
                loop {
                    let name = format!("$tangiFilterMap{index}");
                    if self.reserved_capture_names.insert(name.clone()) {
                        break name;
                    }
                    index += 1;
                }
            });
            let template = template.replacen("$tangiFilterMap", name, 1);
            return super::super::expand_codegen_template(&template, arg_strings);
        }
        super::super::expand_codegen_template(template, arg_strings)
    }

    // ── Constructor Helpers ─────────────────────────────────────

    #[allow(clippy::unused_self)]
    fn emit_variant_constructor_fn(&self, variant_name: &str, field_names: &[String]) -> Document {
        let params = field_names.join(", ");
        let fields = field_names
            .iter()
            .map(|f| format!(", {f}"))
            .collect::<String>();
        pretty::str(format!(
            "({params}) => ({{ {TAG_FIELD}: \"{variant_name}\" as const{fields} }})"
        ))
    }

    fn emit_property(&mut self, key: &str, value: &TypedExpr) -> Document {
        // A constructor, collected read or renamed projection may look like an
        // identifier in Tangi but emit a different expression in TypeScript.
        if matches!(&value.kind, ExprKind::Identifier(name) if name == key)
            && !self.ctx.resolution.constructors.contains_key(&value.id)
            && !self.ctx.resolution.dispatch.contains_key(&value.id)
            && !self.projection_aliases.contains_key(key)
            && self.binding_name(key) == key
            && self.collect_reads.is_empty()
        {
            return self.emit_expr(value);
        }
        pretty::concat([
            pretty::str(property_key(key)),
            pretty::str(": "),
            self.emit_expr(value),
        ])
    }

    fn emit_construct_fields(&mut self, args: &[TypedArg], field_names: &[String]) -> Document {
        let mut docs = Vec::new();
        for (i, arg) in args.iter().enumerate() {
            if i > 0 {
                docs.push(pretty::str(", "));
            }
            match arg {
                Arg::Named { label, value } => {
                    docs.push(self.emit_property(label, value));
                }
                Arg::Positional(expr) => {
                    if let Some(name) = field_names.get(i) {
                        docs.push(self.emit_property(name, expr));
                    } else {
                        docs.push(self.emit_expr(expr));
                    }
                }
            }
        }
        pretty::concat(docs)
    }

    pub(super) fn emit_named_fields(&mut self, args: &[TypedArg], type_name: &str) -> Document {
        let mut docs = Vec::new();
        let mut first = true;
        for arg in args {
            if matches!(arg, Arg::Named { label, value }
                if matches!(value.kind, ExprKind::Unchanged)
                    && self.ctx.field_has_default(type_name, label))
            {
                continue;
            }
            if !first {
                docs.push(pretty::str(", "));
            }
            first = false;
            match arg {
                Arg::Named { label, value }
                    if matches!(*value.ty, crate::checker::Type::Settable(_))
                        && !matches!(
                            value.kind,
                            ExprKind::Clear | ExprKind::Null | ExprKind::Value(_)
                        )
                        && self.ctx.field_has_default(type_name, label) =>
                {
                    // Capture in the enclosing evaluation scope: no per-call
                    // closure, and undefined contributes no object to spread.
                    let name = self.fresh_capture_name();
                    self.projection_bindings.push(name.clone());
                    docs.push(pretty::str(format!("...({name} = ")));
                    docs.push(self.emit_expr(value));
                    docs.push(pretty::str(format!(
                        ", {name} === undefined ? undefined : {{ {}: {name} }})",
                        property_key(label)
                    )));
                }
                Arg::Named { label, value } => {
                    docs.push(self.emit_property(label, value));
                }
                Arg::Positional(expr) => {
                    docs.push(self.emit_expr(expr));
                }
            }
        }
        pretty::concat(docs)
    }

    // ── Arguments (labels erased) ────────────────────────────────

    pub(super) fn emit_args(&mut self, args: &[TypedArg]) -> Document {
        let mut docs = Vec::new();
        for (i, arg) in args.iter().enumerate() {
            if i > 0 {
                docs.push(pretty::str(", "));
            }
            match arg {
                Arg::Positional(expr) => docs.push(self.emit_expr(expr)),
                Arg::Named { value, .. } => docs.push(self.emit_expr(value)),
            }
        }
        pretty::concat(docs)
    }

    // ── Block ────────────────────────────────────────────────────

    pub(super) fn emit_block_expr_with_return(&mut self, expr: &TypedExpr) -> Document {
        self.emit_function_body(expr, true)
    }

    pub(super) fn emit_block_expr(&mut self, expr: &TypedExpr) -> Document {
        self.emit_function_body(expr, false)
    }

    fn emit_function_body(&mut self, expr: &TypedExpr, returns: bool) -> Document {
        let (declarations, contents) = self.in_projection_scope(|this| {
            if let Some(plan) = this.ctx.lowering.returns.plan(expr) {
                if returns {
                    return pretty::concat([pretty::line(), this.emit_return_tail_plan(&plan)]);
                }
                // Discarding a value must not move its await or cleanup to an
                // extra async frame. A unit function still owns all its exits.
                return pretty::concat([
                    pretty::line(),
                    this.emit_return_plan(&plan),
                    this.emit_to(&plan.value, Destination::Discard),
                ]);
            }
            let dest = if returns {
                Destination::Return
            } else {
                Destination::Discard
            };
            match &expr.kind {
                ExprKind::Block(items) => this.emit_items_to(items, dest),
                _ => pretty::concat([pretty::line(), this.emit_to(expr, dest)]),
            }
        });
        Self::function_block(declarations, contents)
    }

    pub(super) fn function_block(declarations: Option<Document>, contents: Document) -> Document {
        let contents = if let Some(declarations) = declarations {
            pretty::concat([pretty::line(), declarations, contents])
        } else {
            contents
        };
        pretty::concat([
            pretty::str("{"),
            pretty::nest(2, contents),
            pretty::line(),
            pretty::str("}"),
        ])
    }

    pub(super) fn emit_block_items(&mut self, items: &[TypedItem]) -> Document {
        let mut inner = Vec::new();
        for item in items {
            inner.push(pretty::line());
            inner.push(self.emit_item(item));
        }
        pretty::concat([
            pretty::str("{"),
            pretty::nest(2, pretty::concat(inner)),
            pretty::line(),
            pretty::str("}"),
        ])
    }

    // ── Collect Block ───────────────────────────────────────────

    fn collect_definition(&self, expr: &TypedExpr) -> Option<Span> {
        let mut expr = expr;
        while let ExprKind::Grouped(inner) = &expr.kind {
            expr = inner;
        }
        let symbol = self.ctx.resolution.references.get(&expr.id)?;
        self.ctx.resolution.declaration(*symbol).span
    }

    fn collect_reference_reads<'b>(
        &'b self,
        expr: &TypedExpr,
    ) -> impl Iterator<Item = &'b (String, String)> {
        self.collect_definition(expr)
            .and_then(|span| self.collect_reads.get(&span))
            .into_iter()
            .flatten()
    }

    fn collect_read_dependencies(&self, expr: &TypedExpr) -> Vec<(String, String)> {
        let mut reads = Vec::new();
        crate::walk::walk_expr(expr, &mut |node| {
            if matches!(node.kind, ExprKind::Identifier(_)) {
                for read in self.collect_reference_reads(node) {
                    if !reads.contains(read) {
                        reads.push(read.clone());
                    }
                }
            }
        });
        reads
    }

    pub(super) fn emit_collect_block(
        &mut self,
        items: &[TypedItem],
        tail_return: bool,
    ) -> Document {
        let has_await = !tail_return && collect_block_is_async(items);
        let errors = if self.reserved_capture_names.contains("$errors") {
            self.fresh_capture_name()
        } else {
            "$errors".to_owned()
        };
        let skip = self.fresh_capture_name();
        let reader = self.fresh_capture_name();
        let mut uses_reader = false;
        self.push_collect_scope(&reader, &skip);
        let mut local_bindings = std::collections::HashMap::new();
        let mut readiness = HashMap::new();
        let mut inner = vec![
            pretty::line(),
            pretty::str(format!("const {errors}: Array<any> = [];")),
        ];
        let mut result = pretty::str("undefined");
        for item in items {
            inner.push(pretty::line());
            if let ItemKind::Function(function) = &item.kind {
                inner.push(self.emit_collect_function(item, function));
                continue;
            }
            let (expr, binding) = match &item.kind {
                ItemKind::Const(decl) => (&decl.value, Some(decl)),
                ItemKind::Expr(expr) | ItemKind::Assign { value: expr, .. } => (expr, None),
                _ => {
                    inner.push(self.emit_item(item));
                    continue;
                }
            };
            if let Some(decl) = binding {
                record_collect_binding(&decl.binding, item.span, &mut local_bindings);
            }
            let tail = matches!(item.kind, ItemKind::Expr(_))
                && std::ptr::eq(item, items.last().expect("nonempty collect"));
            if tail
                && crate::lowering::returns::needs_plan(expr)
                && !crate::lowering::returns::has_unwrap(expr)
            {
                inner.push(pretty::str(format!(
                    "if ({errors}.length) return {{ ok: false as const, error: {errors} }};"
                )));
                inner.push(pretty::line());
            }
            let reads = self.collect_read_dependencies(expr);
            if let Some(value) = self.emit_collect_success_tail(expr, tail, &reads, &reader) {
                result = value;
                continue;
            }
            let dependent = !reads.is_empty();
            let collected = self.emit_collected_result(expr);
            let fallible = collected.is_some();
            if collected.is_none() && !dependent {
                inner.push(self.emit_plain_collect_item(item, expr, tail, &mut result));
                inner.push(reset_collect_assignment(item, &local_bindings, &readiness));
                continue;
            }
            uses_reader |= dependent;
            let (value, temp, ready) = self.emit_collect_value(expr, collected, dependent, &skip);
            inner.push(value);
            inner.push(pretty::str(if fallible {
                format!("; if (!{temp}.ok) {errors}.push({temp}.error);")
            } else {
                ";".to_owned()
            }));
            if let Some(decl) = binding {
                let (binding, ready) =
                    self.emit_collect_binding(decl, item.span, ready, &temp, &mut readiness);
                inner.push(binding);
                let read = vec![(ready, reader.clone())];
                self.set_collect_reads(item.span, read);
            } else if let ItemKind::Assign { name, place, .. } = &item.kind {
                inner.push(pretty::str(format!(" if ({ready}) {{ ")));
                inner.push(
                    place
                        .as_ref()
                        .map_or_else(|| pretty::str(name), |place| self.emit_expr(place)),
                );
                inner.push(pretty::str(format!(" = {temp}.value; }}")));
                if let Some(span) = local_bindings.get(name.as_str()) {
                    let ready =
                        self.store_collect_readiness(*span, &ready, &mut readiness, &mut inner);
                    self.set_collect_reads(*span, vec![(ready, reader.clone())]);
                }
            } else if tail {
                result = pretty::str(format!("{temp}.ok ? {temp}.value : undefined as never"));
            }
        }
        let scope = self.collect_scopes.pop().expect("active collect scope");
        uses_reader |= scope.used;
        self.restore_collect_reads(scope.restored);
        finish_collect_block(
            inner,
            result,
            has_await,
            tail_return,
            &errors,
            uses_reader.then_some((&skip, &reader)),
        )
    }

    fn push_collect_scope(&mut self, reader: &str, skip: &str) {
        self.collect_scopes.push(CollectScope {
            reader: reader.to_owned(),
            skip: skip.to_owned(),
            used: false,
            restored: Vec::new(),
        });
    }

    pub(super) fn emit_collect_function(
        &mut self,
        item: &TypedItem,
        declaration: &crate::parser::ast::TypedFunctionDecl,
    ) -> Document {
        let mut reads = self.collect_read_dependencies(&declaration.body);
        for contract in &declaration.contracts {
            for read in self.collect_read_dependencies(&contract.condition) {
                if !reads.contains(&read) {
                    reads.push(read);
                }
            }
        }
        let mut guarded_defaults = false;
        for default in declaration
            .params
            .iter()
            .filter_map(|param| param.default.as_ref())
        {
            for (_, reader) in self.collect_read_dependencies(default) {
                guarded_defaults = true;
                // The default checks the selected path at invocation, not at capture.
                let marker = ("true".to_owned(), reader);
                if !reads.contains(&marker) {
                    reads.push(marker);
                }
            }
        }
        let observe = declaration.async_fn && !reads.is_empty();
        let function = if guarded_defaults || observe {
            let implementation = self.fresh_capture_name();
            let function = self.emit_function_named(declaration, &implementation, true);
            pretty::concat([
                self.emit_collect_function_wrapper(declaration, &implementation, &reads),
                pretty::line(),
                function,
            ])
        } else {
            self.emit_function_named(declaration, &declaration.name, false)
        };
        if !reads.is_empty() {
            self.set_collect_reads(item.span, reads);
        }
        function
    }

    fn collect_recovery_scopes(&mut self, reads: &[(String, String)]) -> Vec<&str> {
        let mut skips = Vec::new();
        for scope in &mut self.collect_scopes {
            if reads.iter().any(|(_, reader)| *reader == scope.reader) {
                scope.used = true;
                skips.push(scope.skip.as_str());
            }
        }
        skips
    }

    // Observe the producer once. Attaching a catch chain to each alias
    // would change promise identity and manufacture unhandled rejections.
    fn observe_collect_producer(call: &str, skips: &[&str]) -> String {
        let unavailable = skips
            .iter()
            .map(|skip| format!("$error === {skip}"))
            .collect::<Vec<_>>()
            .join(" || ");
        format!(
            "const $observed = {call}.catch($error => {{ if ({unavailable}) void $observed.catch(() => {{}}); throw $error; }}); return $observed;"
        )
    }

    fn emit_collect_function_wrapper(
        &mut self,
        declaration: &crate::parser::ast::TypedFunctionDecl,
        implementation: &str,
        reads: &[(String, String)],
    ) -> Document {
        let types = if declaration.type_params.is_empty() {
            String::new()
        } else {
            format!(
                "<{}>",
                declaration
                    .type_params
                    .iter()
                    .map(|param| param.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        let instantiated = format!("{implementation}{types}");
        let mut docs = vec![pretty::str(format!("function {}", declaration.name))];
        if !declaration.type_params.is_empty() {
            docs.push(self.emit_type_params(&declaration.type_params));
        }
        docs.push(pretty::str(format!(
            "(...args: Parameters<typeof {instantiated}>): ReturnType<typeof {instantiated}> {{"
        )));
        let skips = self.collect_recovery_scopes(reads);
        if declaration.async_fn {
            let observe =
                Self::observe_collect_producer(&format!("{instantiated}(...args)"), &skips);
            let unavailable = skips
                .iter()
                .map(|skip| format!("$error === {skip}"))
                .collect::<Vec<_>>()
                .join(" || ");
            let active = skips
                .iter()
                .map(|skip| format!("($error === {skip} && {skip}.active)"))
                .collect::<Vec<_>>()
                .join(" || ");
            docs.push(pretty::str(format!(
                " try {{ {observe} }} catch ($error) {{ if ({active}) throw $error; const $rejected = Promise.reject($error); if ({unavailable}) void $rejected.catch(() => {{}}); return $rejected; }} }}"
            )));
        } else {
            docs.push(pretty::str(format!(" return {instantiated}(...args); }}")));
        }
        pretty::concat(docs)
    }

    fn set_collect_reads(&mut self, span: Span, reads: Vec<(String, String)>) {
        let previous = self.collect_reads.insert(span, reads);
        self.collect_scopes
            .last_mut()
            .expect("active collect scope")
            .restored
            .push((span, previous));
    }

    fn restore_collect_reads(&mut self, restored: Vec<CollectReadRestore>) {
        for (span, reads) in restored.into_iter().rev() {
            self.collect_reads.remove(&span);
            if let Some(reads) = reads {
                self.collect_reads.insert(span, reads);
            }
        }
    }

    fn emit_collect_success_tail(
        &mut self,
        expr: &TypedExpr,
        tail: bool,
        reads: &[(String, String)],
        reader: &str,
    ) -> Option<Document> {
        if !tail
            || crate::lowering::returns::needs_plan(expr)
            || reads.iter().any(|(_, helper)| helper != reader)
        {
            return None;
        }
        // This value runs only after the final error check, when every
        // local binding is valid. Inherited outer reads remain guarded.
        let context = std::mem::take(&mut self.collect_reads);
        let result = self.emit_expr(expr);
        self.collect_reads = context;
        Some(result)
    }

    fn emit_collect_binding(
        &mut self,
        decl: &crate::parser::ast::TypedConstDecl,
        span: Span,
        mut ready: String,
        temp: &str,
        readiness: &mut HashMap<Span, String>,
    ) -> (Document, String) {
        let fallback = match &decl.binding {
            ConstBinding::Name(_) => "undefined",
            ConstBinding::Tuple(_) => "[]",
            ConstBinding::Object(_) => "{}",
        };
        let mut docs = vec![
            pretty::line(),
            pretty::str(if decl.mutable { "let " } else { "const " }),
            self.emit_binding(&decl.binding),
            pretty::str(format!(" = {ready} ? {temp}.value : {fallback} as never;")),
        ];
        if decl.mutable {
            ready = self.store_collect_readiness(span, &ready, readiness, &mut docs);
        }
        (pretty::concat(docs), ready)
    }

    fn store_collect_readiness(
        &mut self,
        span: Span,
        ready: &str,
        readiness: &mut HashMap<Span, String>,
        docs: &mut Vec<Document>,
    ) -> String {
        if let Some(flag) = readiness.get(&span) {
            docs.push(pretty::str(format!(" {flag} = {ready};")));
            return flag.clone();
        }
        let flag = self.fresh_capture_name();
        docs.push(pretty::str(format!(" let {flag} = {ready};")));
        readiness.insert(span, flag.clone());
        flag
    }

    fn emit_plain_collect_item(
        &mut self,
        item: &TypedItem,
        expr: &TypedExpr,
        tail: bool,
        result: &mut Document,
    ) -> Document {
        let Some(plan) = self.ctx.lowering.returns.plan(expr) else {
            if tail {
                *result = self.emit_expr(expr);
                return pretty::nil();
            }
            return self.emit_item(item);
        };
        let temp = self.fresh_capture_name();
        let mut docs = vec![
            pretty::str(format!("let {temp}; {{")),
            self.emit_return_plan(&plan),
            pretty::str(format!("{temp} = ")),
            self.emit_expr(&plan.value),
            pretty::str("; }"),
        ];
        if tail {
            *result = pretty::str(temp);
        } else {
            let mut item = item.clone();
            let value = TypedExpr::synthetic_with_type(
                ExprKind::Identifier(temp),
                expr.ty.clone(),
                expr.span,
            );
            match &mut item.kind {
                ItemKind::Const(decl) => decl.value = value,
                ItemKind::Expr(expr) | ItemKind::Assign { value: expr, .. } => *expr = value,
                _ => unreachable!("expression-bearing collect item"),
            }
            docs.push(self.emit_item(&item));
        }
        pretty::concat(docs)
    }

    fn emit_collect_value(
        &mut self,
        expr: &TypedExpr,
        collected: Option<Document>,
        dependent: bool,
        skip: &str,
    ) -> (Document, String, String) {
        let collected = collected.unwrap_or_else(|| {
            let plan = self.ctx.lowering.returns.plan(expr);
            let (steps, value) = if let Some(plan) = plan {
                (self.emit_return_plan(&plan), self.emit_expr(&plan.value))
            } else {
                (pretty::nil(), self.emit_expr(expr))
            };
            pretty::concat([
                pretty::str(if expr_contains_await(expr) {
                    "await (async () => { "
                } else {
                    "(() => { "
                }),
                steps,
                pretty::str("return { ok: true as const, value: "),
                value,
                pretty::str(" }; })()"),
            ])
        });
        let temp = self.fresh_capture_name();
        if !dependent {
            return (
                pretty::concat([pretty::str(format!("const {temp} = ")), collected]),
                temp.clone(),
                format!("{temp}.ok"),
            );
        }
        let ready = self.fresh_capture_name();
        let value = pretty::concat([
            pretty::str(format!("let {ready} = true; const {temp} = ")),
            pretty::str(if expr_contains_await(expr) {
                "await (async () => { try { return "
            } else {
                "(() => { try { return "
            }),
            collected,
            pretty::str(format!(
                "; }} catch ($error) {{ if ($error !== {skip}) throw $error; {ready} = false; return {{ ok: true as const, value: undefined as never }}; }} }})()"
            )),
        ]);
        let ready = format!("{ready} && {temp}.ok");
        (value, temp, ready)
    }

    // Each collected binding short-circuits independently. Its first error
    // joins the collection rather than exiting the enclosing function.
    fn emit_collected_result(&mut self, expr: &TypedExpr) -> Option<Document> {
        if !crate::lowering::returns::has_unwrap(expr) {
            return None;
        }
        if let ExprKind::Unwrap(inner) = &expr.kind
            && !crate::lowering::returns::needs_plan(inner)
        {
            return Some(self.emit_expr(inner));
        }
        let plan = self.ctx.lowering.returns.plan(expr)?;
        Some(pretty::concat([
            pretty::str(if expr_contains_await(expr) {
                "await (async () => "
            } else {
                "(() => "
            }),
            pretty::str("{ "),
            self.emit_return_plan(&plan),
            pretty::str("return { ok: true as const, value: "),
            self.emit_expr(&plan.value),
            pretty::str(" }; })()"),
        ]))
    }
}

fn reset_collect_assignment(
    item: &TypedItem,
    bindings: &HashMap<&str, Span>,
    readiness: &HashMap<Span, String>,
) -> Document {
    if let ItemKind::Assign {
        name, place: None, ..
    } = &item.kind
        && let Some(flag) = bindings
            .get(name.as_str())
            .and_then(|span| readiness.get(span))
    {
        return pretty::str(format!(" {flag} = true;"));
    }
    pretty::nil()
}

fn record_collect_binding<'a>(
    binding: &'a ConstBinding,
    span: Span,
    names: &mut HashMap<&'a str, Span>,
) {
    match binding {
        ConstBinding::Name(name) => {
            names.insert(name, span);
        }
        ConstBinding::Tuple(fields) => {
            for name in fields {
                names.insert(name, span);
            }
        }
        ConstBinding::Object(fields) => {
            for field in fields {
                names.insert(field.bound_name(), span);
            }
        }
    }
}

// A colon-form __proto__ would set the prototype, not an own data field.
pub(super) fn property_key(name: &str) -> std::borrow::Cow<'_, str> {
    if name == "__proto__" {
        std::borrow::Cow::Borrowed(r#"["__proto__"]"#)
    } else if name.chars().enumerate().all(|(index, ch)| {
        ch == '_' || ch == '$' || ch.is_ascii_alphabetic() || (index > 0 && ch.is_ascii_digit())
    }) && !name.is_empty()
    {
        std::borrow::Cow::Borrowed(name)
    } else {
        std::borrow::Cow::Owned(format!("\"{}\"", escape_string(name)))
    }
}

fn finish_collect_block(
    mut inner: Vec<Document>,
    result: Document,
    has_await: bool,
    tail_return: bool,
    errors: &str,
    reader: Option<(&str, &str)>,
) -> Document {
    inner.extend([
        pretty::line(),
        pretty::str(format!(
            "if ({errors}.length) return {{ ok: false as const, error: {errors} }};"
        )),
        pretty::line(),
        pretty::str("return { ok: true as const, value: "),
        result,
        pretty::str(" };"),
    ]);
    let inner = pretty::concat(inner);
    let inner = if let Some((skip, reader)) = reader {
        pretty::concat([
            pretty::line(),
            pretty::str(format!(
                "const {skip} = Object.assign(new Error(\"Unavailable collected value\"), {{ active: true }}); const {reader} = <T,>(ready: boolean, value: () => T): T => {{ if (!ready) throw {skip}; return value(); }};"
            )),
            pretty::line(),
            pretty::str("try {"),
            pretty::nest(2, inner),
            pretty::line(),
            pretty::str(format!("}} finally {{ {skip}.active = false; }}")),
        ])
    } else {
        inner
    };
    pretty::concat([
        pretty::str(if tail_return {
            "{"
        } else if has_await {
            "(await (async () => {"
        } else {
            "(() => {"
        }),
        pretty::nest(2, inner),
        pretty::line(),
        pretty::str(if tail_return {
            "}"
        } else if has_await {
            "})())"
        } else {
            "})()"
        }),
    ])
}

/// Check whether the collect expression needs an awaited async IIFE.
///
/// The expression itself awaits this wrapper so every consumer sees the
/// checked `Result` value, not an implementation-detail promise.
pub(super) fn collect_block_is_async(items: &[TypedItem]) -> bool {
    items.iter().any(|item| match &item.kind {
        ItemKind::Expr(e) | ItemKind::Assign { value: e, .. } => expr_contains_await(e),
        ItemKind::Const(c) => expr_contains_await(&c.value),
        _ => false,
    })
}

/// True when an expression tree awaits, so the wrapper codegen emits for it
/// must be `async`.
///
/// The checker asks the same question in `body_has_promise_await`, and its
/// answer decides whether the enclosing function is `async`. Codegen carried
/// a second copy of the walk, and the copy was narrower: it never descended
/// into an array or a tuple, so `collect { let xs = [g() |> await] }` typed
/// as async and emitted `await` inside a plain `(() => {` arrow (glb #1516).
/// One function, two readers, so the two passes cannot part again.
pub(super) fn expr_contains_await(expr: &TypedExpr) -> bool {
    crate::checker::body_has_promise_await(expr)
}
