use super::dispatch::Lift;
use super::inferred_signature::InputRequirement;
use std::sync::Arc;

use super::{
    Arg, BinOp, Checker, ConstructSyntax, Diagnostic, ErrorCode, Expr, ExprId, ExprKind, HashMap,
    Item, ItemKind, MatchArm, Param, ParamDestructure, Span, TemplatePart, Type, TypeDef, TypeExpr,
    TypeExprKind, UnaryOp, hydrator, interop, unify,
};
use crate::parser::ast::{LiteralPattern, Pattern, PatternKind, VariantPatternFields};
use crate::type_layout;

struct RecordFieldInput<'a> {
    name: String,
    ty: Type,
    span: Span,
    expr: Option<&'a Expr>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RecordInputPurpose {
    Inference,
    Validation,
}

impl RecordInputPurpose {
    fn absent_payload(self) -> Type {
        match self {
            Self::Inference => Type::Unknown,
            Self::Validation => Type::Never,
        }
    }
}

pub(super) fn is_hole(arg: &Arg) -> bool {
    let (Arg::Positional(expr) | Arg::Named { value: expr, .. }) = arg;
    matches!(expr.kind, ExprKind::Placeholder)
}

/// Extract chain segments from an expression for chain probe lookup.
/// `Identifier("db")` → `["db"]`
/// `Member { Identifier("db"), "insert" }` → `["db", "insert"]`
/// `Call { Member { Identifier("db"), "insert" }, .. }` → `["db", "insert"]`
fn extract_chain_segments(expr: &Expr) -> Option<Vec<String>> {
    match &expr.kind {
        ExprKind::Identifier(name) => Some(vec![name.clone()]),
        ExprKind::Member { object, field } => {
            let mut segs = extract_chain_segments(object)?;
            segs.push(field.clone());
            Some(segs)
        }
        ExprKind::Call { callee, .. } | ExprKind::Unwrap(callee) => extract_chain_segments(callee),
        _ => None,
    }
}

/// Build the chain probe key for a member access on a call result.
/// For `db.insert(...).values`, returns `Some("db$insert$values")`.
/// For depth-2 terminal calls like `c.json` the key is still built
/// (`c$json`) — the variable-rooted probe isn't emitted for those, but
/// the caller's cascade falls through to the type-rooted key which is.
fn extract_chain_key(object: &Expr, field: &str) -> Option<String> {
    let mut segments = extract_chain_segments(object)?;
    segments.push(field.to_string());
    if segments.len() >= 2 {
        Some(segments.join("$"))
    } else {
        None
    }
}

use super::hydrator::is_single_uppercase as is_generic_param;

use super::type_compat::foreign_base;

/// Parse a Foreign type string like "Context<AuthContextValue>" into
/// ("Context", ["AuthContextValue"]). Returns None if no generics.
fn parse_foreign_generics(s: &str) -> Option<(String, Vec<String>)> {
    let open = s.find('<')?;
    let base = s[..open].to_string();
    let inner = s.get(open + 1..s.len() - 1)?; // strip < and >
    // Split by top-level commas (respecting nested <>)
    let mut args = Vec::new();
    let mut depth = 0;
    let mut start = 0;
    for (i, c) in inner.char_indices() {
        match c {
            '<' => depth += 1,
            '>' => depth -= 1,
            ',' if depth == 0 => {
                args.push(inner[start..i].trim().to_string());
                start = i + 1;
            }
            _ => {}
        }
    }
    args.push(inner[start..].trim().to_string());
    Some((base, args))
}

// ── Expression Checking ──────────────────────────────────────

impl Checker {
    pub(super) fn check_expr(&mut self, expr: &Expr) -> Type {
        self.check_expr_with_pipe_literal(expr, false)
    }

    fn check_expr_with_pipe_literal(&mut self, expr: &Expr, pipe_array_literal: bool) -> Type {
        let error_count = self.problems.error_count();
        let mut ty = self.check_expr_inner(expr, pipe_array_literal);
        if self.problems.error_count() == error_count
            && matches!(&ty, Type::Promise(_))
            && let Some(result) = self.native_promise_result(expr)
        {
            ty = result;
        }
        if let Type::Promise(inner) = &ty
            && matches!(inner.deep_resolved(), Type::Promise(_) | Type::TsUnion(_))
        {
            ty = Type::Promise(Arc::new(inner.awaited_type()));
        }
        if expr.has_optional_chain()
            && ty
                .option_inner()
                .is_some_and(|inner| matches!(inner.resolved(), Type::Unit))
        {
            ty = Type::Unit;
        }
        if expr.has_optional_chain()
            && matches!(
                expr.kind,
                ExprKind::Call { .. } | ExprKind::Member { .. } | ExprKind::Index { .. }
            )
            && !ty.is_option()
            && !matches!(ty, Type::Error | Type::Unit)
        {
            ty = Type::option_of(ty);
        }
        // Promise adoption happens before consumers see a value, regardless of
        // whether it is bound with ?, explicitly awaited, or used by a mapper.
        if let Type::Promise(inner) = &ty
            && self.problems.error_count() == error_count
        {
            self.check_async_option_payload(inner, expr.span);
        }
        if self.problems.error_count() == error_count
            && matches!(expr.kind, ExprKind::Call { .. } | ExprKind::Pipe { .. })
            && let Some(inner) = (match &ty {
                Type::Promise(t) => t.option_inner(),
                _ => ty.option_inner(),
            })
            && !inner.is_undetermined()
        {
            self.check_erased_payload(type_layout::TYPE_OPTION, inner, expr.span);
        }
        if matches!(
            expr.kind,
            ExprKind::Construct { .. } | ExprKind::Identifier(_) | ExprKind::Member { .. }
        ) {
            self.record_constructor(expr, &ty);
        }
        if let ExprKind::Identifier(name) = &expr.kind {
            self.record_reference(expr.id, name);
        }
        // If new errors were emitted while checking this expression and
        // the result type is indeterminate, mark it as invalid so
        // `attach_types` produces `ExprKind::Invalid` and codegen skips
        // the broken subtree.
        //
        // Count errors, not diagnostics. A warning says the compiler
        // carried on, so it must not delete the expression: a call to an
        // npm import whose type tsrs could not resolve (W004) is real
        // code that TypeScript itself checks (#1493).
        if self.problems.error_count() > error_count && ty.is_undetermined() {
            self.invalid_exprs.insert(expr.id);
        }
        let checked_type = Arc::new(ty.clone());
        if let Some(call) = self.expr_types.resolution_mut().calls.get_mut(&expr.id) {
            call.result = checked_type.clone();
        }
        self.expr_types.insert(expr.id, checked_type);
        self.check_sensitive_logging(expr);
        if let Some(offset) = self.query_offset
            && (expr.span.start..expr.span.end).contains(&offset)
        {
            self.capture_expression(expr.span, &ty);
        }
        ty
    }

    fn capture_expression(&mut self, span: Span, actual: &Type) {
        if self
            .expression_info
            .as_ref()
            .is_some_and(|inner| inner.span.end - inner.span.start < span.end - span.start)
        {
            return;
        }
        let mut functions = std::collections::BTreeMap::new();
        if !actual.is_undetermined() {
            for name in self.env.scopes.iter().flat_map(|scope| scope.keys()) {
                if let Some(ty @ Type::Function { params, .. }) = self.env.lookup(name)
                    && params.first() == Some(actual)
                {
                    functions.insert(name.clone(), ty.to_string());
                }
            }
        }
        self.expression_info = Some(Box::new(super::ExpressionInfo {
            span,
            actual: actual.clone(),
            expected: self
                .ctx
                .expected_type
                .clone()
                .filter(|ty| !ty.is_undetermined()),
            functions,
            forward_locals: (self.env.function_cutoff == usize::MAX)
                .then(|| self.env.local_names().cloned().collect()),
        }));
    }

    #[allow(clippy::too_many_lines)]
    fn check_expr_inner(&mut self, expr: &Expr, pipe_array_literal: bool) -> Type {
        match &expr.kind {
            ExprKind::Number(value) => {
                if self.ctx.expected_type.as_ref().is_some_and(|expected| {
                    matches!(expected, Type::NumberLiteral(_) | Type::TsUnion(_))
                }) {
                    Type::NumberLiteral(value.replace('_', ""))
                } else {
                    Type::Number
                }
            }
            ExprKind::String(value) => {
                if self.ctx.expected_type.as_ref().is_some_and(|expected| {
                    matches!(expected, Type::StringLiteral(_))
                        || matches!(expected, Type::TsUnion(parts) if parts.iter().any(|part| matches!(part, Type::StringLiteral(_))))
                }) {
                    Type::StringLiteral(value.clone())
                } else {
                    Type::String
                }
            }
            ExprKind::TemplateLiteral(parts) => {
                for part in parts {
                    if let TemplatePart::Expr(e) = part {
                        self.check_expr_with_expected(e, None);
                    }
                }
                Type::String
            }
            ExprKind::Bool(value) => {
                if self.ctx.expected_type.as_ref().is_some_and(|expected| {
                    matches!(expected, Type::BoolLiteral(_) | Type::TsUnion(_))
                }) {
                    Type::BoolLiteral(*value)
                } else {
                    Type::Bool
                }
            }
            ExprKind::Null => Type::Null,
            ExprKind::Identifier(name) => {
                let declared = self.check_identifier(name, expr.span);
                if !declared.is_result()
                    && let Some(foreign) = self.foreign_calls.get(&expr.id).cloned()
                {
                    let ty = if matches!(declared.resolved(), Type::Promise(_)) {
                        declared
                    } else {
                        interop::wrap_boundary_type_scoped(&foreign, &self.active_type_params)
                    };
                    self.expr_types
                        .resolution_mut()
                        .foreign_types
                        .insert(expr.id, foreign);
                    ty
                } else {
                    declared
                }
            }
            ExprKind::Placeholder => Type::Unknown,
            ExprKind::Binary { left, op, right } => self.check_binary(left, *op, right, expr.span),
            ExprKind::Unary { op, operand } => self.check_unary(*op, operand, expr.span),
            ExprKind::Pipe { left, right } => {
                let checked_callee = self.prepare_pipe_callee(right);
                let array_literal = matches!(Self::call_target(left).kind, ExprKind::Array(_));
                let expected = self.pipe_input_context(
                    right,
                    checked_callee.as_ref().map(|(_, ty)| ty),
                    array_literal,
                );
                let left_ty = self.check_expr_with_expected(left, expected);
                // Special case: `chain_call() |> await` — look up the awaited chain probe
                // which captures `Awaited<ReturnType<typeof chain>>`. This handles drizzle-style
                // thenable builders where the chain result isn't a Promise but resolves via await.
                if Self::is_await_ref(right)
                    && let Some(awaited_ty) = self.lookup_awaited_chain_probe(left)
                {
                    // A probe resolves the payload but must not bypass the await
                    // operation or leave a thenable inside a synchronous Ok.
                    self.record_dispatch(right.id, "Promise", "await", right.span, true, None);
                    return awaited_ty;
                }
                let literal = match &left.kind {
                    ExprKind::String(value) => Some(value.clone()),
                    _ => None,
                };
                let prev_literal = std::mem::replace(&mut self.ctx.pipe_input_literal, literal);
                let prev_callee = std::mem::replace(&mut self.ctx.checked_pipe_callee, checked_callee);
                let result = self.check_pipe_right(&left_ty, right, array_literal);
                self.ctx.pipe_input_literal = prev_literal;
                self.ctx.checked_pipe_callee = prev_callee;
                result
            }
            ExprKind::Unwrap(inner) => self.check_unwrap(inner, expr.span),
            ExprKind::Call {
                callee,
                type_args,
                args,
            } => {
                let piped = self.ctx.pipe_input_type.is_some();
                let ret = self.check_call(callee, type_args, args, expr, pipe_array_literal);
                // A partial captures a callable; its effect belongs to the later
                // invocation, not to creation of the closure.
                if !piped
                    && args.iter().any(is_hole)
                    && let Type::Function {
                        params,
                        return_type,
                        required_params,
                    } = ret
                {
                    self.record_call(expr, callee, args, &return_type, false);
                    return Type::Function {
                        params,
                        return_type,
                        required_params,
                    };
                }
                self.record_call(expr, callee, args, &ret, piped);
                ret
            }
            ExprKind::TaggedTemplate { tag, parts } => {
                self.check_tagged_template(tag, parts, expr.span)
            }
            ExprKind::Construct {
                type_name,
                spread,
                args,
                syntax,
            } => {
                if *syntax == ConstructSyntax::Paren
                    && spread.is_none()
                    && !matches!(self.env.lookup(type_name), Some(Type::Union { variants, .. })
                        if variants.iter().any(|(tag, _)| tag == type_name))
                    && (self.foreign_calls.contains_key(&expr.id)
                        || matches!(self.env.lookup(type_name), Some(Type::Function { .. })))
                {
                    let callee = Expr {
                        id: expr.id,
                        span: expr.span,
                        kind: ExprKind::Identifier(type_name.clone()),
                        ty: (),
                    };
                    // A qualified uppercase call has one ID for the owner and
                    // its member. Use the selected signature instead of looking
                    // for a variable whose literal name contains a dot.
                    if let Some((owner, member)) = type_name.split_once('.')
                        && let Some(interop::TsType::Object(fields)) = self.foreign_calls.get(&expr.id)
                        && let Some(field) = fields.iter().find(|field| field.name == member)
                    {
                        self.unused.used_names.insert(owner.to_owned());
                        let ty = interop::wrap_boundary_type_scoped(&field.ty, &self.active_type_params);
                        self.ctx.checked_pipe_callee = Some((expr.id, ty));
                    }
                    let result = self.check_call(&callee, &[], args, expr, pipe_array_literal);
                    self.record_call(expr, &callee, args, &result, false);
                    result
                } else {
                    self.check_construct(type_name, spread.as_deref(), args, expr.span, *syntax)
                }
            }
            ExprKind::Member { object, field } => self.check_member(
                expr.id,
                object,
                field,
                Span {
                    start: expr.span.end - field.len(),
                    ..expr.span
                },
            ),
            ExprKind::Index { object, index } => {
                if let Some(raw) = self.foreign_calls.get(&expr.id).cloned() {
                    self.check_selected_foreign_receiver(object);
                    self.check_expr_with_expected(index, None);
                    let ty = interop::wrap_boundary_type_scoped(&raw, &self.active_type_params);
                    self.expr_types.resolution_mut().foreign_types.insert(expr.id, raw);
                    ty
                } else {
                    self.check_index(object, index, expr.span)
                }
            }
            ExprKind::Arrow {
                params,
                body,
                async_fn,
            } => self.check_arrow(params, body, *async_fn),
            ExprKind::If {
                branches,
                otherwise,
            } => self.check_if(branches, otherwise),
            ExprKind::Match { subject, arms } => self.check_match(subject, arms, expr.span),
            ExprKind::Throw(value) => {
                self.check_expr_with_expected(value, None);
                if self.ctx.native_catch_depth == 0 && self.ctx.current_return_type.as_ref().is_some_and(Type::is_result) {
                    self.emit_warning_with_help(
                        "`throw` bypasses the function's Result error channel",
                        expr.span,
                        ErrorCode::ThrowBypassesResult,
                        "native exception, not Err",
                        "return Err(...) for a Result failure, or catch the native exception",
                    );
                }
                Type::Never
            }
            ExprKind::Try { body, catch, finally } => {
                self.ctx.native_catch_depth += usize::from(catch.is_some());
                let body_type = self.check_branch_value(body);
                self.ctx.native_catch_depth -= usize::from(catch.is_some());
                let mut result = Some(body_type);
                if let Some((binding, handler)) = catch {
                    let handler_type = self.in_scope(|this| {
                        if let Some(binding) = binding {
                            this.env.define_with_span(binding, Type::Unknown, handler.span);
                        }
                        this.check_branch_value(handler)
                    });
                    self.merge_branch_result(&mut result, handler_type, handler.span, ("try/catch branches", "branch"));
                }
                if let Some(cleanup) = finally {
                    let mut exits = Vec::new();
                    finally_exits(cleanup, false, false, &mut exits);
                    for span in exits {
                        self.emit_error(
                            "unsafe exit from `finally` can replace a pending exception or return",
                            span,
                            ErrorCode::UnsafeFinallyExit,
                            "move throwing or propagating operations outside finally",
                        );
                    }
                    self.check_expr_with_expected(cleanup, None);
                }
                result.unwrap_or(Type::Never)
            }
            ExprKind::Parse { type_arg, value } => {
                let t = self.resolve_type(type_arg);
                self.plan_parse(expr.id, &t, type_arg);
                if !matches!(value.kind, ExprKind::Placeholder) {
                    self.check_expr_with_expected(value, None);
                }
                Type::result_of(t, Type::Named(type_layout::TYPE_ERROR.to_string()))
            }
            ExprKind::Mock {
                type_arg,
                overrides,
            } => {
                let t = self.resolve_type(type_arg);
                for arg in overrides {
                    match arg {
                        Arg::Positional(e) => {
                            self.check_expr_with_expected(e, None);
                        }
                        Arg::Named { value, .. } => {
                            self.check_expr_with_expected(value, None);
                        }
                    }
                }
                t
            }
            // Ok/Err/Some/None are handled by check_construct as variant constructors
            ExprKind::Value(inner) => {
                let expected = match self.ctx.expected_type.as_ref() {
                    Some(Type::Settable(inner)) => Some((**inner).clone()),
                    _ => None,
                };
                let inner_ty = self.check_expr_with_expected(inner, expected);
                self.check_erased_payload(type_layout::TYPE_SETTABLE, &inner_ty, expr.span);
                Type::Settable(Arc::new(inner_ty))
            }
            ExprKind::Clear => self
                .resolve_shadowed_keyword(expr.id, "Clear", expr.span)
                .unwrap_or_else(|| Type::Settable(Arc::new(Type::Unknown))),
            ExprKind::Unchanged => self
                .resolve_shadowed_keyword(expr.id, "Unchanged", expr.span)
                .unwrap_or_else(|| Type::Settable(Arc::new(Type::Unknown))),
            ExprKind::Todo => {
                if let Some(ty) = self.resolve_shadowed_keyword(expr.id, "todo", expr.span) {
                    ty
                } else {
                    self.emit_warning_with_help(
                        "`todo` is a placeholder that will panic at runtime",
                        expr.span,
                        ErrorCode::TodoPlaceholder,
                        "not yet implemented",
                        "replace with actual implementation before shipping",
                    );
                    Type::Never
                }
            }
            ExprKind::Unreachable => self
                .resolve_shadowed_keyword(expr.id, "unreachable", expr.span)
                .unwrap_or(Type::Never),
            ExprKind::Unit => Type::Unit,
            ExprKind::Jsx(element) => {
                self.check_jsx(element);
                Type::Named(type_layout::TYPE_JSX_ELEMENT.to_string())
            }
            ExprKind::Collect(items) => self.check_collect(items),
            ExprKind::While { condition, body } => {
                self.ctx.loops.push((false, None, None));
                self.check_boolean_condition(condition, "while condition");
                self.in_scope(|this| {
                    this.narrow_null_condition(condition, true);
                    this.check_expr_with_expected(body, None);
                });
                self.ctx.loops.pop();
                Type::Unit
            }
            ExprKind::Loop { body } => {
                self.ctx.loops.push((true, None, self.ctx.expected_type.clone()));
                self.check_expr_with_expected(body, None);
                self.ctx.loops.pop().and_then(|(_, result, _)| result).unwrap_or(Type::Never)
            }
            ExprKind::Break(value) => {
                let expected = self.ctx.loops.last().and_then(|(_, _, expected)| expected.clone());
                let ty = value.as_ref().map(|value| {
                    let ty = self.check_expr_with_expected(value, expected);
                    let ty = self.refine_literal_result(value, ty);
                    self.normalize_value_evidence(value, ty)
                }).unwrap_or(Type::Unit);
                if let Some((accepts_value, mut result, expected)) = self.ctx.loops.pop() {
                    if value.is_some() && !accepts_value {
                        self.emit_error("only `loop` accepts a break value", expr.span, ErrorCode::TypeMismatch, "use a bare `break` in `while` or `for`");
                    }
                    self.merge_branch_result(&mut result, ty, expr.span, ("loop exits", "exit"));
                    self.ctx.loops.push((accepts_value, result, expected));
                } else {
                    let message = if self.ctx.inside_collect {
                        "`break` requires an enclosing loop within collect; loop control cannot cross a collect boundary"
                    } else { "`break` requires an enclosing loop" };
                    self.emit_error(message, expr.span, ErrorCode::TypeMismatch, "place `break` inside `while`, `loop` or `for`");
                }
                Type::Never
            }
            ExprKind::Continue => {
                if self.ctx.loops.is_empty() {
                    let message = if self.ctx.inside_collect {
                        "`continue` requires an enclosing loop within collect; loop control cannot cross a collect boundary"
                    } else { "`continue` requires an enclosing loop" };
                    self.emit_error(message, expr.span, ErrorCode::TypeMismatch, "place `continue` inside `while`, `loop` or `for`");
                }
                Type::Never
            }
            ExprKind::For { bindings, iterable, body, is_async } => {
                let source = self.check_expr_with_expected(iterable, None).resolved();
                let source = self.resolve_type_to_concrete(&source);
                if bindings.len() == 2 && bindings[0] == bindings[1] {
                    self.emit_error("iteration bindings must have distinct names", expr.span, ErrorCode::TypeMismatch, "choose a different name for the second binding");
                }
                let item = self.foreign_calls.get(&expr.id).map(interop::wrap_boundary_type)
                    .or_else(|| source.iterable_element(*is_async)).unwrap_or_else(|| {
                    self.emit_error("value is not an iterable", iterable.span, ErrorCode::TypeMismatch, "use an iterable collection or iterator");
                    Type::Error
                });
                self.ctx.loops.push((false, None, None));
                self.in_scope(|this| {
                    let types = if bindings.len() == 1 {
                        vec![item]
                    } else if let Type::Tuple(items) = item {
                        if items.len() != bindings.len() {
                            this.emit_error("iteration binding does not match the entry tuple", expr.span, ErrorCode::TypeMismatch, "bind the complete entry or a key/value pair");
                        }
                        items
                    } else {
                        this.emit_error("paired iteration requires tuple entries", expr.span, ErrorCode::TypeMismatch, "use one binding for this iterable");
                        vec![Type::Error; bindings.len()]
                    };
                    for (name, ty) in bindings.iter().zip(types) {
                        this.env.define_with_span(name, ty, expr.span);
                    }
                    this.check_expr_with_expected(body, None);
                });
                self.ctx.loops.pop();
                Type::Unit
            }
            ExprKind::Block(items) => self.in_scope(|this| {
                let mut last_type = Type::Unit;
                let mut diverges = false;
                for (i, item) in items.iter().enumerate() {
                    let unreachable_loops = diverges.then(|| this.ctx.loops.clone());
                    let is_last = i == items.len() - 1;
                    if is_last {
                        if let ItemKind::Expr(expr) = &item.kind {
                            last_type = this.check_expr(expr);
                        } else {
                            this.check_item(item);
                        }
                    } else {
                        this.check_item(item);
                    }
                    if let Some(loops) = unreachable_loops {
                        this.ctx.loops = loops;
                    }
                    let value = match &item.kind {
                        ItemKind::Expr(value) | ItemKind::Assign { value, .. } => Some(value),
                        ItemKind::Const(decl) => Some(&decl.value),
                        _ => None,
                    };
                    diverges |= value.is_some_and(|value| this.expr_types.get(&value.id).is_some_and(|ty| matches!(ty.as_ref(), Type::Never)));
                }
                if diverges { Type::Never } else { last_type }
            }),
            ExprKind::Grouped(inner) | ExprKind::Spread(inner) => self.check_expr(inner),
            ExprKind::Array(elements) if !matches!(&self.ctx.expected_type, Some(Type::Tuple(types)) if types.len() == elements.len()) => {
                self.check_array(elements)
            }
            // A literal at a fixed tuple boundary has checked positions and
            // length. Ordinary arrays (including bindings) remain arrays.
            ExprKind::Array(elements) | ExprKind::Tuple(elements) => {
                let expected = self.ctx.expected_type.clone();
                let types = elements
                    .iter()
                    .enumerate()
                    .map(|(index, element)| {
                        let expected = match &expected {
                            Some(Type::Tuple(types)) => types.get(index).cloned(),
                            _ => None,
                        };
                        self.check_expr_with_expected(element, expected)
                    })
                    .collect();
                Type::Tuple(types)
            }
            ExprKind::Object(fields) => {
                let expected = self.ctx.expected_type.clone();
                let input_fields = expected.as_ref().and_then(|ty| self.input_fields(ty));
                let structural_context = expected.as_ref().and_then(|ty| self.unfold_structural_alias(ty));
                let structural_fields = match structural_context.as_ref().or(expected.as_ref()) {
                    Some(Type::Record(fields)) if !fields.is_empty() => Some(fields),
                    _ => None,
                };
                let mut alternatives = vec![Vec::new()];
                let mut explicit = std::collections::HashSet::new();
                for (key, value) in fields {
                    if !matches!(value.kind, ExprKind::Spread(_))
                        && input_fields.as_ref().is_some_and(|fields| {
                            !fields.iter().any(|(name, _, _)| name == key)
                        }) || !matches!(value.kind, ExprKind::Spread(_))
                            && structural_fields.is_some_and(|fields| {
                                !fields.iter().any(|(name, _)| name == key)
                            })
                    {
                        self.emit_error(
                            format!("unknown field `{key}` in fresh record"),
                            value.span,
                            ErrorCode::UnknownField,
                            "this property is not declared by the expected record",
                        );
                    }
                    if let ExprKind::Spread(inner) = &value.kind {
                        let ty = self.check_expr(inner);
                        self.expr_types.insert(value.id, Arc::new(ty.clone()));
                        let ty = self.resolve_record_spread(ty);
                        let spreads = match ty {
                            Type::TsUnion(members) => members,
                            ty => vec![ty],
                        };
                        if alternatives.len().saturating_mul(spreads.len()) > 256 {
                            self.emit_error(
                                "record spread has too many union alternatives",
                                value.span, ErrorCode::InvalidSpreadType,
                                "narrow the sources before composing their alternatives",
                            );
                            return Type::Error;
                        }
                        let mut composed = Vec::new();
                        for spread in spreads {
                            if let Type::Record(spread_fields) = spread {
                                for fields in &alternatives {
                                    let mut fields: Vec<(String, Type)> = fields.clone();
                                    for (name, ty) in &spread_fields {
                                        if explicit.contains(name) {
                                            self.emit_error(
                                                format!("initializer for `{name}` is overwritten by a later spread"),
                                                value.span, ErrorCode::DuplicateDefinition,
                                                "move the explicit initializer after this spread",
                                            );
                                        }
                                        fields.retain(|(field, _)| field != name);
                                        fields.push((name.clone(), ty.clone()));
                                    }
                                    composed.push(fields);
                                }
                            } else if !matches!(spread, Type::Error) {
                                self.emit_error("every spread alternative must be a concrete record", value.span,
                                    ErrorCode::InvalidSpreadType, "unwrap or narrow the value first");
                            }
                        }
                        if !composed.is_empty() {
                            alternatives = composed;
                        }
                        continue;
                    }
                    if !explicit.insert(key.clone()) {
                        self.emit_error(format!("duplicate explicit field `{key}`"), value.span,
                            ErrorCode::DuplicateDefinition, "each explicit field may be initialized only once");
                    }
                    let expected = match &expected {
                        Some(Type::Record(fields)) => fields.iter()
                            .find(|(name, _)| name == key).map(|(_, ty)| ty.clone()),
                        Some(Type::RecordMap { value, .. }) => Some((**value).clone()),
                        Some(ty) => self.unfold_structural_alias(ty)
                            .or_else(|| self.input_concrete(ty))
                            .and_then(|ty| match ty {
                                Type::Record(fields) => fields.into_iter()
                                    .find(|(name, _)| name == key).map(|(_, ty)| ty),
                                _ => None,
                            }),
                        None => None,
                    };
                    let expected = expected.map(|ty| ty.mutation_payload().cloned().unwrap_or(ty));
                    let ty = self.check_expr_with_expected(value, expected);
                    for fields in &mut alternatives {
                        fields.retain(|(field, _)| field != key);
                        fields.push((key.clone(), ty.clone()));
                    }
                }
                Self::union_members(alternatives.into_iter().map(Type::Record).collect())
            }
            ExprKind::DotShorthand { predicate, .. } => {
                if let Some((_, rhs)) = predicate {
                    self.check_shorthand_rhs(rhs);
                }
                Type::Unknown
            }
            // Invalid nodes only appear in the typed tree (post-attach).
            // The checker operates on the untyped tree and should never see one.
            ExprKind::Invalid => unreachable!("ExprKind::Invalid in untyped tree"),
        }
    }

    // ── Extracted Expression Checkers ────────────────────────────────

    /// When `name` resolves to a local binding, return its type and flag
    /// the expression for rewrite by `attach_types`.
    fn resolve_shadowed_keyword(
        &mut self,
        expr_id: ExprId,
        name: &'static str,
        span: Span,
    ) -> Option<Type> {
        let ty = self.env.lookup(name).cloned()?;
        if let Some(def_span) = self.env.lookup_def_span(name) {
            self.references.register_binding(name, def_span);
            self.references.record(def_span, span);
        }
        self.unused.used_names.insert(name.to_string());
        self.shadowed_keyword_exprs.insert(expr_id, name);
        Some(ty)
    }

    fn check_variant_ambiguity(&mut self, name: &str, span: Span) {
        // Check for ambiguous bare variant usage
        // A declared value wins over an implicitly imported constructor,
        // including a parameter whose name happens to match a variant.
        if self.env.lookup_def_span(name).is_some() {
            return;
        }
        let unions = self.ambiguous_variants.get(name).cloned().map(|unions| {
            unions
                .into_iter()
                .filter(|owner| {
                    !matches!(owner.as_str(), "Option" | "Result")
                        || self
                            .expr_types
                            .resolution_mut()
                            .variant(owner, name)
                            .is_some()
                })
                .collect::<Vec<_>>()
        });
        if let Some(unions) = unions.filter(|unions| unions.len() > 1) {
            let union_list = unions.join("` and `");
            self.problems.push(
                Diagnostic::error(
                    format!("variant `{name}` is ambiguous — defined in both `{union_list}`"),
                    span,
                )
                .with_help(format!(
                    "use a qualified name: {}",
                    unions
                        .iter()
                        .map(|u| format!("`{u}.{name}`"))
                        .collect::<Vec<_>>()
                        .join(" or ")
                ))
                .with_error_code(ErrorCode::AmbiguousVariant),
            );
        }
    }

    fn check_identifier(&mut self, name: &str, span: Span) -> Type {
        self.unused.used_names.insert(name.to_string());
        self.check_variant_ambiguity(name, span);
        // Type declarations (records, unions, aliases, string literal unions) are
        // never runtime values. Union variants are in the value scope but not
        // type_defs, so they are correctly allowed through.
        if self.env.lookup_def_span(name).is_none()
            && self
                .env
                .lookup_type(name)
                .is_some_and(|info| !info.attrs.brand)
        {
            self.emit_error(
                format!("`{name}` is a type, not a value"),
                span,
                ErrorCode::TypeUsedAsValue,
                "type name used as value",
            );
            return Type::Error;
        }
        if self.env.lookup_def_span(name).is_none()
            && self
                .env
                .lookup_type(name)
                .is_some_and(|info| info.attrs.brand && info.opaque)
            && !self.local_type_names.contains(name)
        {
            self.emit_error(
                "opaque brand constructors are private",
                span,
                ErrorCode::OpaqueConstruction,
                "use an exported factory",
            );
            return Type::Error;
        }
        if self.env.lookup_def_span(name).is_none()
            && !matches!(self.env.lookup(name), Some(Type::Union { .. }))
            && let Some(constructor) = self.ambient_constructors.get(name)
        {
            return constructor.clone();
        }
        if let Some(ty) = self.env.lookup(name).cloned() {
            // Record (definition_span, reference_span) when the name has a
            // known declaration site so LSP find-references picks it up.
            if let Some(def_span) = self.env.lookup_def_span(name) {
                self.references.register_binding(name, def_span);
                self.references.record(def_span, span);
            }
            // Non-unit variant as bare identifier → constructor function
            if let Type::Union { ref variants, .. } = ty
                && let Some((_, field_types)) = variants.iter().find(|(v, _)| v == name)
                && !field_types.is_empty()
            {
                let required_params = field_types.len();
                return Type::Function {
                    params: field_types.clone(),
                    return_type: Arc::new(ty),
                    required_params,
                };
            }
            if let Type::Union {
                name: owner,
                variants,
            } = &ty
                && variants
                    .iter()
                    .any(|(variant, fields)| variant == name && fields.is_empty())
                && let Some(params) = self
                    .env
                    .lookup_type(owner)
                    .map(|info| info.type_params.clone())
                && !params.is_empty()
            {
                return self.check_generic_variant(name, &ty, &params, &[], span);
            }
            self.public_overload_type(name).unwrap_or(ty)
        } else if self.stdlib.is_module(name) {
            // Stdlib module names (Array, String, etc.) are valid identifiers
            Type::Unknown
        } else {
            let correction = crate::suggestions::spelling(
                name,
                self.env
                    .scopes
                    .iter()
                    .rev()
                    .flat_map(|scope| scope.keys().map(String::as_str)),
            );
            let help = match correction {
                crate::suggestions::Spelling::Absent => format!(
                    "check the spelling or add `import {{ {name} }} from \"./module.tg\"` using the actual exporting module's relative path; the value must be exported by that module"
                ),
                crate::suggestions::Spelling::Unique(name) => format!("did you mean `{name}`?"),
                crate::suggestions::Spelling::Ambiguous => "multiple similarly spelled bindings are in scope; choose the intended value or import explicitly".into(),
            };
            self.emit_error_with_help(
                format!("`{name}` is not defined"),
                span,
                ErrorCode::UndefinedName,
                "not found in scope",
                help,
            );
            Type::Error
        }
    }

    fn check_unary(&mut self, op: UnaryOp, operand: &Expr, span: Span) -> Type {
        if op == UnaryOp::New {
            let ty = self.check_expr_with_expected(operand, None);
            let constructible = match &operand.kind {
                ExprKind::Call { callee, .. } => self.foreign_constructs.contains(&callee.id),
                _ => false,
            };
            if !constructible && !self.foreign_query_failed {
                self.emit_error(
                    "`new` requires a JavaScript construct signature",
                    span,
                    ErrorCode::NotCallable,
                    "this value is not constructible",
                );
            }
            return ty;
        }
        if op == UnaryOp::Readonly {
            return self.check_readonly_literal(operand);
        }
        let ty = self.check_expr_with_expected(operand, None);
        if op == UnaryOp::Optional {
            return self.optional_subject(&ty);
        }
        match op {
            UnaryOp::Neg => {
                if ty.is_unbound() {
                    let _ = super::unify::unify(&ty, &Type::Number);
                }
                if !ty.is_numeric() && !ty.is_undetermined() {
                    self.emit_error(
                        format!("cannot negate type `{ty}`, expected `number`"),
                        span,
                        ErrorCode::TypeMismatch,
                        "expected `number`",
                    );
                }
                Type::Number
            }
            UnaryOp::Not => {
                let concrete = self.resolve_type_to_concrete(&ty);
                self.check_boolean_operand(&ty, &concrete, span, "!");
                Type::Bool
            }
            UnaryOp::Readonly => unreachable!("readonly literals are checked above"),
            UnaryOp::New => unreachable!("construction is checked above"),
            UnaryOp::Optional => unreachable!("optional receivers are checked above"),
        }
    }

    fn optional_subject(&mut self, ty: &Type) -> Type {
        let concrete = self.resolve_type_to_concrete(ty);
        let concrete = concrete.option_inner().cloned().unwrap_or(concrete);
        match concrete {
            Type::TsUnion(parts) => Self::union_members(
                parts
                    .into_iter()
                    .filter(|part| !matches!(part, Type::Null | Type::Undefined))
                    .collect(),
            ),
            Type::Null | Type::Undefined => Type::Never,
            other => other,
        }
    }

    /// Handler inference must retain bottom: a handler that only throws does
    /// not add an unresolved generic success alternative to the promise.
    fn native_promise_result(&mut self, expr: &Expr) -> Option<Type> {
        let ExprKind::Call { callee, args, .. } = &expr.kind else {
            return None;
        };
        let foreign_selected = self.foreign_calls.contains_key(&callee.id);
        let ExprKind::Member { object, field } = &Self::call_target(callee).kind else {
            return None;
        };
        if !matches!(field.as_str(), "then" | "catch" | "finally") {
            return None;
        }
        let receiver = self.expr_types.get(&object.id)?.clone();
        let Type::Promise(inner) = self.optional_subject(&receiver) else {
            return None;
        };
        let callback_result = |index| {
            let arg = args.get(index)?;
            let value = match arg {
                Arg::Positional(value) | Arg::Named { value, .. } => value,
            };
            let Type::Function { return_type, .. } =
                self.expr_types.get(&value.id)?.deep_resolved()
            else {
                return None;
            };
            Some(return_type.awaited_type())
        };
        if foreign_selected
            && !(field == "catch" && matches!(callback_result(0), Some(Type::Never)))
        {
            return None;
        }
        let payload = match field.as_str() {
            "then" => Self::union_members(vec![
                callback_result(0).unwrap_or_else(|| (*inner).clone()),
                callback_result(1).unwrap_or(Type::Never),
            ]),
            "catch" => Self::union_members(vec![
                (*inner).clone(),
                callback_result(0).unwrap_or(Type::Never),
            ]),
            "finally" => (*inner).clone(),
            _ => unreachable!(),
        };
        Some(Type::Promise(Arc::new(payload)))
    }

    fn specialize_native_invocation(
        &mut self,
        callee: &Expr,
        args: &[Arg],
        signature: Type,
    ) -> Type {
        if self.foreign_calls.contains_key(&callee.id) {
            return signature;
        }
        let target = Self::call_target(callee);
        let ExprKind::Member { object, field } = &target.kind else {
            return signature;
        };
        let Some(receiver) = self.expr_types.get(&object.id).cloned() else {
            return signature;
        };
        let receiver = self.optional_subject(&receiver);
        if field == "map" && matches!(receiver.without_readonly(), Type::Array(_) | Type::Tuple(_))
        {
            let mut signature = if let Some(expected) = &self.ctx.expected_type
                && let Type::Array(element) = expected.without_readonly()
            {
                super::type_var::map_children(&signature, &mut |ty| {
                    (ty.var_id() == Some(u64::MAX - 5)).then(|| element.as_ref().clone())
                })
            } else {
                signature
            };
            let count = args.first().and_then(|argument| {
                let argument = crate::lowering::value(argument);
                match &argument.kind {
                    ExprKind::Arrow { params, .. } => Some(params.len()),
                    ExprKind::Identifier(name) => match self.env.lookup(name) {
                        Some(Type::Function { params, .. }) => Some(params.len()),
                        _ => None,
                    },
                    _ => None,
                }
            });
            if let Some(count) = count.filter(|count| *count <= 3)
                && let Type::Function { params, .. } = &mut signature
                && let Some(Type::Function {
                    params,
                    required_params,
                    ..
                }) = params.first_mut()
            {
                params.truncate(count);
                *required_params = count;
            }
            return signature;
        }
        if field == "bind"
            && let Type::Function {
                params,
                return_type,
                required_params,
            } = &receiver
            && let Type::Function {
                params: inputs,
                required_params: required,
                ..
            } = signature
        {
            let bound = args.len().saturating_sub(1).min(params.len());
            return Type::Function {
                params: inputs,
                required_params: required,
                return_type: Arc::new(Type::Function {
                    params: params[bound..].to_vec(),
                    return_type: return_type.clone(),
                    required_params: required_params.saturating_sub(bound),
                }),
            };
        }
        let Type::Promise(inner) = receiver else {
            return signature;
        };
        let callback = |inputs: Vec<Type>, output: Type| Type::Function {
            required_params: inputs.len(),
            params: inputs,
            return_type: Arc::new(output),
        };
        let absent = |index: usize| {
            args.get(index).is_none_or(|arg| {
                let value = match arg {
                    Arg::Positional(value) | Arg::Named { value, .. } => value,
                };
                matches!(&value.kind, ExprKind::Identifier(name) if name == "None")
            })
        };
        let first = Type::generic(u64::MAX - 1);
        let second = Type::generic(u64::MAX - 2);
        let adopted = |value: &Type| {
            Type::TsUnion(vec![value.clone(), Type::Promise(Arc::new(value.clone()))])
        };
        let first_handler = callback(vec![(*inner).clone()], adopted(&first));
        let rejection_handler = callback(vec![Type::Unknown], adopted(&second));
        let optional = |index, handler| {
            if absent(index) {
                Type::option_of(handler)
            } else {
                handler
            }
        };
        let (params, output) = match field.as_str() {
            "then" => {
                let success = if absent(0) { (*inner).clone() } else { first };
                let output = if absent(1) {
                    success
                } else {
                    Self::union_members(vec![success, second])
                };
                (
                    vec![optional(0, first_handler), optional(1, rejection_handler)],
                    output,
                )
            }
            "catch" => {
                let output = if absent(0) {
                    (*inner).clone()
                } else {
                    Self::union_members(vec![(*inner).clone(), second])
                };
                (vec![optional(0, rejection_handler)], output)
            }
            "finally" => (
                vec![optional(0, callback(vec![], Type::Unknown))],
                (*inner).clone(),
            ),
            _ => return signature,
        };
        Type::Function {
            params,
            required_params: 0,
            return_type: Arc::new(Type::Promise(Arc::new(output))),
        }
    }

    /// Validate the inferred common error using the normal strict input rules.
    /// Filling holes before comparison preserves unknown recovery and literal
    /// widening, without bypassing rigid generics or invariant containers.
    fn collect_error_types_compatible(&self, a: &Type, b: &Type, merged: &Type) -> bool {
        self.types_unifiable(a, b)
            && self.record_types_compatible(merged, &Self::merge_types(a, merged))
            && self.record_types_compatible(merged, &Self::merge_types(b, merged))
    }

    /// Only unannotated callables need deferred validation. The tail still
    /// chooses the container; propagation never wraps a plain value.
    pub(super) fn finish_propagation(
        &mut self,
        expr: &Expr,
        body: Type,
        asynchronous: bool,
    ) -> Type {
        let Some(mut pending) = self.ctx.propagation.take() else {
            return body;
        };
        // Publish the uninhabited slot even for a helper that never uses ?.
        // Its caller can then join a returned Ok with its own early errors.
        let body = if body.is_result() {
            self.normalize_value_evidence(expr, body)
        } else {
            body
        };
        let Some(span) = pending.first else {
            return body;
        };
        let tail = if asynchronous {
            body.awaited_type()
        } else {
            body.resolved()
        };
        if matches!(tail, Type::Error) {
            return body;
        }
        if pending.errors.is_empty() && tail.is_option() {
            return body;
        }
        if !pending.option
            && let (Some(ok), Some(error)) = (tail.result_ok(), tail.result_err())
        {
            pending.errors.push(error.clone());
            return Type::result_of(ok.clone(), Self::union_members(pending.errors));
        }
        self.emit_error_with_help(
            format!("`?` cannot propagate into inferred return type `{tail}`"),
            span,
            ErrorCode::InvalidTryOperator,
            "incompatible early return",
            "return a matching Result or Option explicitly; use Option.toResult to choose an error for None",
        );
        body
    }

    fn check_propagation(&mut self, ty: &Type, span: Span) {
        if let Some(pending) = &mut self.ctx.propagation {
            if let Some(error) = ty.result_err() {
                pending.first.get_or_insert(span);
                pending.errors.push(error.clone());
            } else if ty.is_option() {
                pending.first.get_or_insert(span);
                pending.option = true;
            }
            return;
        }
        let Some(ret) = self.ctx.current_return_type.clone() else {
            self.emit_error(
                "`?` operator can only be used inside a function",
                span,
                ErrorCode::InvalidTryOperator,
                "not inside a function",
            );
            return;
        };
        if !ret.is_result() && !ret.is_option() {
            self.emit_error_with_help(
                "`?` operator requires function to return `Result` or `Option`",
                span,
                ErrorCode::InvalidTryOperator,
                "enclosing function does not return `Result` or `Option`",
                "change the function's return type to `Result` or `Option`",
            );
        } else {
            let compatible = if ty.is_result() && ret.is_result() {
                match (ret.result_err(), ty.result_err()) {
                    (Some(expected), Some(found)) => self.types_compatible(expected, found),
                    _ => false,
                }
            } else {
                ty.is_option() && ret.is_option()
            };
            if (ty.is_result() || ty.is_option()) && !compatible {
                self.emit_error_with_help(
                    format!("`?` cannot propagate `{ty}` from a function returning `{ret}`"),
                    span,
                    ErrorCode::InvalidTryOperator,
                    "incompatible early return",
                    "match the value explicitly: handle Some(value)/None or Ok(value)/Err(error); choose how absence or errors become the declared return type",
                );
            }
        }
    }

    fn check_unwrap(&mut self, inner: &Expr, span: Span) -> Type {
        let mut ty = self.check_expr_with_expected(inner, None);
        if self.ctx.propagation.is_some() && !self.ctx.inside_collect && ty.is_result() {
            ty = self.normalize_value_evidence(inner, ty);
        }
        if !self.ctx.inside_collect {
            self.check_propagation(&ty, span);
        }
        if ty.is_result() {
            let ok = ty.result_ok().cloned().unwrap_or(Type::Unknown);
            let err = ty.result_err().cloned().unwrap_or(Type::Unknown);
            if self.ctx.inside_collect {
                if let Some(previous) = self.ctx.collect_err_type.clone() {
                    let unified = super::unify::unify(&previous, &err);
                    let previous = previous.deep_resolved();
                    let err = err.deep_resolved();
                    let merged = Self::merge_types(&previous, &err);
                    if matches!(unified, Err(super::unify::UnifyError::InfiniteType))
                        || !self.collect_error_types_compatible(&previous, &err, &merged)
                    {
                        self.emit_error(
                            format!(
                                "collect has incompatible error types: `{previous}` and `{err}`"
                            ),
                            span,
                            ErrorCode::TypeMismatch,
                            format!("expected error type `{previous}`"),
                        );
                    } else {
                        self.ctx.collect_err_type = Some(merged);
                    }
                } else {
                    self.ctx.collect_err_type = Some(err);
                }
            }
            return ok;
        }
        match ty {
            _ if ty.is_option() => {
                if self.ctx.inside_collect {
                    self.emit_error_with_help(
                        "`collect` requires a `Result` for `?`",
                        span,
                        ErrorCode::InvalidTryOperator,
                        "an absent option has no error to collect",
                        "match the option and convert None to an explicit Err before collecting",
                    );
                }
                ty.unwrap_option()
            }
            Type::Promise(_) => {
                self.emit_error_with_help(
                    format!("`?` cannot propagate a promise of type `{ty}`"),
                    span,
                    ErrorCode::InvalidTryOperator,
                    "await the promise before propagating its result",
                    "use .await? or |> await? on a promised Result or Option",
                );
                Type::Error
            }
            _ => {
                self.emit_error(
                    format!("`?` can only be used on `Result` or `Option`, found `{ty}`"),
                    span,
                    ErrorCode::InvalidTryOperator,
                    "not a `Result` or `Option`",
                );
                Type::Error
            }
        }
    }

    fn has_owner_method(&self, owner: &str, field: &str) -> bool {
        self.struct_methods
            .get(field)
            .is_some_and(|methods| methods.contains_key(owner))
    }

    fn check_member(&mut self, id: ExprId, object: &Expr, field: &str, span: Span) -> Type {
        // The native query belongs to this member occurrence, including its
        // control-flow-narrowed receiver. Reprojecting the receiver can erase
        // a discriminated payload relationship even for primitive fields.
        if let Some(raw) = self.foreign_calls.get(&id).cloned() {
            self.check_selected_foreign_receiver(object);
            let ty = interop::wrap_boundary_type_scoped(&raw, &self.active_type_params);
            self.expr_types
                .resolution_mut()
                .foreign_types
                .insert(id, raw);
            return ty;
        }
        // Trait names don't live in the value namespace — `TraitName.method(...)`
        // calls a trait like a module and must be rejected.
        if let ExprKind::Identifier(name) = &object.kind
            && self.is_trait(name)
        {
            self.emit_error_with_help(
                format!(
                    "cannot access `{field}` on trait `{name}` — traits are not values"
                ),
                object.span,
                ErrorCode::TraitUsedAsType,
                "trait used in expression position",
                format!(
                    "implement `{name}` for a type via `impl {name} for MyType {{ ... }}`, then call the method on an instance"
                ),
            );
            return Type::Error;
        }
        // An owner-qualified reference is an unbound function: retain `self`
        // in its signature, and let each later invocation instantiate generics.
        if let ExprKind::Identifier(owner) = &object.kind
            && !self.env.has_local_binding(owner)
            && let Some(method) = self
                .struct_methods
                .get(field)
                .and_then(|methods| methods.get(owner))
                .cloned()
        {
            self.unused.used_names.insert(owner.clone());
            self.expr_types
                .insert(object.id, Arc::new(Type::Named(owner.clone())));
            self.record_dispatch(id, owner, field, span, false, None);
            return self
                .method_overload_type(method.overload_body)
                .unwrap_or_else(|| method.signature.clone());
        }

        let obj_ty = self.check_expr_with_expected(object, None);
        let obj_ty = if object.has_optional_chain() {
            self.optional_subject(&obj_ty)
        } else {
            obj_ty
        };
        if field == "props"
            && matches!(&object.kind, ExprKind::Identifier(name) if matches!(name.as_str(), "Promise" | "Std.Promise") && !self.env.has_local_binding(name))
        {
            self.emit_error(
                "`Promise.props` requires a direct call with a statically named record",
                span,
                ErrorCode::TypeMismatch,
                "write a callback that calls Promise.props on its concrete record",
            );
            return Type::Error;
        }
        // Intrinsics without a corresponding JavaScript member need a
        // callable adapter when passed without invoking them.
        if let ExprKind::Identifier(module) = &object.kind
            && (matches!(module.as_str(), "Model" | "Contract" | "Property")
                || (module == "Error" && field == "fromUnknown")
                || (matches!(module.as_str(), "Promise" | "Std.Promise")
                    && matches!(field, "detach" | "ignore")))
            && !self.local_names.contains(module)
            && !self.env.has_local_binding(module)
            && let Some(f) = self.stdlib.lookup(module, field)
        {
            let ty = Type::Function {
                required_params: f.params.len(),
                params: f.params.clone(),
                return_type: Arc::new(f.return_type.clone()),
            };
            self.record_dispatch(id, module, field, span, true, None);
            return ty;
        }
        self.checked_member(object, field, span, &obj_ty)
    }

    /// Native checking owns the complete member path, including nullable
    /// receivers and explicit `this` constraints. Retain evaluation and
    /// references without checking it through a lossy projected object.
    fn check_selected_foreign_receiver(&mut self, expr: &Expr) {
        if let ExprKind::Member { object, .. } = &expr.kind {
            self.check_selected_foreign_receiver(object);
            let ty = self
                .foreign_calls
                .get(&expr.id)
                .map(|raw| interop::wrap_boundary_type_scoped(raw, &self.active_type_params))
                .unwrap_or(Type::Unknown);
            self.expr_types.insert(expr.id, Arc::new(ty));
        } else {
            self.check_expr_with_expected(expr, None);
        }
    }

    fn checked_member(&mut self, object: &Expr, field: &str, span: Span, obj_ty: &Type) -> Type {
        // A selected foreign member belongs to this receiver occurrence only.
        if matches!(
            object.kind,
            ExprKind::Call { .. } | ExprKind::Member { .. } | ExprKind::Identifier(_)
        ) && !obj_ty.is_result()
            && !matches!(obj_ty.resolved(), Type::Promise(_))
            && let Some(raw) = self.foreign_calls.get(&object.id).cloned()
        {
            let receiver = interop::wrap_boundary_type_scoped(&raw, &self.active_type_params);
            self.expr_types
                .resolution_mut()
                .foreign_types
                .insert(object.id, raw);
            return self.resolve_member_type(&receiver, field, span);
        }

        // Check for npm member access via tsrs probes (e.g. z.object, z.string)
        if let ExprKind::Identifier(name) = &object.kind {
            let member_key = format!("__member_{name}_{field}");
            if let Some(ty) = self.lookup_dts_probe(&member_key) {
                return ty;
            }
        }

        // Check for chain probe (chained member access on call results of imports,
        // e.g. db.insert(snippets).values → __chain_db$insert$values)
        if let Some(chain_key) = extract_chain_key(object, field) {
            // Try variable-name key first (direct imports)
            let probe_name = format!("__chain_{chain_key}");
            if let Some(ty) = self.lookup_dts_probe(&probe_name) {
                return ty;
            }
            // Try type-name key (parameters typed as npm types, e.g. db: Database)
            if let Some(type_key) = self.chain_key_by_root_type(object, field) {
                let probe_name = format!("__chain_{type_key}");
                if let Some(ty) = self.lookup_dts_probe(&probe_name) {
                    return ty;
                }
            }
        }

        // Allow stdlib module access (e.g. JSON.parse) before unknown check
        if matches!(obj_ty, Type::Unknown)
            && let ExprKind::Identifier(name) = &object.kind
            && self.stdlib.is_module(name)
            && !self.local_names.contains(name)
            && !self.env.has_local_binding(name)
            && let Some(stdlib_fn) = self.stdlib.lookup(name, field)
        {
            return stdlib_fn.return_type.clone();
        }

        self.resolve_member_type(obj_ty, field, span)
    }

    fn check_index(&mut self, object: &Expr, index: &Expr, span: Span) -> Type {
        let obj_ty = self.check_expr_with_expected(object, None);
        let obj_ty = if object.has_optional_chain() {
            self.optional_subject(&obj_ty)
        } else {
            obj_ty
        };
        let idx_ty = self.check_expr_with_expected(index, None);

        // Resolve Named types to their concrete definition
        let concrete = self.resolve_type_to_concrete(&obj_ty);

        match concrete.without_readonly() {
            Type::Array(inner) => {
                // Index must be a number
                if !matches!(
                    idx_ty,
                    Type::Number | Type::NumberLiteral(_) | Type::Unknown | Type::Error
                ) {
                    self.emit_error(
                        format!("array index must be `number`, found `{idx_ty}`"),
                        index.span,
                        ErrorCode::InvalidArrayIndex,
                        "expected `number`",
                    );
                }
                self.check_erased_payload(type_layout::TYPE_OPTION, inner, span);
                Type::option_of((**inner).clone())
            }
            Type::Tuple(elements) => {
                // Tuple indexing requires a numeric literal
                if let ExprKind::Number(n) = &index.kind {
                    if let Ok(idx) = n.parse::<usize>() {
                        if idx < elements.len() {
                            elements[idx].clone()
                        } else {
                            self.problems.push(
                                Diagnostic::error(
                                    format!(
                                        "tuple index `{}` out of bounds — tuple has {} element(s)",
                                        n,
                                        elements.len()
                                    ),
                                    index.span,
                                )
                                .with_error_code(ErrorCode::InvalidTupleIndex),
                            );
                            Type::Error
                        }
                    } else {
                        self.problems.push(
                            Diagnostic::error(
                                format!("tuple index must be a non-negative integer, found `{n}`"),
                                index.span,
                            )
                            .with_error_code(ErrorCode::InvalidTupleIndex),
                        );
                        Type::Error
                    }
                } else if matches!(
                    idx_ty,
                    Type::Number | Type::NumberLiteral(_) | Type::Unknown | Type::Error
                ) {
                    let element = super::overload::overload_union(elements.clone());
                    self.check_erased_payload(type_layout::TYPE_OPTION, &element, span);
                    Type::option_of(element)
                } else {
                    self.emit_error(
                        "tuple index must be a number",
                        index.span,
                        ErrorCode::InvalidTupleIndex,
                        "use a numeric index",
                    );
                    Type::Error
                }
            }
            Type::Var(_) => {
                self.emit_error_with_help(
                    "cannot infer a parameter type from bracket access",
                    span,
                    ErrorCode::InvalidBracketAccess,
                    "the receiver has no inferred array or tuple type",
                    "add an explicit parameter type annotation",
                );
                Type::Error
            }
            Type::Unknown | Type::Error | Type::Foreign { .. } | Type::Never => Type::Error,
            _ => {
                if let Type::Named(name) = &obj_ty
                    && self.env.lookup_type(name).is_none()
                {
                    return Type::Error;
                }
                self.emit_error(
                    format!("cannot use bracket access on type `{obj_ty}`"),
                    span,
                    ErrorCode::InvalidBracketAccess,
                    "not an array or tuple type",
                );
                Type::Error
            }
        }
    }

    fn check_arrow(&mut self, params: &[Param], body: &Expr, async_fn: bool) -> Type {
        self.env.push_scope();
        let param_hints = std::mem::take(&mut self.ctx.lambda_param_hints);
        let param_types: Vec<_> = params
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let ty = p
                    .type_ann
                    .as_ref()
                    .map(|t| self.resolve_type(t))
                    .unwrap_or_else(|| {
                        // Use lambda param hint from calling context if available
                        if let Some(hint) = param_hints.get(i).cloned() {
                            return if p.rest {
                                hint.rest_tuple().cloned().unwrap_or(hint)
                            } else {
                                hint
                            };
                        }
                        // In event handler context, infer Event type for the parameter
                        if self.ctx.event_handler_context && p.destructure.is_none() {
                            Type::Named("Event".to_string())
                        } else if self.failed_foreign_argument_context {
                            // No callback signature survived the foreign error.
                            // Propagate that error instead of inventing fresh inputs.
                            Type::Error
                        } else {
                            self.fresh_type_var()
                        }
                    });
                if p.rest {
                    let array_like = matches!(ty.resolved(), Type::Array(_) | Type::Tuple(_))
                        || ty.var_id().is_some_and(|id| {
                            self.generic_constraints.get(&id).is_some_and(|bounds| {
                                bounds.iter().any(|bound| {
                                    matches!(bound.resolved(), Type::Array(_) | Type::Tuple(_))
                                })
                            })
                        });
                    if !array_like {
                        self.emit_error(
                            "rest parameter requires an array or tuple type",
                            p.span,
                            ErrorCode::TypeMismatch,
                            "annotate or constrain the rest parameter as an array or tuple",
                        );
                    }
                }
                self.env.define_with_span(&p.name, ty.clone(), p.span);
                self.references.register_binding(&p.name, p.span);
                // Persist lambda param type for LSP hover (scope is
                // popped after the arrow body is checked, so the param
                // would be lost from the final name_types merge)
                self.name_types.insert(p.name.clone(), ty.to_string());
                // For destructured params, also define the field names
                if let Some(ref destructure) = p.destructure {
                    self.define_destructured_bindings(destructure, &ty, p.span);
                }
                if p.rest { Type::rest(ty) } else { ty }
            })
            .collect();
        let outer_callback = self.ctx.callback.replace(super::CallbackKind::Arrow);
        let outer_collect = std::mem::take(&mut self.ctx.inside_collect);
        let outer_catches = std::mem::take(&mut self.ctx.native_catch_depth);
        let outer_loops = std::mem::take(&mut self.ctx.loops);
        let outer_return = self.ctx.current_return_type.take();
        let outer_propagation = self.ctx.propagation.replace(super::Propagation::default());
        let outer_errors = self.ctx.collect_err_type.take();
        let expected = self
            .ctx
            .expected_type
            .as_ref()
            .and_then(|ty| match ty.resolved() {
                Type::Function { return_type, .. } => Some((*return_type).clone()),
                _ => None,
            });
        let asynchronous = async_fn || super::body_has_promise_await(body);
        let contract_valid = !asynchronous
            || expected.as_ref().is_none_or(|expected| {
                self.check_async_option_payload(&expected.awaited_type(), body.span)
            });
        let return_type = self.check_expr_with_expected(body, expected);
        let return_type = self.finish_propagation(body, return_type, asynchronous);
        let return_type = if asynchronous {
            if contract_valid {
                self.check_async_option_payload(&return_type.awaited_type(), body.span);
            }
            return_type.async_return_type()
        } else {
            return_type
        };
        self.ctx.inside_collect = outer_collect;
        self.ctx.native_catch_depth = outer_catches;
        self.ctx.loops = outer_loops;
        self.ctx.current_return_type = outer_return;
        self.ctx.propagation = outer_propagation;
        self.ctx.collect_err_type = outer_errors;
        self.ctx.callback = outer_callback;
        self.env.pop_scope();
        let required_params = params
            .iter()
            .take_while(|param| !param.rest && param.default.is_none())
            .count();
        Type::Function {
            params: param_types,
            return_type: Arc::new(return_type),
            required_params,
        }
    }

    /// Reject targets for which codegen cannot construct a finite sound validator.
    fn plan_parse(&mut self, id: ExprId, resolved: &Type, type_arg: &TypeExpr) {
        let shape = if matches!(type_arg.kind, TypeExprKind::TypeOf(_)) {
            resolved.clone()
        } else {
            crate::parse_validation::expression_type(type_arg)
        };
        let lookup = |name: &str| {
            self.env.lookup_type(name).and_then(|info| {
                if info.type_params.is_empty() {
                    crate::parse_validation::definition_type(&info.def)
                } else {
                    None
                }
            })
        };
        let validator = crate::parse_validation::finite_type(&shape, &lookup).or_else(|| {
            if matches!(shape, Type::Error) {
                return None;
            }
            crate::parse_validation::finite_type(resolved, &lookup)
        });
        if let Some(validator) = validator {
            self.expr_types
                .resolution_mut()
                .validators
                .insert(id, validator);
            return;
        }
        self.emit_error_with_help(
            "`parse` cannot validate this type at run time".to_string(),
            type_arg.span,
            ErrorCode::UnvalidatableParseType,
            "this target has no finite supported validator",
            "use a concrete primitive, record, tuple or array type, or an explicit decoder for unsupported targets".to_string(),
        );
    }

    /// Preserve literal evidence only at branch/annotated return boundaries.
    /// Ordinary bindings, arrays and unannotated single-string functions widen.
    pub(super) fn check_literal_result(&mut self, expr: &Expr) -> Type {
        let ty = self.check_expr(expr);
        self.refine_literal_result(expr, ty)
    }

    fn refine_literal_result(&mut self, expr: &Expr, ty: Type) -> Type {
        if matches!(ty, Type::Never) {
            return ty;
        }
        let refined = match &expr.kind {
            ExprKind::String(value) => Type::StringLiteral(value.clone()),
            ExprKind::Number(value) => Type::NumberLiteral(value.replace('_', "")),
            ExprKind::Bool(value) => Type::BoolLiteral(*value),
            ExprKind::Object(elements) => {
                if let Type::Record(fields) = ty {
                    let mut refined = Vec::with_capacity(fields.len());
                    for (name, ty) in fields {
                        let ty = if let Some((_, value)) =
                            elements.iter().find(|(key, _)| key == &name)
                        {
                            self.refine_literal_result(value, ty)
                        } else {
                            ty
                        };
                        refined.push((name, ty));
                    }
                    Type::Record(refined)
                } else {
                    ty
                }
            }
            ExprKind::Block(items) => {
                if let Some(ItemKind::Expr(tail)) = items.last().map(|item| &item.kind) {
                    self.refine_literal_result(tail, ty)
                } else {
                    ty
                }
            }
            _ => ty,
        };
        self.expr_types.insert(expr.id, Arc::new(refined.clone()));
        refined
    }

    fn check_native_required_fields(
        &mut self,
        callee: &Expr,
        slot: usize,
        actual: &Type,
        span: Span,
    ) {
        let raw = self
            .foreign_calls
            .get(&callee.id)
            .or_else(|| self.expr_types.resolution().foreign_types.get(&callee.id))
            .or_else(|| {
                let ExprKind::Member { object, field } = &callee.kind else {
                    return None;
                };
                let raw = self
                    .foreign_calls
                    .get(&object.id)
                    .or_else(|| self.expr_types.resolution().foreign_types.get(&object.id))?;
                let (interop::TsType::Object(fields)
                | interop::TsType::NamedIntersection { fields, .. }) = raw
                else {
                    return None;
                };
                fields.iter().find(|f| f.name == *field).map(|f| &f.ty)
            });
        let Some(interop::TsType::Function { params, .. }) = raw else {
            return;
        };
        let expected = params.get(slot).or_else(|| {
            params
                .last()
                .filter(|param| matches!(param.ty, interop::TsType::Rest(_)))
        });
        let Some(expected) = expected else { return };
        let expected = expected.ty.clone();
        let missing = interop::missing_required_fields(&expected, actual, &mut |ty, branch| {
            let actual = self.resolve_type_to_concrete(ty);
            if branch.is_some_and(|expected| {
                !self.types_compatible(&interop::wrap_boundary_type(expected), &actual)
            }) {
                None
            } else {
                Some(actual)
            }
        });
        if !missing.is_empty() {
            self.emit_error(
                format!(
                    "argument {} is missing required field(s): {}",
                    slot + 1,
                    missing.join(", ")
                ),
                span,
                ErrorCode::TypeMismatch,
                "required keys must be present even when their value can be undefined",
            );
        }
    }

    fn check_match(&mut self, subject: &Expr, arms: &[MatchArm], span: Span) -> Type {
        let subject_ty = self.check_expr_with_expected(subject, None);
        let subject_ty = match subject_ty {
            Type::BoolLiteral(_) => Type::Bool,
            Type::NumberLiteral(_) => Type::Number,
            ty => ty,
        };
        self.check_match_exhaustiveness(&subject_ty, arms, span);
        let mut remaining = self.normalize_nullable_type(&subject_ty, 0);
        if matches!(remaining, Type::Named(_) | Type::Applied { .. }) {
            let concrete = self.resolve_type_to_concrete(&remaining);
            if matches!(concrete, Type::Union { .. }) {
                remaining = concrete;
            }
        }
        let nullable_subject = matches!(remaining, Type::TsUnion(_) | Type::Null);
        let mut result_type: Option<Type> = None;
        for (arm_index, arm) in arms.iter().enumerate() {
            self.env.push_scope();
            let arm_subject = if let Type::TsUnion(members) = &remaining {
                Self::union_members(
                    members
                        .iter()
                        .filter(|member| {
                            self.structural_pattern_matches(&arm.pattern, member, false)
                        })
                        .cloned()
                        .collect(),
                )
            } else {
                remaining.clone()
            };
            if matches!(arm.pattern.kind, PatternKind::Record { .. })
                && (matches!(arm_subject, Type::Never)
                    || !self.structural_pattern_matches(&arm.pattern, &arm_subject, false)
                    || arms[..arm_index].iter().any(|previous| {
                        previous.guard.is_none()
                            && Self::pattern_subsumes(&previous.pattern, &arm.pattern)
                    }))
            {
                self.emit_error(
                    "unreachable record pattern", arm.pattern.span, ErrorCode::TypeMismatch,
                    "the required properties cannot match here, or an earlier unguarded pattern covers them",
                );
            }
            if Self::pattern_contains_null(&arm.pattern)
                && arms[..arm_index].iter().any(|previous| {
                    previous.guard.is_none()
                        && Self::pattern_subsumes(&previous.pattern, &arm.pattern)
                })
            {
                self.emit_error(
                    "unreachable null pattern",
                    arm.pattern.span,
                    ErrorCode::TypeMismatch,
                    "an earlier unguarded pattern covers this case",
                );
            }
            if let ExprKind::Identifier(name) = &subject.kind
                && nullable_subject
            {
                let narrowed = if let Type::TsUnion(members) = &remaining {
                    Self::union_members(
                        members
                            .iter()
                            .filter(|member| {
                                self.structural_pattern_matches(&arm.pattern, member, false)
                            })
                            .cloned()
                            .collect(),
                    )
                } else {
                    remaining.clone()
                };
                self.refine_immutable(name, narrowed);
            }
            if let ExprKind::Identifier(name) = &subject.kind
                && remaining.is_option()
                && let PatternKind::Variant {
                    name: variant,
                    fields: VariantPatternFields::Positional(patterns),
                } = &arm.pattern.kind
                && variant.rsplit('.').next() == Some("Some")
                && let [pattern] = patterns.as_slice()
            {
                let payload = self.normalize_nullable_type(&remaining.clone().unwrap_option(), 0);
                let narrowed = if let Type::TsUnion(members) = payload {
                    Self::union_members(
                        members
                            .into_iter()
                            .filter(|member| {
                                self.structural_pattern_matches(pattern, member, false)
                            })
                            .collect(),
                    )
                } else {
                    payload
                };
                self.refine_immutable(name, narrowed);
            }
            if !Self::null_pattern_possible(&remaining, &arm.pattern) {
                self.emit_error(
                    "unreachable null pattern",
                    arm.pattern.span,
                    ErrorCode::TypeMismatch,
                    "this null case was already covered or cannot occur",
                );
            }
            let pattern_ty = if matches!(arm.pattern.kind, PatternKind::Binding(_))
                && matches!(subject_ty, Type::Named(_) | Type::Applied { .. })
                && !nullable_subject
            {
                &subject_ty
            } else {
                &arm_subject
            };
            let pattern_ty = if let Type::Named(name) | Type::Applied { name, .. } = &subject_ty
                && !self.local_type_names.contains(name)
                && self.env.lookup_type(name).is_some_and(|info| info.opaque)
            {
                &subject_ty
            } else {
                pattern_ty
            };
            self.check_arm_pattern(&arm.pattern, pattern_ty);
            // Type-check guard expression if present
            if let Some(guard) = &arm.guard {
                let test = match &guard.kind {
                    ExprKind::Binary {
                        left,
                        op: BinOp::And,
                        ..
                    } => left.as_ref(),
                    _ => guard,
                };
                if let ExprKind::Binary {
                    left,
                    op: BinOp::Is,
                    right,
                } = &test.kind
                    && let ExprKind::Identifier(binding) = &left.kind
                    && binding.starts_with("$is")
                    && let ExprKind::Identifier(subject_name) = &subject.kind
                    && let Some(target) = self.runtime_test_type(right)
                {
                    let narrowed = self.runtime_refinement(&subject_ty, &target, true);
                    self.refine_immutable(subject_name, narrowed);
                }
                self.check_boolean_condition(guard, "match guard");
                self.narrow_null_condition(guard, true);
            }
            let arm_type = self.check_branch_value(&arm.body);
            if self.dispatch_matches.contains(&span) {
                self.env.pop_scope();
                result_type = Some(match result_type {
                    None => arm_type,
                    Some(previous) => Self::union_members(vec![previous, arm_type]),
                });
                continue;
            }
            self.env.pop_scope();
            if arm.guard.is_none() {
                remaining = self.exclude_null_pattern(&remaining, &arm.pattern);
            }
            if let PatternKind::Binding(binding) = &arm.pattern.kind
                && binding.starts_with("$is")
                && let Some(Expr {
                    kind:
                        ExprKind::Binary {
                            op: BinOp::Is,
                            right,
                            ..
                        },
                    ..
                }) = &arm.guard
                && let Some(target) = self.runtime_test_type(right)
            {
                remaining = self.runtime_refinement(&remaining, &target, false);
            }

            self.merge_branch_result(
                &mut result_type,
                arm_type,
                arm.body.span,
                ("match arms", "arm"),
            );
        }
        result_type.unwrap_or(Type::Unit)
    }

    fn exclude_null_pattern(&mut self, ty: &Type, pattern: &Pattern) -> Type {
        let ty = self.normalize_nullable_type(ty, 0);
        match (&pattern.kind, &ty) {
            (_, Type::TsUnion(members))
                if matches!(
                    pattern.kind,
                    PatternKind::Record { .. } | PatternKind::Literal(LiteralPattern::String(_))
                ) =>
            {
                Self::union_members(
                    members
                        .iter()
                        .filter(|member| !self.structural_pattern_matches(pattern, member, true))
                        .cloned()
                        .collect(),
                )
            }
            (PatternKind::Wildcard | PatternKind::Binding(_), _)
            | (PatternKind::Literal(LiteralPattern::Null), Type::Null) => Type::Never,
            (PatternKind::Literal(LiteralPattern::Null), Type::TsUnion(members)) => {
                Self::union_members(
                    members
                        .iter()
                        .filter(|ty| !matches!(ty, Type::Null))
                        .cloned()
                        .collect(),
                )
            }
            (
                PatternKind::Variant {
                    name,
                    fields: VariantPatternFields::Positional(patterns),
                },
                Type::Union {
                    name: owner,
                    variants,
                },
            ) if patterns.len() == 1 => Type::Union {
                name: owner.clone(),
                variants: variants
                    .iter()
                    .map(|(variant, fields)| {
                        if variant == name.rsplit('.').next().unwrap_or(name) && fields.len() == 1 {
                            (
                                variant.clone(),
                                vec![self.exclude_null_pattern(&fields[0], &patterns[0])],
                            )
                        } else {
                            (variant.clone(), fields.clone())
                        }
                    })
                    .collect(),
            },
            _ => ty.clone(),
        }
    }

    pub(super) fn union_members(members: Vec<Type>) -> Type {
        fn push(ty: Type, output: &mut Vec<Type>) {
            if let Type::TsUnion(members) = ty {
                for member in members {
                    push(member, output);
                }
            } else if !matches!(ty, Type::Never) && !output.contains(&ty) {
                output.push(ty);
            }
        }
        let mut flattened = Vec::new();
        for member in members {
            push(member, &mut flattened);
        }
        match flattened.len() {
            0 => Type::Never,
            1 => flattened.pop().expect("single union member"),
            _ => Type::TsUnion(flattened),
        }
    }

    fn normalize_nullable_type(&mut self, ty: &Type, depth: usize) -> Type {
        if depth >= 64 {
            return ty.clone();
        }
        let ty = self
            .unfold_structural_alias(ty)
            .unwrap_or_else(|| ty.resolved());
        match ty {
            Type::TsUnion(members) => {
                let members = members
                    .iter()
                    .map(|ty| self.normalize_nullable_type(ty, depth + 1))
                    .collect();
                Self::union_members(members)
            }
            ty => ty,
        }
    }

    fn pattern_contains_null(pattern: &Pattern) -> bool {
        match &pattern.kind {
            PatternKind::Literal(LiteralPattern::Null) => true,
            PatternKind::Variant { fields, .. } => {
                fields.patterns().any(Self::pattern_contains_null)
            }
            PatternKind::Record { fields } => fields
                .iter()
                .any(|(_, pattern)| Self::pattern_contains_null(pattern)),
            PatternKind::Tuple(patterns) => patterns.iter().any(Self::pattern_contains_null),
            PatternKind::Array { elements, .. } => elements.iter().any(Self::pattern_contains_null),
            _ => false,
        }
    }

    fn pattern_subsumes(earlier: &Pattern, current: &Pattern) -> bool {
        match (&earlier.kind, &current.kind) {
            (PatternKind::Wildcard | PatternKind::Binding(_), _) => true,
            (PatternKind::Literal(a), PatternKind::Literal(b)) => a == b,
            (
                PatternKind::Variant {
                    name: first,
                    fields: a,
                },
                PatternKind::Variant {
                    name: second,
                    fields: b,
                },
            ) if first == second => match (a, b) {
                (VariantPatternFields::Positional(a), VariantPatternFields::Positional(b)) => {
                    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| Self::pattern_subsumes(a, b))
                }
                (VariantPatternFields::Named(a), VariantPatternFields::Named(b)) => {
                    a.iter().all(|(name, a)| {
                        b.iter()
                            .find(|(other, _)| other == name)
                            .is_some_and(|(_, b)| Self::pattern_subsumes(a, b))
                    })
                }
                _ => false,
            },
            (PatternKind::Record { fields: a }, PatternKind::Record { fields: b }) => {
                a.iter().all(|(name, a)| {
                    b.iter()
                        .find(|(other, _)| other == name)
                        .is_some_and(|(_, b)| Self::pattern_subsumes(a, b))
                })
            }
            (PatternKind::Tuple(a), PatternKind::Tuple(b)) => {
                a.len() == b.len() && a.iter().zip(b).all(|(a, b)| Self::pattern_subsumes(a, b))
            }
            (
                PatternKind::Array {
                    elements: a,
                    rest: a_rest,
                },
                PatternKind::Array {
                    elements: b,
                    rest: b_rest,
                },
            ) => {
                let covers_lengths = if a_rest.is_some() {
                    b.len() >= a.len()
                } else {
                    b_rest.is_none() && a.len() == b.len()
                };
                covers_lengths && a.iter().zip(b).all(|(a, b)| Self::pattern_subsumes(a, b))
            }
            _ => false,
        }
    }

    fn refine_immutable(&mut self, name: &str, ty: Type) {
        let Some(def) = self.env.lookup_def_span(name) else {
            return;
        };
        // Mutable locals can be changed through assignments or captured
        // callbacks. Do not retain flow facts about their current value.
        if !self.unused.mutable.contains_key(&def) {
            self.env.define_with_span(name, ty, def);
        }
    }

    fn null_pattern_possible(ty: &Type, pattern: &Pattern) -> bool {
        match &pattern.kind {
            PatternKind::Literal(LiteralPattern::Null) => match ty {
                Type::Null
                | Type::Unknown
                | Type::Error
                | Type::Var(_)
                | Type::Named(_)
                | Type::Applied { .. } => true,
                Type::TsUnion(members) => members
                    .iter()
                    .any(|ty| Self::null_pattern_possible(ty, pattern)),
                _ => false,
            },
            PatternKind::Variant {
                name,
                fields: VariantPatternFields::Positional(patterns),
            } => {
                if let Type::Union { variants, .. } = ty
                    && let Some((_, fields)) = variants
                        .iter()
                        .find(|(variant, _)| variant == name.rsplit('.').next().unwrap_or(name))
                {
                    return patterns
                        .iter()
                        .zip(fields)
                        .all(|(pattern, ty)| Self::null_pattern_possible(ty, pattern));
                }
                true
            }
            _ => true,
        }
    }

    pub(super) fn narrow_null_condition(&mut self, condition: &Expr, truth: bool) {
        if let ExprKind::Grouped(inner) = &condition.kind {
            self.narrow_null_condition(inner, truth);
            return;
        }
        if let ExprKind::Unary {
            op: UnaryOp::Not,
            operand,
        } = &condition.kind
        {
            self.narrow_null_condition(operand, !truth);
            return;
        }
        if let Some((name, target)) = self.predicate_call_target(condition) {
            if let Some(source) = self.env.lookup(&name).cloned() {
                let narrowed = self.runtime_refinement(&source, &target, truth);
                self.refine_immutable(&name, narrowed);
            }
            return;
        }
        let ExprKind::Binary { left, op, right } = &condition.kind else {
            return;
        };
        if (*op == BinOp::And && truth) || (*op == BinOp::Or && !truth) {
            self.narrow_null_condition(left, truth);
            self.narrow_null_condition(right, truth);
            return;
        }
        if *op == BinOp::Is {
            if let ExprKind::Identifier(name) = &left.kind
                && let Some(target) = self.runtime_test_type(right)
                && let Some(source) = self.env.lookup(name).cloned()
            {
                let narrowed = self.runtime_refinement(&source, &target, truth);
                self.refine_immutable(name, narrowed);
            }
            return;
        }
        if !matches!(op, BinOp::Eq | BinOp::NotEq) {
            return;
        }
        let literal = |expression: &ExprKind| match expression {
            ExprKind::String(value) => Some(LiteralPattern::String(value.clone())),
            ExprKind::Number(value) => Some(LiteralPattern::Number(value.clone())),
            ExprKind::Bool(value) => Some(LiteralPattern::Bool(*value)),
            _ => None,
        };
        let guard = if let Some(value) = literal(&right.kind) {
            Some((&left.kind, value))
        } else {
            literal(&left.kind).map(|value| (&right.kind, value))
        };
        let literal_guard = guard.and_then(|(target, value)| {
            let pattern = Pattern {
                kind: PatternKind::Literal(value),
                span: condition.span,
            };
            match target {
                ExprKind::Member { object, field } => {
                    if let ExprKind::Identifier(name) = &object.kind {
                        Some((
                            name,
                            Pattern {
                                kind: PatternKind::Record {
                                    fields: vec![(field.clone(), pattern)],
                                },
                                span: condition.span,
                            },
                        ))
                    } else {
                        None
                    }
                }
                ExprKind::Identifier(name) => Some((name, pattern)),
                _ => None,
            }
        });
        if let Some((name, pattern)) = literal_guard {
            if let Some(ty) = self.env.lookup(name).cloned() {
                let ty = self.normalize_nullable_type(&ty, 0);
                let equal = truth == (*op == BinOp::Eq);
                let members = match ty {
                    Type::TsUnion(members) => members,
                    other => vec![other],
                };
                let narrowed = Self::union_members(
                    members
                        .into_iter()
                        .filter(|member| {
                            if equal {
                                self.structural_pattern_matches(&pattern, member, false)
                            } else {
                                !self.structural_pattern_matches(&pattern, member, true)
                            }
                        })
                        .collect(),
                );
                // Opaque record aliases can expose fields only through TSRS.
                // A failed structural lookup cannot prove the branch diverges.
                if !matches!(narrowed, Type::Never)
                    || !matches!(pattern.kind, PatternKind::Record { .. })
                {
                    self.refine_immutable(name, narrowed);
                }
            }
            return;
        }
        let ((ExprKind::Identifier(name), ExprKind::Null)
        | (ExprKind::Null, ExprKind::Identifier(name))) = (&left.kind, &right.kind)
        else {
            return;
        };
        let Some(ty) = self.env.lookup(name).cloned() else {
            return;
        };
        let ty = self.normalize_nullable_type(&ty, 0);
        let equal = truth == (*op == BinOp::Eq);
        let narrowed = match ty {
            Type::TsUnion(members) => Self::union_members(
                members
                    .into_iter()
                    .filter(|ty| matches!(ty, Type::Null) == equal)
                    .collect(),
            ),
            Type::Null if !equal => Type::Never,
            ty if !equal => ty,
            _ => Type::Null,
        };
        self.refine_immutable(name, narrowed);
    }

    fn check_branch_value(&mut self, expr: &Expr) -> Type {
        let ty = self.check_literal_result(expr);
        self.normalize_value_evidence(expr, ty)
    }

    pub(super) fn normalize_value_evidence(&self, expr: &Expr, ty: Type) -> Type {
        if !super::type_var::any_nested(&ty, &|t| matches!(t, Type::Unknown)) {
            return ty;
        }
        let mut tail = expr;
        while let ExprKind::Block(items) = &tail.kind
            && let Some(ItemKind::Expr(value)) = items.last().map(|item| &item.kind)
        {
            tail = value;
        }
        // Normalize missing constructor slots to Never before joining values.
        self.record_input_type(Some(tail), &ty, RecordInputPurpose::Validation)
            .into_owned()
    }

    fn merge_branch_result(
        &mut self,
        result: &mut Option<Type>,
        ty: Type,
        span: Span,
        (context, branch): (&str, &str),
    ) {
        if let Some(first) = result.as_ref() {
            // Different record layouts can be separate arms of the declared
            // result. Keep the union intact rather than merging their fields.
            if let Some(expected) = self.ctx.expected_type.clone()
                && matches!(first, Type::Record(_) | Type::TsUnion(_))
                && matches!(ty, Type::Record(_) | Type::TsUnion(_))
                && let union @ Type::TsUnion(_) = self.resolve_type_to_concrete(&expected)
                && self.types_compatible(&union, first)
                && self.types_compatible(&union, &ty)
            {
                *result = Some(Self::union_members(vec![first.clone(), ty]));
                return;
            }
            if !self.types_unifiable(first, &ty)
                && !ty.is_undetermined()
                && !first.is_undetermined()
            {
                self.emit_error(
                    format!("{context} have incompatible types: first {branch} returns `{first}`, this {branch} returns `{ty}`"),
                    span,
                    ErrorCode::TypeMismatch,
                    format!("expected `{first}`"),
                );
            }
            *result = Some(Self::merge_evidence::<false>(first, &ty));
        } else {
            *result = Some(ty);
        }
    }

    pub(super) fn check_boolean_condition(&mut self, condition: &Expr, context: &str) {
        let ty = self.check_expr_with_expected(condition, None);
        let concrete = self.resolve_type_to_concrete(&ty);
        if !matches!(concrete, Type::Bool | Type::BoolLiteral(_) | Type::Error)
            && (!matches!(concrete, Type::Var(_)) || super::unify::unify(&ty, &Type::Bool).is_err())
        {
            let help = match &concrete {
                Type::Number => "compare the number explicitly, for example `count > 0`",
                Type::String => {
                    "compare the string explicitly, for example `name != \"\"`; boolean literals have no quotes"
                }
                Type::Array(_) => {
                    "test the length explicitly, for example `Array.length(items) > 0`"
                }
                ty if ty.is_option() => {
                    "match on `Some(value)` and `None` to handle absence explicitly"
                }
                ty if ty.is_result() => {
                    "match on `Ok(value)` and `Err(error)` to handle failure explicitly"
                }
                _ => {
                    "Tangi does not coerce values to booleans; use a comparison or match on the value"
                }
            };
            self.emit_error_with_help(
                format!("{context} must be boolean, found `{ty}`"),
                condition.span,
                ErrorCode::TypeMismatch,
                "expected `boolean`",
                help,
            );
        }
    }

    fn check_if(&mut self, branches: &[crate::parser::ast::IfBranch], otherwise: &Expr) -> Type {
        self.env.push_scope();
        let mut types = Vec::with_capacity(branches.len());
        for branch in branches {
            self.check_boolean_condition(&branch.condition, "if condition");
            self.env.push_scope();
            self.narrow_null_condition(&branch.condition, true);
            types.push(self.check_branch_value(&branch.body));
            self.env.pop_scope();
            self.narrow_null_condition(&branch.condition, false);
        }
        self.env.push_scope();
        let mut tail = self.check_branch_value(otherwise);
        self.env.pop_scope();
        self.env.pop_scope();
        let result_span = |body: &Expr| {
            if let ExprKind::Block(items) = &body.kind
                && let Some(ItemKind::Expr(value)) = items.last().map(|item| &item.kind)
            {
                return value.span;
            }
            body.span
        };
        let mut tail_span = result_span(otherwise);
        // Preserve the nested representation's right-to-left grouping.
        for (branch, ty) in branches.iter().zip(types).rev() {
            let mut result = Some(ty);
            self.merge_branch_result(&mut result, tail, tail_span, ("if branches", "branch"));
            tail = result.expect("branch result");
            tail_span = result_span(&branch.body);
        }
        tail
    }

    fn check_collect(&mut self, items: &[Item]) -> Type {
        // collect { ... } — accumulates errors from ? instead of short-circuiting
        // The block returns Result<T, Array<E>> where T is the last expression type
        // and E is the error type from ? operations
        self.env.push_scope();
        let prev_inside_collect = self.ctx.inside_collect;
        let outer_loops = std::mem::take(&mut self.ctx.loops);
        let outer_errors = self.ctx.collect_err_type.take();
        self.ctx.inside_collect = true;
        let mut last_type = Type::Unit;

        for (i, item) in items.iter().enumerate() {
            // Even immutable collect locals can throw a readiness sentinel on read.
            if matches!(item.kind, ItemKind::Const(_) | ItemKind::Function(_)) {
                self.expr_types
                    .resolution_mut()
                    .unstable_bindings
                    .insert(item.span);
            }
            let is_last = i == items.len() - 1;
            if is_last {
                if let ItemKind::Expr(e) = &item.kind {
                    let expected = self
                        .ctx
                        .expected_type
                        .as_ref()
                        .and_then(|ty| ty.result_ok().cloned());
                    last_type = self.check_expr_with_expected(e, expected);
                } else {
                    self.check_item(item);
                }
            } else {
                self.check_item(item);
            }
        }

        let err_type = self.ctx.collect_err_type.take();
        self.ctx.inside_collect = prev_inside_collect;
        self.ctx.loops = outer_loops;
        self.ctx.collect_err_type = outer_errors;
        self.env.pop_scope();

        let e = err_type.unwrap_or(Type::Never);
        Type::result_of(last_type, Type::Array(Arc::new(e)))
    }

    fn check_array(&mut self, elements: &[Expr]) -> Type {
        let mut elem_type: Option<Type> = None;
        // Only an actually empty literal has an unknown element type.
        let expected = self
            .ctx
            .expected_type
            .as_ref()
            .and_then(|ty| match ty.without_readonly() {
                Type::Array(inner) => Some((**inner).clone()),
                _ => None,
            });
        for el in elements {
            let ty = if let ExprKind::Spread(inner) = &el.kind {
                let source = self.check_expr_with_expected(inner, None).resolved();
                let source = self.resolve_type_to_concrete(&source);
                // Preserve the enclosing binder for native collections. The
                // probe's printed `T` is not the checker's generic identity.
                let item = source
                    .iterable_element(false)
                    .or_else(|| {
                        self.foreign_calls
                            .get(&el.id)
                            .map(interop::wrap_boundary_type)
                    })
                    .unwrap_or_else(|| {
                        self.emit_error(
                            "array spread requires an iterable",
                            el.span,
                            ErrorCode::TypeMismatch,
                            "spread an iterable value",
                        );
                        Type::Error
                    });
                self.expr_types.insert(el.id, Arc::new(source));
                item
            } else {
                self.check_expr_with_expected(el, expected.clone())
            };
            let ty = self
                .record_input_type(Some(el), &ty, RecordInputPurpose::Validation)
                .into_owned();
            if let Some(expected) = &expected
                && !self.types_compatible(expected, &ty)
            {
                self.emit_error(
                    format!("array element: expected `{expected}`, found `{ty}`"),
                    el.span,
                    ErrorCode::TypeMismatch,
                    "incompatible array element",
                );
            }
            if let Some(ref prev) = elem_type {
                // Unify each element with the running type so unbound vars
                // get pinned down. `fn bad(x) { [x, bad(x)] }` tries to unify
                // `x: a` with `bad(x): Array<a>` — the occurs check rejects
                // the infinite `a = Array<a>` that would result.
                if let Err(super::unify::UnifyError::InfiniteType) = super::unify::unify(prev, &ty)
                {
                    self.emit_error(
                        "infinite type: a type variable would have to contain itself",
                        el.span,
                        ErrorCode::TypeMismatch,
                        "recursive type has no finite form",
                    );
                    return Type::Array(Arc::new(Type::Error));
                }
                elem_type = Some(
                    if super::type_var::any_nested(prev, &|ty| matches!(ty, Type::Unknown))
                        || super::type_var::any_nested(&ty, &|ty| matches!(ty, Type::Unknown))
                    {
                        Self::union_members(vec![prev.deep_resolved(), ty.deep_resolved()])
                    } else if self.types_unifiable(prev, &ty) {
                        Self::merge_types(&prev.deep_resolved(), &ty.deep_resolved())
                    } else {
                        Self::union_members(vec![prev.deep_resolved(), ty.deep_resolved()])
                    },
                );
            } else {
                elem_type = Some(ty);
            }
        }
        Type::Array(Arc::new(elem_type.unwrap_or(Type::Never).deep_resolved()))
    }

    fn check_tagged_template(&mut self, tag: &Expr, parts: &[TemplatePart], span: Span) -> Type {
        // Interpolated values are the variadic `...values` args of the tag.
        // Check them for side effects/diagnostics, regardless of the tag type.
        for part in parts {
            if let TemplatePart::Expr(e) = part {
                self.check_expr_with_expected(e, None);
            }
        }

        let tag_ty = self.check_expr_with_expected(tag, None).resolved();
        match tag_ty {
            Type::Function { return_type, .. } => (*return_type).clone(),
            // Foreign/Unknown callees come from .d.ts imports whose signature
            // wasn't probed deeply enough. Trust that TypeScript will validate
            // the tagged-template call at emit time.
            Type::Foreign { .. } | Type::Unknown | Type::Var(_) => Type::Unknown,
            // Error types already emitted a diagnostic upstream — stay quiet.
            Type::Error => Type::Error,
            other => {
                self.emit_error(
                    format!("value of type `{other}` is not callable as a template tag"),
                    span,
                    ErrorCode::NotCallable,
                    "not a function",
                );
                Type::Error
            }
        }
    }

    // ── Call Expression Checking ──────────────────────────────────

    #[allow(clippy::too_many_lines)]
    #[allow(clippy::cognitive_complexity)]
    fn check_call(
        &mut self,
        callee: &Expr,
        type_args: &[TypeExpr],
        args: &[Arg],
        call: &Expr,
        pipe_array_literal: bool,
    ) -> Type {
        self.collection_lengths.clear();
        if let ExprKind::Identifier(name) = &callee.kind
            && self
                .env
                .lookup_type(name)
                .is_some_and(|info| info.attrs.class.is_some())
            && matches!(
                self.env.lookup(name),
                Some(Type::Function { .. } | Type::Foreign { .. })
            )
        {
            self.foreign_constructs.insert(callee.id);
        }
        let span = call.span;
        if args.is_empty()
            && type_args.is_empty()
            && let ExprKind::Member { object, field } = &callee.kind
            && matches!(field.as_str(), "resolve" | "reject")
            && matches!(&object.kind, ExprKind::Identifier(name) if matches!(name.as_str(), "Promise" | "Std.Promise") && !self.env.has_local_binding(name))
            && !self.foreign_calls.contains_key(&callee.id)
        {
            let result = Type::Promise(Arc::new(if field == "resolve" {
                Type::Unit
            } else {
                Type::Never
            }));
            self.record_dispatch(callee.id, "Promise", field, callee.span, true, None);
            self.expr_types.insert(
                callee.id,
                Arc::new(Type::Function {
                    params: vec![],
                    required_params: 0,
                    return_type: Arc::new(result.clone()),
                }),
            );
            return result;
        }
        if let ExprKind::Member { object, field } = &callee.kind
            && field == "props"
            && matches!(&object.kind, ExprKind::Identifier(name) if matches!(name.as_str(), "Promise" | "Std.Promise") && !self.env.has_local_binding(name))
        {
            if args.len() != 1 || !type_args.is_empty() {
                self.check_args_unchecked(args);
                self.emit_error(
                    "`Promise.props` expects one record and no explicit type arguments",
                    span,
                    ErrorCode::TypeMismatch,
                    "infer the joined properties from the record argument",
                );
                return Type::Error;
            }
            let input = match &args[0] {
                Arg::Positional(value) | Arg::Named { value, .. } => value,
            };
            let ty = self.check_expr_with_expected(input, None);
            let concrete = self.resolve_type_to_concrete(&ty);
            let Type::Record(fields) = concrete else {
                self.emit_error(
                    "`Promise.props` requires a statically named record",
                    input.span,
                    ErrorCode::TypeMismatch,
                    "pass a record with known property names",
                );
                return Type::Error;
            };
            self.record_dispatch(callee.id, "Promise", "props", callee.span, true, None);
            let result = Type::Promise(Arc::new(Type::Record(
                fields
                    .into_iter()
                    .map(|(name, ty)| (name, ty.awaited_type()))
                    .collect(),
            )));
            self.expr_types.insert(
                callee.id,
                Arc::new(Type::Function {
                    params: vec![ty],
                    required_params: 1,
                    return_type: Arc::new(result.clone()),
                }),
            );
            return result;
        }
        if let Some(result) = self.check_codec(callee, type_args, args, call) {
            return result;
        }
        if let Some(result) = self.check_reflection(callee, type_args, args, call) {
            return result;
        }
        if let ExprKind::Member { object, field } = &callee.kind
            && field == "literal"
            && let ExprKind::Identifier(name) = &object.kind
            && self
                .env
                .lookup_type(name)
                .is_some_and(|info| info.attrs.brand)
        {
            if !type_args.is_empty() {
                self.emit_error(
                    "brand literal does not accept explicit type arguments",
                    span,
                    ErrorCode::TypeMismatch,
                    "infer the representation from the constant",
                );
            }
            return self.check_brand_literal(name, args, span);
        }
        // Select an inherent method only after resolving the nominal owner. A
        // callable field takes precedence; extension and native calls stay ordinary.
        let mut receiver = None;
        let mut selected = None;
        if let ExprKind::Member { object, field } = &callee.kind
            && (field == "eq"
                || self.struct_methods.contains_key(field)
                || Lift::supports("Result", field)
                || matches!(field.as_str(), "try" | "orThrow" | "fromUnknown"))
            && !matches!(&object.kind, ExprKind::Identifier(name) if self.is_trait(name) || (self.stdlib.lookup(name, field).is_some() && !self.has_owner_method(name, field)))
        {
            if let ExprKind::Identifier(owner) = &object.kind
                && let Some(method) = self
                    .struct_methods
                    .get(field)
                    .and_then(|methods| methods.get(owner))
                    .cloned()
                && !self.env.has_local_binding(owner)
            {
                self.unused.used_names.insert(owner.clone());
                self.expr_types
                    .insert(object.id, Arc::new(Type::Named(owner.clone())));
                self.record_dispatch(callee.id, owner, field, callee.span, false, None);
                selected = Some(method);
            } else {
                let obj_ty = super::type_var::resolve(&self.check_expr_with_expected(object, None));
                if self.ctx.pipe_input_type.is_none()
                    && let Some(module) = match (&obj_ty, field.as_str()) {
                        (Type::Array(_), "eq") => Some("Array"),
                        (Type::Set { .. }, "eq") => Some("Set"),
                        (Type::Map { .. }, "eq") => Some("Map"),
                        (Type::Function { .. }, "try") => Some("Result"),
                        (ty, "orThrow") if ty.is_result() => Some("Result"),
                        (ty, "orThrow") if ty.is_option() => Some("Option"),
                        (_, "fromUnknown") => Some("Error"),
                        _ => Lift::receiver(&obj_ty, field),
                    }
                    && let Some(function) = self.stdlib.lookup(module, field).cloned()
                {
                    self.record_dispatch(callee.id, module, field, callee.span, true, None);
                    self.expr_types
                        .resolution_mut()
                        .dispatch
                        .get_mut(&callee.id)
                        .expect("checked method")
                        .receiver_argument = true;
                    if args.iter().any(is_hole) {
                        self.emit_error(
                            "missing mapping callback",
                            span,
                            ErrorCode::TypeMismatch,
                            "use the qualified function for partial application",
                        );
                        return Type::Error;
                    }
                    return self.validate_stdlib_pipe_call(
                        &function,
                        &format!("{module}.{field}"),
                        &obj_ty,
                        call,
                    );
                }
                if let Type::Named(owner)
                | Type::Applied { name: owner, .. }
                // A generic JS API can return the caller's Tangi type
                // under its written name (for example React's useState<T>).
                | Type::Foreign { name: owner, .. }
                | Type::Union { name: owner, .. } = &obj_ty
                    && let Some(methods) = self.struct_methods.get(field)
                    && let Some((owner, method)) = methods
                        .get_key_value(self.method_owners.get(owner).unwrap_or(owner))
                        .map(|(key, method)| (key.clone(), method.clone()))
                    && method.takes_self()
                    && !matches!(self.resolve_type_to_concrete(&obj_ty), Type::Record(fields) if fields.iter().any(|(name, _)| name == field))
                {
                    self.record_dispatch(callee.id, &owner, field, callee.span, false, None);
                    if let Some(dispatch) = self
                        .expr_types
                        .resolution_mut()
                        .dispatch
                        .get_mut(&callee.id)
                    {
                        dispatch.receiver_argument = true;
                    }
                    receiver = Some(obj_ty);
                    selected = Some(method);
                } else {
                    let native_module = match obj_ty.without_readonly() {
                        Type::Array(_) => Some("Array"),
                        Type::Map { .. } => Some("Map"),
                        Type::Set { .. } => Some("Set"),
                        Type::String | Type::StringLiteral(_) => Some("String"),
                        Type::Number | Type::NumberLiteral(_) => Some("Number"),
                        Type::Bool => Some("Boolean"),
                        _ => None,
                    };
                    let native_member =
                        native_module.is_some_and(|module| self.stdlib.has_function(module, field));
                    let member = if !native_member
                        && let Some(raw) = self.foreign_calls.get(&callee.id).cloned()
                    {
                        let member =
                            interop::wrap_boundary_type_scoped(&raw, &self.active_type_params);
                        self.expr_types
                            .resolution_mut()
                            .foreign_types
                            .insert(callee.id, raw);
                        member
                    } else {
                        self.checked_member(
                            object,
                            field,
                            Span {
                                start: callee.span.end - field.len(),
                                ..callee.span
                            },
                            &obj_ty,
                        )
                    };
                    self.expr_types.insert(callee.id, Arc::new(member.clone()));
                    self.ctx.checked_pipe_callee = Some((callee.id, member));
                }
            }
        } else if let ExprKind::Identifier(field) = &callee.kind
            && let Some(dispatch) = self.expr_types.resolution().dispatch.get(&callee.id)
            && !dispatch.stdlib
        {
            selected = self
                .struct_methods
                .get(field)
                .and_then(|methods| methods.get(&dispatch.receiver))
                .cloned();
        }
        let method = selected.as_deref();
        if let Some(method) = method {
            self.expr_types
                .insert(callee.id, Arc::new(method.signature.clone()));
            if type_args.len() > method.generics.len() {
                self.emit_error(
                    "too many method type arguments",
                    span,
                    ErrorCode::TypeMismatch,
                    "remove the extra type arguments",
                );
            }
        }
        if method.is_none()
            && type_args.is_empty()
            && !args.iter().any(is_hole)
            && let ExprKind::Identifier(name) = &callee.kind
            && let Some(union @ Type::Union { .. }) = self.env.lookup(name).cloned()
            && let Type::Union {
                name: owner,
                variants,
            } = &union
            && variants.iter().any(|(variant, _)| variant == name)
            && let Some(params) = self
                .env
                .lookup_type(owner)
                .map(|info| info.type_params.clone())
            && !params.is_empty()
        {
            self.unused.used_names.insert(name.clone());
            self.record_constructor(callee, &union);
            return self.check_generic_variant(name, &union, &params, args, span);
        }
        if method.is_none()
            && let ExprKind::Member { object, field } = &callee.kind
            && let ExprKind::Identifier(receiver) = &object.kind
            && self
                .for_block_overloads
                .get(field)
                .is_some_and(|entries| entries.iter().any(|(name, _)| name == receiver))
        {
            self.record_dispatch(callee.id, receiver, field, callee.span, false, None);
        }
        // Check for stdlib call: Array.sort(arr), Option.map(opt, fn), etc.
        if method.is_none()
            && !self.foreign_calls.contains_key(&callee.id)
            && let ExprKind::Member { object, field } = &callee.kind
            && let ExprKind::Identifier(module) = &object.kind
            && !self.local_names.contains(module)
            && !self.env.has_local_binding(module)
            && let Some(stdlib_fn) = self.stdlib.lookup(module, field)
        {
            let module = &stdlib_fn.module.to_owned();
            let stdlib_params_src = stdlib_fn.params.clone();
            let stdlib_ret_src = stdlib_fn.return_type.clone();
            let expected_param_count = stdlib_params_src.len();
            let variadic = stdlib_fn.is_variadic();
            let display = format!("{module}.{field}");
            let liftable = Lift::supports(module, field);
            let mut lift = Lift::default();
            self.record_dispatch(callee.id, module, field, callee.span, true, None);
            self.unused.used_names.insert(module.clone());

            // Instantiate the stdlib signature: turn `Generic(id)` into fresh
            // `Unbound` vars so each call site specializes independently.
            let (mut inst_params, mut inst_ret) = hydrator::instantiate_signature(
                &stdlib_params_src,
                &stdlib_ret_src,
                &mut self.next_var,
            );
            self.specialize_stdlib_type_args(&display, type_args, &inst_ret, span);
            // Comparator factories receive their input from the surrounding
            // sort/composition before their nested selector lambdas are checked.
            if (module == "Compare"
                || (field == "empty" && matches!(module.as_str(), "Map" | "Set")))
                && let Some(expected) = self.ctx.expected_type.clone()
            {
                self.unify_stdlib_argument(&inst_ret, &expected);
            }

            // Two-pass argument checking: first check non-arrow args (they
            // carry concrete types that unify into the fresh vars), then
            // check arrow args with lambda_param_hints set — by that point
            // the vars are bound, so hints carry concrete types.

            // Pass 1: check non-arrow args and unify each with the matching param.
            let mut non_arrow_args: Vec<(usize, Type, Span)> = Vec::new();
            for (i, arg) in args.iter().enumerate() {
                let (Arg::Positional(e) | Arg::Named { value: e, .. }) = arg;
                if !is_hole(arg) && !matches!(e.kind, ExprKind::Arrow { .. }) {
                    let actual_ty = self.check_stdlib_value(e, inst_params.get(i));
                    if i == 0 {
                        self.check_stdlib_mutation_receiver(module, field, &actual_ty, e.span);
                    }
                    let actual_ty = if liftable {
                        self.lift_argument(&mut lift, i, actual_ty, inst_params.get(i), e.span)
                    } else {
                        actual_ty
                    };
                    if let Some(param_ty) = inst_params.get_mut(i) {
                        self.widen_nullable_fallback(
                            &display,
                            i,
                            param_ty,
                            &mut inst_ret,
                            &actual_ty,
                        );
                        self.unify_stdlib_argument(param_ty, &actual_ty);
                    }
                    non_arrow_args.push((i, actual_ty, e.span));
                }
            }
            self.specialize_mutation_call(
                module,
                field,
                &non_arrow_args,
                &mut inst_params,
                &mut inst_ret,
            );

            // Validate non-arrow args against the now-resolved param types.
            for &(i, ref actual_ty, arg_span) in &non_arrow_args {
                if let Some(param_ty) = inst_params.get(i) {
                    let resolved_param = param_ty.deep_resolved();
                    if !self.stdlib_compatible(&resolved_param, actual_ty) {
                        let (msg, label) = self.type_mismatch_detail(&resolved_param, actual_ty);
                        self.emit_error(
                            format!("argument {} to `{display}`: {}", i + 1, msg),
                            arg_span,
                            ErrorCode::TypeMismatch,
                            label,
                        );
                    }
                }
            }

            let partial = args.iter().any(is_hole);
            // Pass 2: check arrow args with lambda_param_hints derived from the
            // resolved instantiated params.
            for (i, arg) in args.iter().enumerate() {
                let (Arg::Positional(e) | Arg::Named { value: e, .. }) = arg;
                if matches!(e.kind, ExprKind::Arrow { .. }) {
                    if let Some(inst_param) = inst_params.get(i)
                        && let Type::Function { params, .. } = inst_param.resolved()
                    {
                        self.ctx.lambda_param_hints = params.iter().map(|p| p.resolved()).collect();
                    }
                    let actual_ty = self.check_stdlib_value(e, inst_params.get(i));
                    let actual_ty = if liftable {
                        self.lift_argument(&mut lift, i, actual_ty, inst_params.get(i), e.span)
                    } else {
                        actual_ty
                    };
                    if module == "Compare" {
                        self.expr_types.resolution_mut().callback_hints.insert(e.id);
                    }
                    if partial {
                        self.expr_types.resolution_mut().callback_hints.insert(e.id);
                        if let Type::Function { params, .. } = &actual_ty
                            && params.iter().any(Type::is_undetermined)
                        {
                            self.emit_error_with_help(
                                format!("cannot infer callback input in partial application of `{display}`"),
                                e.span, ErrorCode::TypeMismatch, "missing callback input type",
                                "annotate the callback parameter or supply the collection directly",
                            );
                        }
                    }
                    if let Some(param_ty) = inst_params.get_mut(i) {
                        self.widen_nullable_fallback(
                            &display,
                            i,
                            param_ty,
                            &mut inst_ret,
                            &actual_ty,
                        );
                        self.unify_stdlib_argument(param_ty, &actual_ty);
                        if !self.stdlib_compatible(&param_ty.deep_resolved(), &actual_ty) {
                            let (msg, label) =
                                self.type_mismatch_detail(&param_ty.deep_resolved(), &actual_ty);
                            self.emit_error(
                                format!("argument {} to `{display}`: {msg}", i + 1),
                                e.span,
                                ErrorCode::TypeMismatch,
                                label,
                            );
                        }
                    }
                    self.ctx.lambda_param_hints.clear();
                }
            }

            // Every argument goes through exactly one of the two passes, so
            // `args.len()` is what the call supplies.
            self.check_stdlib_arity(
                &display,
                expected_param_count,
                args.len(),
                variadic,
                span,
                "wrong number of arguments",
            );

            if field == "eq" && matches!(module.as_str(), "Array" | "Map" | "Set") {
                self.expr_types.insert(
                    callee.id,
                    Arc::new(Type::Function {
                        required_params: inst_params.len(),
                        params: inst_params.clone(),
                        return_type: Arc::new(Type::Bool),
                    }),
                );
            }
            if module == "Option" && field == "unwrapOrDefault" {
                self.validate_struct_default(&inst_ret.deep_resolved(), span);
            }
            if partial {
                let params: Vec<_> = args
                    .iter()
                    .zip(&inst_params)
                    .filter(|(arg, _)| is_hole(arg))
                    .map(|(_, p)| p.deep_resolved())
                    .collect();
                let result = self.resolve_stdlib_return(&display, &inst_ret, false, span);
                let output = self.lifted_result(callee.id, lift, result);
                // The enclosing expression is a function, not the promised
                // value that will be created when its holes are supplied.
                if let Type::Promise(inner) = &output {
                    self.check_async_option_payload(inner, span);
                }
                return Type::Function {
                    required_params: params.len(),
                    params,
                    return_type: Arc::new(output),
                };
            }
            if display == "Result.orThrow"
                && args.len() == 1
                && let Some(input) = inst_params.first()
            {
                self.check_unmapped_or_throw(&input.deep_resolved(), span);
            }
            let null_only = non_arrow_args.first().is_some_and(|(_, ty, _)| {
                matches!(self.normalize_nullable_type(ty, 0), Type::Null)
            });
            let result = self.resolve_stdlib_return(&display, &inst_ret, null_only, span);
            return self.lifted_result(callee.id, lift, result);
        }

        // Save pipe context before checking callee (which would consume it)
        let piped_ty = self.ctx.pipe_input_type.take();
        let piped_literal = self.ctx.pipe_input_literal.take();
        let piped_ty_was_none = piped_ty.is_none();

        // Infer lambda param type from piped array element type
        if let Some(ref piped) = piped_ty
            && let Type::Array(elem_ty) = piped
        {
            self.ctx.lambda_param_hints = vec![(**elem_ty).clone()];
        }

        // Detect placeholder args for partial application. Each `_` becomes
        // a parameter of the resulting function in left-to-right order —
        // `add3(_, 5, _)` lowers to `(a, c) => add3(a, 5, c)`.
        let has_placeholder = args.iter().any(is_hole);

        let callee_ty = if let Some(method) = method {
            method.signature.clone()
        } else {
            self.ctx
                .checked_pipe_callee
                .take_if(|(id, _)| *id == callee.id)
                .map_or_else(|| self.check_expr_with_expected(callee, None), |(_, ty)| ty)
        };
        let callee_ty = if callee.has_optional_chain() {
            self.optional_subject(&callee_ty)
        } else {
            callee_ty
        };
        let callee_ty = Self::overload_header(&callee_ty).unwrap_or(callee_ty);
        let callee_ty = self.specialize_native_invocation(callee, args, callee_ty);
        let target = Self::call_target(callee);
        let context_declared = match (method, &target.kind) {
            (Some(method), _) => Some(method.generics.as_slice()),
            (None, ExprKind::Identifier(name)) if !self.env.has_local_binding(name) => {
                self.imported_fn_type_params.get(name).map(Vec::as_slice)
            }
            _ => None,
        };
        let active = &self.active_type_params;
        let argument_context =
            hydrator::instantiate_preserving(&callee_ty, &mut self.next_var, &|id| {
                active.values().any(|ty| ty.var_id() == Some(id))
                    && !context_declared
                        .is_some_and(|binders| binders.iter().any(|ty| ty.var_id() == Some(id)))
            });
        let context_offset =
            usize::from(receiver.is_some()) + usize::from(!piped_ty_was_none && !has_placeholder);
        // Pass 1: check non-arrow args now. Arrow args are deferred (marked
        // with `Type::Unknown`) until the callee's parameter types are known
        // so lambda-param hints can flow in. Without this, a destructured
        // lambda param resolves to a fresh type var and its body comes back
        // as `unknown` (#1204).
        let mut arg_types: Vec<Type> = args
            .iter()
            .enumerate()
            .map(|(index, arg)| match arg {
                Arg::Positional(e) | Arg::Named { value: e, .. } => {
                    if matches!(e.kind, ExprKind::Arrow { .. }) {
                        Type::Unknown
                    } else {
                        let slot = match arg {
                            Arg::Positional(_) => Some(index + context_offset),
                            Arg::Named { label, .. } if method.is_some() => {
                                method.and_then(|m| m.names.iter().position(|name| name == label))
                            }
                            Arg::Named { label, .. } => match &target.kind {
                                ExprKind::Identifier(name) => self
                                    .fn_param_names
                                    .get(name)
                                    .and_then(|names| names.iter().position(|name| name == label)),
                                _ => None,
                            },
                        };
                        let expected = match &argument_context {
                            Type::Function { params, .. } => {
                                slot.and_then(|slot| params.get(slot)).cloned()
                            }
                            _ => None,
                        };
                        let actual = self.check_expr_with_expected(e, expected);
                        self.specialize_callback(actual)
                    }
                }
            })
            .collect();
        self.ctx.lambda_param_hints.clear();

        // Prefer the overload TSRS checked at this exact handler call.
        if method.is_none()
            && !(has_placeholder && piped_ty_was_none)
            && let ExprKind::Member { object, field } = &callee.kind
            && let Some(ty) =
                self.lookup_prefixed_chain_probe(Some(callee.id), "__chain_call_", object, field)
        {
            return ty;
        }

        // Handle piped value insertion
        if let Some(piped_ty) = piped_ty {
            if has_placeholder {
                let repeated_holes = args.iter().filter(|arg| is_hole(arg)).count() > 1;
                for (i, arg) in args.iter().enumerate() {
                    let is_placeholder = match arg {
                        Arg::Positional(e) | Arg::Named { value: e, .. } => {
                            matches!(e.kind, ExprKind::Placeholder)
                        }
                    };
                    if is_placeholder {
                        // TS may instantiate a const-generic hole as a tuple
                        // while another occurrence accepts an ordinary array.
                        // Keep the tuple context for its positions, but check
                        // homogeneous contents against each array slot.
                        arg_types[i] = match (&piped_ty, &argument_context) {
                            (Type::Tuple(elements), Type::Function { params, .. })
                                if repeated_holes && pipe_array_literal =>
                            {
                                match params.get(i) {
                                    Some(Type::Array(element))
                                        if elements.iter().all(|part| part == element.as_ref()) =>
                                    {
                                        Type::Array(element.clone())
                                    }
                                    _ => piped_ty.clone(),
                                }
                            }
                            _ => piped_ty.clone(),
                        };
                    }
                }
            } else {
                arg_types.insert(0, piped_ty);
            }
        }
        if let Some(receiver) = receiver {
            arg_types.insert(0, receiver);
        }

        // A static method has no receiver argument to select it by.
        if method.is_none()
            && let ExprKind::Identifier(name) = &callee.kind
            && let Some(entries) = self.for_block_overloads.get(name)
            && let [(receiver, _)] = entries.as_slice()
            && self.has_declared_signature(name)
            && !self
                .expr_types
                .resolution()
                .dispatch
                .contains_key(&callee.id)
        {
            let receiver = receiver.clone();
            self.record_dispatch(callee.id, &receiver, name, callee.span, false, None);
        }
        // For-block overload resolution: if callee is a for-block function with
        // multiple overloads, select the one matching the first argument's type
        let callee_ty = if method.is_none()
            && let ExprKind::Identifier(name) = &callee.kind
            && let Some(first_arg) = arg_types.first()
            && let Some(resolved) = self.resolve_for_block_overload(name, first_arg)
        {
            // Record the overload this call uses over the type `check_expr`
            // wrote for the callee. That type came from a bare `env.lookup`,
            // which holds the last registration of the name, so it can name
            // a different for-block from the one the call is checked
            // against. Codegen reads the recorded type to pick which
            // for-block function to emit, so the two must be the same one.
            self.record_overload_dispatch(callee.id, name, first_arg, callee.span);
            self.expr_types
                .insert(callee.id, std::sync::Arc::new(resolved.clone()));
            resolved
        } else {
            callee_ty
        };

        // Resolve type args eagerly for validation (catches unknown type names
        // even when the callee type is unknown/unresolved)
        let resolved_type_args: Vec<Type> =
            type_args.iter().map(|t| self.resolve_type(t)).collect();

        // Resolve Named types (e.g. type aliases like `type Handler = fn(...) -> ...`)
        // to their concrete types so function aliases are callable like bare functions.
        let callee_ty = if let Type::Named(_) = &callee_ty {
            self.resolve_type_to_concrete(&callee_ty)
        } else {
            callee_ty
        };
        let callee_ty = if let Some(header) = Self::overload_header(&callee_ty) {
            self.expr_types.insert(callee.id, Arc::new(callee_ty));
            header
        } else {
            callee_ty
        };

        // Instantiate the callee's generic type parameters (let-polymorphism):
        // each call site gets its own fresh `Unbound` vars for the callee's
        // `Generic` vars so multiple calls to a polymorphic function can use
        // different types without the first call fixing the second.
        let callable_declaration = self.callable_generic_metadata(&callee_ty);
        let declared = match (method, &target.kind) {
            (Some(method), _) => Some(method.generics.clone()),
            (None, ExprKind::Identifier(name)) if !self.env.has_local_binding(name) => {
                self.imported_fn_type_params.get(name).cloned()
            }
            _ => None,
        }
        .or_else(|| {
            callable_declaration
                .as_ref()
                .map(|(binders, _)| binders.clone())
        });
        let defaults = if let Some(method) = method {
            Some(method.defaults.clone())
        } else {
            callable_declaration
                .as_ref()
                .map(|(_, defaults)| defaults.clone())
                .or_else(|| {
                    if let ExprKind::Identifier(name) = &target.kind {
                        self.fn_generic_defaults.get(name).cloned()
                    } else {
                        None
                    }
                })
        };
        if let Some(declared) = &declared
            && resolved_type_args.len() > declared.len()
        {
            self.emit_error(
                "too many type arguments",
                span,
                ErrorCode::TypeMismatch,
                "supply only the declared generic parameters",
            );
        }
        let inference_templates = match &target.kind {
            ExprKind::Identifier(name) if method.is_none() => {
                self.fn_inference_params.get(name).cloned()
            }
            _ => None,
        };
        let constrained = declared.as_ref().is_some_and(|params| {
            params
                .iter()
                .filter_map(Type::var_id)
                .any(|id| self.generic_constraints.contains_key(&id))
        });
        let mut invocation_constraints = Vec::new();
        let mut invocation_inference = None;
        let mut invocation_defaults = Vec::new();
        let callee_ty = if matches!(callee_ty, Type::Function { .. })
            && (!resolved_type_args.is_empty()
                // TypeScript otherwise infers from the last overload only.
                || arg_types.iter().any(|ty| ty.overload_signatures().is_some())
                || constrained
                || callable_declaration.is_some()
                || inference_templates.is_some()
                || defaults
                    .as_ref()
                    .is_some_and(|defaults| defaults.iter().any(Option::is_some)))
            && !self.foreign_calls.contains_key(&callee.id)
            && declared.as_ref().is_some_and(|params| !params.is_empty())
        {
            let mut substitutions: HashMap<_, _> = declared
                .as_ref()
                .into_iter()
                .flatten()
                .filter_map(Type::var_id)
                .zip(resolved_type_args.iter().cloned())
                .collect();
            let mut trailing = Vec::new();
            let mut remaining_explicit = resolved_type_args
                .iter()
                .skip(declared.as_ref().map_or(0, Vec::len));
            // Instantiate once, retaining the shared inference variables so the
            // typed call can emit the missing trailing type arguments.
            if let Some(declared) = &declared {
                for param in declared.iter().skip(resolved_type_args.len()) {
                    if let Some(id) = param.var_id() {
                        let fresh = Type::unbound(self.next_var);
                        self.next_var += 1;
                        trailing.push(fresh.clone());
                        substitutions.insert(id, fresh);
                    }
                }
            }
            if let (Some(declared), Some(defaults)) = (&declared, &defaults) {
                for (parameter, default) in
                    declared.iter().zip(defaults).skip(resolved_type_args.len())
                {
                    if let (Some(id), Some(default)) = (parameter.var_id(), default) {
                        let default = super::type_var::map_children(default, &mut |ty| {
                            ty.var_id().and_then(|id| substitutions.get(&id).cloned())
                        });
                        invocation_defaults.push((substitutions[&id].clone(), default));
                    }
                }
            }
            if let Some(declared) = &declared {
                for parameter in declared {
                    if let Some(id) = parameter.var_id()
                        && let Some(bounds) = self.generic_constraints.get(&id)
                    {
                        for bound in bounds {
                            let bound = super::type_var::map_children(bound, &mut |ty| {
                                ty.var_id().and_then(|id| substitutions.get(&id).cloned())
                            });
                            invocation_constraints.push((substitutions[&id].clone(), bound));
                        }
                    }
                }
            }
            let signature = super::type_var::map_children(&callee_ty, &mut |ty| {
                if !ty.is_generic_var() {
                    return None;
                }
                let id = ty.var_id().expect("generic variable");
                if !substitutions.contains_key(&id)
                    && self
                        .active_type_params
                        .values()
                        .any(|outer| outer.var_id() == Some(id))
                {
                    return Some(ty.clone());
                }
                Some(
                    substitutions
                        .entry(id)
                        .or_insert_with(|| {
                            if let Some(explicit) = remaining_explicit.next() {
                                return explicit.clone();
                            }
                            let fresh = Type::unbound(self.next_var);
                            self.next_var += 1;
                            trailing.push(fresh.clone());
                            fresh
                        })
                        .clone(),
                )
            });
            invocation_inference = inference_templates.as_ref().map(|templates| {
                templates
                    .iter()
                    .map(|template| {
                        template.as_ref().map(|template| {
                            super::type_var::map_children(template, &mut |ty| {
                                ty.var_id().and_then(|id| substitutions.get(&id).cloned())
                            })
                        })
                    })
                    .collect::<Vec<_>>()
            });
            if !trailing.is_empty() {
                self.expr_types.resolution_mut().pending_type_args.insert(
                    callee.id,
                    (span, trailing, self.ctx.current_function.clone()),
                );
            }
            signature
        } else {
            let active = &self.active_type_params;
            hydrator::instantiate_preserving(&callee_ty, &mut self.next_var, &|id| {
                active.values().any(|ty| ty.var_id() == Some(id))
                    && !declared
                        .as_ref()
                        .is_some_and(|binders| binders.iter().any(|ty| ty.var_id() == Some(id)))
            })
        };

        match callee_ty {
            Type::Function {
                mut params,
                return_type,
                required_params: mut type_required_params,
            } => {
                let callee_name = match &target.kind {
                    ExprKind::Identifier(name) => name.as_str(),
                    ExprKind::Member { field, .. } if method.is_some() => field.as_str(),
                    _ => "<anonymous>",
                };
                if let Some(result) = self.resolve_explicit_overload(
                    callee_name,
                    callee.id,
                    args,
                    &arg_types,
                    context_offset,
                    span,
                    &resolved_type_args,
                ) {
                    return result;
                }
                let mut spread_slots = args.iter().enumerate().filter_map(|(index, arg)| {
                    matches!(arg, Arg::Positional(expr) if matches!(expr.kind, ExprKind::Spread(_)))
                        .then_some(index + context_offset)
                });
                let first_spread = spread_slots.next();
                let multiple_spreads = spread_slots.next().is_some();
                if let Some(rest) = params.last().and_then(Type::rest_tuple).cloned() {
                    let rest = rest.resolved();
                    params.pop();
                    let fixed = params.len();
                    if first_spread == Some(fixed)
                        && !multiple_spreads
                        && arg_types.len() == fixed + 1
                    {
                        // The final spread supplies the entire rest tuple, not
                        // one element. Keep its identity even when it is generic.
                        let source = &arg_types[fixed];
                        let _ = unify::unify(&rest, source);
                        if !self
                            .record_types_compatible(&rest.deep_resolved(), &source.deep_resolved())
                        {
                            self.emit_error(
                                format!(
                                    "forwarded rest tuple: expected `{rest}`, found `{source}`"
                                ),
                                span,
                                ErrorCode::TypeMismatch,
                                "the spread must satisfy the complete rest tuple",
                            );
                        }
                        params.push(rest);
                        type_required_params = fixed + 1;
                    } else if first_spread.is_some() {
                        self.emit_error(
                            "spread arguments must supply the complete trailing rest tuple",
                            span,
                            ErrorCode::TypeMismatch,
                            "pass fixed arguments before one final tuple spread",
                        );
                        return Type::Error;
                    } else {
                        match rest {
                            Type::Tuple(elements) => {
                                type_required_params = fixed
                                    + elements
                                        .iter()
                                        .take_while(|element| {
                                            element.tuple_slot_payload().is_none()
                                        })
                                        .count();
                                params.extend(elements.into_iter().map(|element| {
                                    element.tuple_slot_payload().cloned().unwrap_or(element)
                                }));
                            }
                            Type::Array(element) => {
                                params.resize(arg_types.len().max(fixed), element.as_ref().clone());
                                type_required_params = type_required_params.min(fixed);
                            }
                            _ => {
                                self.emit_error("cannot determine forwarded argument tuple", span,
                                    ErrorCode::TypeMismatch, "constrain and infer the rest parameter as an argument tuple or array");
                            }
                        }
                    }
                } else if first_spread.is_some() {
                    self.emit_error(
                        "spread call requires a rest callable",
                        span,
                        ErrorCode::TypeMismatch,
                        "the callable must declare a trailing rest tuple",
                    );
                    return Type::Error;
                }
                // Native signatures describe this invocation, not the import's
                // first use (which may have supplied no rest arguments).
                let call_variadic = self.foreign_calls.get(&callee.id).map(|raw| {
                    // Foreign calls carry their own rest metadata.
                    matches!(raw, interop::TsType::Function { params, .. }
                        if params.last().is_some_and(|p| matches!(p.ty, interop::TsType::Rest(_))))
                });
                let call_variadic = call_variadic.or_else(|| {
                    let ExprKind::Member { object, field } = &callee.kind else {
                        return None;
                    };
                    (matches!(field.as_str(), "push" | "unshift" | "splice")
                        && self
                            .expr_types
                            .get(&object.id)
                            .is_some_and(|ty| matches!(ty.without_readonly(), Type::Array(_))))
                    .then_some(true)
                });
                if method.is_none()
                    && call_variadic.unwrap_or_else(|| {
                        self.env.lookup_def_span(callee_name).is_some_and(|span| {
                            self.expr_types.resolution().variadic.contains(&span)
                        })
                    })
                    && let Some(element) = params.pop()
                    && arg_types.len() > params.len()
                {
                    // Expand the same instantiated variable, not a fresh one per element.
                    params.resize(arg_types.len(), element);
                }

                let declared_signature = self.has_declared_signature(callee_name);
                let return_type = if method.is_none()
                    && !(self.dispatch_functions.is_empty() && self.imported_dispatch.is_empty())
                {
                    self.dispatch_result(callee_name, args, &arg_types, context_offset)
                        .unwrap_or(return_type)
                } else {
                    return_type
                };
                let required_params =
                    if method.is_none() && declared_signature && call_variadic.is_none() {
                        self.fn_required_params
                            .get(callee_name)
                            .copied()
                            .unwrap_or(type_required_params)
                    } else {
                        type_required_params
                    };

                // Slot-coverage validation: catches unknown labels,
                // positional-after-named, duplicate coverage (same slot
                // filled by both position and name, or two named args
                // with the same label), and missing required slots that
                // the raw arity check would miss when a later slot is
                // supplied by name.
                // Pipe calls pre-fill slot 0 with the piped value, so
                // the user's positional args start filling from slot 1.
                let piped_prefix = context_offset;
                let slot_check_ran = method.is_some()
                    || (declared_signature && self.fn_param_names.contains_key(callee_name));
                if slot_check_ran {
                    self.validate_arg_slots(
                        (callee.id, callee_name),
                        method.map(|m| m.names.as_slice()),
                        required_params,
                        args,
                        piped_prefix,
                        span,
                    );
                }

                // Slot-check owns the missing-required path; the arity
                // check handles the upper bound and positional-only too-few.
                let too_many = arg_types.len() > params.len();
                let too_few = !slot_check_ran && arg_types.len() < required_params;
                if too_many {
                    self.emit_error_with_help(
                        format!(
                            "`{callee_name}` expects at most {} argument{}, found {}",
                            params.len(),
                            if params.len() == 1 { "" } else { "s" },
                            arg_types.len()
                        ),
                        span,
                        ErrorCode::TypeMismatch,
                        "too many arguments",
                        crate::suggestions::arity_help(params.len(), arg_types.len()),
                    );
                } else if too_few {
                    let expected_msg = if required_params == params.len() {
                        format!(
                            "{} argument{}",
                            params.len(),
                            if params.len() == 1 { "" } else { "s" }
                        )
                    } else {
                        format!("{} to {} arguments", required_params, params.len())
                    };
                    self.emit_error_with_help(
                        format!(
                            "`{callee_name}` expects {expected_msg}, found {}",
                            arg_types.len()
                        ),
                        span,
                        ErrorCode::TypeMismatch,
                        "wrong number of arguments",
                        crate::suggestions::arity_help(required_params, arg_types.len()),
                    );
                }

                let param_offset = piped_prefix;
                let source_slots = if args.iter().any(|arg| matches!(arg, Arg::Named { .. })) {
                    self.argument_slots.get(&callee.id).map(|slots| {
                        let mut indices = (0..arg_types.len()).collect::<Vec<_>>();
                        for (slot, arg) in slots.iter().enumerate() {
                            if let crate::hir::Argument::Source(index) = arg {
                                indices[index + param_offset] = slot;
                            }
                        }
                        indices
                    })
                } else {
                    None
                };
                let param_at =
                    |i: usize| params.get(source_slots.as_ref().map_or(i, |slots| slots[i]));
                let inference_param_at = |i: usize| {
                    let slot = source_slots.as_ref().map_or(i, |slots| slots[i]);
                    invocation_inference
                        .as_ref()
                        .and_then(|templates| templates.get(slot))
                        .and_then(Option::as_ref)
                        .or_else(|| params.get(slot))
                };
                // Refine all supplied arguments before ordinary/partial checking
                // and generic inference. Pipe holes carry the input's evidence.
                for (index, actual) in arg_types.iter_mut().enumerate() {
                    let Some(expected) = param_at(index) else {
                        continue;
                    };
                    let expected = self.resolve_type_to_concrete(expected);
                    if !expected.has_string_literal_constraint()
                        && !matches!((&expected, &*actual), (Type::TsUnion(_), Type::Record(_)))
                    {
                        continue;
                    }
                    let source = index.checked_sub(param_offset).and_then(|i| args.get(i));
                    if (index < param_offset || source.is_some_and(is_hole))
                        && let Some(value) = &piped_literal
                    {
                        *actual = Type::StringLiteral(value.clone());
                    } else if let Some(Arg::Positional(expr) | Arg::Named { value: expr, .. }) =
                        source
                    {
                        *actual = self.refine_literal_result(expr, actual.clone());
                    }
                }
                // Resolve generics
                let generic_params = Self::collect_generic_params(&params, &return_type);
                let return_type = if !generic_params.is_empty() {
                    let substitutions = if !resolved_type_args.is_empty() {
                        generic_params
                            .into_iter()
                            .zip(resolved_type_args.iter().cloned())
                            .collect()
                    } else {
                        Self::infer_generic_params(&generic_params, param_at, &arg_types)
                    };
                    if substitutions.is_empty() {
                        return_type.as_ref().clone()
                    } else {
                        Self::substitute_generics(&return_type, &substitutions)
                    }
                } else {
                    return_type.as_ref().clone()
                };

                let partial = has_placeholder && piped_ty_was_none;
                let is_partial_hole = |i: usize| {
                    partial
                        && i.checked_sub(param_offset)
                            .and_then(|i| args.get(i))
                            .is_some_and(is_hole)
                };
                {
                    // Bind the non-arrow evidence before checking callback bodies.
                    // Use parameter slots rather than source order for named args;
                    // piped inputs already occupy their corresponding arg_types slot.
                    for (i, arg_ty) in arg_types.iter().enumerate() {
                        let deferred = i
                            .checked_sub(param_offset)
                            .and_then(|index| args.get(index))
                            .is_some_and(|arg| {
                                let (Arg::Positional(e) | Arg::Named { value: e, .. }) = arg;
                                matches!(
                                    e.kind,
                                    ExprKind::Arrow { .. } | ExprKind::DotShorthand { .. }
                                )
                            });
                        if !deferred
                            && arg_ty.overload_signatures().is_none()
                            && !is_partial_hole(i)
                            && let Some(param_ty) = inference_param_at(i)
                        {
                            let _ = unify::unify(param_ty, arg_ty);
                        }
                    }

                    // Resolve dot shorthand args against expected function params.
                    // `.field` becomes `(x) => x.field` when the expected param is a function.
                    // When a piped arg is prepended, args are offset by 1 in arg_types/params.
                    for (i, arg) in args.iter().enumerate() {
                        let e = match arg {
                            Arg::Positional(e) | Arg::Named { value: e, .. } => e,
                        };
                        if let ExprKind::DotShorthand { field, predicate } = &e.kind
                            && let Some(Type::Function {
                                params: fn_params, ..
                            }) = param_at(i + param_offset)
                            && let Some(self_ty) = fn_params.first()
                        {
                            if partial {
                                self.expr_types.resolution_mut().callback_hints.insert(e.id);
                            }
                            let field_ty =
                                self.resolve_member_type(&self_ty.deep_resolved(), field, e.span);
                            let resolved_ret =
                                self.check_shorthand_body(field_ty, predicate, e.span);
                            let resolved = Type::Function {
                                params: fn_params.iter().map(Type::deep_resolved).collect(),
                                return_type: Arc::new(resolved_ret),
                                required_params: fn_params.len(),
                            };
                            if let Some(expected) = inference_param_at(i + param_offset) {
                                let _ = unify::unify(expected, &resolved);
                            }
                            self.expr_types
                                .insert(e.id, std::sync::Arc::new(resolved.clone()));
                            arg_types[i + param_offset] = resolved;
                        }
                    }

                    // Prefer callbacks whose input types are known. Each result can
                    // unlock another callback, regardless of source or parameter order.
                    // If there is a cycle, check in source order for diagnostics.
                    let mut callbacks = args.iter().enumerate().filter_map(|(i, arg)| {
                        let (Arg::Positional(e) | Arg::Named { value: e, .. }) = arg;
                        matches!(e.kind, ExprKind::Arrow { .. }).then_some((i + param_offset, e))
                    });
                    let first = callbacks.next();
                    let mut pending = Vec::new();
                    if let Some(second) = callbacks.next() {
                        pending.extend(first);
                        pending.push(second);
                        pending.extend(callbacks);
                    }
                    let mut single = first.filter(|_| pending.is_empty());
                    let mut last_slot = 0;
                    while let Some((idx, e)) = single.take().or_else(|| {
                        if pending.is_empty() {
                            return None;
                        }
                        let ready = pending.iter().position(|(idx, _)| {
                            !matches!(param_at(*idx), Some(Type::Function { params, .. })
                                if params.iter().any(|ty| super::type_var::any_nested(ty, &Type::is_undetermined)))
                        });
                        Some(pending.remove(ready.unwrap_or(0)))
                    }) {
                        let slot = source_slots.as_ref().map_or(idx, |slots| slots[idx]);
                        if partial || slot < last_slot {
                            // Captured callbacks live outside the call's TS context.
                            // Ordinary calls infer left-to-right in emitted slot order.
                            self.expr_types.resolution_mut().callback_hints.insert(e.id);
                        }
                        last_slot = last_slot.max(slot);
                        if let Some(param_ty) = param_at(idx)
                            && let Type::Function {
                                params: fn_params, ..
                            } = param_ty.resolved()
                        {
                            self.ctx.lambda_param_hints =
                                fn_params.iter().map(|p| p.resolved()).collect();
                        }
                        let actual_ty = self.check_expr_with_expected(e, param_at(idx).cloned());
                        self.ctx.lambda_param_hints.clear();
                        // A callback's result can constrain a later callback's input.
                        // Keep the final compatibility check: failed unification
                        // must still report incompatible annotations or returns.
                        if let Some(param_ty) = inference_param_at(idx) {
                            let _ = unify::unify(param_ty, &actual_ty);
                        }
                        if !pending.is_empty()
                            && matches!(&actual_ty, Type::Function { return_type, .. }
                                if matches!(return_type.as_ref(), Type::Tuple(_)))
                            && let Some(Type::Function { return_type, .. }) = param_at(idx)
                            && pending.iter().any(|(next, _)| {
                                matches!(param_at(*next), Some(Type::Function { params, .. })
                                    if params.iter().any(|input| Self::shares_inference_variable(return_type, input)))
                            })
                        {
                            self.expr_types.resolution_mut().callback_hints.insert(e.id);
                        }
                        if idx < arg_types.len() {
                            arg_types[idx] = actual_ty;
                        }
                    }

                    // A later argument can determine the callback's input type.
                    // Select an arm only after collecting that evidence, without
                    // allowing a failed trial to bind the caller's variables.
                    for (i, actual) in arg_types.iter_mut().enumerate() {
                        let Some(arms) = actual.overload_signatures() else {
                            continue;
                        };
                        let Some(expected @ Type::Function { .. }) = inference_param_at(i) else {
                            continue;
                        };
                        let expected = expected.deep_resolved();
                        for arm in arms {
                            let mut fresh = HashMap::new();
                            let trial = super::type_var::map_children(&expected, &mut |ty| {
                                if !ty.is_unbound() {
                                    return None;
                                }
                                Some(
                                    fresh
                                        .entry(ty.var_id()?)
                                        .or_insert_with(|| {
                                            let ty = Type::unbound(self.next_var);
                                            self.next_var += 1;
                                            ty
                                        })
                                        .clone(),
                                )
                            });
                            let candidate = self.specialize_callback(arm.clone());
                            let _ = unify::unify(&trial, &candidate);
                            if self.types_compatible(
                                &trial.deep_resolved(),
                                &candidate.deep_resolved(),
                            ) {
                                *actual = candidate.deep_resolved();
                                break;
                            }
                        }
                    }

                    // Normal call: unify each arg with its param so the callee's
                    // instantiated type vars pick up the arg types, then check.
                    let pairs = arg_types
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| !is_partial_hole(*i))
                        .filter_map(|(i, arg)| param_at(i).map(|param| (i, arg, param)));
                    for (i, arg_ty, _) in pairs.clone() {
                        let param_ty = inference_param_at(i).expect("known parameter");
                        let evidence = self.nullable_argument_evidence(param_ty, arg_ty);
                        let _ = unify::unify(param_ty, &evidence);
                    }
                    // Defaults supply missing solutions, not inference evidence.
                    for (variable, default) in &invocation_defaults {
                        if variable.resolved().is_undetermined() {
                            let _ = unify::unify(variable, &default.deep_resolved());
                        }
                    }
                    for (variable, bound) in &invocation_constraints {
                        let actual = variable.deep_resolved();
                        let bound = bound.deep_resolved();
                        if actual.is_undetermined() {
                            let _ = unify::unify(variable, &bound);
                        } else if !self.generic_bound_satisfied(&bound, &actual) {
                            self.emit_error_with_help(
                                format!(
                                    "type argument `{actual}` does not satisfy constraint `{bound}`"
                                ),
                                span,
                                ErrorCode::TypeMismatch,
                                "generic constraint is not satisfied",
                                "pass a type satisfying the declared constraint",
                            );
                        }
                    }
                    for (i, arg_ty, param_ty) in pairs.clone() {
                        let slot = source_slots.as_ref().map_or(i, |slots| slots[i]);
                        let argument_span = i
                            .checked_sub(param_offset)
                            .and_then(|index| args.get(index))
                            .map_or(span, |arg| match arg {
                                Arg::Positional(expr) | Arg::Named { value: expr, .. } => expr.span,
                            });
                        self.check_native_required_fields(callee, slot, arg_ty, argument_span);
                        let resolved_param = param_ty.deep_resolved();
                        let refined_arg = if resolved_param.has_string_literal_constraint() {
                            i.checked_sub(param_offset)
                                .and_then(|index| args.get(index))
                                .map(|arg| {
                                    self.refine_literal_result(
                                        crate::lowering::value(arg),
                                        arg_ty.clone(),
                                    )
                                })
                        } else {
                            None
                        };
                        let arg_ty = refined_arg.as_ref().unwrap_or(arg_ty);
                        let wrong_owner = slot == 0
                            && method.is_some_and(|m| m.takes_self())
                            && !arg_ty.is_undetermined()
                            && super::dispatch::receiver_name(&resolved_param)
                                != super::dispatch::receiver_name(arg_ty);
                        if wrong_owner || !self.types_compatible(&resolved_param, arg_ty)
                            && !((self.expr_types.resolution().foreign_types.contains_key(&callee.id)
                                || self.foreign_calls.contains_key(&callee.id)
                                || matches!(&callee.kind, ExprKind::Member { object, .. }
                                    if self.foreign_calls.contains_key(&object.id)))
                                && self.native_argument_compatible(
                                    &resolved_param,
                                    arg_ty,
                                    i.checked_sub(param_offset)
                                        .and_then(|index| args.get(index))
                                        .map(|arg| match arg {
                                            Arg::Positional(expr)
                                            | Arg::Named { value: expr, .. } => expr,
                                        }),
                                    self.foreign_calls.contains_key(&callee.id)
                                        || matches!(&callee.kind, ExprKind::Member { object, .. }
                                            if self.foreign_calls.contains_key(&object.id)),
                                ))
                        {
                            let (msg, label) = self.type_mismatch_detail(&resolved_param, arg_ty);
                            let conflicting = self.conflicting_inference_variable(param_ty, arg_ty);
                            let origin = pairs.clone().find_map(|(previous, actual, expected)| {
                                if previous == i
                                    || !conflicting.as_ref().is_some_and(|variable| Self::shares_inference_variable(variable, expected))
                                    || super::type_var::any_nested(actual, &|ty| {
                                        matches!(ty, Type::Unknown | Type::Error | Type::Var(_))
                                    })
                                    || !self.types_compatible(&expected.deep_resolved(), actual)
                                {
                                    return None;
                                }
                                let argument = previous.checked_sub(param_offset)
                                    .and_then(|index| args.get(index))?;
                                let (Arg::Positional(expr) | Arg::Named { value: expr, .. }) = argument;
                                // Ordinary arguments establish callback context even when
                                // they appear later in source order. Contextual callbacks
                                // themselves cannot establish an independent origin.
                                if matches!(expr.kind, ExprKind::Arrow { .. } | ExprKind::DotShorthand { .. }) {
                                    return None;
                                }
                                let location = expr.span;
                                Some(format!(
                                    "argument {} at {}:{} constrains a shared type variable with `{actual}`; pass arguments satisfying the same inferred type",
                                    previous + 1, location.line, location.column
                                ))
                            });
                            let help = if matches!(&resolved_param, Type::Tuple(_))
                                && matches!(arg_ty.deep_resolved(), Type::Array(_))
                            {
                                "use a tuple literal such as `(first, second)` instead of an array; fixed tuple parameters require exactly their declared number of elements"
                            } else {
                                "pass a value of the parameter's expected type"
                            };
                            self.emit_error_with_help(
                                format!("argument {} to `{callee_name}`: {}", i + 1, msg),
                                i.checked_sub(param_offset)
                                    .and_then(|index| args.get(index))
                                    .map_or(span, |arg| match arg {
                                        Arg::Positional(e) | Arg::Named { value: e, .. } => e.span,
                                    }),
                                ErrorCode::TypeMismatch,
                                label,
                                origin.as_deref().unwrap_or(help),
                            );
                        }
                    }
                    self.expr_types.insert(
                        callee.id,
                        Arc::new(Type::Function {
                            params: params.iter().map(Type::deep_resolved).collect(),
                            return_type: Arc::new(return_type.deep_resolved()),
                            required_params: type_required_params,
                        }),
                    );
                    if partial {
                        let holes: Vec<_> = args
                            .iter()
                            .enumerate()
                            .filter(|(_, arg)| is_hole(arg))
                            .filter_map(|(i, _)| {
                                param_at(i + param_offset).map(Type::deep_resolved)
                            })
                            .collect();
                        Type::Function {
                            required_params: holes.len(),
                            params: holes,
                            return_type: Arc::new(return_type.deep_resolved()),
                        }
                    } else {
                        return_type.deep_resolved()
                    }
                }
            }
            // Foreign member access (chained call on opaque npm type like
            // `db.insert(snippets).values`): preserve Foreign so chaining works.
            Type::Foreign { .. } if matches!(callee.kind, ExprKind::Member { .. }) => {
                self.check_args_unchecked(args);
                Type::foreign("_")
            }
            // Standalone Foreign identifier (npm import without type info):
            // argument types can't be validated. Warn so users know to add .d.ts types.
            // Returns Error to suppress cascading — the warning was already emitted.
            Type::Foreign {
                name: foreign_name, ..
            } => {
                self.check_args_unchecked(args);
                self.emit_warning_with_help(
                    format!("`{foreign_name}` has unknown type - arguments are not type-checked"),
                    span,
                    ErrorCode::UncheckedForeignArguments,
                    "type could not be resolved",
                    "check that the import source has type declarations",
                );
                Type::Error
            }
            Type::Error => {
                // Error already emitted upstream — suppress cascading diagnostics
                let failed_foreign = self.is_failed_foreign_callee(callee);
                let previous =
                    std::mem::replace(&mut self.failed_foreign_argument_context, failed_foreign);
                self.check_args_unchecked(args);
                self.failed_foreign_argument_context = previous;
                Type::Error
            }
            Type::Unknown => {
                self.check_args_unchecked(args);
                let callee_name = match &callee.kind {
                    ExprKind::Identifier(name) => name.as_str(),
                    ExprKind::Member { field, .. } => field.as_str(),
                    _ => "<expression>",
                };
                self.emit_error_with_help(
                    format!("`{callee_name}` has unknown type - arguments are not type-checked"),
                    span,
                    ErrorCode::UncheckedArguments,
                    "type could not be resolved",
                    "ensure the value has a known callable type",
                );
                Type::Error
            }
            _ => {
                self.check_args_unchecked(args);
                self.emit_error(
                    format!("value of type `{callee_ty}` is not callable"),
                    span,
                    ErrorCode::NotCallable,
                    "not a function",
                );
                Type::Error
            }
        }
    }
    fn is_failed_foreign_callee(&self, callee: &Expr) -> bool {
        if !self.foreign_query_failed {
            return false;
        }
        match &callee.kind {
            ExprKind::Identifier(name) => self.npm_imports.contains(name),
            ExprKind::Member { object, .. } => self.is_failed_foreign_callee(object),
            ExprKind::Call { callee, .. } => self.is_failed_foreign_callee(callee),
            _ => false,
        }
    }

    /// Check argument expressions without validating types against parameters.
    fn check_args_unchecked(&mut self, args: &[Arg]) {
        for arg in args {
            match arg {
                Arg::Positional(e) | Arg::Named { value: e, .. } => {
                    self.check_expr_with_expected(e, None);
                }
            }
        }
    }

    /// Pin each call arg to a declared-param slot. Reports unknown
    /// labels, positional-after-named, duplicate coverage, and missing
    /// required slots. Caller must ensure `callee_name` is present in
    /// `fn_param_names`.
    fn validate_arg_slots(
        &mut self,
        (callee_id, callee_name): (ExprId, &str),
        scoped_names: Option<&[String]>,
        required_params: usize,
        args: &[Arg],
        piped_prefix: usize,
        call_span: Span,
    ) {
        let param_names = scoped_names
            .unwrap_or_else(|| &self.fn_param_names[callee_name])
            .to_vec();

        use crate::hir::Argument;
        let mut covered = vec![Argument::Default; param_names.len()];
        for slot in covered.iter_mut().take(piped_prefix) {
            *slot = Argument::Pipe;
        }
        let mut positional_index = piped_prefix;
        let mut hit_named = false;

        for (index, arg) in args.iter().enumerate() {
            match arg {
                Arg::Positional(e) => {
                    if hit_named {
                        let suggest = param_names
                            .get(positional_index)
                            .map(String::as_str)
                            .unwrap_or("...");
                        self.emit_error_with_help(
                            "positional argument after named argument",
                            e.span,
                            ErrorCode::TypeMismatch,
                            "positional args must precede named args",
                            format!(
                                "add the label `{suggest}`, or move this before the named args"
                            ),
                        );
                    } else if positional_index >= required_params
                        && positional_index < param_names.len()
                    {
                        let name = &param_names[positional_index];
                        self.emit_error_with_help(
                            format!(
                                "defaulted parameter `{name}` of `{callee_name}` must be passed by name"
                            ),
                            e.span,
                            ErrorCode::TypeMismatch,
                            "positional call for a defaulted parameter",
                            format!("write `{name}: ...` instead"),
                        );
                    }
                    if positional_index < covered.len() {
                        // Consume the slot even after an error so duplicate
                        // detection stays meaningful for later args.
                        covered[positional_index] = Argument::Source(index);
                    }
                    positional_index += 1;
                }
                Arg::Named { label, value } => {
                    hit_named = true;
                    let Some(slot) = param_names.iter().position(|n| n == label) else {
                        // Diagnose after collecting every occupied slot, including
                        // later named arguments, so a correction cannot duplicate one.
                        continue;
                    };
                    if covered[slot] != Argument::Default {
                        self.emit_error(
                            format!("parameter `{label}` of `{callee_name}` was already provided"),
                            value.span,
                            ErrorCode::DuplicateDefinition,
                            "duplicate argument",
                        );
                        continue;
                    }
                    covered[slot] = Argument::Source(index);
                }
            }
        }

        self.report_unfilled_slots(
            callee_name,
            &param_names,
            required_params,
            args,
            &covered,
            call_span,
        );
        self.argument_slots.insert(callee_id, covered);
    }

    fn report_unfilled_slots(
        &mut self,
        callee_name: &str,
        param_names: &[String],
        required_params: usize,
        args: &[Arg],
        covered: &[crate::hir::Argument],
        call_span: Span,
    ) {
        use crate::hir::Argument;

        for arg in args {
            let Arg::Named { label, value } = arg else {
                continue;
            };
            if param_names.iter().any(|name| name == label) {
                continue;
            }
            let available = || {
                param_names
                    .iter()
                    .zip(covered)
                    .filter(|(_, slot)| **slot == Argument::Default)
                    .map(|(name, _)| name.as_str())
            };
            let help = match crate::suggestions::spelling(label, available()) {
                crate::suggestions::Spelling::Unique(name) => {
                    format!("did you mean argument `{name}`? Rename the label, keeping its value")
                }
                crate::suggestions::Spelling::Ambiguous | crate::suggestions::Spelling::Absent => {
                    let labels = available()
                        .map(|name| format!("`{name}`"))
                        .collect::<Vec<_>>()
                        .join(", ");
                    if labels.is_empty() {
                        "all declared parameters are already supplied; check the callee and remove the extra argument only if its value is not needed".into()
                    } else {
                        format!("choose an unfilled parameter label: {labels}")
                    }
                }
            };
            self.emit_error_with_help(
                format!("unknown argument `{label}` in call to `{callee_name}`"),
                value.span,
                ErrorCode::UnknownField,
                format!("`{label}` is not a parameter of `{callee_name}`"),
                help,
            );
        }

        for (i, name) in param_names.iter().enumerate() {
            // Only omit a missing-slot diagnostic when an unknown label could
            // actually be its misspelling. Unrelated omissions remain actionable.
            let misspelled = covered[i] == Argument::Default
                && i < required_params
                && args.iter().any(|arg| {
                    matches!(arg, Arg::Named { label, .. }
                        if !param_names.iter().any(|name| name == label)
                            && crate::suggestions::spelling_candidate(label, name))
                });
            if !misspelled && covered[i] == Argument::Default && i < required_params {
                self.emit_error_with_help(
                    format!("missing required argument `{name}` in call to `{callee_name}`"),
                    call_span,
                    ErrorCode::TypeMismatch,
                    format!("parameter `{name}` was not provided"),
                    format!("provide `{name}: value` with the parameter's declared type; choose the value explicitly rather than inserting a placeholder"),
                );
            }
        }
    }

    fn check_boolean_operand(&mut self, ty: &Type, concrete: &Type, span: Span, op: &str) {
        if !concrete.is_boolean()
            && !matches!(
                concrete,
                Type::Unknown | Type::Error | Type::Var(_) | Type::Foreign { .. }
            )
        {
            self.emit_error_with_help(
                format!("expected boolean operand for `{op}`, found `{ty}`"),
                span,
                ErrorCode::TypeMismatch,
                "expected `boolean`",
                "use `match` for non-boolean conditional logic",
            );
        }
    }

    // ── Binary Expression Checking ───────────────────────────────

    fn check_binary(&mut self, left: &Expr, op: BinOp, right: &Expr, span: Span) -> Type {
        let left_ty = self.check_expr_with_expected(left, None);
        if op == BinOp::Is {
            if let Some(name) = crate::runtime_narrowing::target_name(right) {
                self.unused.used_names.insert(name.clone());
                if let Some(definition) = self.env.lookup_def_span(&name) {
                    self.references.record(definition, right.span);
                }
            }
            if self.runtime_test_type(right).is_none() {
                self.emit_error(
                    "type has no runtime identity",
                    right.span,
                    ErrorCode::TypeMismatch,
                    "use a primitive or a concrete class; use a codec for structural validation",
                );
            }
            return Type::Bool;
        }
        let expected = (matches!(op, BinOp::Eq | BinOp::NotEq)
            && (left_ty.is_result() || left_ty.is_option()))
        .then(|| left_ty.clone());
        let right_ty = if matches!(op, BinOp::And | BinOp::Or) {
            self.env.push_scope();
            self.narrow_null_condition(left, op == BinOp::And);
            let ty = self.check_expr_with_expected(right, expected);
            self.env.pop_scope();
            ty
        } else {
            self.check_expr_with_expected(right, expected)
        };
        self.check_binary_types(left_ty, op, &right_ty, left.span, right.span, span)
    }

    fn check_binary_types(
        &mut self,
        left_ty: Type,
        op: BinOp,
        right_ty: &Type,
        left_span: Span,
        right_span: Span,
        span: Span,
    ) -> Type {
        if matches!(op, BinOp::And | BinOp::Or) {
            for ty in [&left_ty, right_ty] {
                if ty.is_unbound() {
                    let _ = super::unify::unify(ty, &Type::Bool);
                }
            }
        }
        // Arithmetic provides concrete evidence for omitted parameter types.
        // Keep ordinary type validation below; only solve still-unbound inputs.
        match op {
            BinOp::Lt | BinOp::Gt | BinOp::LtEq | BinOp::GtEq => {
                for (ty, other) in [(&left_ty, right_ty), (right_ty, &left_ty)] {
                    if ty.is_unbound() {
                        let evidence = match other.resolved() {
                            Type::Number => Some(Type::Number),
                            Type::String | Type::StringLiteral(_) => Some(Type::String),
                            _ => None,
                        };
                        if let Some(evidence) = evidence {
                            let _ = super::unify::unify(ty, &evidence);
                        }
                    }
                }
            }
            BinOp::Add => {
                if matches!(left_ty.resolved(), Type::Number) && right_ty.is_unbound() {
                    let _ = super::unify::unify(right_ty, &Type::Number);
                }
                if matches!(right_ty.resolved(), Type::Number) && left_ty.is_unbound() {
                    let _ = super::unify::unify(&left_ty, &Type::Number);
                }
            }
            BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod => {
                for ty in [&left_ty, right_ty] {
                    if ty.is_unbound() {
                        let _ = super::unify::unify(ty, &Type::Number);
                    }
                }
            }
            _ => {}
        }
        let string_concat = op == BinOp::Add
            && [&left_ty, right_ty].into_iter().any(|ty| {
                let concrete = self.resolve_type_to_concrete(ty);
                matches!(concrete, Type::String | Type::StringLiteral(_))
                    || concrete.is_string_literal_union()
            });
        if left_ty.is_unbound() || right_ty.is_unbound() {
            self.inferred_input_requirements
                .push(InputRequirement::Operation {
                    left: left_ty.clone(),
                    right: right_ty.clone(),
                    string_concat,
                    op,
                    span,
                });
        } else {
            self.validate_binary_operands(&left_ty, op, right_ty, span);
        }

        match op {
            // Rule 8: == only between same types
            BinOp::Eq | BinOp::NotEq => {
                // Operand validation is shared with deferred inference above.
                Type::Bool
            }
            BinOp::Lt | BinOp::Gt | BinOp::LtEq | BinOp::GtEq => Type::Bool,
            BinOp::Is => Type::Bool,
            BinOp::And | BinOp::Or => {
                let op_str = if op == BinOp::And { "&&" } else { "||" };
                let left_concrete = self.resolve_type_to_concrete(&left_ty);
                let right_concrete = self.resolve_type_to_concrete(right_ty);
                self.check_boolean_operand(&left_ty, &left_concrete, left_span, op_str);
                self.check_boolean_operand(right_ty, &right_concrete, right_span, op_str);
                Type::Bool
            }
            BinOp::Add => {
                // Rule 12: String concat with + warning
                if string_concat {
                    self.emit_warning_with_help(
                        "use template literal instead of `+` for string concatenation",
                        span,
                        ErrorCode::TodoPlaceholder,
                        "prefer template literal",
                        "use `\"${a}${b}\"` instead",
                    );
                }
                if left_ty.is_numeric() && right_ty.is_numeric() {
                    Type::Number
                } else if string_concat {
                    Type::String
                } else {
                    left_ty
                }
            }
            BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod => Type::Number,
        }
    }

    /// Validate both initial and deferred operands using their final concrete types.
    pub(super) fn validate_binary_operands(
        &mut self,
        left: &Type,
        op: BinOp,
        right: &Type,
        span: Span,
    ) {
        let equality = matches!(op, BinOp::Eq | BinOp::NotEq);
        let left = left.deep_resolved();
        let right = right.deep_resolved();
        let (left, right) = if equality {
            (left, right)
        } else {
            (
                self.resolve_type_to_concrete(&left),
                self.resolve_type_to_concrete(&right),
            )
        };
        if left.is_undetermined() || right.is_undetermined() {
            return;
        }
        let is_string = |ty: &Type| {
            matches!(ty, Type::String | Type::StringLiteral(_)) || ty.is_string_literal_union()
        };
        let valid = match op {
            BinOp::Eq | BinOp::NotEq => {
                let is_brand = |ty: &Type| {
                    matches!(ty,
                    Type::Named(name) | Type::Applied { name, .. }
                        if self.env.lookup_type(name).is_some_and(|info| info.attrs.brand))
                };
                (!(is_brand(&left) || is_brand(&right)) || left == right)
                    && (self.types_compatible(&left, &right)
                        || self.types_compatible(&right, &left))
            }
            BinOp::Lt | BinOp::Gt | BinOp::LtEq | BinOp::GtEq => {
                (left.is_numeric() && right.is_numeric()) || (is_string(&left) && is_string(&right))
            }
            BinOp::Add => {
                (left.is_numeric() && right.is_numeric())
                    || ((is_string(&left) || is_string(&right))
                        && [&left, &right]
                            .iter()
                            .all(|ty| is_string(ty) || ty.is_numeric() || matches!(ty, Type::Bool)))
            }
            BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod => {
                left.is_numeric() && right.is_numeric()
            }
            // Logical operands have their own truthiness diagnostics.
            BinOp::And | BinOp::Or => true,
            BinOp::Is => true,
        };
        if !valid {
            if matches!(op, BinOp::Eq | BinOp::NotEq) {
                self.emit_error_with_help(
                    format!("cannot compare `{left}` with `{right}`"),
                    span,
                    ErrorCode::InvalidComparison,
                    "mismatched types",
                    "use compatible operands for `==` and `!=`; brands must have the same declared type. Objects and arrays compare by identity; use `.eq(...)` for explicit structural equality",
                );
            } else {
                self.emit_error(
                    format!("operator cannot be applied to `{left}` and `{right}`"),
                    span,
                    ErrorCode::TypeMismatch,
                    "invalid operand types",
                );
            }
        }
    }

    /// Projection is shallow: nested fields retain their original object identity.
    fn spread_record_compatible(&self, expected: &Type, actual: &Type) -> bool {
        let (Type::Record(fields), Type::Record(source)) = (expected, actual) else {
            return false;
        };
        fields.iter().all(|(name, ty)| {
            source.iter().find(|(key, _)| key == name).map_or_else(
                || ty.is_option() || ty.is_settable(),
                |(_, found)| self.record_types_compatible(ty, found),
            )
        })
    }

    fn check_record_fields(
        &mut self,
        owner: &str,
        fields: &[(String, Type)],
        params: &[String],
        inputs: &[RecordFieldInput<'_>],
        span: Span,
    ) -> Option<Type> {
        use super::{type_resolve, type_var};

        let first_local = self.next_var;
        let substitutions: HashMap<_, _> = params
            .iter()
            .map(|name| {
                let ty = Type::unbound(self.next_var);
                self.next_var += 1;
                (name.clone(), ty)
            })
            .collect();
        let (conflicts, origins) =
            self.constrain_record_inputs(fields, params, inputs, &substitutions);

        let resolved_fields = if params.is_empty() {
            std::borrow::Cow::Borrowed(fields)
        } else {
            // Charge the projected, fully substituted record before cloning any
            // expanded fields. This also follows inference-variable links.
            let mut remaining = type_resolve::TYPE_STRUCTURE_BUDGET - 1;
            if !fields.iter().all(|(_, ty)| {
                type_resolve::charge_substituted_type_structure(
                    ty,
                    &mut remaining,
                    &substitutions,
                    1,
                )
            }) {
                return Some(self.report_type_expansion_error(span));
            }
            let substitutions: HashMap<_, _> = substitutions
                .iter()
                .map(|(name, ty)| (name.clone(), Self::finish_record_inference(ty, first_local)))
                .collect();
            std::borrow::Cow::Owned(
                fields
                    .iter()
                    .map(|(name, ty)| {
                        let ty = type_var::map_children(ty, &mut |ty| match ty {
                            Type::Named(name) => substitutions.get(name).cloned(),
                            _ => None,
                        });
                        (name.clone(), ty)
                    })
                    .collect::<Vec<_>>(),
            )
        };
        for (index, input) in inputs.iter().enumerate() {
            let (_, expected) = resolved_fields
                .iter()
                .find(|(name, _)| name == &input.name)
                .expect("known constructor field");
            let actual =
                self.record_input_type(input.expr, &input.ty, RecordInputPurpose::Validation);
            if let Some(expr) = input.expr
                && matches!(actual.option_inner(), Some(Type::Never))
                && expected.is_option()
            {
                self.expr_types.insert(expr.id, Arc::new(expected.clone()));
            }
            // Only inferred generic positions must agree in both directions.
            // Concrete field contracts still permit fresh array widening.
            let (_, template) = fields
                .iter()
                .find(|(name, _)| name == &input.name)
                .expect("known constructor field");
            let mut consistent_evidence = true;
            Self::visit_generic_evidence(template, &actual, params, &mut |name, evidence| {
                consistent_evidence &= self.record_types_compatible(
                    evidence,
                    &Self::finish_record_inference(&substitutions[name], first_local),
                );
            });
            if conflicts[index]
                || !consistent_evidence
                || !(self.record_types_compatible(expected, &actual)
                    || (input.expr.is_none() && self.spread_record_compatible(expected, &actual)))
            {
                let origin = if input.expr.is_none() {
                    " from spread"
                } else {
                    ""
                };
                self.report_record_field_mismatch(
                    input,
                    expected,
                    &actual,
                    origin,
                    origins.get(&index),
                );
            }
        }
        (!params.is_empty()).then(|| Type::Applied {
            name: owner.to_owned(),
            args: params
                .iter()
                .map(|name| Self::finish_record_inference(&substitutions[name], first_local))
                .collect(),
        })
    }

    fn report_record_field_mismatch(
        &mut self,
        input: &RecordFieldInput<'_>,
        expected: &Type,
        actual: &Type,
        origin: &str,
        help: Option<&String>,
    ) {
        let path = self
            .structural_mismatch_path(expected, actual)
            .map(|path| format!("{}.{}", input.name, path))
            .unwrap_or_else(|| input.name.clone());
        let mut diagnostic = super::Diagnostic::error(
            format!(
                "field `{path}`{origin}: expected `{expected}`, found `{}`",
                input.ty
            ),
            input.span,
        )
        .with_error_code(ErrorCode::TypeMismatch)
        .with_label(format!("expected `{expected}`"));
        if let Some(help) = help {
            diagnostic = diagnostic.with_help(help);
        }
        self.problems.push(diagnostic);
    }

    /// Compare allocation identity without resolving away the inference variables.
    fn shares_inference_variable(left: &Type, right: &Type) -> bool {
        super::type_var::any_nested(left, &|left| {
            let Type::Var(left) = left else { return false };
            super::type_var::any_nested(
                right,
                &|right| matches!(right, Type::Var(right) if Arc::ptr_eq(left, right)),
            )
        })
    }

    /// Recover only variables whose own evidence conflicts, not variables in an
    /// unrelated part of an otherwise-invalid argument. No provenance work is
    /// performed until normal compatibility checking has already failed.
    fn conflicting_inference_variable(&self, parameter: &Type, actual: &Type) -> Option<Type> {
        let mut variables = HashMap::new();
        let symbolic = super::type_var::map_children(parameter, &mut |ty| {
            if !matches!(ty, Type::Var(_)) {
                return None;
            }
            let name = format!("$inference{}", variables.len());
            variables.insert(name.clone(), ty.clone());
            Some(Type::Named(name))
        });
        let names = variables.keys().cloned().collect::<Vec<_>>();
        let mut conflicting = None;
        Self::visit_generic_evidence(&symbolic, actual, &names, &mut |name, evidence| {
            let variable = &variables[name];
            if conflicting.is_none() && !self.types_compatible(&variable.deep_resolved(), evidence)
            {
                conflicting = Some(variable.clone());
            }
        });
        conflicting
    }

    fn constrain_record_inputs(
        &mut self,
        fields: &[(String, Type)],
        params: &[String],
        inputs: &[RecordFieldInput<'_>],
        substitutions: &HashMap<String, Type>,
    ) -> (Vec<bool>, HashMap<usize, String>) {
        use super::type_var;
        let mut conflicts = vec![false; inputs.len()];
        let mut origins = HashMap::new();
        if params.is_empty() {
            return (conflicts, origins);
        }
        for (index, input) in inputs.iter().enumerate() {
            let (_, expected) = fields
                .iter()
                .find(|(name, _)| name == &input.name)
                .expect("known constructor field");
            let actual =
                self.record_input_type(input.expr, &input.ty, RecordInputPurpose::Inference);
            Self::visit_generic_evidence(expected, &actual, params, &mut |name, evidence| {
                // Missing payloads are refinable evidence, not wildcard solutions.
                let evidence = if type_var::any_nested(evidence, &|ty| {
                    matches!(ty, Type::Unknown | Type::Never)
                        || matches!(ty, Type::Var(var) if matches!(
                            type_var::snapshot(var), type_var::TypeVar::Link { .. }
                        ))
                }) {
                    std::borrow::Cow::Owned(self.fresh_record_evidence(evidence))
                } else {
                    std::borrow::Cow::Borrowed(evidence)
                };
                if unify::unify(&substitutions[name], &evidence).is_err() {
                    conflicts[index] = true;
                    if !origins.contains_key(&index) {
                        for previous in &inputs[..index] {
                            let Some((_, template)) =
                                fields.iter().find(|(field, _)| field == &previous.name)
                            else {
                                continue;
                            };
                            let actual = self.record_input_type(
                                previous.expr,
                                &previous.ty,
                                RecordInputPurpose::Inference,
                            );
                            let mut constraint = None;
                            Self::visit_generic_evidence(
                                template,
                                &actual,
                                params,
                                &mut |generic, evidence| {
                                    if generic == name
                                        && !type_var::any_nested(evidence, &|ty| {
                                            matches!(
                                                ty,
                                                Type::Unknown
                                                    | Type::Error
                                                    | Type::Never
                                                    | Type::Var(_)
                                            )
                                        })
                                        && self.types_compatible(
                                            &substitutions[name].deep_resolved(),
                                            evidence,
                                        )
                                    {
                                        constraint = Some(format!(
                                            "type parameter `{name}` was constrained to `{evidence}` by field `{}`{} at {}:{}; use compatible values for fields sharing `{name}`",
                                            previous.name,
                                            if previous.expr.is_none() {
                                                " from spread"
                                            } else {
                                                ""
                                            },
                                            previous.span.line,
                                            previous.span.column,
                                        ));
                                    }
                                },
                            );
                            if let Some(help) = constraint {
                                origins.insert(index, help);
                                break;
                            }
                        }
                    }
                }
            });
        }
        (conflicts, origins)
    }

    /// Literal absence gives no inference constraint, but proves safe bottom
    /// payloads during final validation. Neither case describes a real unknown.
    fn record_input_type<'a>(
        &self,
        expression: Option<&Expr>,
        ty: &'a Type,
        purpose: RecordInputPurpose,
    ) -> std::borrow::Cow<'a, Type> {
        let Some(expression) = expression else {
            return std::borrow::Cow::Borrowed(ty);
        };
        // Only Result constructors inherit synthetic absent payloads from the
        // enclosing return context. Preserve ordinary aggregate inference.
        if purpose == RecordInputPurpose::Inference
            && !super::type_var::any_nested(ty, &Type::is_result)
        {
            return std::borrow::Cow::Borrowed(ty);
        }
        if let Some(ty) = self.record_constructor_input_type(expression, ty, purpose) {
            return std::borrow::Cow::Owned(ty);
        }
        let normalized = match (&expression.kind, ty) {
            (ExprKind::Grouped(inner), _) => {
                return self.record_input_type(Some(inner), ty, purpose);
            }
            (ExprKind::Array(elements), Type::Array(inner))
                if !matches!(inner.as_ref(), Type::Error) =>
            {
                if purpose == RecordInputPurpose::Inference {
                    return std::borrow::Cow::Owned(Type::Array(Arc::new(
                        self.record_array_evidence(elements, inner),
                    )));
                }
                // Preserve genuine unknowns and heterogeneous elements even
                // when aggregate inference has selected a concrete type.
                let validate = |element: &Expr| {
                    let ty = self
                        .expr_types
                        .get(&element.id)
                        .expect("checked array element");
                    self.record_input_type(Some(element), ty, purpose)
                        .into_owned()
                };
                let element = match elements.as_slice() {
                    [] => Type::Never,
                    [only] => validate(only),
                    many => Self::union_members(many.iter().map(validate).collect()),
                };
                Type::Array(Arc::new(element))
            }
            (ExprKind::Tuple(elements), Type::Tuple(types)) => Type::Tuple(
                elements
                    .iter()
                    .zip(types)
                    .map(|(element, ty)| {
                        self.record_input_type(Some(element), ty, purpose)
                            .into_owned()
                    })
                    .collect(),
            ),
            (ExprKind::Object(elements), Type::Record(fields)) => Type::Record(
                fields
                    .iter()
                    .map(|(name, ty)| {
                        let expression = elements
                            .iter()
                            .find(|(field, _)| field == name)
                            .map(|(_, value)| value);
                        (
                            name.clone(),
                            self.record_input_type(expression, ty, purpose).into_owned(),
                        )
                    })
                    .collect(),
            ),
            (ExprKind::Value(value), Type::Settable(inner)) => Type::Settable(Arc::new(
                self.record_input_type(Some(value), inner, purpose)
                    .into_owned(),
            )),
            (ExprKind::Clear | ExprKind::Unchanged, Type::Settable(_))
                if !self.shadowed_keyword_exprs.contains_key(&expression.id) =>
            {
                Type::Settable(Arc::new(purpose.absent_payload()))
            }
            _ => return std::borrow::Cow::Borrowed(ty),
        };
        std::borrow::Cow::Owned(normalized)
    }

    fn record_constructor_input_type(
        &self,
        expression: &Expr,
        ty: &Type,
        purpose: RecordInputPurpose,
    ) -> Option<Type> {
        use crate::hir::Constructor;
        let constructor = self
            .expr_types
            .resolution()
            .constructors
            .get(&expression.id);
        if constructor == Some(&Constructor::None) && ty.is_option() {
            return Some(Type::option_of(purpose.absent_payload()));
        }
        let ExprKind::Construct { args, .. } = &expression.kind else {
            return None;
        };
        let value = args.iter().find_map(|arg| match arg {
            Arg::Positional(value) => Some(value),
            Arg::Named { .. } => None,
        })?;
        let payload = match constructor {
            Some(Constructor::Some) => ty.option_inner(),
            Some(Constructor::Ok) => ty.result_ok(),
            Some(Constructor::Err) => ty.result_err(),
            _ => None,
        }?;
        let payload = self
            .record_input_type(Some(value), payload, purpose)
            .into_owned();
        Some(match constructor {
            Some(Constructor::Some) => Type::option_of(payload),
            Some(Constructor::Ok) => Type::result_of(payload, purpose.absent_payload()),
            Some(Constructor::Err) => Type::result_of(purpose.absent_payload(), payload),
            _ => unreachable!("checked builtin constructor"),
        })
    }

    fn record_array_evidence(&self, elements: &[Expr], aggregate: &Type) -> Type {
        let Some((first, rest)) = elements.split_first() else {
            return aggregate.clone();
        };
        let mut evidence = self
            .record_input_type(Some(first), aggregate, RecordInputPurpose::Inference)
            .into_owned();
        for element in rest {
            let next =
                self.record_input_type(Some(element), aggregate, RecordInputPurpose::Inference);
            evidence = Self::merge_types(&evidence, &next);
        }
        evidence
    }

    fn fresh_record_evidence(&mut self, ty: &Type) -> Type {
        use super::type_var::{self, TypeVar};
        type_var::map_children(ty, &mut |ty| match ty {
            Type::Unknown | Type::Never => {
                let ty = Type::unbound(self.next_var);
                self.next_var += 1;
                Some(ty)
            }
            Type::Var(var) => match type_var::snapshot(var) {
                TypeVar::Link { type_ } => Some(self.fresh_record_evidence(&type_)),
                TypeVar::Unbound { .. } | TypeVar::Generic { .. } => None,
            },
            _ => None,
        })
    }

    fn finish_record_inference(ty: &Type, first_local: u64) -> Type {
        use super::type_var::{self, TypeVar};
        type_var::map_children(ty, &mut |ty| match ty {
            Type::Var(var) => match type_var::snapshot(var) {
                TypeVar::Link { type_ } => Some(Self::finish_record_inference(&type_, first_local)),
                TypeVar::Unbound { id } if id >= first_local => Some(Type::Unknown),
                TypeVar::Unbound { .. } | TypeVar::Generic { .. } => None,
            },
            _ => None,
        })
    }

    fn resolve_record_fields(&mut self, entries: &[super::RecordEntry]) -> Vec<(String, Type)> {
        entries
            .iter()
            .filter_map(|entry| entry.as_field())
            .map(|field| (field.name.clone(), self.resolve_type(&field.type_ann)))
            .collect()
    }

    // A named constructor promises one declared shape, rather than a union
    // result. Only fields supplied by every alternative establish that promise.
    fn constructor_spread_shape(ty: Type) -> Type {
        let Type::TsUnion(members) = ty else {
            return ty;
        };
        if !members
            .iter()
            .all(|member| matches!(member, Type::Record(_)))
        {
            return Type::TsUnion(members);
        }
        let Some(Type::Record(first)) = members.first() else {
            return Type::Record(Vec::new());
        };
        let fields = first
            .iter()
            .filter_map(|(name, _)| {
                let types: Option<Vec<Type>> = members
                    .iter()
                    .map(|member| {
                        let Type::Record(fields) = member else {
                            unreachable!()
                        };
                        fields
                            .iter()
                            .find(|(field, _)| field == name)
                            .map(|(_, ty)| ty.clone())
                    })
                    .collect();
                types.map(|types| (name.clone(), Self::union_members(types)))
            })
            .collect();
        Type::Record(fields)
    }

    fn resolve_record_spread(&mut self, mut ty: Type) -> Type {
        let mut aliases = std::collections::HashSet::new();
        loop {
            if let Type::TsUnion(members) = ty {
                return Self::union_members(
                    members
                        .into_iter()
                        .map(|member| self.resolve_record_spread(member))
                        .collect(),
                );
            }
            if let Some(fields) = self.class_spread_fields(&ty) {
                return fields;
            }
            if let Type::Named(name) | Type::Applied { name, .. } = &ty
                && self
                    .env
                    .lookup_type(name)
                    .is_some_and(|info| info.opaque && !self.local_type_names.contains(name))
            {
                return ty;
            }
            if matches!(ty, Type::Applied { .. }) {
                return self.resolve_type_to_concrete(&ty);
            }
            let Type::Named(name) = &ty else {
                return ty;
            };
            match self.env.lookup_type(name).cloned().map(|info| info.def) {
                Some(TypeDef::Record(entries)) => {
                    return Type::Record(self.resolve_record_fields(&entries));
                }
                Some(TypeDef::Alias(alias)) => {
                    if !aliases.insert(name.clone())
                        || aliases.len() > super::type_resolve::TYPE_STRUCTURE_BUDGET
                    {
                        return self.report_type_expansion_error(alias.span);
                    }
                    // Follow only the outer alias chain. A structural expansion
                    // context here would erase nominal types inside its fields.
                    ty = self.resolve_type(&alias);
                }
                _ => return self.resolve_type_to_concrete(&ty),
            }
        }
    }

    #[allow(clippy::too_many_lines)]
    #[allow(clippy::cognitive_complexity)]
    fn check_construct(
        &mut self,
        type_name: &str,
        spread: Option<&Expr>,
        args: &[Arg],
        span: Span,
        syntax: ConstructSyntax,
    ) -> Type {
        if let Some(info) = self.env.lookup_type(type_name).cloned() {
            if info.attrs.class.is_some()
                && matches!(
                    self.env.lookup(type_name),
                    Some(Type::Function { .. } | Type::Foreign { .. })
                )
                && syntax == ConstructSyntax::Brace
            {
                for arg in args {
                    self.check_expr(crate::lowering::value(arg));
                }
                if let Some(spread) = spread {
                    self.check_expr(spread);
                }
                self.emit_error(
                    format!("class `{type_name}` has a positional constructor"),
                    span,
                    ErrorCode::TypeMismatch,
                    "call the written constructor with parentheses",
                );
                return Type::Error;
            }
            if info.attrs.class.is_some()
                && self.lexical_class.as_deref() != Some(type_name)
                && let Some(field) = info.def.record_fields().find(|field| {
                    info.attrs.private_fields.contains(&field.name) && field.default.is_none()
                })
            {
                self.emit_error(format!("cannot construct `{type_name}` outside its class: private field `{}` requires initialization", field.name), span, ErrorCode::TypeMismatch, "use an associated construction function");
            }
        }
        if !type_name.contains('.') {
            self.check_variant_ambiguity(type_name, span);
        }
        let variant = type_name.contains('.')
            || self
                .env
                .lookup(type_name)
                .is_some_and(|ty| matches!(ty, Type::Union { .. }));
        if variant {
            let mut invalid_spread = false;
            for arg in args {
                if let Arg::Positional(value) = arg
                    && let ExprKind::Spread(inner) = &value.kind
                {
                    self.check_expr(inner);
                    self.emit_error(
                        "enum variant constructors do not support spread arguments",
                        value.span,
                        ErrorCode::InvalidEnumSpread,
                        "supply the variant's declared fields explicitly",
                    );
                    invalid_spread = true;
                }
            }
            if invalid_spread {
                return Type::Error;
            }
        }
        if let Some((owner, variant)) = type_name.split_once('.') {
            self.unused.used_names.insert(owner.to_owned());
            if self.reject_opaque_variant(owner, span) {
                return Type::Error;
            }
            let union = self.resolve_type_to_concrete(&Type::Named(owner.to_owned()));
            let owner = match &union {
                Type::Union { name, variants }
                    if variants.iter().any(|(tag, _)| tag == variant) =>
                {
                    name
                }
                _ => {
                    self.emit_error(
                        format!("unknown variant `{type_name}`"),
                        span,
                        ErrorCode::UndefinedName,
                        "not a variant of this enum",
                    );
                    return Type::Error;
                }
            };
            if let Some(expected) = self.ctx.expected_type.clone()
                && let Type::Union {
                    name: expected_owner,
                    variants,
                } = self.resolve_type_to_concrete(&expected)
                && expected_owner != *owner
                && variants.iter().any(|(tag, _)| tag == variant)
            {
                for arg in args {
                    let value = match arg {
                        Arg::Positional(value) | Arg::Named { value, .. } => value,
                    };
                    self.check_expr_with_expected(value, None);
                }
                self.emit_error_with_help(
                    format!("variant `{variant}` belongs to `{owner}`, but expected `{expected_owner}`"),
                    span,
                    ErrorCode::TypeMismatch,
                    "the explicit enum owner conflicts with the expected type",
                    format!("use `{expected_owner}.{variant}` if that enum was intended, or change the expected type to `{owner}`"),
                );
                return Type::Error;
            }
            let params = self
                .env
                .lookup_type(owner)
                .map(|info| info.type_params.clone())
                .unwrap_or_default();
            if let Some(spread) = spread {
                self.check_expr_with_expected(spread, None);
                self.emit_error(
                    "enum variant constructors do not support spread arguments",
                    spread.span,
                    ErrorCode::TypeMismatch,
                    "supply the variant's declared fields explicitly",
                );
                return Type::Error;
            }
            if args.is_empty()
                && let Some((fields, _)) = self.generic_variant_signature(owner, variant, &params)
                && !fields.is_empty()
            {
                if self.reject_opaque_variant(owner, span) {
                    return Type::Error;
                }
                let substitutions: HashMap<_, _> = params
                    .iter()
                    .map(|name| {
                        let generic = Type::generic(self.next_var);
                        self.next_var += 1;
                        (name.clone(), generic)
                    })
                    .collect();
                let return_type = if params.is_empty() {
                    union
                } else {
                    Type::Applied {
                        name: owner.to_owned(),
                        args: params
                            .iter()
                            .map(|name| substitutions[name].clone())
                            .collect(),
                    }
                };
                return Type::Function {
                    required_params: fields.len(),
                    params: fields
                        .iter()
                        .map(|field| Self::substitute_generics(field, &substitutions))
                        .collect(),
                    return_type: Arc::new(return_type),
                };
            }
            let result = self.check_generic_variant(variant, &union, &params, args, span);
            return if params.is_empty() { union } else { result };
        }
        let builtin_owner = self.env.lookup(type_name).and_then(|ty| {
            if let Type::Union { name, .. } = ty {
                Some(name.clone())
            } else {
                None
            }
        });
        let builtin = builtin_owner.as_deref().is_some_and(|owner| {
            self.expr_types
                .resolution_mut()
                .variant(owner, type_name)
                .is_none()
        });
        self.unused.used_names.insert(type_name.to_string());

        let mut type_info = self.env.lookup_type(type_name).cloned();
        if type_info.as_ref().is_some_and(|info| info.attrs.brand) {
            return self.check_brand_construct(type_name, spread, args, syntax, span);
        }
        if matches!(
            type_info.as_ref().map(|info| &info.def),
            Some(TypeDef::Alias(_))
        ) {
            use crate::record_resolution::FieldError;
            let fields = match crate::record_resolution::try_fields(type_name, |name| {
                self.env
                    .lookup_type(name)
                    .filter(|info| !info.opaque)
                    .map(|info| (info.type_params.clone(), info.def.clone()))
            }) {
                Ok(fields) => fields,
                Err(FieldError::Limit) => return self.report_type_expansion_error(span),
                Err(FieldError::ConflictingDefault(field)) => {
                    self.emit_error(
                        format!("conflicting defaults for field `{field}` in `{type_name}`"),
                        span,
                        ErrorCode::DuplicateDefinition,
                        "inherited defaults must agree",
                    );
                    return Type::Error;
                }
            };
            if let Some(fields) = fields
                && let Some(info) = &mut type_info
            {
                info.def = TypeDef::Record(
                    fields
                        .into_iter()
                        .map(|field| super::RecordEntry::Field(Box::new(field)))
                        .collect(),
                );
            }
        }
        let is_record = matches!(type_info.as_ref().map(|i| &i.def), Some(TypeDef::Record(_)));
        if is_record
            && (spread.is_some() || args.iter().any(|arg|
                matches!(arg, Arg::Positional(value) if matches!(value.kind, ExprKind::Spread(_)))))
        {
            match crate::record_resolution::try_fields(type_name, |name| {
                self.env.lookup_type(name).map(|info| (info.type_params.clone(), info.def.clone()))
            }) {
                Ok(None) => self.emit_error_with_help(
                    format!("cannot project value spreads into `{type_name}` without a closed set of destination fields"),
                    span,
                    ErrorCode::InvalidSpreadType,
                    "the destination includes an unresolved foreign record shape",
                    "declare the destination fields explicitly before using value spreads",
                ),
                Err(crate::record_resolution::FieldError::Limit) => {
                    return self.report_type_expansion_error(span);
                }
                _ => {}
            }
        }

        // Records and non-records take opposite construction operators:
        // records require brace form so they can resolve via the type
        // namespace alone, paren form is reserved for value-namespace
        // constructors (variants, newtypes, opaque types).
        match (syntax, &type_info) {
            (ConstructSyntax::Paren, _) if !is_record => {
                if type_info.is_none() {
                    let is_variant = self
                        .env
                        .lookup(type_name)
                        .is_some_and(|ty| matches!(ty, Type::Union { .. }));
                    let is_known_value = self.env.lookup(type_name).is_some();
                    if !is_variant && !is_known_value {
                        self.emit_error(
                            format!("unknown type `{type_name}`"),
                            span,
                            ErrorCode::UndefinedName,
                            "not defined",
                        );
                    }
                }
            }
            (ConstructSyntax::Paren, _) => {
                self.emit_error_with_help(
                    format!(
                        "construct record `{type_name}` with brace form: `{type_name} {{ ... }}`"
                    ),
                    span,
                    ErrorCode::TypeMismatch,
                    "paren-form record construction was removed",
                    "use `Foo { field: value, ... }` — `Foo(...)` is reserved for the value namespace",
                );
            }
            (ConstructSyntax::Brace, None) => {
                self.emit_error_with_help(
                    format!("unknown type `{type_name}`"),
                    span,
                    ErrorCode::UndefinedName,
                    "not a known type",
                    "brace construction `Name { ... }` only works on record types",
                );
            }
            (ConstructSyntax::Brace, Some(_)) if !is_record => {
                self.emit_error_with_help(
                    format!("`{type_name}` is not a record type"),
                    span,
                    ErrorCode::TypeMismatch,
                    "not a record type",
                    "brace construction `Name { ... }` only works on record types — variants and string unions use their own constructors",
                );
            }
            (ConstructSyntax::Brace, Some(_)) => {}
        }

        // Zero-arg reference to non-unit variant → constructor function
        if args.is_empty()
            && spread.is_none()
            && let Some(ty) = self.env.lookup(type_name).cloned()
            && let Type::Union { variants, .. } = &ty
            && let Some((_, field_types)) = variants.iter().find(|(v, _)| v == type_name)
            && !field_types.is_empty()
        {
            let required_params = field_types.len();
            return Type::Function {
                params: field_types.clone(),
                return_type: Arc::new(ty),
                required_params,
            };
        }

        // Rule 3: Opaque enforcement
        if let Some(ref info) = type_info
            && info.opaque
            && (!self.local_type_names.contains(type_name)
                || !matches!(info.def, TypeDef::Record(_) | TypeDef::Union(_)))
        {
            self.emit_error_with_help(
                format!("cannot construct opaque type `{type_name}` outside its defining module"),
                span,
                ErrorCode::OpaqueConstruction,
                "opaque type cannot be constructed directly",
                "use the module's exported constructor function instead",
            );
        }

        // Collect valid field names for this type
        let valid_fields: Option<Vec<String>> = if let Some(ref info) = type_info {
            match &info.def {
                TypeDef::Record(entries) => Some(
                    entries
                        .iter()
                        .filter_map(|e| e.as_field())
                        .map(|f| f.name.clone())
                        .collect(),
                ),
                _ => None,
            }
        } else {
            self.env
                .lookup(type_name)
                .cloned()
                .and_then(|ty| {
                    if let Type::Union { name, .. } = &ty {
                        self.env.lookup_type(name).cloned()
                    } else {
                        None
                    }
                })
                .and_then(|info| {
                    if let TypeDef::Union(variants) = &info.def {
                        variants
                            .iter()
                            .find(|v| v.name == *type_name)
                            .map(|v| v.fields.iter().filter_map(|f| f.name.clone()).collect())
                    } else {
                        None
                    }
                })
        };

        let legacy_spread_type = spread.map(|expr| {
            let ty = self.check_expr(expr);
            Self::constructor_spread_shape(self.resolve_record_spread(ty))
        });
        let mut composed_fields = match &legacy_spread_type {
            Some(Type::Record(fields)) => fields.clone(),
            _ => Vec::new(),
        };
        let mut ordered_spreads = HashMap::new();
        let mut explicit_fields = std::collections::HashSet::new();
        for arg in args {
            match arg {
                Arg::Named { label, value } => {
                    if !explicit_fields.insert(label.as_str()) {
                        self.emit_error(
                            format!("duplicate explicit field `{label}`"),
                            value.span,
                            ErrorCode::DuplicateDefinition,
                            "each explicit field may be initialized only once",
                        );
                    }
                }
                Arg::Positional(value) if matches!(value.kind, ExprKind::Spread(_)) => {
                    let ExprKind::Spread(inner) = &value.kind else {
                        unreachable!()
                    };
                    let ty = self.check_expr(inner);
                    self.expr_types.insert(value.id, Arc::new(ty.clone()));
                    let opaque = match &ty {
                        Type::Named(name) | Type::Applied { name, .. } => {
                            self.env.lookup_type(name).is_some_and(|info| {
                                info.opaque && !self.local_type_names.contains(name)
                            })
                        }
                        _ => false,
                    };
                    let resolved = if opaque {
                        Type::Error
                    } else {
                        Self::constructor_spread_shape(self.resolve_record_spread(ty))
                    };
                    if let Type::Record(fields) = &resolved {
                        for (name, ty) in fields {
                            if explicit_fields.contains(name.as_str()) {
                                self.emit_error(
                                    format!(
                                        "initializer for `{name}` is overwritten by a later spread"
                                    ),
                                    value.span,
                                    ErrorCode::DuplicateDefinition,
                                    "move the explicit initializer after this spread",
                                );
                            }
                            composed_fields.retain(|(field, _)| field != name);
                            composed_fields.push((name.clone(), ty.clone()));
                        }
                    } else if resolved.is_result() {
                        self.emit_error_with_help(
                            format!("cannot spread `Result` value into `{type_name}` — unwrap the Result first"),
                            value.span, ErrorCode::FieldAccessOnResult,
                            "`Result` must be narrowed first",
                            "use `match result { Ok(v) -> ..., Err(e) -> ... }` or `?` to unwrap",
                        );
                    } else if resolved.is_option() {
                        self.emit_error_with_help(
                            format!("cannot spread `Option` value into `{type_name}` — unwrap the Option first"),
                            value.span, ErrorCode::InvalidSpreadType,
                            "`Option` must be narrowed first",
                            "use `match opt { Some(v) -> ..., None -> ... }` to unwrap",
                        );
                    } else if opaque || !matches!(resolved, Type::Error) {
                        self.emit_error(
                            if opaque {
                                "cannot spread an opaque value".to_owned()
                            } else {
                                "value spreads require a concrete record".to_owned()
                            },
                            value.span,
                            ErrorCode::InvalidSpreadType,
                            "unwrap or narrow the value before spreading it",
                        );
                    }
                    ordered_spreads.insert(value.id, resolved);
                }
                _ => {}
            }
        }
        let spread_type = if ordered_spreads.is_empty() {
            legacy_spread_type.clone()
        } else {
            Some(Type::Record(composed_fields))
        };

        // Validate named arguments against known fields
        if let Some(ref fields) = valid_fields {
            let named_labels: Vec<&str> = args
                .iter()
                .filter_map(|a| {
                    if let Arg::Named { label, .. } = a {
                        Some(label.as_str())
                    } else {
                        None
                    }
                })
                .collect();

            let positional_count = args
                .iter()
                .filter(
                    |a| matches!(a, Arg::Positional(e) if !matches!(e.kind, ExprKind::Spread(_))),
                )
                .count();

            for label in &named_labels {
                if !fields.iter().any(|f| f == label) {
                    let available = fields
                        .iter()
                        .skip(positional_count)
                        .map(String::as_str)
                        .filter(|name| !named_labels.contains(name));
                    let help = match crate::suggestions::spelling(label, available.clone()) {
                        crate::suggestions::Spelling::Unique(name) => format!(
                            "did you mean field `{name}`? Keep the original value and change its label"
                        ),
                        crate::suggestions::Spelling::Absent
                        | crate::suggestions::Spelling::Ambiguous => {
                            let names = available
                                .map(|name| format!("`{name}`"))
                                .collect::<Vec<_>>()
                                .join(", ");
                            if names.is_empty() {
                                "all declared fields are already supplied; check the constructor name".into()
                            } else {
                                format!("available fields: {names}")
                            }
                        }
                    };
                    self.emit_error_with_help(
                        format!("unknown field `{label}` on type `{type_name}`"),
                        span,
                        ErrorCode::UnknownField,
                        format!("`{label}` is not a field of `{type_name}`"),
                        help,
                    );
                }
            }

            // A known partial spread supplies only the fields it actually contains.
            if matches!(spread_type, None | Some(Type::Record(_))) {
                let has_defaults: Vec<String> = if let Some(ref info) = type_info {
                    if let TypeDef::Record(record_entries) = &info.def {
                        record_entries
                            .iter()
                            .filter_map(|e| e.as_field())
                            .filter(|f| f.default.is_some())
                            .map(|f| f.name.clone())
                            .collect()
                    } else {
                        vec![]
                    }
                } else {
                    vec![]
                };

                for (i, field) in fields.iter().enumerate() {
                    let provided_by_name = named_labels.contains(&field.as_str());
                    let provided_by_position = i < positional_count;
                    let has_default = has_defaults.contains(field);
                    let optional_property = type_info.as_ref().is_some_and(|info| {
                        matches!(&info.def, TypeDef::Record(entries) if entries.iter()
                            .filter_map(super::RecordEntry::as_field)
                            .any(|declared| declared.name == *field
                                && declared.type_ann.is_option_field()))
                    });

                    let inherited = matches!(&spread_type, Some(Type::Record(source))
                        if source.iter().any(|(name, _)| name == field));
                    if !provided_by_name
                        && !provided_by_position
                        && !has_default
                        && !optional_property
                        && !inherited
                    {
                        let help = if matches!(syntax, ConstructSyntax::Brace)
                            && self.env.lookup(field).is_some()
                        {
                            format!(
                                "a binding named `{field}` is in scope; use shorthand `{field}` if it has the intended value"
                            )
                        } else {
                            format!("supply `{field}: value` in the constructor")
                        };
                        self.emit_error_with_help(
                            format!(
                                "missing required field `{field}` in `{type_name}` constructor"
                            ),
                            span,
                            ErrorCode::DuplicateDefinition,
                            format!("field `{field}` is required"),
                            help,
                        );
                    }
                }
            }
        }

        if !builtin
            && let Some(union @ Type::Union { .. }) = self.env.lookup(type_name).cloned()
            && let Type::Union { name: owner, .. } = &union
            && let Some(params) = self
                .env
                .lookup_type(owner)
                .map(|info| info.type_params.clone())
            && !params.is_empty()
        {
            return self.check_generic_variant(type_name, &union, &params, args, span);
        }

        // Build field type map for type checking arguments and spread fields.
        // Constructor fields are declared in the record's generic scope,
        // not the scope of the function constructing it.
        let previous_params = type_info.as_ref().and_then(|info| {
            if matches!(info.def, TypeDef::Record(_)) && !info.type_params.is_empty() {
                Some(std::mem::replace(
                    &mut self.active_type_params,
                    info.type_params
                        .iter()
                        .map(|name| (name.clone(), Type::Named(name.clone())))
                        .collect(),
                ))
            } else {
                None
            }
        });
        let field_type_map: Option<Vec<(String, Type)>> = if let Some(ref info) = type_info {
            match &info.def {
                TypeDef::Record(entries) => Some(self.resolve_record_fields(entries)),
                _ => None,
            }
        } else if let Some(Type::Union { name: owner, .. }) = self.env.lookup(type_name).cloned() {
            self.generic_variant_signature(&owner, type_name, &[])
                .map(|(fields, labels)| {
                    labels
                        .into_iter()
                        .zip(fields)
                        .filter_map(|(label, ty)| label.map(|label| (label, ty)))
                        .collect()
                })
        } else {
            None
        };
        if let Some(previous) = previous_params {
            self.active_type_params = previous;
        }
        let record_params = type_info
            .as_ref()
            .filter(|info| matches!(info.def, TypeDef::Record(_)))
            .map(|info| info.type_params.as_slice())
            .unwrap_or_default();
        let input_spreads: std::collections::HashSet<_> = args
            .iter()
            .filter_map(|arg| {
                let Arg::Positional(expr) = arg else {
                    return None;
                };
                let ExprKind::Spread(inner) = &expr.kind else {
                    return None;
                };
                self.expr_types
                    .get(&inner.id)
                    .filter(|ty| self.input_fields(ty).is_some())
                    .map(|_| expr.id)
            })
            .collect();
        let legacy_input = spread.is_some_and(|expr| {
            self.expr_types
                .get(&expr.id)
                .is_some_and(|ty| self.input_fields(ty).is_some())
        });
        let spread_field_type = |input_source: bool, name: &str, ty: Type| {
            let defaulted = type_info.as_ref().is_some_and(|info| {
                matches!(&info.def, TypeDef::Record(entries) if entries.iter().filter_map(super::RecordEntry::as_field).any(|field| field.name == name && field.default.is_some()))
            });
            let required_payload = field_type_map.as_ref().is_some_and(|fields| {
                fields
                    .iter()
                    .any(|(field, expected)| field == name && !expected.is_option())
            });
            if input_source && defaulted && required_payload && ty.is_option() {
                ty.option_inner().expect("checked Option").clone()
            } else {
                ty
            }
        };
        let mut record_inputs = Vec::new();

        if let (Some(spread_expr), Some(spread_type)) = (spread, spread_type) {
            // Reject Result spreads — the Result must be unwrapped first (match or `?`)
            if spread_type.is_result() {
                self.emit_error_with_help(
                    format!(
                        "cannot spread `Result` value into `{type_name}` — unwrap the Result first"
                    ),
                    spread_expr.span,
                    ErrorCode::FieldAccessOnResult,
                    "`Result` must be narrowed first",
                    "use `match result { Ok(v) -> ..., Err(e) -> ... }` or `?` to unwrap",
                );
            }

            // Reject Option spreads — the Option must be unwrapped first (match or binding)
            if spread_type.is_option() {
                self.emit_error_with_help(
                    format!(
                        "cannot spread `Option` value into `{type_name}` — unwrap the Option first"
                    ),
                    spread_expr.span,
                    ErrorCode::InvalidSpreadType,
                    "`Option` must be narrowed first",
                    "use `match opt { Some(v) -> ..., None -> ... }` to unwrap",
                );
            }

            if let Type::Record(spread_fields) = spread_type {
                // Spread fields overwritten by an explicit arg are skipped —
                // the explicit arg is checked below with its own span.
                if let Some(field_types) = &field_type_map {
                    for (name, ty) in spread_fields {
                        if !args
                            .iter()
                            .any(|arg| matches!(arg, Arg::Named { label, .. } if label == &name))
                            && field_types.iter().any(|(field, _)| field == &name)
                        {
                            record_inputs.push(RecordFieldInput {
                                ty: spread_field_type(legacy_input, &name, ty),
                                name,
                                span: spread_expr.span,
                                expr: None,
                            });
                        }
                    }
                }
            }
        }

        // Build ordered field types for variant constructors (positional arg checking)
        let variant_field_types: Option<Vec<Type>> =
            self.env.lookup(type_name).cloned().and_then(|ty| {
                if let Type::Union { variants, .. } = ty {
                    variants
                        .into_iter()
                        .find(|(n, _)| n == type_name)
                        .map(|(_, types)| types)
                } else {
                    None
                }
            });

        let mut positional_index = 0;
        for arg in args {
            match arg {
                Arg::Named {
                    label, value: e, ..
                } => {
                    let expected = field_type_map.as_ref().and_then(|fields| {
                        fields
                            .iter()
                            .find(|(name, _)| name == label)
                            .map(|(_, ty)| ty)
                    });
                    // A field initializer has no surrounding TS call to provide
                    // context, especially in a local nested record update.
                    if let ExprKind::Arrow { .. } = e.kind
                        && let Some(Type::Function { params, .. }) = expected
                        && !params.iter().any(|ty| super::type_var::any_nested(ty, &|inner| {
                            matches!(inner, Type::Named(name) if record_params.contains(name))
                        }))
                    {
                        self.ctx.lambda_param_hints.clone_from(params);
                        self.expr_types.resolution_mut().callback_hints.insert(e.id);
                    }
                    let context = expected.filter(|ty| !super::type_var::any_nested(ty, &|inner| {
                        matches!(inner, Type::Named(name) if record_params.contains(name))
                    })).cloned();
                    let arg_ty = self.check_expr_with_expected(e, context);
                    if expected.is_some() {
                        record_inputs.retain(|input: &RecordFieldInput<'_>| input.name != *label);
                        record_inputs.push(RecordFieldInput {
                            name: label.clone(),
                            ty: arg_ty,
                            span: e.span,
                            expr: Some(e),
                        });
                    }
                }
                Arg::Positional(e) => {
                    if let Some(spread_ty) = ordered_spreads.get(&e.id) {
                        if let Type::Record(fields) = spread_ty {
                            for (name, ty) in fields {
                                if field_type_map.as_ref().is_some_and(|declared| {
                                    declared.iter().any(|(field, _)| field == name)
                                }) {
                                    record_inputs.retain(|input| input.name != *name);
                                    record_inputs.push(RecordFieldInput {
                                        name: name.clone(),
                                        ty: spread_field_type(
                                            input_spreads.contains(&e.id),
                                            name,
                                            ty.clone(),
                                        ),
                                        span: e.span,
                                        expr: None,
                                    });
                                }
                            }
                        }
                        continue;
                    }
                    let payload_context = if builtin {
                        self.ctx.expected_type.as_ref().and_then(|expected| {
                            match (builtin_owner.as_deref(), type_name) {
                                (Some("Option"), type_layout::VARIANT_SOME) => {
                                    expected.option_inner().cloned()
                                }
                                (Some("Result"), type_layout::VARIANT_OK) => {
                                    expected.result_ok().cloned()
                                }
                                (Some("Result"), type_layout::VARIANT_ERR) => {
                                    expected.result_err().cloned()
                                }
                                _ => None,
                            }
                        })
                    } else {
                        None
                    };
                    let payload_context = payload_context.or_else(|| {
                        variant_field_types
                            .as_ref()
                            .and_then(|fields| fields.get(positional_index))
                            .cloned()
                    });
                    let arg_ty = self.check_variant_payload(e, payload_context);
                    if let Some(ref field_types) = variant_field_types
                        && let Some(expected_ty) = field_types.get(positional_index)
                        && !self.types_compatible(expected_ty, &arg_ty)
                        && !arg_ty.is_undetermined()
                    {
                        let (msg, label) = self.type_mismatch_detail(expected_ty, &arg_ty);
                        self.emit_error(
                            format!("argument {}: {}", positional_index + 1, msg),
                            span,
                            ErrorCode::TypeMismatch,
                            label,
                        );
                    }
                    positional_index += 1;
                }
            }
        }

        let inferred_record = field_type_map.as_ref().and_then(|fields| {
            self.check_record_fields(type_name, fields, record_params, &record_inputs, span)
        });

        // Only check arg count when all args are positional (no named args mixing)
        if let Some(ref field_types) = variant_field_types
            && spread.is_none()
            && positional_index == args.len()
            && positional_index != field_types.len()
        {
            self.emit_error(
                format!(
                    "`{type_name}` expects {} argument{}, found {}",
                    field_types.len(),
                    if field_types.len() == 1 { "" } else { "s" },
                    positional_index
                ),
                span,
                ErrorCode::DuplicateDefinition,
                format!(
                    "expected {} argument{}",
                    field_types.len(),
                    if field_types.len() == 1 { "" } else { "s" }
                ),
            );
        }

        // Option<T>: infer T from the Some argument
        if builtin
            && builtin_owner.as_deref() == Some("Option")
            && type_name == crate::type_layout::VARIANT_SOME
        {
            let inner = args
                .iter()
                .find_map(|a| {
                    if let Arg::Positional(e) = a {
                        Some(
                            self.expr_types
                                .get(&e.id)
                                .map(|t| (**t).clone())
                                .unwrap_or(Type::Unknown),
                        )
                    } else {
                        None
                    }
                })
                .unwrap_or(Type::Unknown);
            self.check_erased_payload(type_layout::TYPE_OPTION, &inner, span);
            return Type::option_of(inner);
        }

        // Result<T, E>: infer T/E from the Ok/Err argument + expected type context.
        // Look for expected Result type from: (1) expected_type (const annotation, etc.),
        // then (2) current_return_type (function return type).
        if builtin
            && builtin_owner.as_deref() == Some("Result")
            && type_name == crate::type_layout::VARIANT_OK
        {
            let ok_ty = args
                .iter()
                .find_map(|a| {
                    if let Arg::Positional(e) = a {
                        Some(
                            self.expr_types
                                .get(&e.id)
                                .map(|t| (**t).clone())
                                .unwrap_or(Type::Unknown),
                        )
                    } else {
                        None
                    }
                })
                .unwrap_or(Type::Unknown);
            let err_ty = self
                .ctx
                .expected_type
                .as_ref()
                .filter(|t| t.is_result())
                .and_then(|t| t.result_err().cloned())
                .or_else(|| {
                    self.ctx
                        .current_return_type
                        .as_ref()
                        .filter(|t| t.is_result())
                        .and_then(|t| t.result_err().cloned())
                })
                .unwrap_or(Type::Unknown);
            return Type::result_of(ok_ty, err_ty);
        }
        if builtin
            && builtin_owner.as_deref() == Some("Result")
            && type_name == crate::type_layout::VARIANT_ERR
        {
            let err_ty = args
                .iter()
                .find_map(|a| {
                    if let Arg::Positional(e) = a {
                        Some(
                            self.expr_types
                                .get(&e.id)
                                .map(|t| (**t).clone())
                                .unwrap_or(Type::Unknown),
                        )
                    } else {
                        None
                    }
                })
                .unwrap_or(Type::Unknown);
            let ok_ty = self
                .ctx
                .expected_type
                .as_ref()
                .filter(|t| t.is_result())
                .and_then(|t| t.result_ok().cloned())
                .or_else(|| {
                    self.ctx
                        .current_return_type
                        .as_ref()
                        .filter(|t| t.is_result())
                        .and_then(|t| t.result_ok().cloned())
                })
                .unwrap_or(Type::Unknown);
            return Type::result_of(ok_ty, err_ty);
        }

        // Return parent union type for variant constructors
        if let Some(ty) = self.env.lookup(type_name).cloned()
            && let Type::Union { .. } = &ty
        {
            return ty;
        }
        if let Some(record) = inferred_record {
            return record;
        }
        if let Some(owner) = crate::record_resolution::owner(type_name, |name| {
            self.env.lookup_type(name).map(|info| info.def.clone())
        }) {
            return Type::Named(owner);
        }
        Type::Named(type_name.to_string())
    }

    fn generic_variant_signature(
        &mut self,
        owner: &str,
        name: &str,
        params: &[String],
    ) -> Option<(Vec<Type>, Vec<Option<String>>)> {
        let info = self.env.lookup_type(owner)?.clone();
        let TypeDef::Union(variants) = info.def else {
            return None;
        };
        let variant = variants.iter().find(|variant| variant.name == name)?;
        let labels = variant
            .fields
            .iter()
            .map(|field| field.name.clone())
            .collect();
        let previous = std::mem::replace(
            &mut self.active_type_params,
            params
                .iter()
                .map(|name| (name.clone(), Type::Named(name.clone())))
                .collect(),
        );
        let fields = variant
            .fields
            .iter()
            .map(|field| self.resolve_type(&field.type_ann))
            .collect();
        self.active_type_params = previous;
        Some((fields, labels))
    }

    fn check_variant_payload(&mut self, expression: &Expr, expected: Option<Type>) -> Type {
        if let Some(Type::Function { params, .. }) = &expected
            && matches!(expression.kind, ExprKind::Arrow { .. })
        {
            self.ctx.lambda_param_hints.clone_from(params);
            self.expr_types
                .resolution_mut()
                .callback_hints
                .insert(expression.id);
        }
        self.check_expr_with_expected(expression, expected)
    }

    /// Context belongs to this expression's result, not to arbitrary descendants.
    pub(super) fn check_expr_with_expected(
        &mut self,
        expression: &Expr,
        expected: Option<Type>,
    ) -> Type {
        let previous = std::mem::replace(&mut self.ctx.expected_type, expected);
        let actual = self.check_expr(expression);
        if matches!(self.ctx.expected_type.as_ref(), Some(Type::Function { return_type, .. }) if matches!(return_type.as_ref(), Type::Unit))
            && matches!(&actual, Type::Function { return_type, .. } if matches!(return_type.deep_resolved(), Type::Promise(_)))
        {
            self.emit_warning_with_help(
                "async callback supplied to a void-returning contract",
                expression.span,
                ErrorCode::AsyncVoidCallback,
                "the caller does not own this promise",
                "use a promise-aware API or explicitly transfer ownership with `Promise.detach` or `Promise.ignore`",
            );
        }
        self.ctx.expected_type = previous;
        actual
    }

    fn reject_opaque_variant(&mut self, owner: &str, span: Span) -> bool {
        if !self.local_type_names.contains(owner)
            && self.env.lookup_type(owner).is_some_and(|info| info.opaque)
        {
            self.emit_error(
                format!("cannot construct opaque type `{owner}` outside its defining module"),
                span,
                ErrorCode::OpaqueConstruction,
                "opaque representation is private",
            );
            return true;
        }
        false
    }

    fn check_generic_variant(
        &mut self,
        name: &str,
        union: &Type,
        params: &[String],
        args: &[Arg],
        span: Span,
    ) -> Type {
        let Type::Union { name: owner, .. } = union else {
            unreachable!("variant belongs to a union");
        };
        if self.reject_opaque_variant(owner, span) {
            return Type::Error;
        }
        let Some((fields, labels)) = self.generic_variant_signature(owner, name, params) else {
            return Type::Error;
        };
        let substitutions: HashMap<_, _> = params
            .iter()
            .map(|name| {
                let variable = Type::unbound(self.next_var);
                self.next_var += 1;
                (name.clone(), variable)
            })
            .collect();
        self.constrain_variant_from_context(owner, params, &substitutions);
        let inferred_params = params
            .iter()
            .filter(|name| substitutions[*name].is_unbound())
            .cloned()
            .collect::<Vec<_>>();
        let mut positional = 0;
        let mut inputs = Vec::with_capacity(args.len());
        let mut covered = vec![false; fields.len()];
        for arg in args {
            let (index, expression) = match arg {
                Arg::Positional(expression) => {
                    let index = positional;
                    positional += 1;
                    (Some(index), expression)
                }
                Arg::Named { label, value, .. } => (
                    labels.iter().position(|name| name.as_ref() == Some(label)),
                    value,
                ),
            };
            match index.and_then(|index| covered.get_mut(index)) {
                Some(used) if !*used => *used = true,
                Some(_) => self.emit_error(
                    "constructor field supplied more than once",
                    expression.span,
                    ErrorCode::TypeMismatch,
                    "remove the duplicate argument",
                ),
                None => self.emit_error(
                    "unknown constructor field or excess argument",
                    expression.span,
                    ErrorCode::TypeMismatch,
                    "use the variant's declared fields",
                ),
            }
            let template = index.and_then(|index| fields.get(index));
            let expected =
                template.map(|ty| Self::substitute_generics(ty, &substitutions).deep_resolved());
            let actual = self.check_variant_payload(expression, expected);
            if let Some(template) = template {
                let evidence = self.record_input_type(
                    Some(expression),
                    &actual,
                    RecordInputPurpose::Inference,
                );
                let mut conflict = false;
                Self::visit_generic_evidence(template, &evidence, params, &mut |name, evidence| {
                    if unify::unify(&substitutions[name], evidence).is_err() {
                        conflict = true;
                    }
                });
                inputs.push((template, actual, expression, conflict));
            }
        }
        if args.len() != fields.len() {
            self.emit_error(
                format!(
                    "`{name}` expects {} arguments, found {}",
                    fields.len(),
                    args.len()
                ),
                span,
                ErrorCode::TypeMismatch,
                "incorrect constructor argument count",
            );
        }
        let substitutions = substitutions
            .into_iter()
            .map(|(name, ty)| (name, ty.deep_resolved()))
            .collect();
        self.validate_variant_inputs(inputs, &substitutions, &inferred_params);
        let applied = Type::Applied {
            name: owner.clone(),
            args: params
                .iter()
                .map(|name| substitutions[name].clone())
                .collect(),
        };
        self.check_applied_erased_payloads(&applied, span);
        applied
    }

    fn validate_variant_inputs(
        &mut self,
        inputs: Vec<(&Type, Type, &Expr, bool)>,
        substitutions: &HashMap<String, Type>,
        inferred_params: &[String],
    ) {
        for (template, actual, expression, conflict) in inputs {
            let expected = Self::substitute_generics(template, substitutions);
            let actual =
                self.record_input_type(Some(expression), &actual, RecordInputPurpose::Validation);
            let mut consistent_evidence = true;
            Self::visit_generic_evidence(
                template,
                &actual,
                inferred_params,
                &mut |name, evidence| {
                    // The solution may still be a caller parameter awaiting generalization.
                    // Keep its identity instead of finalizing it to unknown.
                    consistent_evidence &=
                        self.record_types_compatible(evidence, &substitutions[name]);
                },
            );
            if conflict || !consistent_evidence || !self.record_types_compatible(&expected, &actual)
            {
                let (message, label) = self.type_mismatch_detail(&expected, &actual);
                self.emit_error(message, expression.span, ErrorCode::TypeMismatch, label);
            }
        }
    }

    fn constrain_variant_from_context(
        &self,
        owner: &str,
        params: &[String],
        substitutions: &HashMap<String, Type>,
    ) {
        if let Some(context) = &self.ctx.expected_type {
            let result = Type::Applied {
                name: owner.to_owned(),
                args: params
                    .iter()
                    .map(|name| Type::Named(name.clone()))
                    .collect(),
            };
            Self::visit_generic_evidence(&result, context, params, &mut |name, evidence| {
                let _ = unify::unify(&substitutions[name], evidence);
            });
        }
    }

    pub(super) fn record_constructor(&mut self, expr: &Expr, ty: &Type) {
        use crate::hir::Constructor;
        if matches!(
            self.expr_types.resolution().constructors.get(&expr.id),
            Some(Constructor::Foreign { construct: true })
        ) {
            return;
        }
        let name = match &expr.kind {
            ExprKind::Construct { type_name, .. } => type_name,
            ExprKind::Identifier(name) => name,
            _ => return,
        };
        let qualified_union = name
            .split_once('.')
            .map(|(owner, _)| self.resolve_type_to_concrete(&Type::Named(owner.to_owned())));
        let union_ty = match qualified_union.as_ref().or_else(|| self.env.lookup(name)) {
            Some(value @ Type::Union { .. }) => Some(value),
            _ => match ty {
                Type::Function { return_type, .. } => Some(return_type.as_ref()),
                _ => Some(ty),
            },
        };
        let constructor = if let Some(Type::Union {
            name: owner,
            variants,
        }) = union_ty
        {
            let tag = name.rsplit('.').next().unwrap_or(name);
            let Some((_, types)) = variants.iter().find(|(variant, _)| variant == tag) else {
                return;
            };
            if let Some(variant) = self.expr_types.resolution().variant(owner, tag) {
                let fields = self.constructor_variant_fields(owner, tag, types.len());
                Constructor::Variant {
                    owner: variant.owner,
                    variant,
                    tag: tag.to_string(),
                    fields,
                }
            } else {
                match (owner.as_str(), tag) {
                    ("Option", "Some") => Constructor::Some,
                    ("Option", "None") => Constructor::None,
                    ("Result", "Ok") => Constructor::Ok,
                    ("Result", "Err") => Constructor::Err,
                    _ => return,
                }
            }
        } else if let ExprKind::Construct { args, spread, .. } = &expr.kind {
            let resolved_name = match ty {
                Type::Named(owner) => owner.as_str(),
                _ => name.as_str(),
            };
            if let Some(owner) = self
                .expr_types
                .resolution()
                .named_type(resolved_name)
                .or_else(|| self.expr_types.resolution().named_type(name))
            {
                Constructor::Record {
                    owner,
                    factory: self
                        .expr_types
                        .resolution()
                        .factory_names
                        .get(name)
                        .cloned(),
                }
            } else if spread.is_some() || args.iter().any(|a| matches!(a, Arg::Named { .. })) {
                // Recovery for an unresolved record, not a positional JS constructor.
                return;
            } else {
                Constructor::Foreign {
                    construct: self.foreign_constructs.contains(&expr.id)
                        || (!self.foreign_calls.contains_key(&expr.id)
                            && !matches!(self.env.lookup(name), Some(Type::Function { .. }))),
                }
            }
        } else {
            return;
        };
        self.expr_types
            .resolution_mut()
            .constructors
            .insert(expr.id, constructor);
    }

    fn constructor_variant_fields(&self, owner: &str, tag: &str, count: usize) -> Vec<String> {
        self.env
            .lookup_type(owner)
            .and_then(|info| {
                if let TypeDef::Union(variants) = &info.def {
                    variants.iter().find(|v| v.name == tag).map(|v| {
                        v.fields
                            .iter()
                            .enumerate()
                            .map(|(i, f)| {
                                f.name.clone().unwrap_or_else(|| {
                                    crate::type_layout::positional_field_name(i, v.fields.len())
                                })
                            })
                            .collect()
                    })
                } else {
                    None
                }
            })
            .unwrap_or_else(|| {
                (0..count)
                    .map(|i| crate::type_layout::positional_field_name(i, count))
                    .collect()
            })
    }

    fn call_target(mut expr: &Expr) -> &Expr {
        loop {
            match &expr.kind {
                ExprKind::Grouped(inner)
                | ExprKind::Unary {
                    op: UnaryOp::Optional,
                    operand: inner,
                } => expr = inner,
                _ => break,
            }
        }
        expr
    }

    fn prepare_pipe_callee(&mut self, right: &Expr) -> Option<(ExprId, Type)> {
        let ExprKind::Call { callee, .. } = &right.kind else {
            return None;
        };
        let target = Self::call_target(callee);
        // A bare identifier may dispatch on the input. All other ordinary
        // callees, including grouped functions, can be checked before it.
        if matches!(callee.kind, ExprKind::Identifier(_)) {
            return None;
        }
        if let ExprKind::Member { object, field } = &target.kind
            && let ExprKind::Identifier(module) = &object.kind
        {
            if self.struct_methods.contains_key(field) {
                return None;
            }
            if !self.local_names.contains(module)
                && !self.env.has_local_binding(module)
                && self.stdlib.lookup(module, field).is_some()
            {
                return None;
            }
            if let Some(overloads) = self.for_block_overloads.get(field) {
                let receiver = self
                    .env
                    .lookup(module)
                    .map(super::dispatch::receiver_name)
                    .unwrap_or_else(|| module.as_str().into());
                if overloads.iter().any(|(name, _)| name == receiver.as_ref()) {
                    return None;
                }
            }
        }
        Some((callee.id, self.check_expr_with_expected(callee, None)))
    }

    fn pipe_input_context(
        &mut self,
        right: &Expr,
        checked_callee: Option<&Type>,
        array_literal: bool,
    ) -> Option<Type> {
        let (callee, args) = match &right.kind {
            ExprKind::Call { callee, args, .. } => (callee.as_ref(), args.as_slice()),
            _ => (right, &[][..]),
        };
        let callee = Self::call_target(callee);
        let signature = checked_callee.cloned().or_else(|| match &callee.kind {
            ExprKind::Identifier(name) => self.env.lookup(name).cloned(),
            ExprKind::Member { object, field } => {
                let ExprKind::Identifier(module) = &object.kind else {
                    return None;
                };
                if self.local_names.contains(module)
                    || self.env.has_local_binding(module)
                    || self.has_owner_method(module, field)
                {
                    return None;
                }
                self.stdlib
                    .lookup(module, field)
                    .map(|signature| Type::Function {
                        params: signature.params.clone(),
                        required_params: signature.params.len(),
                        return_type: Arc::new(signature.return_type.clone()),
                    })
            }
            _ => None,
        })?;
        let signature = self.resolve_type_to_concrete(&signature);
        let Type::Function {
            params,
            return_type,
            ..
        } = signature
        else {
            return None;
        };
        let (params, result) =
            hydrator::instantiate_signature(&params, &return_type, &mut self.next_var);
        // Only the callee's shared variables may carry result context back to
        // its input. A stage returning another type must not constrain its source.
        if let Some(expected) = &self.ctx.expected_type {
            let _ = unify::unify(&result, expected);
        }
        let expected = if args.iter().any(is_hole) {
            args.iter()
                .enumerate()
                .filter(|(_, arg)| is_hole(arg))
                .filter_map(|(index, arg)| {
                    let slot = match arg {
                        Arg::Positional(_) => Some(index),
                        Arg::Named { label, .. } => match &callee.kind {
                            ExprKind::Identifier(name) => self
                                .fn_param_names
                                .get(name)
                                .and_then(|names| names.iter().position(|name| name == label)),
                            _ => Some(index),
                        },
                    }?;
                    params.get(slot)
                })
                .filter(|ty| !ty.is_undetermined())
                .reduce(|first, next| {
                    if array_literal
                        && !matches!(first, Type::Tuple(_))
                        && matches!(next, Type::Tuple(_))
                    {
                        next
                    } else {
                        first
                    }
                })
        } else {
            params.first()
        }?;
        Some(expected.deep_resolved())
    }

    #[allow(clippy::too_many_lines)]
    fn check_pipe_right(&mut self, left_ty: &Type, right: &Expr, array_literal: bool) -> Type {
        let dispatch_expr = match &right.kind {
            ExprKind::Call { callee, .. } => callee.as_ref(),
            _ => right,
        };
        // Handle `x |> Module.func` or `x |> Module.func(args)` — stdlib member access
        let member_info = match &right.kind {
            ExprKind::Member { object, field } => {
                if let ExprKind::Identifier(module) = &object.kind {
                    Some((module.as_str(), field.as_str()))
                } else {
                    None
                }
            }
            ExprKind::Call { callee, .. } => {
                if let ExprKind::Member { object, field } = &callee.kind {
                    if let ExprKind::Identifier(module) = &object.kind {
                        Some((module.as_str(), field.as_str()))
                    } else {
                        None
                    }
                } else {
                    None
                }
            }
            _ => None,
        };

        if let Some((module, func_name)) = member_info
            && !self.local_names.contains(module)
            && !self.env.has_local_binding(module)
            && !self.has_owner_method(module, func_name)
            && let Some(stdlib_fn) = self.stdlib.lookup(module, func_name).cloned()
        {
            let module = stdlib_fn.module;
            self.unused.used_names.insert(module.to_string());
            let display = format!("{module}.{func_name}");
            self.record_dispatch(
                dispatch_expr.id,
                module,
                func_name,
                dispatch_expr.span,
                true,
                None,
            );
            let result = self.validate_stdlib_pipe_call(&stdlib_fn, &display, left_ty, right);
            if module == "Option" && func_name == "unwrapOrDefault" {
                self.validate_struct_default(&result, right.span);
            }
            return result;
        }

        let method_owner = match &dispatch_expr.kind {
            ExprKind::Identifier(name)
                if !self.local_names.contains(name) && !self.env.has_local_binding(name) =>
            {
                self.struct_methods.get(name).and_then(|methods| {
                    let owner = super::dispatch::receiver_name(left_ty);
                    let owner = self
                        .method_owners
                        .get(owner.as_ref())
                        .map_or(owner, |local| local.clone().into());
                    methods
                        .get(owner.as_ref())
                        .filter(|method| method.takes_self())
                        .map(|_| (owner, name.as_str()))
                })
            }
            ExprKind::Member { .. } => member_info
                .filter(|(owner, field)| {
                    self.struct_methods
                        .get(*field)
                        .is_some_and(|methods| methods.contains_key(*owner))
                })
                .map(|(owner, field)| (owner.into(), field)),
            _ => None,
        };
        if let Some((owner, name)) = method_owner {
            self.record_dispatch(
                dispatch_expr.id,
                &owner,
                name,
                dispatch_expr.span,
                false,
                None,
            );
            self.ctx.pipe_input_type = Some(left_ty.clone());
            return if matches!(right.kind, ExprKind::Call { .. }) {
                self.check_expr_with_pipe_literal(right, array_literal)
            } else {
                self.check_call(right, &[], &[], right, array_literal)
            };
        }
        // Qualified for-block call: `row |> AccentRow.toModel` or `row |> AccentRow.toModel(args)`
        if let Some((type_name, func_name)) = member_info
            && let Some(overloads) = self.for_block_overloads.get(func_name)
            && let receiver = self
                .env
                .lookup(type_name)
                .map(super::dispatch::receiver_name)
                .map_or_else(|| type_name.to_string(), |name| name.into_owned())
            && let Some((_, fn_type)) = overloads.iter().find(|(tn, _)| tn == &receiver)
        {
            let result = match fn_type {
                Type::Function { return_type, .. } => return_type.as_ref().clone(),
                _ => Type::Unknown,
            };
            self.unused.used_names.insert(func_name.to_string());
            self.unused.used_names.insert(type_name.to_string());
            self.record_dispatch(
                dispatch_expr.id,
                &receiver,
                func_name,
                dispatch_expr.span,
                false,
                None,
            );
            return result;
        }
        // Extract the bare function name from the right side
        let bare_name = match &right.kind {
            ExprKind::Identifier(name) => Some(name.as_str()),
            ExprKind::Call { callee, .. } => match &callee.kind {
                ExprKind::Identifier(name) => Some(name.as_str()),
                _ => None,
            },
            _ => None,
        };

        // The nearest lexical binding wins, even when it is not callable.
        if let Some(name) = bare_name
            && !self.stdlib.is_module(name)
            && !self.local_names.contains(name)
            && !self.env.has_local_binding(name)
            && self.resolve_for_block_overload(name, left_ty).is_none()
        {
            // Type-directed: the piped type names the module, so
            // `[1, 2] |> reverse` is `Array.reverse`.
            if let Some(m) = Lift::receiver(left_ty, name)
                .or_else(|| type_layout::type_to_stdlib_module(left_ty))
                && let Some(stdlib_fn) = self.stdlib.lookup(m, name).cloned()
            {
                self.unused.used_names.insert(name.to_string());
                let display = format!("{m}.{name}");
                self.record_dispatch(dispatch_expr.id, m, name, dispatch_expr.span, true, None);
                return self.validate_stdlib_pipe_call(&stdlib_fn, &display, left_ty, right);
            }

            // Name-based fallback: the piped type names no module, so take the
            // first stdlib function that carries the name.
            if let Some(stdlib_fn) = self
                .stdlib
                .lookup_by_name(name)
                .first()
                .map(|f| (*f).clone())
            {
                self.unused.used_names.insert(name.to_string());
                self.record_dispatch(
                    dispatch_expr.id,
                    stdlib_fn.module,
                    name,
                    dispatch_expr.span,
                    true,
                    None,
                );
                return self.validate_stdlib_pipe_call(&stdlib_fn, name, left_ty, right);
            }
        }

        // For-block overload resolution: if the function has multiple overloads
        // (e.g. toModel on AccentRow vs EntryRow), select based on piped type.
        // Uses a temporary scope so the overload doesn't leak to subsequent code.
        let has_overload = bare_name.is_some_and(|name| {
            self.resolve_for_block_overload(name, left_ty)
                .is_some_and(|fn_type| {
                    self.record_overload_dispatch(
                        dispatch_expr.id,
                        name,
                        left_ty,
                        dispatch_expr.span,
                    );
                    self.env.push_scope();
                    self.env.define(name, fn_type);
                    true
                })
        });

        // Trait-bounded generic dispatch: if the left side is a type parameter
        // with trait bounds, resolve the method from the trait definition.
        let has_trait_method =
            if !has_overload
                && let Some(name) = bare_name
                && !self.env.has_local_binding(name)
                && let Type::Named(type_param) = left_ty
            {
                let bounds = self.env.get_type_param_bounds(type_param.as_str()).cloned();
                if let Some(bounds) = bounds {
                    let fn_type = self.resolve_trait_method(name, &bounds, dispatch_expr.id);
                    if let Some(fn_type) = fn_type {
                        let trait_name =
                            bounds
                                .iter()
                                .find(|bound| {
                                    self.traits.trait_defs.get(bound.as_str()).is_some_and(
                                        |methods| methods.iter().any(|method| method.name == name),
                                    )
                                })
                                .cloned();
                        self.record_dispatch(
                            dispatch_expr.id,
                            type_param,
                            name,
                            dispatch_expr.span,
                            false,
                            trait_name,
                        );
                        self.env.push_scope();
                        self.env.define(name, fn_type);
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
            } else {
                false
            };

        // Default: check normally, with pipe context for arg validation
        let previous = self.ctx.pipe_input_type.replace(left_ty.clone());
        let right_ty = self.check_expr_with_pipe_literal(right, array_literal);
        self.ctx.pipe_input_type = previous;

        if has_overload || has_trait_method {
            self.env.pop_scope();
        }

        // A bare function or member stage calls the selected value with the pipe input.
        if let ExprKind::Identifier(name) | ExprKind::Member { field: name, .. } = &right.kind {
            if right_ty.overload_signatures().is_some()
                && let Some(result) = self.resolve_explicit_overload(
                    name,
                    dispatch_expr.id,
                    &[],
                    std::slice::from_ref(left_ty),
                    1,
                    right.span,
                    &[],
                )
            {
                return result;
            }
            match right_ty {
                Type::Function {
                    params,
                    return_type,
                    required_params,
                } => {
                    // Instantiate Generic vars as fresh Unbound, then unify
                    // the first param with the piped-in type so the callee's
                    // type parameters pick up `left_ty`'s shape. Without this,
                    // `a |> genericFn` leaves the generic vars unsolved and
                    // the return type comes back as a bare `?T1`.
                    let (inst_params, inst_ret) =
                        hydrator::instantiate_signature(&params, &return_type, &mut self.next_var);
                    if let Some(first_param) = inst_params.first() {
                        let expects_literal = self
                            .resolve_type_to_concrete(first_param)
                            .has_string_literal_constraint();
                        let literal = self
                            .ctx
                            .pipe_input_literal
                            .as_ref()
                            .filter(|_| expects_literal)
                            .map(|value| Type::StringLiteral(value.clone()));
                        let left_ty = literal.as_ref().unwrap_or(left_ty);
                        let _ = unify::unify(first_param, left_ty);
                        self.check_native_required_fields(right, 0, left_ty, right.span);
                        let resolved_first = first_param.deep_resolved();
                        if !self.types_compatible(&resolved_first, left_ty)
                            && !((self
                                .expr_types
                                .resolution()
                                .foreign_types
                                .contains_key(&right.id)
                                || self.foreign_calls.contains_key(&right.id))
                                && self.native_argument_compatible(
                                    &resolved_first,
                                    left_ty,
                                    None,
                                    self.foreign_calls.contains_key(&right.id),
                                ))
                        {
                            let (msg, label) = self.type_mismatch_detail(&resolved_first, left_ty);
                            self.emit_error(
                                format!("argument 1 to `{name}`: {msg}"),
                                right.span,
                                ErrorCode::TypeMismatch,
                                label,
                            );
                        }
                    }
                    self.expr_types.insert(
                        right.id,
                        Arc::new(Type::Function {
                            params: inst_params.iter().map(Type::deep_resolved).collect(),
                            return_type: Arc::new(inst_ret.deep_resolved()),
                            required_params,
                        }),
                    );
                    let result = inst_ret.deep_resolved();
                    self.record_call(right, right, &[], &result, true);
                    return result;
                }
                // Unknown/Error types: don't error (not enough info or error already emitted)
                Type::Unknown | Type::Error | Type::Var(_) => {}
                // Non-function types: error
                _ => {
                    self.emit_error(
                        format!(
                            "cannot pipe into `{name}`: expected a function, found `{right_ty}`"
                        ),
                        right.span,
                        ErrorCode::TypeMismatch,
                        "not a function",
                    );
                }
            }
        }

        right_ty
    }

    fn check_shorthand_body(
        &mut self,
        field_ty: Type,
        predicate: &Option<(BinOp, Box<Expr>)>,
        span: Span,
    ) -> Type {
        let Some((op, rhs)) = predicate else {
            return field_ty;
        };
        let rhs_ty = self
            .expr_types
            .get(&rhs.id)
            .map(|ty| ty.as_ref().clone())
            .unwrap_or_else(|| self.check_shorthand_rhs(rhs));
        self.check_binary_types(field_ty, *op, &rhs_ty, span, rhs.span, span)
    }

    fn check_shorthand_rhs(&mut self, rhs: &Expr) -> Type {
        // This expression executes in a generated callback, not its enclosing
        // function or collect block. Propagation cannot escape that callback.
        let outer_return = self.ctx.current_return_type.replace(Type::Unknown);
        let outer_collect = std::mem::take(&mut self.ctx.inside_collect);
        let outer_propagation = self.ctx.propagation.take();
        let outer_callback = self.ctx.callback.replace(super::CallbackKind::Shorthand);
        let outer_errors = self.ctx.collect_err_type.take();
        let rhs_ty = self.check_expr_with_expected(rhs, None);
        self.ctx.current_return_type = outer_return;
        self.ctx.inside_collect = outer_collect;
        self.ctx.propagation = outer_propagation;
        self.ctx.collect_err_type = outer_errors;
        self.ctx.callback = outer_callback;
        rhs_ty
    }

    pub(super) fn check_stdlib_callback_returns(&mut self) {
        // A partial application's later call can finish specializing a
        // callback. Validate after inference, not just at adapter creation.
        let returns: Vec<_> = self
            .expr_types
            .resolution()
            .dispatch
            .iter()
            .filter(|(_, dispatch)| dispatch.stdlib)
            .filter_map(|(id, dispatch)| {
                let Type::Function { return_type, .. } = self.expr_types.get(id)?.as_ref() else {
                    return None;
                };
                Some((return_type.deep_resolved(), dispatch.span))
            })
            .collect();
        for (return_type, span) in returns {
            self.check_applied_erased_payloads(&return_type, span);
        }
        let comparisons: Vec<_> = self
            .expr_types
            .resolution()
            .dispatch
            .iter()
            .filter(|(_, d)| {
                d.stdlib
                    && d.method == "eq"
                    && matches!(d.receiver.as_str(), "Array" | "Map" | "Set")
            })
            .filter_map(|(id, d)| {
                let Type::Function { params, .. } = self.expr_types.get(id)?.as_ref() else {
                    return None;
                };
                Some((params.first()?.deep_resolved(), d.span))
            })
            .collect();
        for (ty, span) in comparisons {
            if !self.derived_eq_comparable(&ty) {
                self.emit_error_with_help(
                    format!("cannot structurally compare `{ty}`"), span,
                    ErrorCode::InvalidComparison, "collection elements must support Eq",
                    "derive Eq or implement Eq for the element type; use `==` for identity comparison");
            }
        }
    }

    fn specialize_stdlib_type_args(
        &mut self,
        display: &str,
        args: &[TypeExpr],
        return_type: &Type,
        span: Span,
    ) {
        if matches!(display, "Map.empty" | "Set.empty") {
            let arity = if display == "Map.empty" { 2 } else { 1 };
            if !args.is_empty() {
                self.check_type_arg_arity(display, arity, args.len(), span);
                for (index, arg) in args.iter().enumerate() {
                    let slot = match (return_type, index) {
                        (Type::Map { key, .. }, 0) => Some(key.as_ref()),
                        (Type::Map { value, .. }, 1) => Some(value.as_ref()),
                        (Type::Set { element }, 0) => Some(element.as_ref()),
                        _ => None,
                    };
                    let selected = self.resolve_type(arg);
                    if let Some(slot) = slot {
                        let _ = unify::unify(slot, &selected);
                    }
                }
            }
            return;
        }
        if display != "JSON.parse" || args.is_empty() {
            return;
        }
        self.check_type_arg_arity(display, 1, args.len(), span);
        for (index, arg) in args.iter().enumerate() {
            let selected = self.resolve_type(arg);
            if index == 0
                && let Some(success) = return_type.result_ok()
            {
                let _ = unify::unify(success, &selected);
            }
        }
    }

    // A shorthand needs the callback's input type. A stdlib member passed as
    // a value denotes the function, not the result of invoking it.
    fn check_stdlib_value(&mut self, expr: &Expr, expected: Option<&Type>) -> Type {
        // Select the applicable sortWith overload before propagating context
        // into a comparator list or a traditional two-argument lambda.
        let selected = expected.and_then(|ty| {
            let Type::TsUnion(parts) = ty else {
                return None;
            };
            if !matches!(parts.as_slice(), [Type::Function { .. }, Type::Array(_)]) {
                return None;
            }
            parts.iter().find(|part| {
                matches!(
                    (&expr.kind, part),
                    (ExprKind::Array(_), Type::Array(_))
                        | (
                            ExprKind::Arrow { .. } | ExprKind::Call { .. },
                            Type::Function { .. }
                        )
                )
            })
        });
        let expected = selected.or(expected);
        if matches!(expr.kind, ExprKind::Arrow { .. })
            && let Some(Type::Function { params, .. }) = expected.map(Type::resolved)
        {
            self.ctx.lambda_param_hints = params.iter().map(Type::resolved).collect();
        }
        let actual = self.check_expr_with_expected(expr, expected.cloned());
        let actual = if expected.is_some_and(|ty| {
            self.resolve_type_to_concrete(&ty.deep_resolved())
                .has_string_literal_constraint()
        }) {
            self.refine_literal_result(expr, actual)
        } else {
            actual
        };
        // Give tuple-producing literals output context without imposing a
        // tuple annotation on arbitrary existing values returned by callbacks.
        if let ExprKind::Arrow { body, .. } = &expr.kind {
            let mut result = body.as_ref();
            while let ExprKind::Grouped(inner) = &result.kind {
                result = inner;
            }
            if matches!(result.kind, ExprKind::Tuple(_)) {
                self.expr_types
                    .resolution_mut()
                    .tuple_callback_returns
                    .insert(expr.id);
            }
        }
        let Some(Type::Function { params, .. }) = expected else {
            return actual;
        };
        let callback = match &expr.kind {
            ExprKind::DotShorthand { field, predicate } if !params.is_empty() => {
                let input = params[0].deep_resolved();
                let field_ty = self.resolve_member_type(&input, field, expr.span);
                Type::Function {
                    params: vec![input],
                    required_params: 1,
                    return_type: Arc::new(
                        self.check_shorthand_body(field_ty, predicate, expr.span),
                    ),
                }
            }
            ExprKind::Member { object, field }
                if let ExprKind::Identifier(module) = &object.kind
                    && !self.local_names.contains(module)
                    && !self.env.has_local_binding(module)
                    && !self.has_owner_method(module, field)
                    && let Some(f) = self.stdlib.lookup(module, field) =>
            {
                if module == "Promise" && field == "await" {
                    self.emit_error(
                        "`Promise.await` cannot be used as a callback",
                        expr.span,
                        ErrorCode::TypeMismatch,
                        "use an explicit async callback with an API that accepts promises",
                    );
                    return Type::Error;
                }
                let variadic = f.is_variadic();
                let (callback_params, ret) =
                    hydrator::instantiate_signature(&f.params, &f.return_type, &mut self.next_var);
                // Variadic native operations receive the arguments supplied
                // by this callback contract, not an empty registry signature.
                let params = if variadic {
                    params.clone()
                } else {
                    callback_params
                };
                self.record_dispatch(expr.id, module, field, expr.span, true, None);
                Type::Function {
                    required_params: params.len(),
                    params,
                    return_type: Arc::new(ret),
                }
            }
            _ => return actual,
        };
        self.expr_types.insert(expr.id, Arc::new(callback.clone()));
        callback
    }

    fn specialize_callback(&mut self, actual: Type) -> Type {
        if matches!(actual, Type::Function { .. }) {
            // Passing a polymorphic function specializes this use,
            // not its stored binding. Enclosing type parameters
            // remain rigid, just as when calling callback params.
            let mut mapping = HashMap::new();
            super::type_var::map_children(&actual, &mut |ty| {
                let id = ty.var_id()?;
                if !ty.is_generic_var()
                    || self
                        .active_type_params
                        .values()
                        .any(|active| active.var_id() == Some(id))
                {
                    return None;
                }
                Some(
                    mapping
                        .entry(id)
                        .or_insert_with(|| {
                            let fresh = Type::unbound(self.next_var);
                            self.next_var += 1;
                            fresh
                        })
                        .clone(),
                )
            })
        } else {
            actual
        }
    }

    fn lift_argument(
        &mut self,
        lift: &mut Lift,
        slot: usize,
        actual: Type,
        expected: Option<&Type>,
        span: Span,
    ) -> Type {
        if slot != 1 {
            return lift.argument(slot, actual);
        }
        let actual = self.specialize_callback(actual);
        if let Type::Function {
            params,
            return_type,
            ..
        } = &actual
        {
            // Resolve identity-like generic callbacks from their input before
            // deciding which side of the container owns the promise.
            if let Some(Type::Function { params: inputs, .. }) = expected {
                for (input, param) in inputs.iter().zip(params) {
                    let _ = unify::unify(input, param);
                }
            }
            let output = return_type.resolved();
            if output.is_generic_var()
                || matches!(&output, Type::TsUnion(parts) if parts.iter().any(|t| matches!(t.resolved(), Type::Promise(_))))
            {
                self.emit_error_with_help(
                    "cannot infer whether this mapper returns a promise", span, ErrorCode::TypeMismatch,
                    "the callback needs a consistent synchronous or asynchronous result",
                    "return a Promise on every path, or wrap the value in a record to store it as data",
                );
            }
        }
        lift.argument(slot, actual)
    }

    fn unify_stdlib_argument(&mut self, expected: &Type, actual: &Type) {
        if let (
            Type::Function {
                params,
                return_type,
                ..
            },
            Type::Function {
                params: taken,
                return_type: ret,
                ..
            },
        ) = (expected, actual)
            && taken.len() <= params.len()
        {
            // Ignoring supplied callback arguments is valid. Full-function
            // unification requires equal arity and would leave the result
            // generic unconstrained even when the callback returns a known type.
            for (param, input) in params.iter().zip(taken) {
                let _ = unify::unify(param, input);
            }
            let _ = unify::unify(return_type, ret);
        } else {
            let actual = self.nullable_argument_evidence(expected, actual);
            let _ = unify::unify(expected, &actual);
        }
    }

    fn nullable_argument_evidence(&self, expected: &Type, actual: &Type) -> Type {
        fn normalize(checker: &Checker, ty: &Type, depth: usize) -> Type {
            if depth >= 64 {
                return ty.clone();
            }
            if let Some(alias) = checker.unfold_structural_alias(ty) {
                return normalize(checker, &alias, depth + 1);
            }
            match ty.resolved() {
                Type::TsUnion(members) => Checker::union_members(
                    members
                        .iter()
                        .map(|ty| normalize(checker, ty, depth + 1))
                        .collect(),
                ),
                ty => ty,
            }
        }
        if matches!(&expected.resolved(), Type::TsUnion(members)
            if members.iter().any(|ty| matches!(ty, Type::Null)))
        {
            normalize(self, actual, 0)
        } else {
            actual.clone()
        }
    }

    // The fallback is an alternative result, not a value stored in the wrapper.
    // Widen only the output and fallback slot; keep the input and error type intact.
    fn widen_nullable_fallback(
        &mut self,
        display: &str,
        index: usize,
        expected: &mut Type,
        result: &mut Type,
        actual: &Type,
    ) {
        if index != 1 {
            return;
        }
        let lazy = match display {
            "Option.unwrapOr" | "Result.unwrapOr" => false,
            "Option.unwrapOrElse" | "Result.unwrapOrElse" => true,
            _ => return,
        };
        let fallback = if lazy {
            let Type::Function { return_type, .. } = actual else {
                return;
            };
            return_type.as_ref()
        } else {
            actual
        };
        let fallback = self.normalize_nullable_type(fallback, 0);
        if !matches!(&fallback, Type::Null)
            && !matches!(&fallback, Type::TsUnion(parts) if parts.contains(&Type::Null))
        {
            return;
        }
        let payload = result.deep_resolved();
        if payload.is_undetermined() || self.types_compatible(&payload, &Type::Null) {
            return;
        }
        let widened = Self::union_members(vec![payload, Type::Null]);
        if !self.record_types_compatible(&widened, &fallback) {
            return;
        }
        if lazy && let Type::Function { return_type, .. } = expected {
            *return_type = Arc::new(widened.clone());
        } else {
            *expected = widened.clone();
        }
        *result = widened;
    }

    fn check_unmapped_or_throw(&mut self, input: &Type, span: Span) {
        let Some(error) = input.result_err() else {
            return;
        };
        let error = error.deep_resolved();
        if error.is_undetermined() || !self.types_compatible(&Type::Named("Error".into()), &error) {
            self.emit_error(
                "`Result.orThrow` requires an Error payload or an error mapper",
                span,
                ErrorCode::TypeMismatch,
                "map the error explicitly, for example with Error.fromUnknown",
            );
        }
    }

    fn resolve_stdlib_return(
        &mut self,
        display: &str,
        result: &Type,
        null_only: bool,
        span: Span,
    ) -> Type {
        let result = result.deep_resolved();
        if display == "Result.try" {
            let Some(payload) = result.result_ok() else {
                return result;
            };
            let mut asynchronous = false;
            fn awaited(ty: &Type, asynchronous: &mut bool) -> Type {
                match ty.deep_resolved() {
                    Type::Promise(inner) => {
                        *asynchronous = true;
                        awaited(&inner, asynchronous)
                    }
                    Type::TsUnion(parts) => Checker::union_members(
                        parts
                            .iter()
                            .map(|part| awaited(part, asynchronous))
                            .collect(),
                    ),
                    other => other,
                }
            }
            let payload = awaited(payload, &mut asynchronous);
            let error = result.result_err().cloned().unwrap_or(Type::Unknown);
            let error = if error.is_unbound() {
                Type::Unknown
            } else {
                error
            };
            if matches!(error.deep_resolved(), Type::Promise(_))
                || matches!(&error.deep_resolved(), Type::TsUnion(parts) if parts.iter().any(|part| matches!(part.deep_resolved(), Type::Promise(_))))
            {
                self.emit_error(
                    "`Result.try` requires a synchronous error mapper",
                    span,
                    ErrorCode::TypeMismatch,
                    "return an error value, not a Promise",
                );
            }
            let captured = Type::result_of(payload, error);
            return if asynchronous {
                Type::Promise(Arc::new(captured))
            } else {
                captured
            };
        }
        if display == "Option.fromNullable"
            && null_only
            && result.option_inner().is_some_and(Type::is_unbound)
        {
            Type::option_of(Type::Never)
        } else if display == "Option.fromNullable"
            && result.option_inner().is_some_and(Type::is_undetermined)
        {
            self.emit_error("cannot infer a safe payload for `Option.fromNullable`",
                span, ErrorCode::TypeMismatch,
                "annotate the input with a concrete nullable type; unresolved inputs may contain undefined");
            Type::Error
        } else {
            result
        }
    }

    fn stdlib_compatible(&self, expected: &Type, actual: &Type) -> bool {
        // Native Map identity comes from TSRS's StandardMap projection, not
        // the spelling or structural members of an arbitrary foreign type.
        if matches!(expected.resolved().without_readonly(), Type::Map { .. })
            && matches!(actual.resolved().without_readonly(), Type::Foreign { .. })
        {
            return false;
        }
        // A callback may ignore arguments supplied by the library.
        if let (
            Type::Function {
                params,
                return_type,
                ..
            },
            Type::Function {
                params: taken,
                return_type: ret,
                ..
            },
        ) = (expected, actual)
        {
            return taken.len() <= params.len()
                && params
                    .iter()
                    .zip(taken)
                    // A callback must accept every value the library can supply.
                    .all(|(supplied, accepted)| self.record_types_compatible(accepted, supplied))
                && self.types_compatible(return_type, ret);
        }
        self.types_compatible(expected, actual)
    }

    fn check_pipe_input(
        &mut self,
        param: &Type,
        input: &Type,
        display_name: &str,
        position: usize,
        span: Span,
    ) {
        let expects_literal = self
            .resolve_type_to_concrete(&param.deep_resolved())
            .has_string_literal_constraint();
        let literal = self
            .ctx
            .pipe_input_literal
            .as_ref()
            .filter(|_| expects_literal)
            .map(|value| Type::StringLiteral(value.clone()));
        let input = literal.as_ref().unwrap_or(input);
        self.unify_stdlib_argument(param, input);
        let expected = param.deep_resolved();
        if !self.stdlib_compatible(&expected, input) {
            let (msg, label) = self.type_mismatch_detail(&expected, input);
            self.emit_error(
                format!("argument {position} to `{display_name}`: {msg}"),
                span,
                ErrorCode::TypeMismatch,
                label,
            );
        }
    }

    fn check_stdlib_mutation_receiver(
        &mut self,
        module: &str,
        name: &str,
        receiver: &Type,
        span: Span,
    ) {
        let writes = match module {
            "Array" => matches!(
                name,
                "sort"
                    | "reverse"
                    | "push"
                    | "pop"
                    | "shift"
                    | "unshift"
                    | "splice"
                    | "fill"
                    | "copyWithin"
            ),
            "Map" => matches!(
                name,
                "set" | "delete" | "clear" | "getOrInsert" | "getOrInsertComputed"
            ),
            "Set" => matches!(name, "add" | "delete" | "clear"),
            _ => false,
        };
        if writes && receiver.resolved().readonly_inner().is_some() {
            self.emit_error(
                "cannot mutate a readonly collection",
                span,
                ErrorCode::InvalidAssignment,
                "this method writes to its receiver",
            );
        }
    }

    /// Validate a stdlib function call in a pipe, checking the first parameter type,
    /// resolving generic return types, and checking additional arguments.
    fn validate_stdlib_pipe_call(
        &mut self,
        stdlib_fn: &crate::stdlib::StdlibFn,
        display_name: &str,
        left_ty: &Type,
        right: &Expr,
    ) -> Type {
        // `x |> f` and `x |> f(a, b)` both reach here. The bare form supplies
        // no arguments beyond the piped value.
        let call_args: &[Arg] = match &right.kind {
            ExprKind::Call { args, .. } => args,
            _ => &[],
        };

        // Instantiate the stdlib signature so Generics become fresh Unbounds.
        let (mut inst_params, mut inst_ret) = hydrator::instantiate_signature(
            &stdlib_fn.params,
            &stdlib_fn.return_type,
            &mut self.next_var,
        );
        if let ExprKind::Call { type_args, .. } = &right.kind {
            self.specialize_stdlib_type_args(display_name, type_args, &inst_ret, right.span);
        }

        // Explicit holes replace their slots; only an implicit pipe adds a slot.
        let prefix = usize::from(!call_args.iter().any(is_hole));
        let liftable = Lift::supports(stdlib_fn.module, stdlib_fn.name);
        let mut lift = Lift::default();
        let normalized;
        let left_ty = if liftable {
            let slot = call_args.iter().position(is_hole).unwrap_or(0);
            normalized = self.lift_argument(
                &mut lift,
                slot,
                left_ty.resolved(),
                inst_params.get(slot),
                right.span,
            );
            &normalized
        } else {
            left_ty
        };
        if prefix == 1 || call_args.first().is_some_and(is_hole) {
            self.check_stdlib_mutation_receiver(
                stdlib_fn.module,
                stdlib_fn.name,
                left_ty,
                right.span,
            );
        }
        if prefix == 1
            && let Some(first_param) = inst_params.first()
        {
            self.check_pipe_input(first_param, left_ty, display_name, 1, right.span);
        }
        if display_name == "Result.orThrow" && prefix + call_args.len() == 1 {
            self.check_unmapped_or_throw(left_ty, right.span);
        }

        // As with qualified calls, constrain generics from values before
        // checking callbacks. In `items |> reduce((acc, item) => ..., seed)`,
        // the seed determines acc's shape even though it follows the callback.
        // This is checker order only; codegen preserves evaluation order.
        let mut checked_args = Vec::with_capacity(call_args.len());
        for callbacks in [false, true] {
            for (i, arg) in call_args.iter().enumerate() {
                let (Arg::Positional(e) | Arg::Named { value: e, .. }) = arg;
                let inst_param = inst_params.get(i + prefix);
                if is_hole(arg) {
                    if !callbacks && let Some(param) = inst_params.get_mut(i + prefix) {
                        self.widen_nullable_fallback(
                            display_name,
                            i + prefix,
                            param,
                            &mut inst_ret,
                            left_ty,
                        );
                        self.check_pipe_input(param, left_ty, display_name, i + 1, e.span);
                    }
                    continue;
                }
                if matches!(e.kind, ExprKind::Arrow { .. }) != callbacks {
                    continue;
                }
                if let Some(p) = inst_param
                    && let Type::Function { params, .. } = p.resolved()
                {
                    self.ctx.lambda_param_hints = params.iter().map(|p| p.resolved()).collect();
                }
                let actual_ty = self.check_stdlib_value(e, inst_param);
                if i + prefix == 0 {
                    self.check_stdlib_mutation_receiver(
                        stdlib_fn.module,
                        stdlib_fn.name,
                        &actual_ty,
                        e.span,
                    );
                }
                let actual_ty = if liftable {
                    self.lift_argument(&mut lift, i + prefix, actual_ty, inst_param, e.span)
                } else {
                    actual_ty
                };
                self.ctx.lambda_param_hints.clear();
                if let Some(p) = inst_params.get_mut(i + prefix) {
                    self.widen_nullable_fallback(
                        display_name,
                        i + prefix,
                        p,
                        &mut inst_ret,
                        &actual_ty,
                    );
                    self.unify_stdlib_argument(p, &actual_ty);
                    checked_args.push((i + prefix, actual_ty, e.span));
                }
            }
        }

        self.validate_stdlib_pipe_arguments(display_name, &inst_params, checked_args);

        self.check_stdlib_arity(
            display_name,
            stdlib_fn.params.len(),
            prefix + call_args.len(),
            stdlib_fn.is_variadic(),
            right.span,
            "the piped value counts as argument 1",
        );

        // Foreign input: generics can't be resolved, propagate Foreign
        // so chained calls like db.insert(...).values(...).returning() |> await
        // don't collapse to Unknown.
        let null_only = matches!(self.normalize_nullable_type(left_ty, 0), Type::Null);
        let resolved_ret =
            self.resolve_stdlib_return(display_name, &inst_ret, null_only, right.span);
        self.record_stdlib_pipe_equality(stdlib_fn, right, inst_params);
        self.finish_stdlib_pipe_return(right, left_ty, lift, resolved_ret)
    }

    fn finish_stdlib_pipe_return(
        &mut self,
        right: &Expr,
        left_ty: &Type,
        lift: Lift,
        resolved_ret: Type,
    ) -> Type {
        if lift.input || lift.callback {
            let id = match &right.kind {
                ExprKind::Call { callee, .. } => callee.id,
                _ => right.id,
            };
            return self.lifted_result(id, lift, resolved_ret);
        }
        match (&resolved_ret, left_ty) {
            (_, Type::Foreign { .. }) if matches!(resolved_ret, Type::Var(_)) => left_ty.clone(),
            _ if left_ty.is_result()
                && matches!(left_ty.result_ok(), Some(Type::Foreign { .. }))
                && matches!(resolved_ret, Type::Var(_)) =>
            {
                left_ty.clone()
            }
            _ => resolved_ret,
        }
    }

    fn validate_stdlib_pipe_arguments(
        &mut self,
        display_name: &str,
        params: &[Type],
        checked_args: Vec<(usize, Type, Span)>,
    ) {
        // Validate after inference so later arguments can constrain shared
        // generic variables without losing the original offending span.
        for (index, actual_ty, arg_span) in checked_args {
            let expected = params[index].deep_resolved();
            if !self.stdlib_compatible(&expected, &actual_ty) {
                let (msg, label) = self.type_mismatch_detail(&expected, &actual_ty);
                self.emit_error(
                    format!("argument {} to `{display_name}`: {msg}", index + 1),
                    arg_span,
                    ErrorCode::TypeMismatch,
                    label,
                );
            }
        }
    }

    fn record_stdlib_pipe_equality(
        &mut self,
        stdlib_fn: &crate::stdlib::StdlibFn,
        right: &Expr,
        params: Vec<Type>,
    ) {
        if stdlib_fn.name == "eq" && matches!(stdlib_fn.module, "Array" | "Map" | "Set") {
            let id = match &right.kind {
                ExprKind::Call { callee, .. } => callee.id,
                _ => right.id,
            };
            self.expr_types.insert(
                id,
                Arc::new(Type::Function {
                    required_params: params.len(),
                    params,
                    return_type: Arc::new(Type::Bool),
                }),
            );
        }
    }

    /// Report a stdlib call that supplies the wrong number of arguments.
    ///
    /// A codegen template substitutes only the placeholders it declares, so
    /// arity has to be enforced here or the mistake reaches the emitted
    /// TypeScript. An extra argument disappears: `products |> Array.sort(cmp)`
    /// emitted `[...products].sort((a, b) => a - b)` and dropped `cmp`
    /// (glb #1492). A missing one leaves the placeholder behind: `xs |>
    /// Array.take()` emitted `xs.slice(0, $1)`, which is not valid
    /// TypeScript.
    ///
    /// The qualified form `Array.sort(products, cmp)` and the pipe form
    /// `products |> Array.sort(cmp)` share this rule and this wording. They
    /// differ only in the span they blame and the label they attach, so both
    /// come in as arguments. A variadic function takes any number and is
    /// exempt.
    fn check_stdlib_arity(
        &mut self,
        display_name: &str,
        expected: usize,
        supplied: usize,
        variadic: bool,
        span: Span,
        label: &'static str,
    ) {
        if matches!(
            display_name,
            "Result.try" | "Result.orThrow" | "Option.orThrow"
        ) && supplied + 1 == expected
        {
            return;
        }
        if variadic || supplied == expected {
            return;
        }

        self.emit_error_with_help(
            format!(
                "`{display_name}` expects {expected} argument{}, found {supplied}",
                if expected == 1 { "" } else { "s" }
            ),
            span,
            ErrorCode::TypeMismatch,
            label,
            crate::suggestions::arity_help(expected, supplied),
        );
    }

    /// Collect single-letter type param names used in a function signature.
    /// These are `Named("S")`, `Named("T")`, etc. that represent generic params.
    fn collect_generic_params(params: &[Type], return_type: &Type) -> Vec<String> {
        let mut names = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for ty in params.iter().chain(std::iter::once(return_type)) {
            Self::collect_generic_params_from_type(ty, &mut names, &mut seen);
        }
        names
    }

    fn collect_generic_params_from_type(
        ty: &Type,
        names: &mut Vec<String>,
        seen: &mut std::collections::HashSet<String>,
    ) {
        match ty {
            Type::Applied { args, .. } => {
                for arg in args.iter() {
                    Self::collect_generic_params_from_type(arg, names, seen);
                }
            }
            Type::Named(n) if is_generic_param(n) => {
                if seen.insert(n.clone()) {
                    names.push(n.clone());
                }
            }
            Type::Array(inner) => {
                Self::collect_generic_params_from_type(inner, names, seen);
            }
            Type::Tuple(types) => {
                for t in types {
                    Self::collect_generic_params_from_type(t, names, seen);
                }
            }
            Type::Function {
                params,
                return_type,
                ..
            } => {
                for p in params {
                    Self::collect_generic_params_from_type(p, names, seen);
                }
                Self::collect_generic_params_from_type(return_type, names, seen);
            }
            Type::Map { key, value } | Type::RecordMap { key, value } => {
                Self::collect_generic_params_from_type(key, names, seen);
                Self::collect_generic_params_from_type(value, names, seen);
            }
            Type::Set { element } => {
                Self::collect_generic_params_from_type(element, names, seen);
            }
            Type::Union { variants, .. } => {
                for (_, field_types) in variants {
                    for ft in field_types {
                        Self::collect_generic_params_from_type(ft, names, seen);
                    }
                }
            }
            Type::Foreign { name: s, .. } => {
                // Extract generic params from Foreign strings like "Context<T>"
                if let Some((_, args)) = parse_foreign_generics(s) {
                    for arg in &args {
                        if is_generic_param(arg) && seen.insert(arg.clone()) {
                            names.push(arg.clone());
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// Infer generic params by matching argument types against parameter types.
    /// e.g., param `S` with arg `string` → S = string
    fn infer_generic_params<'a>(
        generic_params: &[String],
        param_at: impl Fn(usize) -> Option<&'a Type>,
        arg_types: &[Type],
    ) -> HashMap<String, Type> {
        let mut subs = HashMap::new();
        for (i, arg_ty) in arg_types.iter().enumerate() {
            if let Some(param_ty) = param_at(i) {
                Self::unify_for_inference(param_ty, arg_ty, generic_params, &mut subs);
            }
        }
        subs
    }

    /// Try to unify a parameter type with an argument type to infer generic params.
    fn unify_for_inference(
        param: &Type,
        arg: &Type,
        generics: &[String],
        subs: &mut HashMap<String, Type>,
    ) {
        Self::visit_generic_evidence(param, arg, generics, &mut |name, evidence| {
            subs.entry(name.to_owned())
                .or_insert_with(|| evidence.clone());
        });
    }

    /// Visit only positions which constrain a declared generic parameter.
    /// Unknown/error payloads (including empty arrays) provide no evidence.
    fn visit_generic_evidence(
        param: &Type,
        arg: &Type,
        generics: &[String],
        visit: &mut impl FnMut(&str, &Type),
    ) {
        if let Some(inner) = param
            .readonly_inner()
            .or_else(|| param.readonly_field_inner())
        {
            Self::visit_generic_evidence(inner, arg.without_readonly(), generics, visit);
            return;
        }
        if let (Type::Array(element), Type::Tuple(items)) = (param, arg) {
            for item in items {
                Self::visit_generic_evidence(element, item, generics, visit);
            }
            return;
        }
        if let Type::Var(var) = arg
            && let super::type_var::TypeVar::Link { type_ } = super::type_var::snapshot(var)
        {
            Self::visit_generic_evidence(param, &type_, generics, visit);
            return;
        }
        match (param, arg) {
            (_, Type::Unknown | Type::Error) => {}
            (Type::Named(name), _) if generics.contains(name) => visit(name, arg),
            (
                Type::Applied { name: p, args: ps },
                Type::Applied {
                    name: a,
                    args: actual,
                },
            ) if p == a && ps.len() == actual.len() => {
                for (p, a) in ps.iter().zip(actual.iter()) {
                    Self::visit_generic_evidence(p, a, generics, visit);
                }
            }
            (Type::Array(p), Type::Array(a))
            | (Type::Promise(p), Type::Promise(a))
            | (Type::Settable(p), Type::Settable(a))
            | (Type::Set { element: p }, Type::Set { element: a }) => {
                Self::visit_generic_evidence(p, a, generics, visit);
            }
            (Type::Map { key: pk, value: pv }, Type::Map { key: ak, value: av })
            | (Type::RecordMap { key: pk, value: pv }, Type::RecordMap { key: ak, value: av }) => {
                Self::visit_generic_evidence(pk, ak, generics, visit);
                Self::visit_generic_evidence(pv, av, generics, visit);
            }
            (Type::Tuple(ps), Type::Tuple(actual)) => {
                for (p, a) in ps.iter().zip(actual) {
                    Self::visit_generic_evidence(p, a, generics, visit);
                }
            }
            (Type::Record(ps), Type::Record(actual)) => {
                for (name, p) in ps {
                    if let Some((_, a)) = actual.iter().find(|(field, _)| field == name) {
                        Self::visit_generic_evidence(p, a, generics, visit);
                    }
                }
            }
            (p, a) if p.is_option() && a.is_option() => {
                if let (Some(p), Some(a)) = (p.option_inner(), a.option_inner()) {
                    Self::visit_generic_evidence(p, a, generics, visit);
                }
            }
            (
                Type::Union {
                    name: pn,
                    variants: pv,
                },
                Type::Union {
                    name: an,
                    variants: av,
                },
            ) if pn == an => {
                for ((_, ps), (_, actual)) in pv.iter().zip(av) {
                    for (p, a) in ps.iter().zip(actual) {
                        Self::visit_generic_evidence(p, a, generics, visit);
                    }
                }
            }
            (
                Type::Function {
                    params: pp,
                    return_type: pr,
                    ..
                },
                Type::Function {
                    params: ap,
                    return_type: ar,
                    ..
                },
            ) => {
                for (p, a) in pp.iter().zip(ap) {
                    Self::visit_generic_evidence(p, a, generics, visit);
                }
                Self::visit_generic_evidence(pr, ar, generics, visit);
            }
            (Type::Foreign { name: p, .. }, Type::Foreign { name: a, .. }) => {
                Self::visit_foreign_generic_evidence(p, a, generics, visit);
            }
            _ => {}
        }
    }

    fn visit_foreign_generic_evidence(
        param: &str,
        arg: &str,
        generics: &[String],
        visit: &mut impl FnMut(&str, &Type),
    ) {
        if let Some((pb, ps)) = parse_foreign_generics(param)
            && let Some((ab, actual)) = parse_foreign_generics(arg)
            && pb == ab
            && ps.len() == actual.len()
        {
            for (p, a) in ps.iter().zip(actual) {
                if is_generic_param(p) && generics.contains(p) {
                    visit(p, &Type::foreign(a));
                }
            }
        }
    }

    /// Substitute generic type params (e.g. Named("S") → Array<Todo>) in a type.
    fn substitute_generics(ty: &Type, subs: &HashMap<String, Type>) -> Type {
        super::type_var::map_children(ty, &mut |ty| match ty {
            Type::Named(name) => subs.get(name).cloned(),
            _ => None,
        })
    }

    /// Resolve the correct for-block overload for a function name based on the
    /// dispatch type (first arg or piped value). Returns None if no overload matches
    /// or if the function has only one definition.
    fn resolve_for_block_overload(&self, name: &str, dispatch_ty: &Type) -> Option<Type> {
        let overloads = self.for_block_overloads.get(name)?;
        if self.env.has_local_binding(name) {
            return None;
        }
        let dispatch_name = super::dispatch::receiver_name(dispatch_ty);
        let (_, fn_type) = overloads
            .iter()
            .find(|(type_name, _)| type_name == dispatch_name.as_ref())?;
        Some(fn_type.clone())
    }

    /// Look up a for-block method for member-access syntax (`obj.method()`).
    /// Strips the `self` parameter since the object provides it implicitly.
    fn resolve_for_block_method(&self, field: &str, obj_ty: &Type) -> Option<Type> {
        let type_name = match obj_ty {
            Type::Named(n) | Type::Foreign { name: n, .. } => n.as_str(),
            _ => return None,
        };
        let overloads = self.for_block_overloads.get(field)?;
        let (_, fn_type) = overloads.iter().find(|(tn, _)| tn == type_name)?;
        if let Type::Function {
            params,
            return_type,
            required_params,
        } = fn_type
        {
            let new_params: Vec<_> = params.iter().skip(1).cloned().collect();
            let new_required = required_params.saturating_sub(1);
            Some(Type::Function {
                params: new_params,
                return_type: return_type.clone(),
                required_params: new_required,
            })
        } else {
            Some(fn_type.clone())
        }
    }

    /// Build a chain key using the root's Foreign type name instead of the variable name.
    /// Handles both direct parameters (`db: Database` → `"Database$insert$values"`) and
    /// self.field access (`self.client` where client: Database → `"Database$insert$values"`).
    fn chain_key_by_root_type(&self, object: &Expr, field: &str) -> Option<String> {
        let mut segments = extract_chain_segments(object)?;
        segments.push(field.to_string());
        if segments.len() < 2 {
            return None;
        }

        // Try the root identifier's type directly (e.g. db: Database)
        let root_name = &segments[0];
        if let Some(root_type) = self.env.lookup(root_name) {
            let type_name = match root_type {
                // Probes are keyed by the base type name (no generic args), so
                // `Context<unknown>` must lookup as `Context$...`.
                Type::Foreign { name, .. } => Some(foreign_base(name).to_string()),
                // Unknown types (not registered locally) and structural type aliases
                // (wrapping a TS type) both use chain probes since resolve_member_type
                // can't evaluate TypeScript method access for either.
                Type::Named(name)
                    if self.env.lookup_type(name).is_none()
                        || self
                            .env
                            .lookup_type(name)
                            .is_some_and(|info| matches!(info.def, TypeDef::Alias(_))) =>
                {
                    Some(name.clone())
                }
                _ => None,
            };
            if let Some(type_name) = type_name {
                segments[0] = type_name;
                return Some(segments.join("$"));
            }
        }

        // Try self.field pattern: if root is a record type, check if the second segment
        // is a field with a Foreign type (e.g. self.client where client: Database)
        if segments.len() >= 4 {
            let second = &segments[1];
            if let Some(root_type) = self.env.lookup(root_name) {
                let member_ty = self.resolve_member_type_silent(root_type, second);
                let type_name = match &member_ty {
                    Type::Foreign { name, .. } => Some(foreign_base(name).to_string()),
                    Type::Named(name)
                        if self.env.lookup_type(name).is_none()
                            || self
                                .env
                                .lookup_type(name)
                                .is_some_and(|info| matches!(info.def, TypeDef::Alias(_))) =>
                    {
                        Some(name.clone())
                    }
                    _ => None,
                };
                if let Some(type_name) = type_name {
                    // Collapse [self, client, insert, values] → [Database, insert, values]
                    let mut new_segments = vec![type_name];
                    new_segments.extend(segments[2..].iter().cloned());
                    return Some(new_segments.join("$"));
                }
            }
        }

        None
    }

    /// Check if an expression is a reference to the `await` stdlib function
    /// (either `await` bare or `Promise.await`).
    fn is_await_ref(expr: &Expr) -> bool {
        match &expr.kind {
            ExprKind::Identifier(name) => name == "await",
            ExprKind::Member { object, field } => {
                field == "await"
                    && matches!(&object.kind, ExprKind::Identifier(m) if m == "Promise")
            }
            _ => false,
        }
    }

    /// Look up a chain probe for a Member `object.field`, trying the
    /// variable-rooted key first (e.g. `db$insert$values`) and then the
    /// type-rooted key (e.g. `Database$insert$values`). `prefix` selects the
    /// probe family: `"__chain_call_"` for overload-resolved call results,
    /// `"__chain_await_"` for awaited chain results.
    fn lookup_prefixed_chain_probe(
        &mut self,
        callee: Option<ExprId>,
        prefix: &str,
        object: &Expr,
        field: &str,
    ) -> Option<Type> {
        if let Some(id) = callee {
            let site = format!("__chain_call_site${}", id.0);
            if let Some(ty) = self.lookup_dts_probe(&site) {
                self.selected_probes.insert(id, site);
                return Some(ty);
            }
        }
        let chain_key = extract_chain_key(object, field)?;
        let fn_name = self.ctx.current_function.clone();
        let type_key = self.chain_key_by_root_type(object, field);
        for key in std::iter::once(&chain_key).chain(type_key.as_ref()) {
            let scoped = fn_name
                .as_ref()
                .map(|name| format!("{prefix}{name}__{key}"));
            for probe in scoped
                .into_iter()
                .chain(std::iter::once_with(|| format!("{prefix}{key}")))
            {
                if let Some(ty) = self.lookup_dts_probe(&probe) {
                    if let Some(id) = callee {
                        self.selected_probes.insert(id, probe);
                    }
                    return Some(ty);
                }
            }
        }
        None
    }

    /// Look up the awaited chain probe for a chain call expression
    /// (e.g. `db.insert(t).values({...}).returning()` →
    /// `__chain_await_Database$insert$values$returning`). Peels through the
    /// `?` unwrap form `chain()?` to reach the underlying call.
    fn lookup_awaited_chain_probe(&mut self, left: &Expr) -> Option<Type> {
        let expr = match &left.kind {
            ExprKind::Unwrap(inner) => inner.as_ref(),
            _ => left,
        };
        let ExprKind::Call { callee, .. } = &expr.kind else {
            return None;
        };
        let ExprKind::Member { object, field } = &callee.kind else {
            return None;
        };
        self.lookup_prefixed_chain_probe(None, "__chain_await_", object, field)
    }

    /// Resolve a member type without emitting diagnostics (for probe key lookups).
    fn resolve_member_type_silent(&self, obj_ty: &Type, field: &str) -> Type {
        let concrete = match obj_ty {
            Type::Applied { .. } => self.env.resolve_to_concrete(obj_ty),
            Type::Named(name) => {
                // Try type definition first (for record types like DrizzleSnippetRepository)
                if let Some(info) = self.env.lookup_type(name) {
                    if let TypeDef::Record(entries) = &info.def {
                        let fields: Vec<(String, Type)> = entries
                            .iter()
                            .filter_map(|e| e.as_field())
                            .map(|f| {
                                (
                                    f.name.clone(),
                                    self.env.resolve_type_expression(&f.type_ann),
                                )
                            })
                            .collect();
                        Type::Record(fields)
                    } else {
                        self.env.lookup(name).cloned().unwrap_or(Type::Unknown)
                    }
                } else {
                    self.env.lookup(name).cloned().unwrap_or(Type::Unknown)
                }
            }
            other => other.clone(),
        };
        if let Some(member) = concrete.native_member_type(field) {
            return member;
        }
        if let Type::Record(fields) = concrete.without_readonly()
            && let Some((_, ty)) = fields.iter().find(|(n, _)| n == field)
        {
            return ty.clone();
        }
        if let Type::Foreign { name, .. } = obj_ty {
            return Type::foreign(format!("{name}.{field}"));
        }
        Type::Unknown
    }

    /// Look up a DTS probe by name across all import specifiers.
    /// Returns the wrapped Tangi type if found, or None.
    fn lookup_dts_probe(&mut self, probe_name: &str) -> Option<Type> {
        use crate::interop::ForeignTypeEngine;
        let projection = self.dts_imports.expression_type(probe_name)?;
        let ty = crate::interop::wrap_boundary_type_scoped(projection, &self.active_type_params);
        self.name_types
            .insert(probe_name.to_string(), ty.to_string());
        Some(ty)
    }

    #[allow(clippy::too_many_lines)]
    pub(super) fn resolve_member_type(&mut self, obj_ty: &Type, field: &str, span: Span) -> Type {
        if let Some(id) = obj_ty.var_id()
            && let Some(bounds) = self.generic_constraints.get(&id).cloned()
        {
            for bound in bounds {
                let bound = self.resolve_type_to_concrete(&bound);
                if let Type::Record(fields) = &bound
                    && fields.iter().any(|(name, _)| name == field)
                {
                    return self.check_record_field_access(fields, field, &bound, span);
                }
            }
        }
        if matches!(obj_ty, Type::Named(_) | Type::Applied { .. }) {
            if let Some(member) = self.class_member(obj_ty, field, span) {
                return member;
            }
        }
        if let Type::TsUnion(members) = obj_ty {
            let mut values = Vec::new();
            for member in members {
                let concrete = self.resolve_type_to_concrete(member);
                if let Type::Record(fields) = concrete.without_readonly()
                    && let Some((_, value)) = fields.iter().find(|(name, _)| name == field)
                {
                    values.push(value.clone());
                } else {
                    self.emit_error(
                        format!("field `{field}` is not present on every union member"),
                        span,
                        ErrorCode::TypeMismatch,
                        "narrow the union before accessing this field",
                    );
                    return Type::Error;
                }
            }
            return Self::union_members(values);
        }
        // Rule 6: No property access on unnarrowed unions
        if obj_ty.is_result() {
            self.emit_error_with_help(
                format!("cannot access `.{field}` on `Result` - use `match` or `?` first"),
                span,
                ErrorCode::FieldAccessOnResult,
                "`Result` must be narrowed first",
                "use `match result { Ok(v) -> ..., Err(e) -> ... }`",
            );
            return Type::Error;
        }
        if let Type::Union { name, .. } = obj_ty {
            self.emit_error_with_help(
                format!("cannot access `.{field}` on union `{name}` - use `match` first"),
                span,
                ErrorCode::FieldAccessOnResult,
                "union must be narrowed first",
                "use `match` to narrow the union first",
            );
            return Type::Error;
        }

        // Error on member access on Promise — must use Promise.await first
        if let Type::Promise(_) = obj_ty {
            if let Some(member) = obj_ty.native_member_type(field) {
                return member;
            }
            self.emit_error(
                format!("cannot access `.{field}` on `{obj_ty}` — use `Promise.await` first"),
                span,
                ErrorCode::AccessOnPromise,
                "must use `Promise.await` before accessing members",
            );
            return Type::Error;
        }

        // Error on member access on `unknown` — must narrow first
        if matches!(obj_ty, Type::Unknown) {
            self.emit_error_with_help(
                format!("cannot access `.{field}` on `unknown`"),
                span,
                ErrorCode::AccessOnUnknown,
                "`unknown` must be narrowed before member access",
                "use `match`, type validation (e.g. Zod), or pattern matching",
            );
            return Type::Error;
        }

        // Error propagation: if the object type is already an error, propagate silently
        if matches!(obj_ty, Type::Error) {
            return Type::Error;
        }

        // Resolve Named types to their concrete definition
        let concrete = self.resolve_type_to_concrete(obj_ty);
        if let Some(member) = concrete.native_member_type(field) {
            return member;
        }
        if let Some(inner) = concrete.readonly_inner() {
            if matches!(
                field,
                "push"
                    | "pop"
                    | "shift"
                    | "unshift"
                    | "splice"
                    | "sort"
                    | "reverse"
                    | "fill"
                    | "copyWithin"
                    | "set"
                    | "add"
                    | "delete"
                    | "clear"
                    | "getOrInsert"
                    | "getOrInsertComputed"
            ) {
                self.emit_error(
                    "cannot mutate a readonly collection",
                    span,
                    ErrorCode::InvalidAssignment,
                    "this method writes to its receiver",
                );
                return Type::Error;
            }
            return self.resolve_member_type(inner, field, span);
        }
        if let Type::Record(fields) = &concrete {
            return self.check_record_field_access(fields, field, obj_ty, span);
        }

        // Tuple index access: pair.0, pair.1
        if let Type::Tuple(elements) = &concrete
            && let Ok(idx) = field.parse::<usize>()
        {
            if idx < elements.len() {
                return elements[idx].clone();
            }
            self.problems.push(
                Diagnostic::error(
                    format!(
                        "tuple index `{field}` out of bounds — tuple has {} element(s)",
                        elements.len()
                    ),
                    span,
                )
                .with_error_code(ErrorCode::InvalidTupleIndex),
            );
            return Type::Error;
        }

        // Error on member access on primitive and function types
        match obj_ty {
            Type::Number
            | Type::NumberLiteral(_)
            | Type::String
            | Type::StringLiteral(_)
            | Type::Bool
            | Type::BoolLiteral(_)
            | Type::Unit
            | Type::Function { .. } => {
                self.emit_error(
                    format!("cannot access `.{field}` on type `{obj_ty}`"),
                    span,
                    ErrorCode::InvalidFieldAccess,
                    "not a record type",
                );
                return Type::Error;
            }
            _ => {}
        }

        // For-block methods via dot syntax are not allowed — pipe syntax is required.
        // `obj.method()` → error; use `obj |> method()` instead.
        // Foreign types (npm/TS) with for-blocks are included: all for-block methods
        // must go through pipes regardless of receiver type.
        if self.resolve_for_block_method(field, obj_ty).is_some() {
            self.emit_error_with_help(
                format!("cannot access impl method `{field}` with dot syntax here"),
                span,
                ErrorCode::DotCallOnForBlockMethod,
                "this impl method requires pipe syntax",
                format!("use `|> {field}(...)` instead of `.{field}(...)`"),
            );
            return Type::Error;
        }

        // Trait methods reached through a type-parameter bound also require pipe
        // syntax — otherwise `r.create(x)` slips through when `r: R` and `R: Repo`
        // because the receiver's type is a bare `Type::Named("R")` that
        // `resolve_for_block_method` doesn't recognise.
        if let Type::Named(type_param) = obj_ty
            && let Some(bounds) = self.env.get_type_param_bounds(type_param.as_str()).cloned()
            && let Some(trait_name) = self.trait_defining_method_in_bounds(field, &bounds)
        {
            self.emit_error_with_help(
                format!("cannot call trait method `{field}` with dot syntax"),
                span,
                ErrorCode::DotCallOnForBlockMethod,
                format!("`{field}` comes from trait `{trait_name}` and requires pipe syntax"),
                format!("use `|> {field}(...)` instead of `.{field}(...)`"),
            );
            return Type::Error;
        }

        // Foreign types: try to resolve to Record via DTS before allowing blind access
        if let Type::Foreign { name, .. } = obj_ty {
            let concrete = self.resolve_type_to_concrete(obj_ty);
            if let Type::Record(fields) = &concrete {
                return self.check_record_field_access(fields, field, obj_ty, span);
            }
            // Truly opaque: allow member access for chained foreign access
            return Type::foreign(format!("{name}.{field}"));
        }

        // Named type that couldn't resolve to concrete — if no local type definition
        // exists, treat as foreign (the type came from npm through cross-file propagation).
        // If it HAS a local definition, it's a genuine error (missing field) UNLESS the
        // definition is a structural type alias wrapping a foreign TS type.
        if let Type::Named(name) = obj_ty {
            let type_info = self.env.lookup_type(name);
            if type_info.is_none() {
                return Type::foreign(format!("{name}.{field}"));
            }
            // Structural alias: resolve through the alias and check if it reaches a
            // foreign/unknown type. If so, propagate member access silently so chain
            // probes at deeper levels (depth ≥ 3) can resolve the full chain type.
            if type_info.is_some_and(|info| matches!(info.def, TypeDef::Alias(_))) {
                let resolved = self.resolve_type_to_concrete(obj_ty);
                match &resolved {
                    Type::Named(resolved_name) if self.env.lookup_type(resolved_name).is_none() => {
                        return Type::foreign(format!("{resolved_name}.{field}"));
                    }
                    Type::Foreign {
                        name: resolved_name,
                        ..
                    } => {
                        return Type::foreign(format!("{resolved_name}.{field}"));
                    }
                    _ => {}
                }
            }
            self.emit_error_with_help(
                format!("cannot access `.{field}` on unresolved type `{name}`"),
                span,
                ErrorCode::AccessOnUnknown,
                "type definition not found",
                "ensure the type's source module has a .d.ts file or is a .tg file",
            );
            return Type::Error;
        }

        // Never is the bottom type — member access propagates Never
        if matches!(obj_ty, Type::Never) {
            return Type::Never;
        }

        // Defer both validation and result inference until the receiver is solved.
        if matches!(obj_ty, Type::Var(_)) {
            let result = self.fresh_type_var();
            self.inferred_input_requirements
                .push(InputRequirement::Member {
                    receiver: obj_ty.clone(),
                    field: field.into(),
                    result: result.clone(),
                    span,
                });
            return result;
        }

        // Fallback: type doesn't support member access
        self.emit_error(
            format!("cannot access `.{field}` on type `{obj_ty}`"),
            span,
            ErrorCode::InvalidFieldAccess,
            "this type does not support member access",
        );
        Type::Error
    }

    /// Validate field access on a resolved Record type, returning the field type
    /// or emitting an error with available fields.
    fn check_record_field_access(
        &mut self,
        fields: &[(String, Type)],
        field: &str,
        obj_ty: &Type,
        span: Span,
    ) -> Type {
        if let Some((_, ty)) = fields.iter().find(|(n, _)| n == field) {
            if let Some(payload) = ty.mutation_payload() {
                return if payload.is_option() {
                    payload.clone()
                } else {
                    Type::option_of(payload.clone())
                };
            }
            return ty.readonly_field_inner().unwrap_or(ty).clone();
        }
        if self.resolve_for_block_method(field, obj_ty).is_some() {
            self.emit_error_with_help(
                format!("cannot access impl method `{field}` with dot syntax here"),
                span,
                ErrorCode::DotCallOnForBlockMethod,
                "this impl method requires pipe syntax",
                format!("use `|> {field}(...)` instead of `.{field}(...)`"),
            );
            return Type::Error;
        }
        let available = || {
            format!(
                "available fields: {}",
                fields
                    .iter()
                    .map(|(name, _)| format!("`{name}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        // Structural records can be partial projections of foreign values. Only
        // a complete, explicitly declared Tangi record establishes uniqueness.
        let complete = matches!(obj_ty, Type::Named(name)
        if self.env.lookup_type(name).is_some_and(|info| {
            info.complete_record_fields && matches!(&info.def, TypeDef::Record(entries)
                if entries.len() == fields.len()
                    && entries.iter().all(|entry| entry.as_field().is_some_and(|declared| {
                        fields.iter().any(|(name, _)| name == &declared.name)
                    })))
        }));
        let help = match crate::suggestions::spelling(
            field,
            fields
                .iter()
                .filter(|_| complete)
                .map(|(name, _)| name.as_str()),
        ) {
            crate::suggestions::Spelling::Unique(name) => {
                format!(
                    "did you mean field `{name}`?\nreplace only `{field}` with `{name}`, keeping the receiver unchanged; the field must belong to `{obj_ty}`"
                )
            }
            crate::suggestions::Spelling::Ambiguous => format!(
                "multiple similarly spelled fields exist on this receiver; choose the intended field. {}",
                available()
            ),
            crate::suggestions::Spelling::Absent => available(),
        };
        self.emit_error_with_help(
            format!("type `{obj_ty}` has no field `{field}`"),
            span,
            ErrorCode::InvalidFieldAccess,
            "unknown field",
            help,
        );
        Type::Error
    }

    /// Define bindings for a destructured parameter in the current scope.
    ///
    /// Resolves the parameter type to its concrete form and extracts field/element
    /// types. Emits errors when destructuring is applied to an incompatible concrete
    /// type. When the type is unresolved (TypeVar, Unknown), fields fall back to
    /// Unknown silently — arrow params may have their types inferred later.
    pub(crate) fn define_destructured_bindings(
        &mut self,
        destructure: &ParamDestructure,
        ty: &Type,
        span: Span,
    ) {
        let concrete_ty = self.resolve_type_to_concrete(ty);
        let type_is_unresolved = matches!(
            concrete_ty,
            Type::Unknown | Type::Var(_) | Type::Named(_) | Type::Foreign { .. }
        );

        match destructure {
            ParamDestructure::Object(fields) => {
                if let Type::Record(ref rec_fields) = concrete_ty {
                    for f in fields {
                        if self.class_private_storage(ty, Some(&f.field)) {
                            self.emit_error(
                                format!("private field `{}` cannot be destructured", f.field),
                                f.binding_span,
                                ErrorCode::TypeMismatch,
                                "access private storage through a class method",
                            );
                            self.env
                                .define_with_span(f.bound_name(), Type::Error, f.binding_span);
                            continue;
                        }
                        if self.sensitive_field(ty, &f.field, &mut std::collections::HashSet::new())
                        {
                            self.sensitive_bindings
                                .entry(f.binding_span)
                                .or_default()
                                .insert(f.bound_name().to_owned());
                        }
                        let field_ty = rec_fields
                            .iter()
                            .find(|(n, _)| n == &f.field)
                            .map(|(_, t)| t.clone())
                            .unwrap_or_else(|| {
                                self.emit_error(
                                    format!("field `{}` does not exist on type `{}`", f.field, ty),
                                    span,
                                    ErrorCode::TypeMismatch,
                                    format!("`{}` has no field `{}`", ty, f.field),
                                );
                                Type::Error
                            });
                        let name = f.bound_name();
                        self.references.register_binding(name, f.binding_span);
                        self.name_types
                            .insert(name.to_owned(), field_ty.to_string());
                        self.env.define_with_span(name, field_ty, f.binding_span);
                    }
                } else {
                    if !type_is_unresolved {
                        self.emit_error(
                            format!("cannot destructure parameter of type `{ty}`"),
                            span,
                            ErrorCode::TypeMismatch,
                            "destructuring requires a record type".to_string(),
                        );
                    }
                    for f in fields {
                        self.env
                            .define_with_span(f.bound_name(), Type::Unknown, f.binding_span);
                    }
                }
            }
            ParamDestructure::Array(fields) => {
                if let Type::Array(inner) = &concrete_ty {
                    for field in fields {
                        self.env
                            .define_with_span(field, inner.as_ref().clone(), span);
                    }
                } else {
                    if !type_is_unresolved {
                        self.emit_error(
                            format!("cannot array-destructure parameter of type `{ty}`"),
                            span,
                            ErrorCode::TypeMismatch,
                            "array-destructuring requires an array type".to_string(),
                        );
                    }
                    for field in fields {
                        self.env.define_with_span(field, Type::Unknown, span);
                    }
                }
            }
        }
    }

    /// Resolve a type to its concrete definition, following Named type lookups.
    pub(crate) fn resolve_type_to_concrete(&mut self, ty: &Type) -> Type {
        if let Some(input) = self.input_concrete(ty) {
            return input;
        }
        if let Type::Named(name) | Type::Applied { name, .. } = ty
            && self.env.lookup_type(name).is_some_and(|info| info.opaque)
            && !self.local_type_names.contains(name)
        {
            return ty.clone();
        }
        if let Type::Applied { name, args } = ty
            && let Some(info) = self.env.lookup_type(name).cloned()
        {
            return self.specialize_type_definition(name, info, args.to_vec());
        }
        if let Type::Named(name) = ty
            && let Some(info) = self.env.lookup_type(name).cloned()
            && matches!(info.def, TypeDef::Alias(_))
            && !self.env.has_checked_alias(name)
        {
            let resolved = self.specialize_type_definition(name, info.clone(), Vec::new());
            if resolved != *ty {
                if info.type_params.is_empty()
                    && self.active_type_params.is_empty()
                    && !resolved.is_undetermined()
                {
                    self.env.cache_type_alias(name, resolved.clone());
                }
                return self.resolve_type_to_concrete(&resolved);
            }
        }
        let resolved = self.env.resolve_to_concrete(ty);
        // If still Named or Foreign after type_defs resolution, check if it's a known
        // value (e.g. built-in Response, Error, or TS interface imported via DTS)
        let name = match &resolved {
            Type::Named(n) | Type::Foreign { name: n, .. } => Some(n.as_str()),
            _ => None,
        };
        if let Some(name) = name {
            // A same-named parameter shadows the constructor value, not its
            // instance type. Explicit local and imported types still win.
            if let Some(instance @ Type::Record(_)) = self.ambient_types.get(name)
                && self.env.lookup_type(name).is_none()
                && !self.is_imported_name(name)
            {
                return instance.clone();
            }
            // Check env first (built-in types, previous imports)
            if let Some(val_ty) = self.env.lookup(name).cloned()
                && matches!(val_ty, Type::Record(_))
            {
                return val_ty;
            }
            // Check DTS imports for type/interface definitions (e.g. non-exported
            // interfaces like IssueFilters that are referenced in probe output).
            // Strip generic args for lookup: "DraggableLocation<TId>" → "DraggableLocation"
            let base_name = name.split('<').next().unwrap_or(name);
            for exports in self.dts_imports.values() {
                if let Some(export) = exports.iter().find(|e| e.name == base_name) {
                    let ty = crate::interop::wrap_boundary_type(&export.ts_type);
                    if matches!(ty, Type::Record(_)) {
                        return ty;
                    }
                }
            }
            // Check ambient types from TypeScript lib definitions (e.g., lib.dom.d.ts).
            // This resolves types like Window, Navigator, Console for member access.
            if let Some(ambient_ty) = self.ambient_types.get(base_name)
                && matches!(ambient_ty, Type::Record(_))
            {
                return ambient_ty.clone();
            }
        }
        resolved
    }

    fn payload_mismatch(&self, expected: &Type, found: &Type) -> Option<(String, String)> {
        // Only suggest unwrapping if the payload itself fits the destination.
        if !expected.is_option()
            && !expected.is_result()
            && let Some(inner) = found.option_inner().or_else(|| found.result_ok())
            && !inner.is_undetermined()
            && !expected.is_undetermined()
            && self.types_compatible(expected, inner)
        {
            let hint = if found.is_option() {
                "match `Some` and `None` or supply a fallback with `Option.unwrapOr`"
            } else {
                "match `Ok` and `Err` or supply a fallback with `Result.unwrapOr`"
            };
            return Some((
                format!("expected `{expected}`, found `{found}` — {hint}"),
                format!("expected `{expected}`, found `{found}`"),
            ));
        }
        None
    }

    /// Returns extra diagnostic detail when there is a specific explanation for the mismatch.
    /// Returns `None` for ordinary mismatches — callers fall back to `"expected X, found Y"`.
    /// Returns `Some((annotation, inline_label))` for:
    /// - Record field-level diffs
    /// - Bare `T` where `Option<T>` is expected (suggest `Some(...)` / `None`)
    pub(super) fn extra_mismatch_detail(
        &self,
        expected: &Type,
        found: &Type,
    ) -> Option<(String, String)> {
        // `Promise<T>` supplied where the payload `T` is expected needs await.
        // Promise-to-promise forwarding is valid and must not suggest awaiting.
        if let Type::Promise(inner) = found
            && !matches!(expected, Type::Promise(_))
            && self.types_compatible(expected, inner)
        {
            return Some((
                format!("expected `{expected}`, found `{found}` — did you forget `|> await`?"),
                format!("expected `{expected}`"),
            ));
        }

        if let Some(detail) = self.payload_mismatch(expected, found) {
            return Some(detail);
        }

        // Bare `T` supplied where `Option<T>` expected: TS users coming from
        // `T | undefined` subtyping hit this constantly; point them at the
        // constructors instead of a bare `expected X, found Y`.
        if expected.is_option()
            && !found.is_option()
            && let Some(inner) = expected.option_inner()
            && !matches!(inner, Type::Unknown | Type::Var(_))
            && !matches!(found, Type::Unknown | Type::Error | Type::Var(_))
            && self.types_compatible(inner, found)
        {
            return Some((
                format!(
                    "expected `{expected}`, found `{found}` — wrap with `Some(...)` or use `None`"
                ),
                format!("expected `{expected}`"),
            ));
        }

        if expected.is_result()
            && !found.is_result()
            && let Some(ok) = expected.result_ok()
            && !matches!(ok, Type::Unknown | Type::Var(_))
            && !matches!(found, Type::Unknown | Type::Error | Type::Var(_))
            && self.types_compatible(ok, found)
        {
            return Some((
                format!(
                    "expected `{expected}`, found `{found}` — wrap a successful value with `Ok(...)` or return `Err(error)` for failure"
                ),
                format!("expected `{expected}`, actual `{found}`"),
            ));
        }

        // Both are records — diff the fields and report only mismatches
        if let (Type::Record(exp_fields), Type::Record(fnd_fields)) = (expected, found) {
            let fnd_map: std::collections::HashMap<&str, &Type> =
                fnd_fields.iter().map(|(k, v)| (k.as_str(), v)).collect();

            let mismatches: Vec<String> = exp_fields
                .iter()
                .filter_map(|(name, exp_ty)| match fnd_map.get(name.as_str()) {
                    Some(fnd_ty) => {
                        let compat = if self.types_compatible(exp_ty, fnd_ty) {
                            true
                        } else if let Type::Settable(inner) = exp_ty {
                            self.types_compatible(inner, fnd_ty)
                        } else {
                            false
                        };
                        if compat {
                            None
                        } else if matches!(exp_ty, Type::Undefined) && fnd_ty.is_option() {
                            Some(format!(
                                "`{name}`: expected `undefined`, found `{fnd_ty}` — a required literal undefined needs a typed TypeScript wrapper that constructs this field"
                            ))
                        } else if let Some((msg, _)) = self.extra_mismatch_detail(exp_ty, fnd_ty) {
                            Some(format!("`{name}`: {msg}"))
                        } else {
                            Some(format!("`{name}`: expected `{exp_ty}`, found `{fnd_ty}`"))
                        }
                    }
                    None if !exp_ty.is_settable()
                        && !exp_ty.is_option()
                        && !crate::interop::is_implicit_object_method(name) => {
                        if matches!(exp_ty, Type::Undefined) {
                            Some(format!("`{name}` is missing — use a typed TypeScript wrapper to supply the required `undefined` field"))
                        } else {
                            Some(format!("`{name}` is missing (expected `{exp_ty}`)"))
                        }
                    }
                    _ => None,
                })
                .collect();

            if !mismatches.is_empty() {
                let label = mismatches[0].clone();
                return Some((format!("field mismatch — {}", mismatches.join(", ")), label));
            }
        }

        None
    }

    /// When both types are records or found is an unwrapped Result, returns a focused message.
    /// Otherwise returns the standard `expected X, found Y` form.
    /// Returns `(main_message, inline_label)`.
    pub(super) fn type_mismatch_detail(&self, expected: &Type, found: &Type) -> (String, String) {
        if let Some(path) = self.structural_mismatch_path(expected, found) {
            if !path.contains('.')
                && let Some(detail) = self.extra_mismatch_detail(expected, found)
            {
                return detail;
            }
            return (
                format!("expected `{expected}`, found `{found}`; incompatible property `{path}`"),
                format!("incompatible property `{path}`"),
            );
        }
        if let Some(detail) = self.extra_mismatch_detail(expected, found) {
            return detail;
        }
        (
            format!("expected `{expected}`, found `{found}`"),
            format!("expected `{expected}`"),
        )
    }
}

/// Simple type expression resolver for concrete type resolution.
/// Handles Named, Array, Record, and Function type expressions without
/// needing mutable access to the checker (no self parameter).
pub fn simple_resolve_type_expr<T>(type_expr: &crate::parser::ast::TypeExpr<T>) -> Type {
    simple_resolve_type_expr_scoped(type_expr, &|_| false)
}

pub(super) fn simple_resolve_type_expr_scoped<T>(
    type_expr: &crate::parser::ast::TypeExpr<T>,
    is_native: &impl Fn(&str) -> bool,
) -> Type {
    use crate::parser::ast::TypeExprKind;
    let resolve = |expression| simple_resolve_type_expr_scoped(expression, is_native);
    match &type_expr.kind {
        TypeExprKind::Named {
            name, type_args, ..
        } => {
            if matches!(name.as_str(), "true" | "false") {
                return Type::BoolLiteral(name == "true");
            }
            if name.starts_with(|c: char| c.is_ascii_digit() || c == '-') {
                return Type::NumberLiteral(name.replace('_', ""));
            }
            let arg = |index: usize| type_args.get(index).map(resolve).unwrap_or(Type::Unknown);
            if name == "OneOf" {
                return Type::TsUnion(type_args.iter().map(resolve).collect());
            }
            if is_native(name) {
                return if type_args.is_empty() {
                    Type::Named(name.clone())
                } else {
                    Type::Applied {
                        name: name.clone(),
                        args: type_args.iter().map(resolve).collect(),
                    }
                };
            }
            if let Some(builtin) = super::types::BuiltinGeneric::named(name) {
                return builtin.resolve(arg);
            }
            match name.as_str() {
                type_layout::TYPE_NUMBER => Type::Number,
                type_layout::TYPE_STRING => Type::String,
                type_layout::TYPE_BOOLEAN => Type::Bool,
                type_layout::TYPE_UNIT => Type::Unit,
                type_layout::TYPE_UNDEFINED => Type::Undefined,
                "null" => Type::Null,
                "never" => Type::Never,
                "unknown" => Type::Unknown,
                _ if !type_args.is_empty() => Type::Applied {
                    name: name.to_string(),
                    args: type_args.iter().map(resolve).collect(),
                },
                _ => Type::Named(name.to_string()),
            }
        }
        TypeExprKind::Array(inner) => Type::Array(Arc::new(resolve(inner))),
        TypeExprKind::Record(fields) => {
            let field_types: Vec<_> = fields
                .iter()
                .map(|f| (f.name.clone(), resolve(&f.type_ann)))
                .collect();
            Type::Record(field_types)
        }
        TypeExprKind::Function {
            params,
            return_type,
            ..
        } => {
            let param_types: Vec<_> = params
                .iter()
                .map(|p| {
                    let ty = resolve(&p.type_ann);
                    if p.rest { Type::rest(ty) } else { ty }
                })
                .collect();
            let ret = resolve(return_type);
            let required_params = params.iter().take_while(|p| !p.optional && !p.rest).count();
            Type::Function {
                params: param_types,
                return_type: Arc::new(ret),
                required_params,
            }
        }
        TypeExprKind::Tuple(types) => Type::Tuple(types.iter().map(resolve).collect()),
        TypeExprKind::TypeOf(_) => {
            // Without environment context, typeof can't be resolved
            Type::Unknown
        }
        TypeExprKind::StringLiteral(value) => Type::StringLiteral(value.clone()),
        TypeExprKind::Intersection(types) => {
            let resolved: Vec<Type> = types.iter().map(resolve).collect();
            if resolved
                .iter()
                .all(|ty| matches!(ty, Type::Function { .. }) || ty.overload_signatures().is_some())
            {
                return Type::overloaded(
                    resolved
                        .into_iter()
                        .flat_map(|ty| {
                            ty.overload_signatures()
                                .map(<[Type]>::to_vec)
                                .unwrap_or_else(|| vec![ty])
                        })
                        .collect(),
                );
            }
            if resolved.len() > 1 && resolved.iter().any(super::type_resolve::has_explicit_null) {
                return Type::Error;
            }
            let mut fields = Vec::new();
            let mut all_records = true;
            for ty in &resolved {
                if let Type::Record(f) = ty {
                    fields.extend(f.clone());
                } else {
                    all_records = false;
                }
            }
            if all_records && !fields.is_empty() {
                Type::Record(fields)
            } else {
                resolved.into_iter().next().unwrap_or(Type::Unknown)
            }
        }
    }
}

/// Only exits from this cleanup matter: callbacks own their exits, native
/// catches own throws, and collect owns its propagation operators.
fn finally_exits(expr: &Expr, caught: bool, collecting: bool, exits: &mut Vec<Span>) {
    match &expr.kind {
        ExprKind::Arrow { .. } => return,
        ExprKind::Throw(_) if !caught => exits.push(expr.span),
        ExprKind::Unwrap(_) if !collecting => exits.push(expr.span),
        ExprKind::Try {
            body,
            catch,
            finally,
        } => {
            finally_exits(body, caught || catch.is_some(), collecting, exits);
            if let Some((_, handler)) = catch {
                finally_exits(handler, caught, collecting, exits);
            }
            if let Some(cleanup) = finally {
                finally_exits(cleanup, caught, collecting, exits);
            }
            return;
        }
        ExprKind::Block(items) | ExprKind::Collect(items) => {
            let collecting = collecting || matches!(expr.kind, ExprKind::Collect(_));
            for item in items {
                match &item.kind {
                    ItemKind::Expr(value) | ItemKind::Assign { value, .. } => {
                        finally_exits(value, caught, collecting, exits)
                    }
                    ItemKind::Const(decl) => finally_exits(&decl.value, caught, collecting, exits),
                    _ => {}
                }
            }
            return;
        }
        _ => {}
    }
    crate::walk::walk_expr_children(expr, &mut |child| {
        finally_exits(child, caught, collecting, exits);
        false
    });
}
#[cfg(test)]
mod inference_conflict_tests {
    use super::*;

    #[test]
    fn inference_conflict_variable_identity_is_not_the_numeric_id() {
        let left = Type::unbound(1);
        let unrelated = Type::unbound(1);
        assert!(!Checker::shares_inference_variable(&left, &unrelated));
        assert!(Checker::shares_inference_variable(
            &Type::Array(Arc::new(left.clone())),
            &left,
        ));
    }
}
