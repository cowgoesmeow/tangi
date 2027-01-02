use std::sync::Arc;

use super::{
    Arg, Checker, ConstBinding, ConstDecl, DefaultExportDecl, DtsExport, ErrorCode, Expr, ExprKind,
    ForBlock, FunctionDecl, Item, ItemKind, JsxChild, JsxElement, JsxElementKind, JsxProp,
    ObjectDestructureField, Program, Span, TestBlock, TestStatement, Type, TypeExprKind, interop,
};

struct FunctionHeader {
    contracts: Vec<Type>,
    parameters: Vec<Type>,
    result: Type,
    required: usize,
    generics: super::HashMap<String, Type>,
}

/// Returns the span of the last item in a block body, falling back to the body's own span.
/// Used to point return-type errors at the actual return value instead of the whole function.
fn last_expr_span(body: &Expr) -> Span {
    if let ExprKind::Block(items) = &body.kind
        && let Some(last) = items.last()
    {
        return match &last.kind {
            ItemKind::Expr(expr) => last_expr_span(expr),
            _ => last.span,
        };
    }
    body.span
}

fn deferred_application(expr: &Expr, call: Option<&crate::hir::ResolvedCall>) -> bool {
    let ExprKind::Call { args, .. } = &expr.kind else {
        return false;
    };
    args.iter().enumerate().any(|(index, arg)| {
        let (Arg::Positional(value) | Arg::Named { value, .. }) = arg;
        matches!(value.kind, ExprKind::Placeholder)
            && call.is_none_or(|call| {
                call.arguments
                    .contains(&crate::hir::Argument::Source(index))
            })
    })
}

fn has_eager_function_body(function: &FunctionDecl) -> bool {
    if function.async_fn || super::body_has_promise_await(&function.body) {
        return false;
    }
    let mut propagates = false;
    crate::walk::walk_expr(&function.body, &mut |expr| {
        if matches!(
            expr.kind,
            ExprKind::Arrow { .. } | ExprKind::DotShorthand { .. }
        ) {
            return false;
        }
        propagates |= matches!(expr.kind, ExprKind::Unwrap(_));
        !propagates
    });
    !propagates
}

fn queue_eager_children<'a>(expr: &'a Expr, pending: &mut Vec<&'a Expr>) {
    match &expr.kind {
        ExprKind::Arrow { .. } | ExprKind::DotShorthand { .. } | ExprKind::Collect(_) => {}
        ExprKind::If { branches, .. } => {
            if let Some(first) = branches.first() {
                pending.push(&first.condition);
            }
        }
        ExprKind::Match { subject, .. } => pending.push(subject),
        ExprKind::Binary {
            left,
            op: crate::parser::ast::BinOp::And | crate::parser::ast::BinOp::Or,
            ..
        } => {
            pending.push(left);
        }
        ExprKind::Block(items) => {
            for item in items {
                match &item.kind {
                    ItemKind::Const(decl) => pending.push(&decl.value),
                    ItemKind::Expr(expr) | ItemKind::Assign { value: expr, .. } => {
                        pending.push(expr)
                    }
                    _ => {}
                }
            }
        }
        _ => crate::walk::walk_expr_children(expr, &mut |child| {
            pending.push(child);
            false
        }),
    }
}

impl Checker {
    // ── Default Exports ──────────────────────────────────────────

    /// Validate that each `export default <name>` refers to a binding
    /// declared at the top of the module, that the module has at most one
    /// default export, and that no default export hides inside a nested
    /// block (where blocks happen to accept items but modules can't reach
    /// them). Runs after the second item-check pass so the full set of
    /// top-level names is available.
    pub(crate) fn check_default_exports(&mut self, program: &Program) {
        self.check_nested_default_exports(&program.items);
        let mut top_level_names = std::collections::HashSet::new();
        for item in &program.items {
            match &item.kind {
                ItemKind::Const(decl) => {
                    if let ConstBinding::Name(name) = &decl.binding {
                        top_level_names.insert(name.clone());
                    }
                }
                ItemKind::Function(decl) => {
                    top_level_names.insert(decl.name.clone());
                }
                ItemKind::TypeDecl(decl) => {
                    top_level_names.insert(decl.name.clone());
                }
                ItemKind::Import(decl) => {
                    for spec in &decl.specifiers {
                        top_level_names.insert(spec.alias.clone().unwrap_or(spec.name.clone()));
                    }
                    if let Some(name) = &decl.default_import {
                        top_level_names.insert(name.clone());
                    }
                }
                _ => {}
            }
        }

        let defaults: Vec<&DefaultExportDecl> = program
            .items
            .iter()
            .filter_map(|item| match &item.kind {
                ItemKind::DefaultExport(decl) => Some(decl),
                _ => None,
            })
            .collect();

        for item in &program.items {
            if let ItemKind::Function(function) = &item.kind
                && (function.exported || defaults.iter().any(|export| export.name == function.name))
                && !self.has_error_within_span(item.span)
                && let Some(Type::Function { return_type, .. }) =
                    self.env.lookup(&function.name).cloned()
            {
                self.warn_public_return(function, &return_type, item.span);
                self.expr_types
                    .resolution_mut()
                    .public_returns
                    .insert(function.body.id, return_type);
            }
            if let ItemKind::ForBlock(block) = &item.kind
                && let Some(owner) = block.type_name.base_name()
                && block.trait_name.is_none()
            {
                for function in &block.functions {
                    if !function.exported
                        || function.internal
                        || self.has_error_within_span(function.body.span)
                        || matches!(
                            self.contract_method(&owner, &function.name, function.body.span),
                            Some(Type::Function { .. })
                        )
                    {
                        continue;
                    }
                    let signature = self
                        .struct_methods
                        .get(&function.name)
                        .and_then(|methods| methods.get(&owner))
                        .map(|method| method.signature.clone())
                        .or_else(|| {
                            self.for_block_overloads
                                .get(&function.name)
                                .and_then(|methods| {
                                    methods.iter().find(|(receiver, _)| receiver == &owner)
                                })
                                .map(|(_, signature)| signature.clone())
                        });
                    if let Some(Type::Function { return_type, .. }) = signature {
                        self.warn_public_return(function, &return_type, function.body.span);
                        self.expr_types
                            .resolution_mut()
                            .public_returns
                            .insert(function.body.id, return_type);
                    }
                }
            }
        }

        for decl in defaults.iter().skip(1) {
            self.emit_error_with_help(
                "a module can have at most one default export",
                decl.name_span,
                ErrorCode::InvalidDefaultExport,
                "duplicate `export default`",
                "remove this declaration — only the first default export is kept",
            );
        }

        for decl in &defaults {
            if !top_level_names.contains(&decl.name) {
                self.emit_error_with_help(
                    format!(
                        "cannot default-export `{}` — no such binding in this module",
                        decl.name
                    ),
                    decl.name_span,
                    ErrorCode::InvalidDefaultExport,
                    "unknown binding",
                    "declare it with `const`, `fn`, `type`, or `import` before referencing it here",
                );
            }
        }
    }

    /// Walk nested blocks and error on any `export default` that sneaks in.
    /// Top-level items are handled by `check_default_exports`; this covers
    /// the "block expression happens to accept items" gap.
    fn check_nested_default_exports(&mut self, items: &[Item]) {
        use crate::walk;
        for item in items {
            match &item.kind {
                ItemKind::Const(d) => {
                    walk::walk_expr(&d.value, &mut |e| self.flag_nested_default(e))
                }
                ItemKind::Function(d) => {
                    walk::walk_expr(&d.body, &mut |e| self.flag_nested_default(e))
                }
                ItemKind::ForBlock(b) => {
                    for f in &b.functions {
                        walk::walk_expr(&f.body, &mut |e| self.flag_nested_default(e));
                    }
                }
                ItemKind::TraitDecl(d) => {
                    for m in &d.methods {
                        if let Some(body) = &m.body {
                            walk::walk_expr(body, &mut |e| self.flag_nested_default(e));
                        }
                    }
                }
                ItemKind::Expr(e) | ItemKind::Assign { value: e, .. } => {
                    walk::walk_expr(e, &mut |e| self.flag_nested_default(e))
                }
                _ => {}
            }
        }
    }

    fn flag_nested_default(&mut self, expr: &Expr) {
        let (ExprKind::Block(items) | ExprKind::Collect(items)) = &expr.kind else {
            return;
        };
        for item in items {
            if let ItemKind::DefaultExport(decl) = &item.kind {
                self.emit_error_with_help(
                    "`export default` is only valid at module level",
                    decl.name_span,
                    ErrorCode::InvalidDefaultExport,
                    "nested default export",
                    "move this statement to the top of the file",
                );
            }
        }
    }

    // ── Item Checking ────────────────────────────────────────────

    pub(crate) fn check_item(&mut self, item: &Item) {
        match &item.kind {
            ItemKind::Import(decl) => self.check_import(decl, item.span),
            ItemKind::ReExport(_) | ItemKind::DefaultExport(_) => {
                // Re-exports don't introduce names into the current scope.
                // `export default foo` is validated once per program in
                // `check_default_exports` so the duplicate / unknown-binding
                // diagnostics fire with full-program context.
            }
            ItemKind::Const(decl) => self.check_const(decl, item.span),
            ItemKind::Assign {
                place: Some(place),
                value,
                ..
            } => self.check_collection_write(place, value),
            ItemKind::Assign {
                name,
                target,
                value,
                place: None,
            } => self.check_assignment(name, *target, value),
            ItemKind::Function(decl) => self.check_function(decl, item.span),
            ItemKind::TypeDecl(decl) => self.validate_type_decl_annotations(decl),
            ItemKind::ForBlock(block) => self.check_for_block(block, item.span),
            ItemKind::TraitDecl(decl) => self.check_trait_decl(decl),
            ItemKind::TestBlock(block) => self.check_test_block(block),
            ItemKind::Expr(expr) => self.check_discarded_expr(expr),
        }
    }

    /// Statement positions discard their value; block tails are checked separately.
    fn check_discarded_expr(&mut self, expr: &Expr) {
        let ty = self.check_expr_with_expected(expr, None);
        if matches!(ty, Type::Promise(_)) {
            self.emit_warning_with_help(
                "discarded `Promise` value",
                expr.span,
                ErrorCode::DiscardedPromise,
                "this `Promise` is not used",
                "await or return the promise, pass it to `Promise.detach` with a rejection handler, or deliberately suppress rejection with `Promise.ignore`",
            );
        } else if ty.is_result() {
            self.emit_error_with_help(
                "unhandled `Result` value",
                expr.span,
                ErrorCode::UnhandledResult,
                "this `Result` is not used",
                "handle with `match`, propagate with `?`, or return the result; use `const _ignored = expression` to intentionally discard it",
            );
        }
    }

    fn check_assignment(&mut self, name: &str, target: Span, value: &Expr) {
        if let Some(def) = self.env.lookup_def_span(name) {
            self.collection_lengths.remove(&def);
        }
        let Some((def, written)) = self.env.lookup_def_span(name).and_then(|def| {
            self.unused
                .mutable
                .get_mut(&def)
                .map(|written| (def, written))
        }) else {
            self.emit_error_with_help(
                format!("cannot assign to `{name}`"),
                target,
                ErrorCode::InvalidAssignment,
                "not a mutable local binding",
                "declare a local variable with `let` before assigning to it",
            );
            self.check_expr(value);
            return;
        };
        *written = true;
        self.references.record(def, target);
        let expected = self.env.lookup(name).cloned().expect("resolved local");
        let prev = self.ctx.expected_type.replace(expected.clone());
        let actual = if expected.is_string_literal_union() {
            self.check_literal_result(value)
        } else {
            self.check_expr(value)
        };
        self.ctx.expected_type = prev;
        if self.sensitive_expr(value) {
            self.sensitive_bindings
                .entry(def)
                .or_default()
                .insert(name.to_owned());
        }
        self.resolve_const_type(actual, Some(&expected), &None, value, target);
    }

    pub(crate) fn check_const(&mut self, decl: &ConstDecl, span: Span) {
        if matches!(decl.value.kind, ExprKind::Identifier(_)) {
            self.collection_lengths.clear();
        }
        if decl.mutable {
            if decl.exported
                || (self.ctx.current_return_type.is_none() && self.ctx.callback.is_none())
            {
                self.emit_error_with_help(
                    "mutable bindings must be local to a function",
                    span,
                    ErrorCode::InvalidAssignment,
                    "invalid `let` declaration",
                    "use `const` for a module binding",
                );
            } else {
                self.unused.mutable.insert(span, false);
                self.expr_types
                    .resolution_mut()
                    .unstable_bindings
                    .insert(span);
            }
        }
        // Resolve the type annotation first so we can use it for bidirectional inference
        let declared_type = decl.type_ann.as_ref().map(|t| self.resolve_type(t));
        let contracts = self.contract_types(&decl.satisfies, span);

        // Propagate the declared type as expected_type for Ok/Err inference
        let prev_expected = self.ctx.expected_type.take();
        if declared_type.is_none()
            && let [contract] = contracts.as_slice()
        {
            self.ctx.expected_type = Some(contract.clone());
        }
        if let Some(ref dt) = declared_type {
            self.ctx.expected_type = Some(dt.clone());
        }

        let value_type = if !decl.mutable
            || declared_type
                .as_ref()
                .is_some_and(Type::is_string_literal_union)
        {
            self.check_literal_result(&decl.value)
        } else {
            self.check_expr(&decl.value)
        };

        self.ctx.expected_type = prev_expected;

        for (name, contract) in decl.satisfies.iter().zip(&contracts) {
            if !self.is_foreign_contract(name) {
                self.verify_contracts(std::slice::from_ref(contract), &value_type, span);
            }
        }
        // Refine None: if value is Option<Unknown> and declared type is Option<T>,
        // Refine None: record the concrete Option type for hover
        if let Some(ref declared) = declared_type
            && value_type.is_option()
            && matches!(value_type.option_inner(), Some(Type::Unknown))
            && declared.is_option()
        {
            self.expr_types
                .insert(decl.value.id, std::sync::Arc::new(declared.clone()));
        }
        // The TS probe models the raw call, before partial application or
        // propagation. Its return type must not overwrite the checked payload.
        let tsrs_type = self.find_and_consume_tsrs_probe(&decl.binding)
            .filter(|_| !matches!(decl.value.kind, ExprKind::Unwrap(_)))
            .filter(|_| !matches!(&decl.value.kind, ExprKind::Call { args, .. } if args.iter().any(super::expr::is_hole)))
            .map(|ty| {
            // The tsrs probe generates the raw call expression without `await`,
            // so adjust the probe type to match the Tangi expression:
            // - `await`: unwrap Promise<T> → T
            if Self::expr_has_promise_await(&decl.value)
                && let Type::Promise(inner) = ty
            {
                inner.as_ref().clone()
            } else {
                ty
            }
        });
        let mut final_type = self.resolve_const_type(
            value_type.clone(),
            declared_type.as_ref(),
            &tsrs_type,
            &decl.value,
            span,
        );
        if let (ConstBinding::Name(_), ExprKind::Array(items)) = (&decl.binding, &decl.value.kind) {
            self.collection_lengths.insert(span, items.len());
        }

        // A mutable initializer describes the first value, not every future write.
        if decl.mutable && declared_type.is_none() {
            final_type = match final_type {
                Type::NumberLiteral(_) => Type::Number,
                Type::BoolLiteral(_) => Type::Bool,
                Type::StringLiteral(_) => Type::String,
                other if other.is_string_literal_union() => Type::String,
                other => other,
            };
        }

        if !decl.mutable && declared_type.is_none() && tsrs_type.is_none() {
            final_type = self.normalize_value_evidence(&decl.value, final_type);
        }

        if self.sensitive_expr(&decl.value) {
            match &decl.binding {
                ConstBinding::Name(name) => {
                    self.sensitive_bindings
                        .entry(span)
                        .or_default()
                        .insert(name.clone());
                }
                ConstBinding::Tuple(names) => {
                    self.sensitive_bindings
                        .entry(span)
                        .or_default()
                        .extend(names.iter().cloned());
                }
                ConstBinding::Object(fields) => {
                    self.sensitive_bindings
                        .entry(span)
                        .or_default()
                        .extend(fields.iter().map(|field| field.bound_name().to_owned()));
                }
            }
        }
        match &decl.binding {
            ConstBinding::Name(name) => {
                if !decl.mutable {
                    self.record_alias(&decl.value, span);
                }
                if final_type.overload_signatures().is_some() {
                    self.record_overload_alias(&decl.value, span);
                }
                self.define_const_binding(name, final_type, decl.exported, span);
            }
            ConstBinding::Tuple(names) => {
                for (i, name) in names.iter().enumerate() {
                    let elem_ty = Self::tuple_element_type(&final_type, i);
                    self.define_const_binding(name, elem_ty, false, span);
                }
            }
            ConstBinding::Object(names) => {
                self.define_object_destructured_bindings(
                    names,
                    &final_type,
                    tsrs_type.is_some(),
                    span,
                );
            }
        }
    }

    /// Find, consume, and return a probe export matching the predicate.
    /// Prefer "inlined" variants when `prefer_inlined` is true.
    fn consume_probe(
        &mut self,
        predicate: impl Fn(&str) -> bool,
        prefer_inlined: bool,
    ) -> Option<Type> {
        let mut found: Option<(String, usize, DtsExport)> = None;
        let mut found_inlined: Option<(String, usize, DtsExport)> = None;
        'outer: for (spec, exports) in &self.dts_imports {
            for (exp_idx, export) in exports.iter().enumerate() {
                let key = (spec.clone(), exp_idx);
                if self.probe_consumed.contains(&key) || !predicate(&export.name) {
                    continue;
                }
                if prefer_inlined && export.name.contains("inlined") {
                    found_inlined = Some((spec.clone(), exp_idx, export.clone()));
                    break 'outer;
                } else if found.is_none() {
                    found = Some((spec.clone(), exp_idx, export.clone()));
                    if !prefer_inlined {
                        break 'outer;
                    }
                }
            }
        }
        let result = if prefer_inlined {
            found_inlined.or(found)
        } else {
            found
        };
        if let Some((spec, exp_idx, _)) = &result {
            self.probe_consumed.insert((spec.clone(), *exp_idx));
        }
        result.map(|(_, _, e)| interop::wrap_boundary_type(&e.ts_type))
    }

    /// Search dts_imports for a tsrs probe matching the binding name, consume it, and return its type.
    fn find_and_consume_tsrs_probe(&mut self, binding: &ConstBinding) -> Option<Type> {
        let binding_name = binding.binding_name();
        let probe_key = format!("__probe_{binding_name}");
        let probe_prefix = format!("__probe_{binding_name}_");
        self.consume_probe(
            |name| name == probe_key || name.starts_with(&probe_prefix),
            true,
        )
    }

    /// Search for a per-field probe (e.g. `__probe_data_4` or `__probe_data_inlined_N`).
    fn find_per_field_probe(&mut self, field_name: &str) -> Option<Type> {
        let prefix = format!("__probe_{field_name}_");
        self.consume_probe(|name| name.starts_with(&prefix), true)
    }

    /// Determine the final type for a const binding given value type, declared type, and tsrs probe.
    fn resolve_const_type(
        &mut self,
        value_type: Type,
        declared_type: Option<&Type>,
        tsrs_type: &Option<Type>,
        value_expr: &Expr,
        span: Span,
    ) -> Type {
        let value_type = if let Some(tsrs_ty) = tsrs_type {
            if matches!(tsrs_ty, Type::Unknown)
                && (!value_type.is_undetermined() || matches!(value_type.resolved(), Type::Error))
            {
                // Probe resolved to Unknown (e.g. useMemo callback with free
                // variables) but the checker inferred a concrete type via
                // generic inference — prefer the checker's type.
                //
                // `Error` counts as knowing better. tsrs emits `any` for a
                // module it cannot resolve, which reads back as Unknown and
                // would overwrite the marker that says a diagnostic already
                // went out. The binding would then start a fresh W006
                // cascade under the E013 that already named the cause
                // (#1465).
                value_type
            } else if let Type::Function {
                params: tsrs_params,
                return_type: tsrs_ret,
                required_params: tsrs_req,
            } = tsrs_ty
                && matches!(tsrs_ret.as_ref(), Type::Unknown)
            {
                // Probe has concrete param types but Unknown return (e.g.
                // useCallback with free variables in the body). Try to get
                // the return type from the checker's inference of the arrow arg.
                let checker_ret = Self::find_arrow_arg(value_expr)
                    .and_then(|arrow| self.expr_types.get(&arrow.id))
                    .and_then(|ty| match &**ty {
                        Type::Function { return_type, .. } => Some(return_type.clone()),
                        _ => None,
                    })
                    .unwrap_or_else(|| tsrs_ret.clone());
                Type::Function {
                    params: tsrs_params.clone(),
                    required_params: *tsrs_req,
                    return_type: checker_ret,
                }
            } else {
                tsrs_ty.clone()
            }
        } else {
            value_type
        };
        if let Some(declared) = declared_type {
            if matches!(value_type, Type::Unknown) && !matches!(declared, Type::Unknown) {
                self.emit_error_with_help(
                    format!(
                        "cannot narrow `unknown` to `{declared}` — use runtime validation instead"
                    ),
                    span,
                    ErrorCode::UnsafeNarrowing,
                    "unsafe narrowing from `unknown`",
                    "use a validation library like Zod, or match on the value",
                );
            } else if !self.types_compatible(declared, &value_type) {
                let (msg, label) = self.type_mismatch_detail(declared, &value_type);
                self.emit_error_with_help(
                    format!("binding annotation: {msg}"),
                    value_expr.span,
                    ErrorCode::TypeMismatch,
                    label,
                    "use a value matching the annotation, or change the annotation to the intended type",
                );
            }
            declared.clone()
        } else {
            value_type
        }
    }

    /// Find the first arrow function argument in a call expression.
    /// For `useCallback((item) => {...}, [])`, returns the `(item) => {...}` expr.
    fn find_arrow_arg(expr: &Expr) -> Option<&Expr> {
        if let ExprKind::Call { args, .. } = &expr.kind {
            for arg in args {
                let arg_expr = match arg {
                    Arg::Positional(e) | Arg::Named { value: e, .. } => e,
                };
                if matches!(arg_expr.kind, ExprKind::Arrow { .. }) {
                    return Some(arg_expr);
                }
            }
        }
        None
    }

    /// Check if an expression contains a `Promise.await` pipe call.
    fn expr_has_promise_await(expr: &Expr) -> bool {
        match &expr.kind {
            ExprKind::Pipe { left, right } => {
                Self::is_promise_await_member(right)
                    || Self::expr_has_promise_await(left)
                    || Self::expr_has_promise_await(right)
            }
            ExprKind::Unwrap(inner) => Self::expr_has_promise_await(inner),
            _ => false,
        }
    }

    fn is_promise_await_member(expr: &Expr) -> bool {
        matches!(&expr.kind, ExprKind::Member { object, field }
            if field == "await" && matches!(&object.kind, ExprKind::Identifier(m) if m == "Promise"))
            || matches!(&expr.kind, ExprKind::Identifier(name) if name == "await")
    }

    /// Infer the type of a tuple element at a given index.
    fn tuple_element_type(final_type: &Type, i: usize) -> Type {
        match final_type {
            Type::Tuple(types) => types.get(i).cloned().unwrap_or(Type::Unknown),
            _ => Type::Unknown,
        }
    }

    /// Define a single const binding (handles no-redefinition check, name_types, env, etc.)
    fn define_const_binding(&mut self, name: &str, ty: Type, exported: bool, span: Span) {
        self.check_no_redefinition(name, span);
        // Catch unresolved tsrs probes, missing .d.ts types, and untyped npm
        // imports early instead of letting them cascade into confusing errors.
        if matches!(ty, Type::Unknown)
            && !name.starts_with('_')
            && !self.has_error_within_span(span)
        {
            self.emit_warning_with_help(
                format!("binding `{name}` has type `unknown`"),
                span,
                ErrorCode::UnknownBinding,
                "type could not be resolved",
                "add a type annotation or check that the import has type definitions",
            );
        }
        let display = ty.to_string();
        if !matches!(ty, Type::Error) {
            self.references
                .record_binding_display(span, display.clone());
        }
        self.name_types.insert(name.to_string(), display);
        self.env.define_with_span(name, ty, span);
        self.references.register_definition(name, span);
        self.unused
            .defined_sources
            .insert(name.to_string(), "const".to_string());
        if exported {
            self.unused.used_names.insert(name.to_string());
        }
        self.unused.defined_names.push((name.to_string(), span));
    }

    /// Handle object destructuring for const bindings.
    fn define_object_destructured_bindings(
        &mut self,
        fields: &[ObjectDestructureField],
        final_type: &Type,
        has_tsrs: bool,
        span: Span,
    ) {
        let concrete = self.resolve_type_to_concrete(final_type);

        let field_map: Option<std::collections::HashMap<&str, &Type>> = match &concrete {
            Type::Record(rec_fields) => {
                Some(rec_fields.iter().map(|(n, t)| (n.as_str(), t)).collect())
            }
            _ => None,
        };

        // If tsrs resolved a single-field destructure and the type isn't a Record
        // with that field, assign it directly (legacy behavior for field-level probes)
        if has_tsrs
            && fields.len() == 1
            && field_map
                .as_ref()
                .is_none_or(|m| !m.contains_key(fields[0].field.as_str()))
        {
            self.define_const_binding(fields[0].bound_name(), final_type.clone(), false, span);
            return;
        }

        for f in fields {
            if self.class_private_storage(final_type, Some(&f.field)) {
                self.emit_error(
                    format!("private field `{}` cannot be destructured", f.field),
                    span,
                    ErrorCode::TypeMismatch,
                    "access private storage through a class method",
                );
                self.define_const_binding(f.bound_name(), Type::Error, false, span);
                continue;
            }
            if self.sensitive_field(final_type, &f.field, &mut std::collections::HashSet::new()) {
                self.sensitive_bindings
                    .entry(span)
                    .or_default()
                    .insert(f.bound_name().to_owned());
            }
            // Look up by the original field name in the source type
            let field_ty = field_map
                .as_ref()
                .and_then(|m| m.get(f.field.as_str()))
                .cloned()
                .cloned();
            // If no field found (e.g. Foreign type), try a per-field probe lookup
            let ty = field_ty
                .unwrap_or_else(|| self.find_per_field_probe(&f.field).unwrap_or(Type::Unknown));
            self.define_const_binding(f.bound_name(), ty, false, span);
        }
    }

    /// Check dependencies before their callers so inferred constraints and
    /// return types are available, even across a chain of forward references.
    /// Register the signature on entry to break cycles, then check the body
    /// on exit. An explicit stack keeps long call chains off the Rust stack.
    pub(super) fn check_module_items(&mut self, program: &Program) {
        enum Work<'a> {
            Visit(&'a Item),
            Body(&'a FunctionDecl, Span, FunctionHeader),
            Check(&'a Item),
        }
        let mut functions: super::HashMap<_, _> = program
            .items
            .iter()
            .filter_map(|item| {
                let ItemKind::Function(decl) = &item.kind else {
                    return None;
                };
                Some((decl.name.as_str(), item))
            })
            .collect();
        self.env.module_functions = functions.values().map(|item| item.span.start).collect();
        // A later declaration sees the preceding module values, even if a
        // caller pulled its body forward. Check each initializer once, in
        // source order. The caller must not inherit the callee's captures.
        let mut values = program
            .items
            .iter()
            .filter(|item| matches!(item.kind, ItemKind::Const(_)))
            .peekable();
        let mut headers = super::HashMap::new();
        // Validators form part of a brand's callable signature. Resolve their
        // named dependencies before checking any ordinary constructor caller.
        let mut pending = Vec::new();
        for item in &program.items {
            if let ItemKind::TypeDecl(decl) = &item.kind {
                for validator in &decl.attrs.validators {
                    crate::walk::walk_expr(&validator.predicate, &mut |expr| {
                        if let ExprKind::Identifier(name) = &expr.kind
                            && let Some(function) = functions.get(name.as_str())
                        {
                            pending.push(*function);
                        }
                    });
                }
            }
        }
        let mut validator_dependencies = super::HashSet::new();
        let mut inferred_validators = Vec::new();
        while let Some(item) = pending.pop() {
            if !validator_dependencies.insert(item.span) {
                continue;
            }
            crate::walk::walk_item(item, &mut |expr| {
                if let ExprKind::Identifier(name) = &expr.kind
                    && let Some(function) = functions.get(name.as_str())
                {
                    pending.push(*function);
                }
            });
            let ItemKind::Function(function) = &item.kind else {
                continue;
            };
            if function.return_type.is_some()
                && function.params.iter().all(|param| param.type_ann.is_some())
            {
                let header = self.declare_function(function, item.span);
                headers.insert(item.span, header);
                functions.remove(function.name.as_str());
            } else {
                inferred_validators.push(item);
            }
        }
        let preparation_count = inferred_validators.len();
        let mut visited = super::HashSet::new();
        let mut stack = Vec::new();
        for (index, item_origin) in inferred_validators
            .into_iter()
            .chain(program.items.iter())
            .enumerate()
        {
            if index == preparation_count {
                self.prepare_brand_constructors(program);
            }
            stack.push(Work::Visit(item_origin));
            while let Some(work) = stack.pop() {
                let item = match work {
                    Work::Visit(item) => item,
                    Work::Body(decl, span, header) => {
                        self.env.value_cutoff = span.start;
                        self.check_function_body(decl, span, header);
                        continue;
                    }
                    Work::Check(item) => {
                        self.env.set_module_position(item.span.start);
                        self.check_item(item);
                        continue;
                    }
                };
                if matches!(item.kind, ItemKind::Import(_)) {
                    continue;
                }
                let item = if let Some(value) = values.next_if(|v| v.span.start <= item.span.start)
                {
                    if value.span.start > item_origin.span.start {
                        self.env.deferred_values.insert(value.span.start);
                    }
                    if value.span != item.span {
                        stack.push(Work::Visit(item));
                    }
                    stack.push(Work::Check(value));
                    value
                } else {
                    self.env.set_module_position(item.span.start);
                    match &item.kind {
                        ItemKind::Const(_) => continue,
                        ItemKind::Function(decl) => {
                            if !visited.insert(item.span) {
                                continue;
                            }
                            functions.remove(decl.name.as_str());
                            let header = headers
                                .remove(&item.span)
                                .unwrap_or_else(|| self.declare_function(decl, item.span));
                            stack.push(Work::Body(decl, item.span, header));
                        }
                        ItemKind::ForBlock(_) => stack.push(Work::Check(item)),
                        _ => {
                            self.check_item(item);
                            continue;
                        }
                    }
                    item
                };
                if !functions.is_empty() {
                    crate::walk::walk_item(item, &mut |expr| {
                        if let ExprKind::Identifier(name) = &expr.kind
                            && let Some(&dependency) = functions.get(name.as_str())
                            && (!matches!(item.kind, ItemKind::Const(_))
                                || dependency.span.start < item.span.start)
                        {
                            // A complete contract breaks function/value cycles. In
                            // particular an initializer can call a function whose
                            // body refers back to the value being initialized.
                            if let ItemKind::Function(decl) = &dependency.kind
                                && decl.return_type.is_some()
                                && decl.params.iter().all(|p| p.type_ann.is_some())
                            {
                                let signature = self.declare_function(decl, dependency.span);
                                headers.insert(dependency.span, signature);
                                functions.remove(name.as_str());
                            } else {
                                stack.push(Work::Visit(dependency));
                            }
                        }
                    });
                }
            }
        }
        self.env.clear_module_visibility();
        self.check_eager_module_initializers(program);
    }

    /// Catch eager reads through resolved module-function targets, not arbitrary
    /// whole-program TDZ violations. Unknown indirect calls, conditional branches,
    /// deferred closures/partials, async bodies and propagation paths are not
    /// followed. No branch reachability or callback execution is inferred.
    fn check_eager_module_initializers(&mut self, program: &Program) {
        let values: super::HashSet<_> = program
            .items
            .iter()
            .filter(|item| matches!(item.kind, ItemKind::Const(_)))
            .map(|item| item.span)
            .collect();
        if values.is_empty() {
            return;
        }
        let functions: super::HashMap<_, _> = program
            .items
            .iter()
            .filter_map(|item| {
                let ItemKind::Function(function) = &item.kind else {
                    return None;
                };
                Some((item.span, function))
            })
            .collect();
        if functions.is_empty() {
            return;
        }
        let hir = self.expr_types.resolution();
        let mut errors = Vec::new();
        // Source order makes the first caller the strictest one. Once a body
        // or a particular omitted default is safe, all later callers are safe;
        // otherwise report the earliest unsafe caller once.
        let mut visited = super::HashSet::new();
        let mut pending = Vec::new();
        let mut reported = super::HashSet::new();
        for item in &program.items {
            let initializer = match &item.kind {
                ItemKind::Const(decl) => &decl.value,
                ItemKind::Expr(expr) | ItemKind::Assign { value: expr, .. } => expr,
                _ => continue,
            };
            pending.push(initializer);
            reported.clear();
            while let Some(expr) = pending.pop() {
                let call = hir.calls.get(&expr.id);
                if let ExprKind::Call { callee, args, .. } = &expr.kind
                    && deferred_application(expr, call)
                {
                    // A partial defers the target body, not the operands that
                    // the call plan must capture while constructing its closure.
                    let target = crate::lowering::Invocation::target(hir, expr, callee);
                    if !crate::lowering::stable_operand(hir, callee) {
                        pending.push(callee);
                    }
                    for arg in args {
                        let (Arg::Positional(value) | Arg::Named { value, .. }) = arg;
                        if target.captures_partial_argument(hir, value) {
                            pending.push(value);
                        }
                    }
                    continue;
                }
                if let ExprKind::Identifier(name) = &expr.kind
                    && let Some(symbol) = hir.references.get(&expr.id)
                {
                    let declaration = hir.declaration(*symbol);
                    if declaration.module == crate::hir::Module::Local
                        && let Some(span) = declaration.span
                        && span.start >= item.span.start
                        && values.contains(&span)
                        && reported.insert(span)
                    {
                        errors.push((initializer.span, name.as_str()));
                    }
                }
                if let Some(call) = call {
                    let declaration = hir.declaration(call.target.0);
                    if declaration.module == crate::hir::Module::Local
                        && let Some(function) = declaration.span.and_then(|s| functions.get(&s))
                    {
                        if visited.insert(function.body.id) && has_eager_function_body(function) {
                            pending.push(&function.body);
                        }
                        for (param, slot) in function.params.iter().zip(&call.arguments) {
                            if *slot == crate::hir::Argument::Default
                                && let Some(default) = &param.default
                                && visited.insert(default.id)
                            {
                                pending.push(default);
                            }
                        }
                    }
                }
                queue_eager_children(expr, &mut pending);
            }
        }
        for (span, name) in errors {
            self.emit_error_with_help(
                format!("module initializer reads `{name}` before its declaration"),
                span,
                ErrorCode::UndefinedName,
                "this initializer reaches an uninitialized module binding",
                format!("declare `{name}` before this initializer, or defer the call until module initialization finishes"),
            );
        }
    }

    fn check_function(&mut self, decl: &FunctionDecl, span: Span) {
        let header = self.declare_function(decl, span);
        self.check_function_body(decl, span, header);
    }

    #[allow(clippy::too_many_lines)]
    #[allow(clippy::cognitive_complexity)]
    fn declare_function(&mut self, decl: &FunctionDecl, span: Span) -> FunctionHeader {
        // Hydrate the fn's generic type parameters into `Generic` vars. Each
        // unconstrained name (`T`, `U`, …) becomes a unique Generic variable
        // shared across every occurrence inside the signature. Trait-bounded
        // params (`R: Repo`) keep their `Named(name)` resolution so trait
        // method dispatch and codegen continue to fire on them — the bound
        // carries structural requirements that current inference doesn't
        // model, and the static dispatch path relies on the name.
        let prev_type_params = std::mem::take(&mut self.active_type_params);
        {
            let mut hydrator = super::hydrator::Hydrator::new();
            for tp in &decl.type_params {
                if tp
                    .bounds
                    .iter()
                    .any(|bound| self.traits.trait_defs.contains_key(bound.as_str()))
                {
                    continue;
                }
                let g = hydrator.generic_for(&tp.name, &mut self.next_var);
                self.expr_types
                    .resolution_mut()
                    .generic_names
                    .insert(g.var_id().expect("hydrated generic"), tp.name.clone());
                self.active_type_params.insert(tp.name.clone(), g);
            }
        }
        self.imported_fn_type_params.insert(
            decl.name.clone(),
            decl.type_params
                .iter()
                .filter_map(|param| self.active_type_params.get(&param.name).cloned())
                .collect(),
        );

        // Trait bounds keep their dispatch path; structural constraints share
        // the same metadata registration as imported generic signatures.
        for tp in &decl.type_params {
            self.env.define(&tp.name, Type::Named(tp.name.clone()));
            for bound in &tp.bounds {
                if self.traits.trait_defs.contains_key(bound.as_str()) {
                    self.unused.used_names.insert(bound.clone());
                }
            }
            if !tp.bounds.is_empty() {
                self.env
                    .define_type_param_bounds(&tp.name, tp.bounds.clone());
            }
        }
        self.register_generic_metadata(&decl.name, &decl.type_params, &decl.params, span);

        for param in &decl.params {
            if let Some(type_ann) = &param.type_ann
                && matches!(type_ann.kind, TypeExprKind::Record(_))
            {
                let pascal = super::uppercase_initial(&param.name);
                self.emit_error_with_help(
                    "inline record type in function signature",
                    type_ann.span,
                    ErrorCode::InlineRecordTypeInSignature,
                    "anonymous record not allowed",
                    format!(
                        "declare a named type first, then reference it:\n    type T{pascal} = {{ ... }}\n    fn {fname}({pname}: T{pascal}) => ...",
                        fname = decl.name,
                        pname = param.name
                    ),
                );
            }
        }

        let return_type = decl
            .return_type
            .as_ref()
            .map(|t| self.resolve_type(t))
            .unwrap_or_else(|| self.fresh_type_var());

        // `async fn f() -> T` is sugar for `fn f() -> Promise<T>`.
        // Error if the user wrote `async fn f() -> Promise<T>` — the Promise is
        // already implied by `async`.
        let return_type = if decl.async_fn {
            if matches!(return_type, Type::Promise(_)) {
                self.emit_error_with_help(
                    format!(
                        "`async fn {}` already implies `Promise<T>` in the return type",
                        decl.name
                    ),
                    span,
                    ErrorCode::TypeMismatch,
                    "redundant `Promise<>` wrapper",
                    "remove the explicit `Promise<>` — `async` wraps the return type automatically",
                );
                return_type
            } else {
                Type::Promise(Arc::new(return_type))
            }
        } else {
            return_type
        };

        // Define function in outer scope before checking body
        let contracts = self.contract_types(&decl.satisfies, span);
        let contextual = match contracts.as_slice() {
            [Type::Function { params, .. }] => Some(params),
            _ => None,
        };
        let param_types: Vec<_> = decl
            .params
            .iter()
            .enumerate()
            .map(|(index, p)| {
                p.type_ann
                    .as_ref()
                    .map(|t| self.resolve_type(t))
                    .or_else(|| contextual.and_then(|types| types.get(index)).cloned())
                    .unwrap_or_else(|| self.fresh_type_var())
            })
            .collect();

        // Track required (non-default) parameter count
        let required_params = decl.params.iter().filter(|p| p.default.is_none()).count();
        let (param_types, return_type, required_params) = if let Some((
            inferred,
            result,
            required,
        )) =
            self.register_explicit_overloads(decl, span)
        {
            for (index, parameter) in decl.params.iter().enumerate() {
                if parameter.type_ann.is_some()
                    && inferred
                        .get(index)
                        .is_some_and(|ty| !self.types_compatible(&param_types[index], ty))
                {
                    self.emit_error(
                        "implementation parameter annotation excludes an overload",
                        parameter.span,
                        ErrorCode::TypeMismatch,
                        "accept every written contract in this parameter slot",
                    );
                }
            }
            (
                inferred,
                if decl.return_type.is_some() {
                    return_type
                } else {
                    result
                },
                required,
            )
        } else {
            (param_types, return_type, required_params)
        };
        let fn_type = Type::Function {
            params: param_types.clone(),
            return_type: Arc::new(return_type.clone()),
            required_params,
        };
        self.check_no_redefinition(&decl.name, span);
        self.env.define_with_span(&decl.name, fn_type, span);
        self.references.register_definition(&decl.name, span);
        self.unused
            .defined_sources
            .insert(decl.name.clone(), "function".to_string());
        if required_params < decl.params.len() {
            self.fn_required_params
                .insert(decl.name.clone(), required_params);
        }

        // Track parameter names for named argument validation
        self.fn_param_names.insert(
            decl.name.clone(),
            decl.params.iter().map(|p| p.name.clone()).collect(),
        );

        if decl.exported {
            self.unused.used_names.insert(decl.name.clone());
        }
        self.unused.defined_names.push((decl.name.clone(), span));
        FunctionHeader {
            parameters: param_types,
            result: return_type,
            required: required_params,
            contracts,
            generics: std::mem::replace(&mut self.active_type_params, prev_type_params),
        }
    }

    #[allow(clippy::too_many_lines, clippy::cognitive_complexity)]
    fn check_function_body(&mut self, decl: &FunctionDecl, span: Span, header: FunctionHeader) {
        if !decl.overload_signatures.is_empty() {
            let contracts = self
                .expr_types
                .resolution()
                .overloads
                .get(&decl.body.id)
                .map(|set| set.contracts.clone())
                .unwrap_or_default();
            let mut merged_types: super::HashMap<crate::parser::ast::ExprId, Vec<Type>> =
                super::HashMap::new();
            // Each reachable branch shares one emitted body. Keep its slot
            // order independent of which contract happens to be checked last.
            let mut layouts = super::HashMap::new();
            for (contract, signature) in contracts.into_iter().zip(&decl.overload_signatures) {
                let mut implementation = decl.clone();
                implementation.overload = false;
                implementation.overload_signatures.clear();
                implementation.return_type = signature.return_type.clone();
                let mut parameters = contract.params;
                parameters.resize(decl.params.len(), Type::Undefined);
                let names: Vec<_> = decl.params.iter().map(|p| p.name.clone()).collect();
                super::overload::restrict_body(&mut implementation.body, &names, &parameters);
                for (index, parameter) in parameters.iter_mut().enumerate() {
                    if header.parameters.get(index).is_some_and(Type::is_option)
                        && !parameter.is_option()
                    {
                        *parameter = Type::option_of(if *parameter == Type::Undefined {
                            Type::Never
                        } else {
                            parameter.clone()
                        });
                    }
                }
                self.check_function_body(
                    &implementation,
                    span,
                    FunctionHeader {
                        contracts: Vec::new(),
                        parameters,
                        result: contract.result,
                        required: contract.required,
                        generics: header.generics.clone(),
                    },
                );
                crate::walk::walk_expr(&implementation.body, &mut |expr| {
                    if let Some(call) = self.expr_types.resolution().calls.get(&expr.id)
                        && expr.id != crate::parser::ast::ExprId::SYNTHETIC
                        && layouts
                            .entry(expr.id)
                            .or_insert_with(|| call.arguments.clone())
                            != &call.arguments
                    {
                        self.emit_error(
                            "ambiguous named overload argument positions",
                            expr.span,
                            ErrorCode::TypeMismatch,
                            "narrow the arguments to one contract before using named arguments",
                        );
                    }
                    if let Some(ty) = self.expr_types.get(&expr.id) {
                        merged_types
                            .entry(expr.id)
                            .or_default()
                            .push(ty.deep_resolved());
                    }
                });
            }
            for (id, types) in merged_types {
                self.expr_types
                    .insert(id, Arc::new(super::overload::overload_union(types)));
            }
            let signature = Type::Function {
                params: header.parameters.clone(),
                return_type: Arc::new(header.result.clone()),
                required_params: header.required,
            };
            self.record_inferred_signature(decl, &signature);
            self.name_types
                .insert(decl.name.clone(), signature.to_string());
            self.env.define(&decl.name, signature.clone());
            let public_signature = self
                .method_overload_type(Some(decl.body.id))
                .unwrap_or_else(|| signature.clone());
            for (name, contract) in decl.satisfies.iter().zip(&header.contracts) {
                if !self.is_foreign_contract(name) {
                    self.verify_contracts(std::slice::from_ref(contract), &public_signature, span);
                }
            }
            return;
        }
        let FunctionHeader {
            contracts,
            parameters: param_types,
            result: return_type,
            required: required_params,
            generics,
        } = header;
        let prev_type_params = std::mem::replace(&mut self.active_type_params, generics);
        let outer_inferred_inputs = std::mem::take(&mut self.inferred_input_requirements);
        let outer_function_cutoff = std::mem::replace(&mut self.env.function_cutoff, usize::MAX);

        // Set up scope for function body
        let prev_return_type = self.ctx.current_return_type.take();
        let outer_callback = self.ctx.callback.take();
        let outer_collect = std::mem::take(&mut self.ctx.inside_collect);
        let outer_catches = std::mem::take(&mut self.ctx.native_catch_depth);
        let outer_loops = std::mem::take(&mut self.ctx.loops);
        let outer_errors = self.ctx.collect_err_type.take();
        let outer_propagation = self.ctx.propagation.take();
        let prev_expected = self.ctx.expected_type.take();
        let prev_function = self.ctx.current_function.replace(decl.name.clone());
        // For Promise<T> return types, unwrap so ? sees the inner type
        let effective_return = match &return_type {
            Type::Promise(inner) => inner.as_ref().clone(),
            _ => return_type.clone(),
        };
        self.ctx.current_return_type = Some(effective_return.clone());
        self.ctx.expected_type = Some(effective_return);

        self.env.push_scope();

        // Define parameters (check for shadowing, but skip `self`)
        for (param, ty) in decl.params.iter().zip(param_types.iter()) {
            if param.name != "self" {
                self.check_no_redefinition(&param.name, span);
            }
            self.env
                .define_with_span(&param.name, ty.clone(), param.span);
            self.references.register_binding(&param.name, param.span);
            // Persist param type for LSP hover / dot-completion. Function
            // scopes are popped after body-checking, so the later name_types
            // scope-merge never reaches them. Matches the equivalent insert
            // for lambda params in `check_arrow`.
            self.name_types.insert(param.name.clone(), ty.to_string());
        }

        // Type-check default parameter values
        for (param, ty) in decl.params.iter().zip(param_types.iter()) {
            if let Some(default_expr) = &param.default {
                let default_ty = self.check_parameter_default(default_expr, ty);
                if param.type_ann.is_none() {
                    let _ = super::unify::unify(ty, &default_ty);
                }
                self.check_default_type(&param.name, ty, &default_ty, default_expr.span);
            }
            if let Some(destructure) = &param.destructure {
                let resolved = ty.resolved();
                if param.type_ann.is_none() && resolved.is_undetermined() {
                    self.emit_error_with_help(
                        "cannot infer a destructured parameter type",
                        param.span,
                        ErrorCode::TypeMismatch,
                        "destructuring requires a known record or tuple shape",
                        "add an explicit parameter type annotation",
                    );
                }
                self.define_destructured_bindings(destructure, &resolved, param.span);
            }
        }

        // Check body
        self.ctx.propagation = decl.return_type.is_none().then(super::Propagation::default);
        let body_type =
            if self.ctx.current_return_type.as_ref().is_some_and(|ty| {
                ty.is_string_literal_union() || matches!(ty, Type::StringLiteral(_))
            }) {
                self.check_literal_result(&decl.body)
            } else {
                self.check_expr(&decl.body)
            };
        let uses_await = super::body_has_promise_await(&decl.body);
        let body_type = self.finish_propagation(&decl.body, body_type, decl.async_fn || uses_await);
        // An explicit async payload contract constrains a still-unknown value
        // before adoption turns it into a deferred `Awaited` application.
        if decl.async_fn
            && decl.return_type.is_some()
            && body_type.is_unbound()
            && let Type::Promise(payload) = &return_type
            && super::unify::unify(&body_type, payload).is_err()
        {
            self.emit_error_with_help(
                "async return payload cannot satisfy its annotation",
                last_expr_span(&decl.body),
                ErrorCode::TypeMismatch,
                format!("expected `{payload}`"),
                "add an explicit parameter type annotation",
            );
        }

        // Unify the body type with the declared/fresh return type. This
        // propagates inference into the return var and triggers the occurs
        // check on recursive types like `fn bad(x) { [x, bad(x)] }` where
        // unifying `return_var` with `Array<return_var>` would build an
        // infinite type.
        let effective_body_type = if decl.async_fn || uses_await {
            if self
                .check_async_option_payload(&body_type.awaited_type(), last_expr_span(&decl.body))
            {
                self.check_async_option_payload(
                    &return_type.awaited_type(),
                    last_expr_span(&decl.body),
                );
            }
            body_type.async_return_type()
        } else {
            body_type.clone()
        };
        if !contracts.is_empty() {
            let actual = Type::Function {
                params: param_types.clone(),
                required_params,
                return_type: Arc::new(effective_body_type.clone()),
            };
            for (name, contract) in decl.satisfies.iter().zip(&contracts) {
                // TSRS compares foreign contracts against their original identity,
                // not a structural projection with inherited Object members.
                if self.is_foreign_contract(name) {
                    continue;
                }
                self.verify_contracts(std::slice::from_ref(contract), &actual, span);
            }
        }
        if let Err(super::unify::UnifyError::InfiniteType) =
            super::unify::unify(&return_type, &effective_body_type)
        {
            self.emit_error(
                format!(
                    "function `{}` has an infinite type — a type variable would have to contain itself",
                    decl.name
                ),
                last_expr_span(&decl.body),
                ErrorCode::TypeMismatch,
                "recursive type has no finite form",
            );
        }
        let body_is_error = matches!(body_type, Type::Error);
        let implicit_async = !decl.async_fn
            && !uses_await
            && !body_is_error
            && matches!(return_type.resolved(), Type::Promise(_))
            && !matches!(body_type.resolved(), Type::Promise(_));
        if !decl.contracts.is_empty() {
            let result = if decl.return_type.is_some() {
                &return_type
            } else {
                &effective_body_type
            };
            self.check_contracts(decl, result, decl.async_fn || uses_await || implicit_async);
        }
        self.validate_inferred_inputs();
        self.inferred_input_requirements = outer_inferred_inputs;

        // When no return type annotation, infer from body and update the function type.
        // Body type may itself be an unbound type variable (e.g. `fn id(x) { x }`);
        // we still want to register and generalise in that case so the fn becomes
        // polymorphic at call sites.
        if implicit_async {
            self.check_async_option_payload(
                &return_type.awaited_type(),
                last_expr_span(&decl.body),
            );
            self.expr_types
                .resolution_mut()
                .implicit_async
                .insert(decl.body.id);
        }
        if decl.return_type.is_none() && !body_is_error {
            let inferred_return = if decl.async_fn || uses_await {
                body_type.async_return_type()
            } else {
                body_type.clone()
            };
            // Generalise: any `Unbound` vars still in the signature become
            // `Generic` so each call site gets its own fresh instantiation
            // (let-polymorphism). This is what makes `fn id(x) { x }` behave
            // as `(a) -> a` at multiple call sites with different argument
            // types.
            let fn_type = super::hydrator::generalise(&Type::Function {
                params: param_types.clone(),
                return_type: Arc::new(inferred_return),
                required_params,
            });
            self.record_inferred_signature(decl, &fn_type);
            // Update in the name_types map for hover display
            self.name_types
                .insert(decl.name.clone(), fn_type.to_string());
            // Mark for updating in outer scope after pop
            self.env.define_in_parent_scope(&decl.name, fn_type);
        }
        if decl.return_type.is_some() && !body_is_error {
            let signature = super::hydrator::generalise(&Type::Function {
                params: param_types.clone(),
                return_type: Arc::new(if decl.async_fn {
                    return_type.async_return_type()
                } else {
                    return_type.clone()
                }),
                required_params,
            });
            self.record_inferred_signature(decl, &signature);
            self.env.define_in_parent_scope(&decl.name, signature);
        }

        // Check return type compatibility
        // `return_type` is already resolved above; derive `resolved` from it to
        // avoid calling resolve_type twice (which would duplicate diagnostics).
        // For `async fn`, return_type is Promise<T>, so unwrap to get the raw T.
        if decl.return_type.is_some() {
            let resolved = if decl.async_fn {
                match &return_type {
                    Type::Promise(inner) => inner.as_ref().clone(),
                    _ => return_type.clone(),
                }
            } else {
                return_type.clone()
            };

            // Error if function uses await but return type is not Promise<T>.
            // `async fn` implicitly wraps the return type in `Promise<T>`, so skip
            // this check — the body uses the inner type directly.
            if uses_await && !decl.async_fn && !matches!(resolved, Type::Promise(_)) {
                self.emit_error_with_help(
                    format!(
                        "function `{}` uses `await` but return type is `{}`, not `Promise<{}>`",
                        decl.name, resolved, body_type
                    ),
                    span,
                    ErrorCode::MissingPromiseReturn,
                    format!("expected `Promise<{body_type}>`"),
                    "change the return type to `Promise<T>`, or remove the `await`",
                );
            }

            let body_type = if decl.async_fn || uses_await {
                body_type.awaited_type().deep_resolved()
            } else {
                body_type.deep_resolved()
            };
            // Promise annotations support implicit async payload bodies as well as
            // forwarding an existing promise without erasing its payload contract.
            let effective_declared = if decl.async_fn || uses_await {
                resolved.awaited_type().deep_resolved()
            } else {
                match &resolved {
                    Type::Promise(inner) if !matches!(body_type.resolved(), Type::Promise(_)) => {
                        inner.as_ref().clone()
                    }
                    _ => resolved.clone(),
                }
            };
            if !self.generic_return_compatible(&effective_declared, &body_type)
                && (!matches!(body_type, Type::Var(_) | Type::Error) || body_type.is_generic_var())
            {
                let (msg, label) = if let Some((annotation, lbl)) =
                    self.extra_mismatch_detail(&effective_declared, &body_type)
                {
                    (
                        format!(
                            "function `{}`: expected return type `{}`, {}",
                            decl.name, resolved, annotation
                        ),
                        lbl,
                    )
                } else {
                    (
                        format!(
                            "function `{}`: expected return type `{}`, found `{}`",
                            decl.name, resolved, body_type
                        ),
                        format!("expected `{resolved}`"),
                    )
                };
                self.emit_error_with_help(
                    msg,
                    last_expr_span(&decl.body),
                    ErrorCode::TypeMismatch,
                    label,
                    crate::suggestions::type_mismatch_help(&effective_declared, &body_type),
                );
            }

            // Rule: non-unit functions must have an explicit return value
            if !matches!(resolved, Type::Unit)
                && matches!(body_type, Type::Unit)
                && !self.body_has_return(&decl.body)
            {
                self.emit_error_with_help(
                    format!(
                        "function `{}` must return a value of type `{}`",
                        decl.name, resolved
                    ),
                    span,
                    ErrorCode::MissingReturnValue,
                    "missing return value",
                    "add a return expression or change return type to `()`",
                );
            }
        }

        self.env.pop_scope();
        self.ctx.current_return_type = prev_return_type;
        self.ctx.callback = outer_callback;
        self.ctx.inside_collect = outer_collect;
        self.ctx.native_catch_depth = outer_catches;
        self.ctx.loops = outer_loops;
        self.ctx.collect_err_type = outer_errors;
        self.ctx.propagation = outer_propagation;
        self.ctx.expected_type = prev_expected;
        self.ctx.current_function = prev_function;
        self.active_type_params = prev_type_params;
        self.env.function_cutoff = outer_function_cutoff;
    }

    #[allow(clippy::too_many_lines)]
    pub(crate) fn check_for_block(&mut self, block: &ForBlock, _span: Span) {
        if self.check_struct_impl(block) {
            return;
        }
        let for_type = self.resolve_type(&block.type_name);
        let type_name = block.type_name.base_name();

        // If this is a trait impl block, validate the trait contract +
        // enforce the orphan rule (at least one of Trait or Type must be
        // declared in this module) + reject structural-type impls + reject
        // duplicate impls.
        if let Some(ref trait_name) = block.trait_name {
            self.unused.used_names.insert(trait_name.clone());
            if let Some(owner) = &type_name {
                for func in &block.functions {
                    if self
                        .struct_methods
                        .get(&func.name)
                        .is_some_and(|methods| methods.contains_key(owner))
                    {
                        self.emit_error(
                            format!(
                                "trait method conflicts with inherent method `{owner}.{}`",
                                func.name
                            ),
                            block.span,
                            ErrorCode::DuplicateDefinition,
                            "rename the inherent method",
                        );
                    }
                }
            }

            // Structural types (tuples, inline records, function types,
            // intersections) have no nominal anchor for coherence. Reject
            // outright rather than silently skipping the orphan check.
            if type_name.is_none() {
                self.emit_error_with_help(
                    format!(
                        "cannot `impl {trait_name} for <structural type>`: only nominal \
                         types can anchor a trait impl"
                    ),
                    block.trait_name_span.unwrap_or(block.span),
                    ErrorCode::StructuralImpl,
                    "impl target is structural, not nominal",
                    format!(
                        "wrap the shape in a `type` declaration and implement `{trait_name}` for that",
                    ),
                );
                return;
            }

            let trait_is_local = self.local_trait_names.contains(trait_name);
            let type_is_local = type_name
                .as_deref()
                .is_some_and(|n| self.local_type_names.contains(n));
            if !trait_is_local && !type_is_local {
                let t = type_name.as_deref().unwrap();
                self.emit_error_with_help(
                    format!(
                        "cannot `impl {trait_name} for {t}`: both are declared outside this module",
                    ),
                    block.trait_name_span.unwrap_or(block.span),
                    ErrorCode::OrphanImpl,
                    "neither trait nor type is local",
                    format!(
                        "declare `{trait_name}` or a newtype wrapping `{t}` in this \
                         module, or implement the trait where the type is defined"
                    ),
                );
            }

            if let Some(type_str) = type_name.as_deref() {
                let key = (type_str.to_string(), trait_name.clone());
                if let Some((existing_source, _)) = self.impl_sources.get(&key) {
                    self.emit_error_with_help(
                        format!(
                            "`impl {trait_name} for {type_str}` is already defined by {existing_source}",
                        ),
                        block.trait_name_span.unwrap_or(block.span),
                        ErrorCode::DuplicateImpl,
                        "duplicate trait implementation",
                        "remove one of the two impls, or narrow the import to avoid bringing both into scope",
                    );
                } else {
                    self.impl_sources
                        .insert(key, ("this module".to_string(), None));
                }
            }

            let type_display = for_type.to_string();
            self.check_trait_impl(&type_display, trait_name, &block.functions, block.span);
        }

        for func in &block.functions {
            // For-block methods carry the same public-contract rules as
            // trait methods: `self` receiver + typed non-`self` params.
            if func.overload_signatures.is_empty() {
                self.validate_non_self_params_have_types(&func.params, "impl method", &func.name);
            }
            let outer_generics = self.active_type_params.clone();
            let generics = func
                .type_params
                .iter()
                .map(|parameter| self.method_param(&parameter.name))
                .collect::<Vec<_>>();
            self.imported_fn_type_params
                .insert(func.name.clone(), generics);
            self.register_generic_metadata(&func.name, &func.type_params, &func.params, block.span);

            // Check each function, injecting `self` type for self params
            let return_type = func
                .return_type
                .as_ref()
                .map(|t| self.resolve_type(t))
                .unwrap_or_else(|| self.fresh_type_var());

            let param_types: Vec<_> = func
                .params
                .iter()
                .map(|p| {
                    if p.name == "self" {
                        for_type.clone()
                    } else {
                        p.type_ann
                            .as_ref()
                            .map(|t| self.resolve_type(t))
                            .unwrap_or_else(|| self.fresh_type_var())
                    }
                })
                .collect();

            let required_params = param_types.len();
            let (mut param_types, return_type, required_params) = self
                .register_explicit_overloads(func, block.span)
                .unwrap_or((param_types, return_type, required_params));
            if !func.overload_signatures.is_empty()
                && let Some(slot) = func
                    .params
                    .iter()
                    .position(|parameter| parameter.name == "self")
            {
                param_types[slot] = for_type.clone();
                if let Some(set) = self
                    .expr_types
                    .resolution_mut()
                    .overloads
                    .get_mut(&func.body.id)
                {
                    for contract in &mut set.contracts {
                        contract.params[slot] = for_type.clone();
                    }
                    self.extension_overload_sets
                        .entry(func.name.clone())
                        .or_default()
                        .insert(
                            super::dispatch::receiver_name(&for_type).into_owned(),
                            (func.body.id, block.span),
                        );
                }
            }
            let fn_type = Type::Function {
                params: param_types.clone(),
                return_type: Arc::new(return_type.clone()),
                required_params,
            };
            // Allow for-block functions with the same name on different types
            // (e.g. Entry.fromRow and Accent.fromRow are not in conflict)
            let current_type_key = type_name.clone().unwrap_or_default();
            let is_different_for_block = self
                .for_block_overloads
                .get(&func.name)
                .and_then(|o| o.last())
                .is_some_and(|(existing_type, _)| *existing_type != current_type_key);
            if !is_different_for_block {
                self.check_no_redefinition(&func.name, block.span);
            }
            self.env
                .define_with_span(&func.name, fn_type.clone(), block.span);
            self.unused
                .defined_sources
                .insert(func.name.clone(), "impl function".to_string());
            self.for_block_overloads
                .entry(func.name.clone())
                .or_default()
                .push((current_type_key, fn_type));

            // Track required (non-default) parameter count
            let required_params = func.params.iter().filter(|p| p.default.is_none()).count();
            if required_params < func.params.len() {
                self.fn_required_params
                    .insert(func.name.clone(), required_params);
            }

            // Track parameter names for named argument validation
            self.fn_param_names.insert(
                func.name.clone(),
                func.params.iter().map(|p| p.name.clone()).collect(),
            );

            if func.exported {
                self.unused.used_names.insert(func.name.clone());
            }
            self.unused
                .defined_names
                .push((func.name.clone(), block.span));

            self.check_method_body(func, &param_types, &return_type);
            self.active_type_params = outer_generics;
        }
    }

    fn check_parameter_default(&mut self, expr: &Expr, ty: &Type) -> Type {
        // A parameter initializer cannot suspend or return from the function.
        // Nested callbacks own their own async and propagation boundaries.
        if super::body_has_promise_await(expr) {
            self.emit_error_with_help(
                "cannot await in a parameter default",
                expr.span,
                ErrorCode::MissingPromiseReturn,
                "parameter initializers must be synchronous",
                "move the await into the function body",
            );
        }
        let outer = self.ctx.current_return_type.take();
        let result = self.check_expr_with_expected(expr, Some(ty.clone()));
        self.ctx.current_return_type = outer;
        result
    }

    fn check_default_type(&mut self, name: &str, ty: &Type, default_ty: &Type, span: Span) {
        if !self.types_compatible(ty, default_ty) {
            self.emit_error(
                format!("default value for `{name}`: expected `{ty}`, found `{default_ty}`"),
                span,
                ErrorCode::TypeMismatch,
                format!("expected `{ty}`"),
            );
        }
    }

    fn method_body_return(return_type: &Type, is_async: bool) -> Type {
        let effective_return = match return_type {
            Type::Promise(inner) => inner.as_ref().clone(),
            _ => return_type.clone(),
        };
        // The callable adopts promises, but inference must bind the raw return
        // variable before Awaited is reduced at each specialized call site.
        match &effective_return {
            Type::Applied { name, args }
                if is_async && name == crate::type_layout::TYPE_AWAITED =>
            {
                args[0].clone()
            }
            _ => effective_return,
        }
    }

    pub(super) fn check_method_body(
        &mut self,
        func: &FunctionDecl,
        param_types: &[Type],
        return_type: &Type,
    ) {
        if !func.overload_signatures.is_empty() {
            let contracts = self
                .expr_types
                .resolution()
                .overloads
                .get(&func.body.id)
                .map(|set| set.contracts.clone())
                .unwrap_or_default();
            let mut merged: super::HashMap<crate::parser::ast::ExprId, Vec<Type>> =
                super::HashMap::new();
            for (contract, signature) in contracts.into_iter().zip(&func.overload_signatures) {
                let mut implementation = func.clone();
                implementation.overload = false;
                implementation.overload_signatures.clear();
                implementation.return_type = signature.return_type.clone();
                let mut parameters = contract.params;
                parameters.resize(func.params.len(), Type::Undefined);
                let names: Vec<_> = func.params.iter().map(|p| p.name.clone()).collect();
                super::overload::restrict_body(&mut implementation.body, &names, &parameters);
                for (index, parameter) in parameters.iter_mut().enumerate() {
                    if param_types.get(index).is_some_and(Type::is_option) && !parameter.is_option()
                    {
                        *parameter = Type::option_of(if *parameter == Type::Undefined {
                            Type::Never
                        } else {
                            parameter.clone()
                        });
                    }
                }
                self.check_method_body(&implementation, &parameters, &contract.result);
                crate::walk::walk_expr(&implementation.body, &mut |expr| {
                    if let Some(ty) = self.expr_types.get(&expr.id) {
                        merged.entry(expr.id).or_default().push(ty.deep_resolved());
                    }
                });
            }
            for (id, types) in merged {
                self.expr_types
                    .insert(id, Arc::new(super::overload::overload_union(types)));
            }
            self.record_inferred_method_return(func, return_type);
            return;
        }
        // Check the function body
        let outer_function_cutoff = std::mem::replace(&mut self.env.function_cutoff, usize::MAX);
        let prev_return_type = self.ctx.current_return_type.take();
        let outer_callback = self.ctx.callback.take();
        let outer_propagation = self.ctx.propagation.take();
        let outer_collect = std::mem::take(&mut self.ctx.inside_collect);
        let outer_catches = std::mem::take(&mut self.ctx.native_catch_depth);
        let outer_loops = std::mem::take(&mut self.ctx.loops);
        let prev_expected = self.ctx.expected_type.take();
        let is_async = func.async_fn || super::body_has_promise_await(&func.body);
        // For Promise<T> return types, unwrap so ? sees the inner type
        let effective_return = Self::method_body_return(return_type, is_async);
        self.ctx.current_return_type = Some(effective_return.clone());
        self.ctx.expected_type = Some(effective_return.clone());

        self.env.push_scope();

        for (param, ty) in func.params.iter().zip(param_types.iter()) {
            self.env
                .define_with_span(&param.name, ty.clone(), param.span);
            self.references.register_binding(&param.name, param.span);
            self.name_types.insert(param.name.clone(), ty.to_string());
        }

        // Type-check default parameter values
        for (param, ty) in func.params.iter().zip(param_types.iter()) {
            if let Some(default_expr) = &param.default {
                let default_ty = self.check_parameter_default(default_expr, ty);
                self.check_default_type(&param.name, ty, &default_ty, default_expr.span);
            }
        }

        self.ctx.propagation = func.return_type.is_none().then(super::Propagation::default);
        let body_type = self.check_expr(&func.body);
        let body_type = self.finish_propagation(&func.body, body_type, is_async);
        if func.return_type.is_none() {
            let _ = super::unify::unify(&effective_return, &body_type);
        }
        let body_type = if is_async {
            if self
                .check_async_option_payload(&body_type.awaited_type(), last_expr_span(&func.body))
            {
                self.check_async_option_payload(
                    &effective_return.awaited_type(),
                    last_expr_span(&func.body),
                );
            }
            body_type.awaited_type()
        } else {
            body_type
        };

        self.check_contracts(func, return_type, is_async);
        if let Some(ref declared_return) = func.return_type {
            let resolved = self.resolve_type(declared_return);
            // For Promise<T> return types, unwrap Promise since the body
            // type is the inner value (async wrapping is automatic)
            let effective_declared = if is_async {
                resolved.awaited_type()
            } else {
                match &resolved {
                    Type::Promise(inner) => inner.as_ref().clone(),
                    _ => resolved.clone(),
                }
            };
            if !self.generic_return_compatible(&effective_declared, &body_type)
                && (!matches!(body_type, Type::Var(_)) || body_type.is_generic_var())
            {
                let (msg, label) = if let Some((annotation, lbl)) =
                    self.extra_mismatch_detail(&effective_declared, &body_type)
                {
                    (
                        format!(
                            "function `{}`: expected return type `{}`, {}",
                            func.name, resolved, annotation
                        ),
                        lbl,
                    )
                } else {
                    (
                        format!(
                            "function `{}`: expected return type `{}`, found `{}`",
                            func.name, resolved, body_type
                        ),
                        format!("expected `{resolved}`"),
                    )
                };
                self.emit_error_with_help(
                    msg,
                    last_expr_span(&func.body),
                    ErrorCode::TypeMismatch,
                    label,
                    "return a value matching the declared return type, or change the return annotation",
                );
            }
        }

        self.env.pop_scope();
        self.ctx.current_return_type = prev_return_type;
        self.ctx.callback = outer_callback;
        self.ctx.propagation = outer_propagation;
        self.ctx.inside_collect = outer_collect;
        self.ctx.native_catch_depth = outer_catches;
        self.ctx.loops = outer_loops;
        self.ctx.expected_type = prev_expected;
        self.env.function_cutoff = outer_function_cutoff;
    }

    pub(crate) fn check_test_block(&mut self, block: &TestBlock) {
        // Type-check test block body in its own scope
        self.env.push_scope();

        self.bind_property_inputs(block);
        for stmt in &block.body {
            match stmt {
                TestStatement::Assert(expr, span) => {
                    let ty = self.check_expr(expr);
                    // Ensure assert expression evaluates to boolean
                    if !matches!(ty, Type::Bool | Type::Unknown | Type::Error | Type::Var(_)) {
                        self.emit_error(
                            format!("assert expression must be boolean, found `{ty}`"),
                            *span,
                            ErrorCode::AssertNotBoolean,
                            "expected boolean expression",
                        );
                    }
                }
                TestStatement::Let(decl, span) => {
                    self.check_const(decl, *span);
                }
                TestStatement::Expr(expr) => {
                    self.check_discarded_expr(expr);
                }
            }
        }

        self.env.pop_scope();
    }

    /// Checks if a function body contains a value-producing expression
    /// (implicit return). With implicit returns, the last expression in
    /// a block is the return value.
    pub(crate) fn body_has_return(&self, body: &Expr) -> bool {
        match &body.kind {
            ExprKind::Block(items) => {
                // Check if the last item is an expression (implicit return)
                items.last().is_some_and(|item| {
                    if let ItemKind::Expr(e) = &item.kind {
                        self.body_has_return(e)
                    } else {
                        false
                    }
                })
            }
            ExprKind::If {
                branches,
                otherwise,
            } => {
                branches
                    .iter()
                    .all(|branch| self.body_has_return(&branch.body))
                    && self.body_has_return(otherwise)
            }
            ExprKind::Match { arms, .. } => {
                !arms.is_empty() && arms.iter().all(|arm| self.body_has_return(&arm.body))
            }
            // Any other expression (including `todo`/`unreachable`) is value-producing
            _ => true,
        }
    }

    // ── JSX Checking ─────────────────────────────────────────────

    pub(crate) fn check_jsx(&mut self, element: &JsxElement) {
        match &element.kind {
            JsxElementKind::Element {
                name,
                props,
                children,
                ..
            } => {
                // Resolve the component's props type for prop validation
                let props_map: Option<std::collections::HashMap<String, Type>> =
                    if name.starts_with(|c: char| c.is_uppercase()) {
                        if let Some((root, _)) = name.split_once('.') {
                            // Member expression: mark root as used, skip prop resolution
                            self.unused.used_names.insert(root.to_string());
                            None
                        } else {
                            self.unused.used_names.insert(name.clone());
                            if let Some(comp_ty) = self.env.lookup(name).cloned() {
                                self.resolve_jsx_props_fields(&comp_ty)
                            } else {
                                self.emit_error(
                                    format!("component `{name}` is not defined"),
                                    element.span,
                                    ErrorCode::UndefinedName,
                                    "not found in scope",
                                );
                                None
                            }
                        }
                    } else {
                        None
                    };
                for prop in props {
                    match prop {
                        JsxProp::Named {
                            name: prop_name,
                            value,
                            span: prop_span,
                        } => {
                            if let Some(value) = value {
                                let value_ty = if prop_name.starts_with("on") && prop_name.len() > 2
                                {
                                    let prev = self.ctx.event_handler_context;
                                    self.ctx.event_handler_context = true;
                                    let ty = self.check_expr(value);
                                    self.ctx.event_handler_context = prev;
                                    ty
                                } else if matches!(value.kind, ExprKind::Arrow { .. }) {
                                    // Set callback param hint from tsrs probe if available
                                    let prev = std::mem::take(&mut self.ctx.lambda_param_hints);
                                    if let Some(hint_ty) = self
                                        .jsx_callback_hints
                                        .get(name)
                                        .and_then(|m| m.get(prop_name))
                                        .cloned()
                                    {
                                        self.ctx.lambda_param_hints = vec![hint_ty];
                                    }
                                    let ty = self.check_expr(value);
                                    self.ctx.lambda_param_hints = prev;
                                    ty
                                } else {
                                    self.check_expr(value)
                                };

                                // Validate prop value type against expected prop type.
                                // Skip when either side is unresolvable (Foreign, Named,
                                // Unknown, Var) since we can't validate npm type
                                // compatibility (e.g. JSX.Element vs ReactNode).
                                if let Some(ref map) = props_map
                                    && let Some(expected_ty) = map.get(prop_name.as_str())
                                    && self.is_jsx_prop_type_checkable(expected_ty)
                                    && self.is_jsx_prop_type_checkable(&value_ty)
                                    && !self.types_compatible(expected_ty, &value_ty)
                                {
                                    self.emit_error(
                                        format!(
                                            "prop `{prop_name}`: expected `{expected_ty}`, found `{value_ty}`"
                                        ),
                                        *prop_span,
                                        ErrorCode::TypeMismatch,
                                        format!("expected `{expected_ty}`"),
                                    );
                                }
                            }
                        }
                        JsxProp::Spread { expr, .. } => {
                            self.check_expr(expr);
                        }
                    }
                }
                self.check_jsx_children(children, Some(name));
            }
            JsxElementKind::Fragment { children } => {
                self.check_jsx_children(children, None);
            }
        }
    }

    /// Check if a type is concrete enough for JSX prop validation.
    /// Skip Foreign, Named (npm types), Unknown, Var, and Option-wrapped versions.
    fn is_jsx_prop_type_checkable(&self, ty: &Type) -> bool {
        match ty {
            Type::Unknown | Type::Error | Type::Foreign { .. } | Type::Named(_) | Type::Var(_) => {
                false
            }
            _ if ty.is_option() => {
                // Option<T> — check if T is checkable
                ty.option_inner()
                    .is_some_and(|inner| self.is_jsx_prop_type_checkable(inner))
            }
            _ => true,
        }
    }

    /// Resolve a component's function type to its props as a HashMap for O(1) lookup.
    /// Returns None if the type can't be resolved to known fields.
    fn resolve_jsx_props_fields(
        &mut self,
        comp_ty: &Type,
    ) -> Option<std::collections::HashMap<String, Type>> {
        let props_ty = match comp_ty {
            Type::Function { params, .. } if !params.is_empty() => &params[0],
            _ => return None,
        };
        let concrete = self.resolve_type_to_concrete(props_ty);
        match concrete {
            Type::Record(fields) => Some(fields.into_iter().collect()),
            _ => None,
        }
    }

    pub(crate) fn check_jsx_children(
        &mut self,
        children: &[JsxChild],
        component_name: Option<&str>,
    ) {
        for child in children {
            match child {
                JsxChild::Expr(e) => {
                    // Set children render prop hints for arrow function children
                    if matches!(e.kind, ExprKind::Arrow { .. })
                        && let Some(name) = component_name
                        && let Some(hints) = self.jsx_children_hints.get(name).cloned()
                    {
                        let prev = std::mem::replace(&mut self.ctx.lambda_param_hints, hints);
                        self.check_expr(e);
                        self.ctx.lambda_param_hints = prev;
                    } else {
                        self.check_expr(e);
                    }
                }
                JsxChild::Element(el) => {
                    self.check_jsx(el);
                }
                JsxChild::Text(_) => {}
            }
        }
    }
}
