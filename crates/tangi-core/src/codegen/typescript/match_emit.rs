use crate::checker::Type;
use crate::lexer::span::Span;
use crate::parser::ast::{
    ExprKind, ItemKind, LiteralPattern, Pattern, PatternKind, StringPatternSegment, TypedExpr,
    TypedMatchArm,
};
use crate::pretty::{self, Document};
use crate::type_layout;

use super::super::escape_string;
use super::expression::expr_contains_await;
use super::generator::{THROW_NON_EXHAUSTIVE, TypeContext, TypeScriptGenerator};

impl<'a> TypeScriptGenerator<'a> {
    // ── Match Lowering ───────────────────────────────────────────

    /// Emit an ordinary tail match directly into the enclosing return context.
    pub(super) fn emit_return_match(
        &mut self,
        subject: &TypedExpr,
        arms: &[TypedMatchArm],
    ) -> Document {
        let name = runtime_subject_name(subject, arms);
        let inserted = name
            .as_ref()
            .is_some_and(|name| self.runtime_match_subjects.insert(name.clone()));
        let result = self.emit_return_match_inner(subject, arms);
        if inserted {
            self.runtime_match_subjects.remove(name.as_ref().unwrap());
        }
        result
    }

    fn emit_return_match_inner(&mut self, subject: &TypedExpr, arms: &[TypedMatchArm]) -> Document {
        if subject.id != crate::parser::ast::ExprId::SYNTHETIC
            && self
                .opaque_representation_name(subject.ty.as_ref())
                .is_some()
        {
            let name = self.fresh_capture_name();
            self.opaque_projection_bindings.insert(name.clone());
            let value = self.emit_projection_string(subject);
            let reference = TypedExpr::synthetic_with_type(
                ExprKind::Identifier(name.clone()),
                subject.ty.clone(),
                subject.span,
            );
            let body = self.emit_return_match(&reference, arms);
            return pretty::concat([pretty::str(format!("const {name} = {value}; ")), body]);
        }
        // A switch preserves strict equality and order only for unguarded
        // literals, optionally followed by an irrefutable default.
        let switch = !arms.is_empty()
            && arms.iter().enumerate().all(|(index, arm)| {
                arm.guard.is_none()
                    && (matches!(arm.pattern.kind, PatternKind::Literal(_))
                        || (index + 1 == arms.len()
                            && matches!(arm.pattern.kind, PatternKind::Wildcard)))
            });
        let capture = self
            .ctx
            .lowering
            .matches
            .plan(subject.id)
            .is_some_and(|plan| plan.subject.is_some());
        let mut docs = Vec::new();
        let reference;
        let subject = if capture && !switch {
            let name = self.fresh_capture_name();
            docs.extend([
                pretty::str(format!("const {name} = ")),
                self.emit_expr(subject),
                pretty::str("; "),
            ]);
            reference = TypedExpr::synthetic_with_type(
                ExprKind::Identifier(name),
                subject.ty.clone(),
                subject.span,
            );
            &reference
        } else {
            subject
        };
        if switch {
            self.emit_return_match_switch(subject, arms, &mut docs);
        } else {
            for arm in arms {
                let mut bindings = Vec::new();
                let mut captures = Vec::new();
                let condition = self.emit_pattern_condition(
                    subject,
                    &arm.pattern,
                    &mut bindings,
                    &mut captures,
                );
                collect_bindings_inner(
                    &self.emit_projection_string(subject),
                    &subject.ty,
                    &arm.pattern,
                    self.ctx,
                    &mut bindings,
                );
                // Keep condition temporaries outside the binding scope: an arm
                // may bind the subject's own name without a temporal dead zone.
                if !captures.is_empty() {
                    docs.push(pretty::str("{ "));
                    for capture in &captures {
                        docs.push(pretty::str(format!("let {capture}: string[] | null; ")));
                    }
                }
                let irrefutable = matches!(
                    arm.pattern.kind,
                    PatternKind::Wildcard | PatternKind::Binding(_)
                );
                if irrefutable {
                    docs.push(pretty::str("{ "));
                } else {
                    docs.extend([pretty::str("if ("), condition, pretty::str(") { ")]);
                }
                // A direct return of one string capture needs no other bindings.
                // Do not elide record/array reads: those may invoke user getters.
                if arm.guard.is_none()
                    && matches!(arm.pattern.kind, PatternKind::StringPattern { .. })
                    && let ExprKind::Identifier(result) = &arm.body.kind
                {
                    bindings.retain(|(name, _)| name == result);
                }
                for (name, access) in bindings {
                    let name = self.binding_name(&name);
                    docs.push(pretty::str(format!("const {name} = {access}; ")));
                }
                if let Some(guard) = &arm.guard {
                    docs.extend([
                        pretty::str("if ("),
                        self.emit_expr(guard),
                        pretty::str(") { "),
                    ]);
                }
                docs.push(self.emit_to(&arm.body, super::control_flow::Destination::Return));
                if arm.guard.is_some() {
                    docs.push(pretty::str(" }"));
                }
                docs.push(pretty::str("} "));
                if !captures.is_empty() {
                    docs.push(pretty::str("} "));
                }
            }
        }
        if !arms.last().is_some_and(|arm| {
            arm.guard.is_none()
                && matches!(
                    arm.pattern.kind,
                    PatternKind::Wildcard | PatternKind::Binding(_)
                )
        }) {
            docs.push(self.match_failure("non-exhaustive match"));
        }
        pretty::concat(docs)
    }

    fn emit_return_match_switch(
        &mut self,
        subject: &TypedExpr,
        arms: &[TypedMatchArm],
        docs: &mut Vec<Document>,
    ) {
        docs.extend([
            pretty::str("switch ("),
            self.emit_expr(subject),
            pretty::str(") { "),
        ]);
        for arm in arms {
            if let PatternKind::Literal(literal) = &arm.pattern.kind {
                docs.extend([
                    pretty::str("case "),
                    self.emit_literal_pattern(literal),
                    pretty::str(": "),
                ]);
            } else {
                docs.push(pretty::str("default: "));
            }
            docs.push(self.emit_to(&arm.body, super::control_flow::Destination::Return));
            docs.push(pretty::str(" "));
        }
        docs.push(pretty::str("} "));
    }

    pub(super) fn emit_if_body(&mut self, body: &TypedExpr) -> Document {
        let ExprKind::Block(items) = &body.kind else {
            return self.emit_expr(body);
        };
        if let [item] = items.as_slice()
            && let ItemKind::Expr(expr) = &item.kind
        {
            return self.emit_if_body(expr);
        }
        let prefix = if expr_contains_await(body) {
            "await (async () => { "
        } else {
            "(() => { "
        };
        let mut out = String::from(prefix);
        self.append_match_body(body, &mut out);
        out.push_str(" })()");
        pretty::str(out)
    }

    pub(super) fn emit_match(
        &mut self,
        subject: &TypedExpr,
        arms: &[TypedMatchArm],
        jsx_root: bool,
    ) -> Document {
        let name = runtime_subject_name(subject, arms);
        let inserted = name
            .as_ref()
            .is_some_and(|name| self.runtime_match_subjects.insert(name.clone()));
        let result = self.emit_match_inner(subject, arms, jsx_root);
        if inserted {
            self.runtime_match_subjects.remove(name.as_ref().unwrap());
        }
        result
    }

    fn emit_match_inner(
        &mut self,
        subject: &TypedExpr,
        arms: &[TypedMatchArm],
        jsx_root: bool,
    ) -> Document {
        if subject.id != crate::parser::ast::ExprId::SYNTHETIC
            && self
                .opaque_representation_name(subject.ty.as_ref())
                .is_some()
        {
            let name = self.fresh_capture_name();
            self.opaque_projection_bindings.insert(name.clone());
            let value = pretty::str(self.emit_projection_string(subject));
            let reference = TypedExpr::synthetic_with_type(
                ExprKind::Identifier(name.clone()),
                subject.ty.clone(),
                subject.span,
            );
            let body = self.emit_expression_capture(&name, value, |this| {
                this.emit_match(&reference, arms, jsx_root)
            });
            return Self::capture_at(body, jsx_root);
        }
        // Projection lowering creates one synthetic irrefutable binding. Keep
        // its value and all stage arguments in the enclosing await context:
        // an async IIFE would assimilate a promise returned by the stage.
        if let [arm] = arms
            && arm.guard.is_none()
            && arm.pattern.span.is_empty()
            && let PatternKind::Binding(name) = &arm.pattern.kind
        {
            let subject = self.emit_expr(subject);
            let body =
                self.emit_expression_capture(name, subject, |this| this.emit_expr(&arm.body));
            return Self::capture_at(body, jsx_root);
        }
        let plan = self.ctx.lowering.matches.plan(subject.id);
        let lowered_subject = plan.and_then(|plan| plan.subject.as_ref());
        let scoped_arms = plan.is_some_and(|plan| plan.scoped_arms);
        let hygienic_reference = lowered_subject.and_then(|reference| {
            let ExprKind::Identifier(name) = &reference.kind else {
                return None;
            };
            self.reserved_capture_names.contains(name).then(|| {
                TypedExpr::synthetic_with_type(
                    ExprKind::Identifier(self.fresh_capture_name()),
                    reference.ty.clone(),
                    reference.span,
                )
            })
        });
        let reference = hygienic_reference
            .as_ref()
            .or(lowered_subject)
            .unwrap_or(subject);
        if scoped_arms {
            return self.emit_scoped_match(subject, reference, arms, lowered_subject.is_some());
        }
        if lowered_subject.is_none() {
            return self.emit_match_arms(reference, arms, 0);
        }
        // A synchronous capture needs no closure. Reuse projection scopes, but
        // allocate a fresh name per emission: record defaults can clone a match.
        // Async matches retain their suspension and assimilation behavior.
        if !expr_contains_await(subject) && !arms_contain_await(arms) {
            let value = self.emit_expr(subject);
            let name = self.fresh_capture_name();
            self.projection_bindings.push(name.clone());
            // Use a distinct synthetic reference, not a string alias: a user
            // identifier such as `$match2` in an arm is not the captured subject.
            let reference = TypedExpr::synthetic_with_type(
                ExprKind::Identifier(name.clone()),
                reference.ty.clone(),
                reference.span,
            );
            let body = self.emit_match_arms(&reference, arms, 0);
            let capture = pretty::concat([
                pretty::str(format!("({name} = ")),
                value,
                pretty::str(", "),
                body,
                pretty::str(")"),
            ]);
            return Self::capture_at(capture, jsx_root);
        }
        let body = self.emit_match_arms(reference, arms, 0);
        let name = self.emit_expr_string(reference);
        let value = self.emit_projection_string(subject);
        let body = Self::doc_to_string(&body);
        let prefix = if expr_contains_await(subject) || arms_contain_await(arms) {
            "await (async () => {"
        } else {
            "(() => {"
        };
        pretty::str(format!(
            "{prefix} const {name} = {value}; return {body}; }})()"
        ))
    }

    // TS18007 rejects a comma expression directly inside JSX, even in
    // parentheses. Wrap only that sequence, never a containing expression.
    fn capture_at(body: Document, jsx_root: bool) -> Document {
        if jsx_root {
            pretty::concat([body, pretty::str(" satisfies unknown")])
        } else {
            body
        }
    }

    fn emit_expression_capture(
        &mut self,
        name: &str,
        value: Document,
        emit: impl FnOnce(&mut Self) -> Document,
    ) -> Document {
        let emitted_name = self.fresh_capture_name();
        self.projection_bindings.push(emitted_name.clone());
        let previous = self
            .projection_aliases
            .insert(name.to_string(), emitted_name.clone());
        let body = emit(self);
        if let Some(previous) = previous {
            self.projection_aliases.insert(name.to_string(), previous);
        } else {
            self.projection_aliases.remove(name);
        }
        pretty::concat([
            pretty::str(format!("({emitted_name} = ")),
            value,
            pretty::str(", "),
            body,
            pretty::str(")"),
        ])
    }

    fn emit_scoped_match(
        &mut self,
        original: &TypedExpr,
        subject: &TypedExpr,
        arms: &[TypedMatchArm],
        capture_subject: bool,
    ) -> Document {
        let prefix = if expr_contains_await(original) || arms_contain_await(arms) {
            "await (async () => { "
        } else {
            "(() => { "
        };
        let mut out = String::from(prefix);
        let subject_str = self.emit_projection_string(subject);
        if capture_subject {
            out.push_str(&format!(
                "const {subject_str} = {}; ",
                self.emit_expr_string(original)
            ));
        }
        for arm in arms {
            let (condition, bindings) = self.emit_pattern(subject, &arm.pattern);
            out.push_str(&format!("if ({}) {{ ", Self::doc_to_string(&condition)));
            for (name, access) in bindings {
                let name = self.binding_name(&name);
                out.push_str(&format!("const {name} = {access}; "));
            }
            if let Some(guard) = &arm.guard {
                out.push_str(&format!("if ({}) {{ ", self.emit_expr_string(guard)));
            }
            self.append_match_body(&arm.body, &mut out);
            if arm.guard.is_some() {
                out.push_str("} ");
            }
            out.push_str("} ");
        }
        out.push_str("return ");
        out.push_str(THROW_NON_EXHAUSTIVE);
        out.push_str("; })()");
        pretty::str(out)
    }

    fn emit_match_arms(
        &mut self,
        subject: &TypedExpr,
        arms: &[TypedMatchArm],
        index: usize,
    ) -> Document {
        if index >= arms.len() {
            return pretty::str(THROW_NON_EXHAUSTIVE);
        }

        let arm = &arms[index];
        let is_last = index == arms.len() - 1;
        let (condition, bindings) = self.emit_pattern(subject, &arm.pattern);
        let body = self.emit_match_body(subject, &bindings, &arm.body);

        if is_last
            && arm.guard.is_none()
            && matches!(
                arm.pattern.kind,
                PatternKind::Wildcard | PatternKind::Binding(_)
            )
        {
            return body;
        }

        let mut docs = vec![
            pretty::str("("),
            condition,
            pretty::str(" ? "),
            body,
            pretty::str(" : "),
        ];
        if is_last {
            docs.push(pretty::str(THROW_NON_EXHAUSTIVE));
        } else {
            docs.push(self.emit_match_arms(subject, arms, index + 1));
        }
        docs.push(pretty::str(")"));
        pretty::concat(docs)
    }

    pub(super) fn emit_pattern(
        &mut self,
        subject: &TypedExpr,
        pattern: &Pattern,
    ) -> (Document, Vec<(String, String)>) {
        let mut bindings = Vec::new();
        let mut captures = Vec::new();
        let condition = self.emit_pattern_condition(subject, pattern, &mut bindings, &mut captures);
        self.projection_bindings.extend(
            captures
                .into_iter()
                .map(|name| format!("{name}: string[] | null")),
        );
        collect_bindings_inner(
            &self.emit_projection_string(subject),
            &subject.ty,
            pattern,
            self.ctx,
            &mut bindings,
        );
        (condition, bindings)
    }

    #[allow(clippy::too_many_lines)]
    fn emit_pattern_condition(
        &mut self,
        subject: &TypedExpr,
        pattern: &Pattern,
        bindings: &mut Vec<(String, String)>,
        captures: &mut Vec<String>,
    ) -> Document {
        match &pattern.kind {
            PatternKind::Literal(lit) => {
                let needs_parens = matches!(
                    subject.kind,
                    ExprKind::Binary { .. } | ExprKind::Pipe { .. } | ExprKind::Unary { .. }
                );
                let mut docs = Vec::new();
                if needs_parens {
                    docs.push(pretty::str("("));
                }
                docs.push(self.emit_expr(subject));
                if needs_parens {
                    docs.push(pretty::str(")"));
                }
                docs.push(pretty::str(" === "));
                docs.push(self.emit_literal_pattern(lit));
                pretty::concat(docs)
            }
            PatternKind::Range { start, end } => pretty::concat([
                pretty::str("("),
                self.emit_expr(subject),
                pretty::str(" >= "),
                self.emit_literal_pattern(start),
                pretty::str(" && "),
                self.emit_expr(subject),
                pretty::str(" <= "),
                self.emit_literal_pattern(end),
                pretty::str(")"),
            ]),
            PatternKind::Variant { name, fields } => {
                let qualified_name = name;
                let name = name.rsplit('.').next().unwrap_or(name);
                let subj_str = self.emit_projection_string(subject);
                let mut docs = vec![pretty::str(type_layout::variant_discriminant_for(
                    &subject.ty,
                    name,
                    &subj_str,
                ))];

                let field_names = self
                    .ctx
                    .variant_info
                    .get(qualified_name.as_str())
                    .map(|(_, names)| names.clone());
                let total = fields.len();
                for (i, field_name, field_pat) in fields.entries() {
                    if matches!(
                        field_pat.kind,
                        PatternKind::Wildcard | PatternKind::Binding(_)
                    ) {
                        continue;
                    }
                    docs.push(pretty::str(" && "));
                    let field_access = match field_name {
                        Some(fname) => format!("{subj_str}.{fname}"),
                        None => type_layout::variant_field_accessor_for(
                            &subject.ty,
                            name,
                            i,
                            total,
                            field_names.as_deref(),
                            &subj_str,
                        ),
                    };
                    let mut field_expr = TypedExpr::synthetic_typed(
                        ExprKind::Identifier(field_access),
                        subject.span,
                    );
                    field_expr.ty =
                        project_pattern_type(self.ctx, &subject.ty, Some(name), field_name, i)
                            .into();
                    docs.push(self.emit_pattern_condition(
                        &field_expr,
                        field_pat,
                        bindings,
                        captures,
                    ));
                }
                pretty::concat(docs)
            }
            PatternKind::Record { fields } => {
                let subj_str = self.emit_projection_string(subject);
                let ctx = self.ctx;
                let mut docs = vec![pretty::str(format!(
                    "({subj_str} !== null && (typeof {subj_str} === \"object\" || typeof {subj_str} === \"function\"))"
                ))];
                for (name, pat) in fields {
                    docs.push(pretty::str(format!(
                        " && \"{}\" in {subj_str}",
                        escape_string(name)
                    )));
                    if !matches!(pat.kind, PatternKind::Wildcard | PatternKind::Binding(_)) {
                        docs.push(pretty::str(" && "));
                        let mut field = TypedExpr::synthetic_typed(
                            ExprKind::Identifier(format!("{subj_str}.{name}")),
                            subject.span,
                        );
                        field.ty =
                            project_pattern_type(ctx, &subject.ty, None, Some(name), 0).into();
                        docs.push(self.emit_pattern_condition(&field, pat, bindings, captures));
                    }
                }
                pretty::concat(docs)
            }
            PatternKind::Tuple(patterns) => {
                let subj_str = self.emit_projection_string(subject);
                let ctx = self.ctx;
                let items = patterns.iter().enumerate().map(|(i, pat)| {
                    (
                        format!("{subj_str}[{i}]"),
                        pat,
                        project_pattern_type(ctx, &subject.ty, None, None, i),
                    )
                });
                self.emit_field_pattern_conditions(subject.span, items, bindings, captures)
            }
            PatternKind::StringPattern { segments } => {
                // Capture on the short-circuited condition path, before any guard.
                let name = self.fresh_capture_name();
                captures.push(name.clone());
                let mut s = format!(
                    "({name} = {}.match(/^",
                    self.emit_projection_string(subject)
                );
                append_string_pattern_regex_body(&mut s, segments);
                s.push_str("$/))");
                let mut index = 0;
                for segment in segments {
                    if let StringPatternSegment::Capture(binding) = segment {
                        index += 1;
                        bindings.push((binding.clone(), format!("{name}![{index}]")));
                    }
                }
                pretty::str(s)
            }
            PatternKind::Array { elements, rest } => {
                let subj_str = self.emit_projection_string(subject);
                let mut docs = Vec::new();

                if elements.is_empty() && rest.is_none() {
                    docs.push(pretty::str(format!("{subj_str}.length === 0")));
                } else {
                    let length_op = if rest.is_some() { ">=" } else { "===" };
                    docs.push(pretty::str(format!(
                        "{subj_str}.length {length_op} {}",
                        elements.len()
                    )));
                    self.append_array_element_conditions(
                        elements, &subj_str, subject, bindings, &mut docs, captures,
                    );
                }
                pattern_conjunction(docs)
            }
            PatternKind::Binding(_) | PatternKind::Wildcard => pretty::str("true"),
        }
    }

    fn emit_match_body(
        &mut self,
        subject: &TypedExpr,
        bindings: &[(String, String)],
        body: &TypedExpr,
    ) -> Document {
        let needs_iife = !bindings.is_empty() || matches!(body.kind, ExprKind::Block(_));
        if needs_iife {
            let has_await = expr_contains_await(subject) || expr_contains_await(body);
            let mut s = String::new();
            if has_await {
                s.push_str("await (async () => { ");
            } else {
                s.push_str("(() => { ");
            }
            for (name, access) in bindings {
                let name = self.binding_name(name);
                s.push_str(&format!("const {name} = {access}; "));
            }
            self.append_match_body(body, &mut s);
            s.push_str(" })()");
            pretty::str(s)
        } else {
            self.emit_expr(body)
        }
    }

    #[allow(clippy::unused_self)]
    fn emit_literal_pattern(&self, lit: &LiteralPattern) -> Document {
        match lit {
            LiteralPattern::Number(n) => pretty::str(n),
            LiteralPattern::String(s) => pretty::str(format!("\"{}\"", escape_string(s))),
            // Earlier arms can narrow the subject to the opposite literal.
            // Widen the constant without changing strict equality or reads.
            LiteralPattern::Null => pretty::str("null"),
            LiteralPattern::Bool(true) => pretty::str("(true as boolean)"),
            LiteralPattern::Bool(false) => pretty::str("(false as boolean)"),
        }
    }

    fn emit_field_pattern_conditions<'p>(
        &mut self,
        span: Span,
        items: impl IntoIterator<Item = (String, &'p Pattern, Type)>,
        bindings: &mut Vec<(String, String)>,
        captures: &mut Vec<String>,
    ) -> Document {
        let mut docs = Vec::new();
        let mut first = true;
        for (accessor, pat, ty) in items {
            if matches!(pat.kind, PatternKind::Wildcard | PatternKind::Binding(_)) {
                continue;
            }
            if !first {
                docs.push(pretty::str(" && "));
            }
            first = false;
            let mut field_expr = TypedExpr::synthetic_typed(ExprKind::Identifier(accessor), span);
            field_expr.ty = ty.into();
            docs.push(self.emit_pattern_condition(&field_expr, pat, bindings, captures));
        }
        if first {
            pretty::str("true")
        } else {
            pretty::concat(docs)
        }
    }

    fn append_array_element_conditions(
        &mut self,
        elements: &[Pattern],
        subj_str: &str,
        subject: &TypedExpr,
        bindings: &mut Vec<(String, String)>,
        docs: &mut Vec<Document>,
        captures: &mut Vec<String>,
    ) {
        for (i, pat) in elements.iter().enumerate() {
            if matches!(pat.kind, PatternKind::Wildcard | PatternKind::Binding(_)) {
                continue;
            }
            docs.push(pretty::str(" && "));
            let mut elem_expr = TypedExpr::synthetic_typed(
                ExprKind::Identifier(format!("{subj_str}[{i}]")),
                subject.span,
            );
            elem_expr.ty = project_pattern_type(self.ctx, &subject.ty, None, None, i).into();
            docs.push(self.emit_pattern_condition(&elem_expr, pat, bindings, captures));
        }
    }

    fn append_match_body(&mut self, body: &TypedExpr, out: &mut String) {
        if let ExprKind::Block(items) = &body.kind {
            for (i, item) in items.iter().enumerate() {
                let is_last = i == items.len() - 1;
                if is_last && matches!(item.kind, ItemKind::Expr(_)) {
                    if let ItemKind::Expr(expr) = &item.kind {
                        out.push_str("return ");
                        let value = self.emit_if_body(expr);
                        out.push_str(&Self::doc_to_string(&value));
                        out.push_str("; ");
                    }
                } else {
                    let item_doc = self.emit_item(item);
                    out.push_str(&Self::doc_to_string(&item_doc));
                    out.push(' ');
                }
            }
            // A selected unit-valued block still completes the arm. In scoped
            // matches, falling through here would try subsequent arms.
            if !matches!(items.last().map(|item| &item.kind), Some(ItemKind::Expr(_))) {
                out.push_str("return; ");
            }
        } else {
            out.push_str("return ");
            out.push_str(&self.emit_expr_string(body));
            out.push(';');
        }
    }
}

fn arms_contain_await(arms: &[TypedMatchArm]) -> bool {
    arms.iter().any(|arm| {
        expr_contains_await(&arm.body) || arm.guard.as_ref().is_some_and(expr_contains_await)
    })
}

fn append_string_pattern_regex_body(s: &mut String, segments: &[StringPatternSegment]) {
    for segment in segments {
        match segment {
            StringPatternSegment::Literal(lit) => s.push_str(&escape_regex(lit)),
            StringPatternSegment::Capture(_) => s.push_str("([^/]+)"),
        }
    }
}

/// Collect variable bindings from a match pattern. `subject_str` is the
/// already-rendered JS expression for the subject (e.g. `"user.role"`), and
/// `subject_ty` is the type the checker resolved for it. The type picks the
/// runtime layout, so a user union with a variant named `Ok`, `Err`, `Some`
/// or `None` reads its own fields instead of the builtin ones.
fn collect_bindings_inner(
    subject_str: &str,
    subject_ty: &Type,
    pattern: &Pattern,
    ctx: &TypeContext,
    bindings: &mut Vec<(String, String)>,
) {
    match &pattern.kind {
        PatternKind::Binding(name) => {
            bindings.push((name.clone(), subject_str.to_string()));
        }
        PatternKind::Variant { name, fields } => {
            let qualified_name = name;
            let name = name.rsplit('.').next().unwrap_or(name);
            let field_names = ctx
                .variant_info
                .get(qualified_name.as_str())
                .map(|(_, names)| names);
            let total = fields.len();
            for (i, field_name, field_pat) in fields.entries() {
                let field_access = match field_name {
                    Some(fname) => format!("{subject_str}.{fname}"),
                    None => type_layout::variant_field_accessor_for(
                        subject_ty,
                        name,
                        i,
                        total,
                        field_names.map(|v| v.as_slice()),
                        subject_str,
                    ),
                };
                collect_bindings_inner(
                    &field_access,
                    &project_pattern_type(ctx, subject_ty, Some(name), field_name, i),
                    field_pat,
                    ctx,
                    bindings,
                );
            }
        }
        PatternKind::Record { fields } => {
            for (name, pat) in fields {
                let field_access = format!("{subject_str}.{name}");
                collect_bindings_inner(
                    &field_access,
                    &project_pattern_type(ctx, subject_ty, None, Some(name), 0),
                    pat,
                    ctx,
                    bindings,
                );
            }
        }
        PatternKind::Tuple(patterns) => {
            for (i, pat) in patterns.iter().enumerate() {
                let elem_access = format!("{subject_str}[{i}]");
                collect_bindings_inner(
                    &elem_access,
                    &project_pattern_type(ctx, subject_ty, None, None, i),
                    pat,
                    ctx,
                    bindings,
                );
            }
        }
        PatternKind::Array { elements, rest } => {
            for (i, pat) in elements.iter().enumerate() {
                let elem_access = format!("{subject_str}[{i}]");
                collect_bindings_inner(
                    &elem_access,
                    &project_pattern_type(ctx, subject_ty, None, None, i),
                    pat,
                    ctx,
                    bindings,
                );
            }
            if let Some(name) = rest
                && name != "_"
            {
                let rest_access = format!("{subject_str}.slice({})", elements.len());
                bindings.push((name.clone(), rest_access));
            }
        }
        // String captures were bound while rendering the condition.
        PatternKind::StringPattern { .. }
        | PatternKind::Wildcard
        | PatternKind::Literal(_)
        | PatternKind::Range { .. } => {}
    }
}

// A flat chain of thousands of && operations creates a left-deep syntax
// tree that overflows the editor worker stack. Split between predicates,
// preserving both short-circuit order and the initial length check.
fn pattern_conjunction(mut docs: Vec<Document>) -> Document {
    if docs.len() <= 63 {
        return pretty::concat(docs);
    }
    // At very large sizes the host also reaches its control-flow budget.
    // Evaluate chunks in separate predicates without hoisting any reads.
    let separate_flow = docs.len() > 1023;
    let right = docs.split_off((docs.len() / 2) & !1);
    docs.pop();
    let group = |part| {
        let body = pattern_conjunction(part);
        if separate_flow {
            pretty::concat([pretty::str("((): boolean => "), body, pretty::str(")()")])
        } else {
            pretty::concat([pretty::str("("), body, pretty::str(")")])
        }
    };
    pretty::concat([group(docs), pretty::str(" && "), group(right)])
}

/// Project the checked subject shape along the same path used by JS accessors.
/// A nested pattern must not fall back to variant-name-based builtin layouts.
pub(super) fn project_pattern_type(
    ctx: &TypeContext,
    subject: &Type,
    variant: Option<&str>,
    field: Option<&str>,
    index: usize,
) -> Type {
    match subject {
        Type::Var(_) => {
            let resolved = subject.resolved();
            if matches!(resolved, Type::Var(_)) {
                Type::Unknown
            } else {
                project_pattern_type(ctx, &resolved, variant, field, index)
            }
        }
        Type::Named(name) | Type::Applied { name, .. } => {
            if let Some(crate::parser::ast::TypeDef::Alias(target)) = ctx.type_defs.get(name) {
                let resolved = ctx.pattern_field_type(subject, target);
                return project_pattern_type(ctx, &resolved, variant, field, index);
            }
            if let Some(variant) = variant
                && let Some(crate::parser::ast::TypeDef::Union(variants)) = ctx.type_defs.get(name)
            {
                return variants
                    .iter()
                    .find(|item| item.name == variant)
                    .and_then(|item| {
                        field.map_or_else(
                            || item.fields.get(index),
                            |name| {
                                item.fields
                                    .iter()
                                    .find(|item| item.name.as_deref() == Some(name))
                            },
                        )
                    })
                    .map_or(Type::Unknown, |item| {
                        ctx.pattern_field_type(subject, &item.type_ann)
                    });
            }
            if let Some(field) = field {
                return crate::record_resolution::fields_for_emission(name, |name| {
                    ctx.type_defs.get(name).map(|def| (Vec::new(), def.clone()))
                })
                .and_then(|fields| fields.into_iter().find(|item| item.name == field))
                .map_or(Type::Unknown, |item| {
                    ctx.pattern_field_type(subject, &item.type_ann)
                });
            }
            Type::Unknown
        }
        Type::TsUnion(members) => {
            let mut projected = Vec::new();
            for member in members {
                let ty = project_pattern_type(ctx, member, variant, field, index);
                if matches!(ty, Type::Unknown) {
                    return Type::Unknown;
                }
                if !projected.contains(&ty) {
                    projected.push(ty);
                }
            }
            if projected.len() == 1 {
                projected.pop().expect("single projected type")
            } else {
                Type::TsUnion(projected)
            }
        }
        Type::Record(fields) => field
            .and_then(|name| fields.iter().find(|(field, _)| field == name))
            .map_or(Type::Unknown, |(_, ty)| ty.clone()),
        Type::Tuple(items) => items.get(index).cloned().unwrap_or(Type::Unknown),
        Type::Array(inner) => (**inner).clone(),
        Type::Union { variants, .. } => variant
            .and_then(|name| variants.iter().find(|(variant, _)| variant == name))
            .and_then(|(_, fields)| {
                let index = field
                    .and_then(|field| {
                        variant
                            .and_then(|name| ctx.variant_info.get(name))
                            .and_then(|(_, names)| names.iter().position(|name| name == field))
                    })
                    .unwrap_or(index);
                fields.get(index)
            })
            .cloned()
            .unwrap_or(Type::Unknown),
        _ => Type::Unknown,
    }
}

fn escape_regex(s: &str) -> String {
    let mut result = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' | '/' | '.' | '*' | '+' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '^' | '$'
            | '|' => {
                result.push('\\');
                result.push(ch);
            }
            _ => result.push(ch),
        }
    }
    result
}

fn runtime_subject_name(subject: &TypedExpr, arms: &[TypedMatchArm]) -> Option<String> {
    if arms.iter().any(
        |arm| matches!(&arm.pattern.kind, PatternKind::Binding(name) if name.starts_with("$is")),
    ) && let ExprKind::Identifier(name) = &subject.kind
    {
        Some(name.clone())
    } else {
        None
    }
}
