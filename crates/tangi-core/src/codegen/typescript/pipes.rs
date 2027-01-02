use crate::checker::Type;
use crate::lowering::{Input, Invocation, Target, value};
use crate::parser::ast::{ExprKind, TypedArg, TypedExpr, TypedParam, TypedTypeExpr};
use crate::pretty::{self, Document};

use super::generator::TypeScriptGenerator;

// Captures have their own lexical scopes; colliding source names stay outside.
fn name(input: Input) -> String {
    match input {
        Input::Pipe => "$pipe".into(),
        Input::Callee => "$fn".into(),
        Input::Argument(i) => format!("$arg{i}"),
        Input::Hole(i) => format!("$hole{i}"),
        Input::Default => "undefined".into(),
    }
}

fn separated(docs: impl IntoIterator<Item = Document>) -> Document {
    let mut result = Vec::new();
    for doc in docs {
        if !result.is_empty() {
            result.push(pretty::str(", "));
        }
        result.push(doc);
    }
    pretty::concat(result)
}

/// Only inline an eager binding when the template evaluates every operand
/// once in order, outside any callback, branch or short-circuit expression.
fn linear(template: &str, count: usize) -> bool {
    if template.contains("$..") {
        return true;
    }
    let mut rest = template;
    for i in 0..count {
        // Named `$` identifiers belong to the template, not its operands.
        let Some(index) = rest
            .match_indices('$')
            .find(|(index, _)| {
                rest.as_bytes()
                    .get(index + 1)
                    .is_some_and(u8::is_ascii_digit)
            })
            .map(|(index, _)| index)
        else {
            return false;
        };
        let (head, operand) = rest.split_at(index);
        let tail = &operand[1..];
        if ["=>", "?", "&&", "||"].iter().any(|op| head.contains(op)) {
            return false;
        }
        let Some(next) = tail.strip_prefix(&i.to_string()) else {
            return false;
        };
        rest = next;
    }
    !rest.match_indices('$').any(|(index, _)| {
        rest.as_bytes()
            .get(index + 1)
            .is_some_and(u8::is_ascii_digit)
    })
}

impl TypeScriptGenerator<'_> {
    /// TypeScript diagnoses syntactically always/never-nullish operands of ??,
    /// even when the Tangi expression has an Option type (Some erases its tag).
    /// Restrict this optimization to reads and calls that emit unknown-result
    /// syntax, plus Map.get's explicitly nullable conditional.
    fn coalescible_operand(&self, expr: &TypedExpr) -> bool {
        // Null is a payload, so ?? is sound only for proven non-null options.
        if !matches!(
            expr.ty.option_inner(),
            Some(Type::String | Type::Number | Type::Bool)
        ) {
            return false;
        }
        if self.ctx.resolution.constructors.contains_key(&expr.id) {
            return false;
        }
        match &expr.kind {
            ExprKind::Identifier(_) => self.ctx.resolution.references.contains_key(&expr.id),
            ExprKind::Member { .. } | ExprKind::Index { .. } => true,
            ExprKind::Call { .. } => self.coalescible_invocation(expr),
            ExprKind::Pipe { right, .. } => self.coalescible_invocation(right),
            _ => false,
        }
    }

    fn coalescible_invocation(&self, stage: &TypedExpr) -> bool {
        let callee = match &stage.kind {
            ExprKind::Call { callee, .. } => callee.as_ref(),
            _ => stage,
        };
        if self.ctx.resolution.constructors.contains_key(&stage.id)
            || self.ctx.resolution.constructors.contains_key(&callee.id)
        {
            return false;
        }
        self.ctx
            .resolution
            .dispatch
            .get(&callee.id)
            .is_none_or(|dispatch| {
                !dispatch.stdlib || (dispatch.receiver == "Map" && dispatch.method == "get")
            })
    }

    pub(super) fn callback_input(&self, ty: &Type) -> Option<String> {
        match ty {
            Type::Applied { name, args } if name == "Readonly" => {
                Some(format!("Readonly<{}>", self.callback_input(args.first()?)?))
            }
            Type::Applied { name, args } if name == "__ReadonlyField" => {
                self.callback_input(args.first()?)
            }
            Type::NumberLiteral(value) => Some(value.clone()),
            Type::BoolLiteral(value) => Some(value.to_string()),
            Type::Var(_) => {
                let resolved = ty.resolved();
                if matches!(resolved, Type::Var(_)) {
                    self.ctx
                        .resolution
                        .generic_names
                        .get(&ty.var_id()?)
                        .cloned()
                } else {
                    self.callback_input(&resolved)
                }
            }
            Type::Named(name) if name == "ParseError" => Some("{ message: string }".into()),
            Type::Named(name) => Some(self.ctx.type_binding(name).to_owned()),
            Type::Applied { name, args } if self.ctx.type_defs.contains_key(name) => {
                let params = self.callback_type_list(args)?;
                Some(format!("{}<{}>", self.ctx.type_binding(name), params))
            }
            Type::String | Type::Number | Type::Bool | Type::Null => Some(intrinsic_parameter(ty)),
            Type::Settable(inner) => Some(format!(
                "({}) | null | undefined",
                self.callback_input(inner)?,
            )),
            Type::Union { .. } if ty.is_option() => Some(format!(
                "({}) | undefined",
                self.callback_input(ty.option_inner()?)?,
            )),
            Type::Union { .. } if ty.is_result() => {
                use crate::type_layout::{ERROR_FIELD, OK_FIELD, VALUE_FIELD};
                let ok = self.callback_input(ty.result_ok()?)?;
                let err = self.callback_input(ty.result_err()?)?;
                Some(format!(
                    "{{ {OK_FIELD}: true; {VALUE_FIELD}: {ok} }} | {{ {OK_FIELD}: false; {ERROR_FIELD}: {err} }}"
                ))
            }
            Type::Function {
                params,
                required_params,
                return_type,
            } => {
                let args = params
                    .iter()
                    .enumerate()
                    .map(|(i, ty)| {
                        let optional = if i < *required_params { "" } else { "?" };
                        Some(format!("arg{i}{optional}: {}", self.callback_input(ty)?))
                    })
                    .collect::<Option<Vec<_>>>()?;
                Some(format!(
                    "({}) => {}",
                    args.join(", "),
                    self.callback_input(return_type)?
                ))
            }
            Type::StringLiteral(value) => serde_json::to_string(value).ok(),
            Type::TsUnion(items) => Some(
                items
                    .iter()
                    .map(|ty| self.callback_input(ty))
                    .collect::<Option<Vec<_>>>()?
                    .join(" | "),
            ),
            Type::Map { key, value } => Some(format!(
                "Map<{}, {}>",
                self.callback_input(key)?,
                self.callback_input(value)?
            )),
            Type::RecordMap { key, value } => Some(format!(
                "Record<{}, {}>",
                self.callback_input(key)?,
                self.callback_input(value)?
            )),
            Type::Set { element } => Some(format!("Set<{}>", self.callback_input(element)?)),
            Type::Unknown => Some("unknown".into()),
            Type::Never => Some("never".into()),
            Type::Unit => Some("void".into()),
            Type::Promise(inner) => Some(format!("Promise<{}>", self.callback_input(inner)?)),
            Type::Array(inner) => Some(format!("Array<{}>", self.callback_input(inner)?)),
            Type::Record(fields) => {
                let parts = fields
                    .iter()
                    .map(|(key, ty)| {
                        let name = serde_json::to_string(key).ok()?;
                        let optional = if ty.is_option() { "?" } else { "" };
                        Some(format!("{name}{optional}: {}", self.callback_input(ty)?))
                    })
                    .collect::<Option<Vec<_>>>()?;
                Some(format!("{{ {} }}", parts.join("; ")))
            }
            Type::Tuple(items) => Some(format!("[{}]", self.callback_type_list(items)?)),
            _ => None,
        }
    }

    fn callback_type_list(&self, types: &[Type]) -> Option<String> {
        let parts = types
            .iter()
            .map(|ty| self.callback_input(ty))
            .collect::<Option<Vec<_>>>()?;
        Some(parts.join(", "))
    }

    pub(super) fn emit_pipe(&mut self, left: &TypedExpr, right: &TypedExpr) -> Document {
        self.emit_invocation(right, Some(left))
    }

    fn intrinsic_hole_types(&self, stage: &TypedExpr) -> Vec<String> {
        let Type::Function { params, .. } = stage.ty.as_ref() else {
            return Vec::new();
        };
        params
            .iter()
            .map(|ty| {
                self.callback_input(ty)
                    .unwrap_or_else(|| intrinsic_parameter(ty))
            })
            .collect()
    }

    fn needs_parameter_capture(&self, stage: &TypedExpr) -> bool {
        match stage.ty.as_ref() {
            Type::Function { params, .. } => {
                params.iter().any(|ty| self.callback_input(ty).is_none())
            }
            _ => true,
        }
    }

    fn contextual_hole_types(
        &self,
        stage: &TypedExpr,
        args: &[TypedArg],
        inference: bool,
    ) -> Vec<Option<String>> {
        // Parameters<typeof fn> loses the instantiation of a generic function.
        // Keep the checked inputs when a captured callback constrains the holes.
        if (inference
            || args
                .iter()
                .any(|arg| self.ctx.resolution.callback_hints.contains(&value(arg).id)))
            && let Type::Function { params, .. } = stage.ty.as_ref()
        {
            params
                .iter()
                .map(|ty| self.callback_input(ty))
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        }
    }

    fn emit_intrinsic_template(
        &mut self,
        dispatch: Option<&crate::checker::Dispatch>,
        template: &str,
        values: &[String],
    ) -> String {
        if let Some(d) = dispatch
            && d.lift.input
        {
            let binding = self.fresh_capture_name();
            let awaited;
            let body = if d.lift.callback {
                awaited = template.replace("($1)(", "await ($1)(");
                &awaited
            } else {
                template
            };
            let prefix = if d.lift.callback { "async " } else { "" };
            let body = self.apply_stdlib_template(body, &[binding.clone(), values[1].clone()]);
            format!("({}).then({prefix}{binding} => {body})", values[0])
        } else if let Some(d) = dispatch
            && d.lift.callback
        {
            // Invoke immediately on the selected track. A skipped callback
            // still has a promise result, even for an already-known Err.
            let mapping = match (d.receiver.as_str(), d.method.as_str()) {
                ("Result", "map") => {
                    "$0.ok ? ($1)($0.value).then(value => ({ ok: true as const, value })) : Promise.resolve($0)"
                }
                ("Result", "mapErr") => {
                    "$0.ok ? Promise.resolve($0) : ($1)($0.error).then(error => ({ ok: false as const, error }))"
                }
                ("Result", "flatMap") => "$0.ok ? ($1)($0.value) : Promise.resolve($0)",
                ("Result", "orElse") => "$0.ok ? Promise.resolve($0) : ($1)($0.error)",
                ("Option", "orElse") => "$0 !== undefined ? Promise.resolve($0) : ($1)()",
                ("Option", _) => "$0 !== undefined ? ($1)($0) : Promise.resolve(undefined)",
                _ => unreachable!("checked lifting operation"),
            };
            if !self.reserved_capture_names.contains("Promise") {
                return self.apply_stdlib_template(mapping, values);
            }
            // Avoid capturing a source binding on the skipped track. Even
            // globalThis can be shadowed; an async identity needs no globals.
            let resolve = if self.reserved_capture_names.contains("globalThis") {
                "(async <T,>(value: T) => value)"
            } else {
                "globalThis.Promise.resolve"
            };
            self.apply_stdlib_template(&mapping.replace("Promise.resolve", resolve), values)
        } else {
            self.apply_stdlib_template(template, values)
        }
    }

    fn result_capture_template(
        stage: &TypedExpr,
        pipe: Option<&TypedExpr>,
        has_mapper: bool,
    ) -> String {
        let ty = stage.ty.deep_resolved();
        let ty = match &ty {
            Type::Function { return_type, .. } => return_type.as_ref(),
            ty => ty,
        };
        let asynchronous = matches!(ty, Type::Promise(_)) || pipe.is_some_and(|input| {
                    matches!(input.ty.as_ref(), Type::Function { return_type, .. } if matches!(return_type.as_ref(), Type::Promise(_))
                        || matches!(return_type.as_ref(), Type::TsUnion(parts) if parts.iter().any(|ty| matches!(ty, Type::Promise(_)))))
                });
        let mapper = if has_mapper {
            "$1"
        } else {
            "($error: unknown) => $error"
        };
        let prefix = if asynchronous { "async " } else { "" };
        let await_value = if asynchronous { "await " } else { "" };
        let output = if asynchronous { "Awaited<T>" } else { "T" };
        // TypeScript otherwise infers optional opposite-arm properties on
        // exported functions, widening their public Result declarations.
        let result = format!("{{ ok: true; value: {output} }} | {{ ok: false; error: E }}");
        let result = if asynchronous {
            format!("Promise<{result}>")
        } else {
            result
        };
        format!(
            "({prefix}<T, E,>($run: () => T, $map: (error: unknown) => E): {result} => {{ let $value: {output}; try {{ $value = {await_value}$run(); }} catch ($error) {{ return {{ ok: false, error: $map($error) }}; }} return {{ ok: true, value: $value }}; }})($0, {mapper})"
        )
    }

    fn is_array_predicate(signature: &[Type]) -> bool {
        let [
            array,
            Type::Function {
                params,
                return_type,
                ..
            },
        ] = signature
        else {
            return false;
        };
        let array = match array {
            Type::Applied { name, args } if name == "Readonly" => args.first().unwrap_or(array),
            _ => array,
        };
        matches!(array, Type::Array(element)
                    if matches!(params.as_slice(), [item] if item == element.as_ref())
                        && matches!(return_type.as_ref(), Type::Bool))
    }

    fn default_constructor_template(
        &self,
        stage: &TypedExpr,
        input: Option<&TypedExpr>,
        template: &str,
    ) -> String {
        let result = input
            .and_then(|input| input.ty.option_inner())
            .map_or_else(|| stage.ty.deep_resolved(), Type::deep_resolved);
        let result = match &result {
            Type::Function { return_type, .. } => return_type.as_ref(),
            result => result,
        };
        let (Type::Named(name) | Type::Applied { name, .. }) = result else {
            unreachable!("checked zero-argument struct constructor")
        };
        let constructor = self.ctx.resolution.factory_names.get(name).unwrap_or(name);
        if self
            .ctx
            .type_attrs
            .get(name)
            .is_some_and(|attrs| attrs.class.is_some())
        {
            template.replace("$default", &format!("new {constructor}"))
        } else {
            template.replace("$default", constructor)
        }
    }

    fn emit_call_template(
        &mut self,
        callee: &TypedExpr,
        dispatch: Option<&crate::checker::Dispatch>,
        template: &str,
        values: &[String],
    ) -> String {
        if dispatch.is_some_and(|d| {
            d.stdlib && d.method == "eq" && matches!(d.receiver.as_str(), "Array" | "Map" | "Set")
        }) && let Type::Function { params, .. } = callee.ty.as_ref()
            && let Some(ty) = params.first()
            && values.len() == 2
        {
            let left = self.fresh_capture_name();
            let right = self.fresh_capture_name();
            let annotation = self
                .callback_input(ty)
                .unwrap_or_else(|| intrinsic_parameter(ty));
            let body = self.derived_compare(ty, &left, &right, true);
            format!(
                "(({left}: {annotation}, {right}: {annotation}) => {body})({}, {})",
                values[0], values[1]
            )
        } else {
            self.emit_intrinsic_template(dispatch, template, values)
        }
    }

    // Keep each optional boundary in the same continuation as the remaining
    // chain. An absent receiver skips the rest; a present receiver with a
    // missing nonoptional member still throws.
    fn emit_partial_reference(
        &mut self,
        expr: &TypedExpr,
        next: &mut dyn FnMut(&mut Self, Document, Option<Document>) -> Document,
    ) -> Document {
        match &expr.kind {
            ExprKind::Grouped(inner) if !inner.has_optional_chain() => {
                self.emit_partial_reference(inner, next)
            }
            ExprKind::Unary {
                op: crate::parser::ast::UnaryOp::Optional,
                operand,
            } => self.emit_partial_reference(operand, &mut |this, value, receiver| {
                pretty::concat([
                    value.clone(),
                    pretty::str(" == null ? undefined : "),
                    next(this, value, receiver),
                ])
            }),
            ExprKind::Member { object, field } => {
                self.emit_partial_reference(object, &mut |this, object, _| {
                    let binding = this.fresh_capture_name();
                    let body = next(this, pretty::str(&binding), Some(object.clone()));
                    Self::partial_reference_binding(
                        pretty::concat([object, pretty::str(format!(".{field}"))]),
                        &binding,
                        body,
                    )
                })
            }
            ExprKind::Index { object, index } => {
                self.emit_partial_reference(object, &mut |this, object, _| {
                    let binding = this.fresh_capture_name();
                    let key = this.emit_expr(index);
                    let body = next(this, pretty::str(&binding), Some(object.clone()));
                    Self::partial_reference_binding(
                        pretty::concat([object, pretty::str("["), key, pretty::str("]")]),
                        &binding,
                        body,
                    )
                })
            }
            ExprKind::Call {
                callee,
                type_args,
                args,
            } if callee.has_optional_chain() => {
                let plan = Invocation::lower(&self.ctx.resolution, expr, None);
                self.emit_partial_reference(callee, &mut |this, function, receiver| {
                    let callable = Self::partial_receiver(function, receiver);
                    let mut call = vec![callable, this.emit_type_args(type_args), pretty::str("(")];
                    // The tuple evaluates source arguments before applying the
                    // checked positional permutation.
                    call.push(pretty::str("...(<T extends unknown[]>(v: [...T]) => ["));
                    call.push(separated(plan.slots.iter().map(|slot| match slot {
                        Input::Argument(i) => pretty::str(format!("v[{i}]")),
                        Input::Default => pretty::str("undefined"),
                        _ => unreachable!("checked intermediate optional call"),
                    })));
                    call.push(pretty::str("] as const)(["));
                    call.push(separated(args.iter().map(|arg| this.emit_expr(value(arg)))));
                    call.push(pretty::str("]))"));
                    let binding = this.fresh_capture_name();
                    let body = next(this, pretty::str(&binding), None);
                    Self::partial_reference_binding(pretty::concat(call), &binding, body)
                })
            }
            _ => {
                let binding = self.fresh_capture_name();
                let input = self.emit_expr(expr);
                let body = next(self, pretty::str(&binding), None);
                Self::partial_reference_binding(input, &binding, body)
            }
        }
    }

    fn partial_reference_binding(input: Document, binding: &str, body: Document) -> Document {
        pretty::concat([
            pretty::str("(<T, R>(v: T, k: (v: T) => R) => k(v))("),
            input,
            pretty::str(format!(", {binding} => (")),
            body,
            pretty::str("))"),
        ])
    }

    fn partial_receiver(function: Document, receiver: Option<Document>) -> Document {
        if let Some(receiver) = receiver {
            pretty::concat([function, pretty::str(".bind("), receiver, pretty::str(")")])
        } else {
            function
        }
    }

    fn emit_optional_partial(
        &mut self,
        stage: &TypedExpr,
        callee: &TypedExpr,
        types: &[TypedTypeExpr],
        args: &[TypedArg],
        plan: &Invocation,
    ) -> Document {
        let callable_type = stage.ty.option_inner().unwrap_or(stage.ty.as_ref());
        let hole_types = match callable_type {
            Type::Function { params, .. } => params
                .iter()
                .map(|ty| self.callback_input(ty))
                .collect::<Vec<_>>(),
            _ => Vec::new(),
        };
        let adapter = self.emit_partial_reference(callee, &mut |this, function, receiver| {
            let callable = this.fresh_capture_name();
            let mut captures = Vec::new();
            let mut arguments = vec![None; args.len()];
            for (index, arg) in args.iter().enumerate() {
                if !matches!(value(arg).kind, ExprKind::Placeholder) {
                    let binding = this.fresh_capture_name();
                    let slot = plan
                        .slots
                        .iter()
                        .position(|input| *input == Input::Argument(index))
                        .expect("checked optional argument slot");
                    let ty = this
                        .callback_input(value(arg).ty.as_ref())
                        .unwrap_or_else(|| format!("Parameters<typeof {callable}>[{slot}]"));
                    captures.push(pretty::str(format!("{binding}: {ty}")));
                    arguments[index] = Some(binding);
                }
            }
            let mut holes = plan
                .slots
                .iter()
                .enumerate()
                .filter_map(|(slot, input)| {
                    if let Input::Hole(index) = input {
                        Some((*index, slot))
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>();
            holes.sort_unstable();
            let hole_names = holes
                .iter()
                .map(|_| this.fresh_capture_name())
                .collect::<Vec<_>>();
            let mut docs = vec![pretty::str("("), separated(captures), pretty::str(") => (")];
            docs.push(separated(holes.iter().enumerate().map(
                |(index, (_, slot))| {
                    let ty = hole_types
                        .get(index)
                        .and_then(Option::as_ref)
                        .cloned()
                        .unwrap_or_else(|| format!("Parameters<typeof {callable}>[{slot}]"));
                    pretty::str(format!("{}: {ty}", hole_names[index]))
                },
            )));
            docs.extend([
                pretty::str(") => "),
                pretty::str(&callable),
                this.emit_type_args(types),
                pretty::str("("),
            ]);
            docs.push(separated(plan.slots.iter().map(|input| match input {
                Input::Argument(index) => pretty::str(arguments[*index].as_ref().unwrap()),
                Input::Hole(index) => {
                    pretty::str(&hole_names[holes.iter().position(|(i, _)| i == index).unwrap()])
                }
                Input::Default => pretty::str("undefined"),
                _ => unreachable!("checked optional partial input"),
            })));
            docs.push(pretty::str(")"));
            let body = pretty::concat(docs);
            Self::partial_reference_binding(
                Self::partial_receiver(function, receiver),
                &callable,
                body,
            )
        });
        // Native optional invocation keeps eager captures lazy on absence, and
        // leaves await expressions in their owning frame rather than a helper.
        pretty::concat([
            pretty::str("("),
            adapter,
            pretty::str(")?.("),
            separated(
                args.iter()
                    .filter(|arg| !matches!(value(arg).kind, ExprKind::Placeholder))
                    .map(|arg| self.emit_expr(value(arg))),
            ),
            pretty::str(")"),
        ])
    }

    #[allow(clippy::too_many_lines)]
    pub(super) fn emit_invocation(
        &mut self,
        stage: &TypedExpr,
        pipe: Option<&TypedExpr>,
    ) -> Document {
        let ctx = self.ctx;
        let synthetic;
        let plan = if let Some(plan) = ctx.lowering.calls.get(&stage.id) {
            plan
        } else {
            // Imported default expressions carry no local expression IDs.
            synthetic = Invocation::lower(&ctx.resolution, stage, pipe);
            &synthetic
        };
        debug_assert_eq!(stage.span, plan.span);
        let (callee, types, args): (_, &[TypedTypeExpr], &[TypedArg]) = match &stage.kind {
            ExprKind::Call {
                callee,
                type_args,
                args,
            } => (callee.as_ref(), type_args, args),
            ExprKind::Parse { type_arg, .. } if plan.target == Target::Parse => {
                return self.emit_parse(type_arg, pipe.expect("parse stage input"), stage.id);
            }
            _ => (stage, &[], &[]),
        };
        if callee.has_optional_chain()
            && pipe.is_none()
            && plan.slots.iter().any(|slot| matches!(slot, Input::Hole(_)))
        {
            return self.emit_optional_partial(stage, callee, types, args, plan);
        }
        // Keep the entire argument evaluation inside the native optional call.
        // Reordered labels use a tuple expression *in* the argument list, not
        // eager captures outside it; the original receiver therefore keeps this.
        if callee.has_optional_chain() && pipe.is_none() {
            let reordered = !plan
                .slots
                .iter()
                .filter_map(|slot| match slot {
                    Input::Argument(index) => Some(*index),
                    _ => None,
                })
                .is_sorted();
            let mut docs = vec![
                self.emit_expr(callee),
                self.emit_type_args(types),
                pretty::str("("),
            ];
            if reordered {
                let generics = (0..args.len())
                    .map(|index| format!("_T{index}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                let parameters = (0..args.len())
                    .map(|index| format!("_arg{index}: _T{index}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                docs.push(pretty::str(format!("...(<{generics},>({parameters}) => [")));
                docs.push(separated(plan.slots.iter().map(|slot| match slot {
                    Input::Argument(index) => pretty::str(format!("_arg{index}")),
                    Input::Default => pretty::str("undefined"),
                    _ => unreachable!("checked optional invocation argument"),
                })));
                docs.push(pretty::str("] as const)("));
                docs.push(separated(args.iter().map(|arg| self.emit_expr(value(arg)))));
                docs.push(pretty::str(")"));
            } else {
                docs.push(separated(plan.slots.iter().map(|slot| match slot {
                    Input::Argument(index) => self.emit_expr(value(&args[*index])),
                    Input::Default => pretty::str("undefined"),
                    _ => unreachable!("checked optional invocation argument"),
                })));
            }
            docs.push(pretty::str(")"));
            return pretty::concat(docs);
        }
        let pipe = pipe.or_else(|| Invocation::intrinsic_receiver(&ctx.resolution, callee));
        let intrinsic = (plan.target == Target::Intrinsic).then(|| {
            let dispatch = &ctx.resolution.dispatch[&callee.id];
            ctx.stdlib
                .lookup(&dispatch.receiver, &dispatch.method)
                .expect("checked intrinsic")
        });
        let partial = plan.slots.iter().any(|slot| matches!(slot, Input::Hole(_)));
        if !partial
            && intrinsic
                .is_some_and(|function| function.module == "Debug" && function.name == "inspect")
        {
            let input = pipe
                .or_else(|| args.first().map(value))
                .expect("checked inspect input");
            return self.emit_inspect(input, stage.span);
        }
        let json_parse_template = intrinsic
            .filter(|function| function.module == "JSON" && function.name == "parse")
            .map(|function| {
                // Utility types may have a lossy checked representation. Preserve
                // the complete explicit argument, including nested parameters.
                let selected = types.first().map_or_else(
                    || "unknown".to_owned(),
                    |ty| Self::doc_to_string(&self.emit_type_expr(ty)),
                );
                function.codegen.replacen(
                    "JSON.parse($0)",
                    &format!("(JSON.parse($0) as {selected})"),
                    1,
                )
            });
        let struct_default_template = intrinsic
            .filter(|function| function.module == "Option" && function.name == "unwrapOrDefault")
            .map(|function| {
                let input = pipe.or_else(|| args.first().map(value));
                self.default_constructor_template(stage, input, function.codegen)
            });
        let inspection_template = intrinsic
            .filter(|function| function.module == "Debug" && function.name == "inspect")
            .map(|_| {
                let adapter = if let Some(input) = pipe.or_else(|| args.first().map(value)) {
                    self.inspection_expr_adapter(input, stage.span)
                } else {
                    let ty = match stage.ty.as_ref() {
                        Type::Function { params, .. } => params.first().unwrap_or(&Type::Unknown),
                        ty => ty,
                    };
                    self.inspection_adapter(ty, stage.span)
                };
                format!("{adapter}($0)")
            });
        let capture_template = intrinsic
            .filter(|function| function.module == "Result" && function.name == "try")
            .map(|_| Self::result_capture_template(stage, pipe, plan.slots.len() > 1));
        let props_template = intrinsic
            .filter(|function| function.module == "Promise" && function.name == "props")
            .map(|_| {
                let Type::Promise(inner) = stage.ty.as_ref() else {
                    unreachable!("checked Promise.props result");
                };
                let Type::Record(fields) = inner.as_ref() else {
                    unreachable!("checked Promise.props record");
                };
                let keys: Vec<_> = fields.iter()
                    .map(|(name, _)| format!("\"{}\"", crate::codegen::escape_string(name)))
                    .collect();
                let inputs = keys.iter().map(|key| format!("_record[{key}]")).collect::<Vec<_>>().join(", ");
                let outputs = keys.iter().enumerate()
                    .map(|(index, key)| format!("[{key}]: _values[{index}]"))
                    .collect::<Vec<_>>().join(", ");
                let parameters = keys.iter().enumerate()
                    .map(|(index, key)| format!("[{key}]: _P{index}"))
                    .collect::<Vec<_>>().join("; ");
                let generics = if keys.is_empty() { String::new() } else {
                    format!("<{},>", (0..keys.len()).map(|index| format!("_P{index}")).collect::<Vec<_>>().join(", "))
                };
                format!("({generics}(_record: {{ {parameters} }}) => Promise.all([{inputs}]).then(_values => ({{ {outputs} }})))($0)")
            });
        let empty_promise_template = intrinsic
            .filter(|function| function.module == "Promise" && plan.slots.is_empty())
            .and_then(|function| match function.name {
                "resolve" => Some("Promise.resolve()"),
                "reject" => Some("Promise.reject()"),
                _ => None,
            });
        let mut template = json_parse_template
            .as_deref()
            .or(struct_default_template.as_deref())
            .or(inspection_template.as_deref())
            .or(capture_template.as_deref())
            .or(props_template.as_deref())
            .or(empty_promise_template)
            .or_else(|| intrinsic.map(|function| function.codegen));
        let stable = |input: Input| match input {
            Input::Pipe => {
                pipe.is_some_and(|expr| crate::lowering::stable_operand(&ctx.resolution, expr))
            }
            Input::Argument(i) => crate::lowering::stable_operand(&ctx.resolution, value(&args[i])),
            _ => false,
        };
        let inert = |input: Input| {
            stable(input)
                || match input {
                    Input::Pipe => pipe,
                    Input::Argument(i) => Some(value(&args[i])),
                    _ => None,
                }
                .is_some_and(|expr| matches!(expr.kind, ExprKind::Arrow { .. }))
        };
        let dispatch = intrinsic.map(|_| &ctx.resolution.dispatch[&callee.id]);
        let lazy_fallback = dispatch.is_some_and(|d| {
            d.receiver == "Option" && matches!(d.method.as_str(), "unwrapOrElse" | "orElse")
        });
        // A callback literal may be created in the absent branch, but callback
        // factories must still run eagerly, even when the option is present.
        let coalesce = !partial
            && !dispatch.is_some_and(|d| d.lift.input || d.lift.callback)
            && dispatch.is_some_and(|d| {
                d.receiver == "Option"
                    && matches!(
                        d.method.as_str(),
                        "unwrapOr" | "unwrapOrElse" | "or" | "orElse"
                    )
            })
            && plan.slots.get(1).copied().is_some_and(|input| {
                if lazy_fallback {
                    inert(input)
                } else {
                    stable(input)
                }
            })
            && plan.slots.first().is_some_and(|input| match input {
                Input::Pipe => pipe.is_some_and(|expr| self.coalescible_operand(expr)),
                Input::Argument(i) => self.coalescible_operand(value(&args[*i])),
                _ => false,
            });
        let guard = dispatch.is_some_and(|d| d.receiver == "Bool" && d.method == "guard");
        template = match (coalesce, lazy_fallback, guard) {
            (true, true, _) => Some("(($0) ?? ($1)())"),
            (true, false, _) => Some("(($0) ?? ($1))"),
            (_, _, true) => Some("(($0) ? ($2)() : ($1))"),
            _ => template,
        };
        // Bool.guard reads its condition exactly once before branching. Only
        // inert defaults/callbacks can move into the branch; eager factories
        // and mutable reads retain the invocation's ordered captures.
        let boolean_guard = !partial && guard && plan.slots.iter().skip(1).copied().all(inert);
        // A .then receiver occurs once before its continuation. Only inert
        // callbacks can move into it; factories and mutable reads stay eager.
        let continuation = dispatch.is_some_and(|d| d.lift.input)
            && matches!(
                plan.slots.as_slice(),
                [Input::Pipe, Input::Argument(0)] | [Input::Argument(0), Input::Argument(1)]
            )
            && inert(plan.slots[1]);
        let bindings = if !partial
            && !plan.bindings.is_empty()
            && (coalesce
                || boolean_guard
                || continuation
                || ((pipe.is_none()
                    || (plan.slots.first() == Some(&Input::Pipe)
                        && !plan.slots[1..].contains(&Input::Pipe)))
                    && template.is_some_and(|t| linear(t, plan.slots.len()))))
        {
            &[][..]
        } else {
            plan.bindings.as_slice()
        };
        // Direct partials need precise hole annotations. If the checked type
        // cannot be named here, retain the callee and recover its parameter
        // type instead of widening an argument to unknown.
        let typed_bindings;
        let bindings = if partial
            && matches!(plan.target, Target::Direct | Target::Static)
            && !bindings.contains(&Input::Callee)
            && self.needs_parameter_capture(stage)
        {
            typed_bindings = std::iter::once(Input::Callee)
                .chain(bindings.iter().copied())
                .collect::<Vec<_>>();
            typed_bindings.as_slice()
        } else {
            bindings
        };
        let inferred_capture = Self::captures_receiver(plan, callee);
        let inference = inferred_capture;
        let contextual_holes = if partial && bindings.contains(&Input::Callee) {
            self.contextual_hole_types(stage, args, inference)
        } else {
            Vec::new()
        };
        let intrinsic_holes = if partial && !bindings.contains(&Input::Callee) {
            self.intrinsic_hole_types(stage)
        } else {
            Vec::new()
        };
        let mut operand = |input: Input, capture: bool| {
            if !capture && bindings.contains(&input) {
                return pretty::str(name(input));
            }
            match input {
                Input::Pipe if inference => {
                    self.emit_inference_input(pipe.expect("lowered pipe input"))
                }
                Input::Pipe => self.emit_expr(pipe.expect("lowered pipe input")),
                // A function adapter has no construct signature. Preserve the
                // original constructor (including its prototype and new.target).
                Input::Callee
                    if matches!(
                        ctx.resolution.constructors.get(&stage.id),
                        Some(crate::hir::Constructor::Foreign { construct: true })
                    ) =>
                {
                    pretty::concat([self.emit_expr(callee), self.emit_type_args(types)])
                }
                Input::Callee => self.emit_callable_inputs(
                    Some(plan),
                    callee,
                    types,
                    capture,
                    plan.slots.len(),
                    &|i| match plan.slots.get(i) {
                        Some(Input::Pipe) => pipe.map(|expr| expr.ty.as_ref()),
                        Some(Input::Argument(index)) => Some(value(&args[*index]).ty.as_ref()),
                        Some(Input::Hole(index)) => match stage.ty.as_ref() {
                            Type::Function { params, .. } => params.get(*index),
                            _ => None,
                        },
                        _ => None,
                    },
                ),
                Input::Argument(i) if inference => self.emit_inference_input(value(&args[i])),
                Input::Argument(i) => self.emit_expr(value(&args[i])),
                Input::Hole(_) | Input::Default => pretty::str(name(input)),
            }
        };
        let mut docs = Vec::new();
        if !bindings.is_empty() {
            // Pass values *into* the scope so awaits, short-circuits and nested
            // calls stay in their original context. The tuple keeps TS inference.
            docs.push(pretty::str(
                "(<T extends unknown[], R>(v: [...T], k: (...xs: T) => R) => k(...v))([",
            ));
            docs.push(separated(bindings.iter().map(|b| operand(*b, true))));
            docs.push(pretty::str("], ("));
            docs.push(separated(bindings.iter().map(|b| pretty::str(name(*b)))));
            docs.push(pretty::str(") => ("));
        }
        if partial {
            let array_predicate =
                intrinsic.is_some_and(|function| Self::is_array_predicate(&function.params));
            let generic_pair = array_predicate
                && matches!(plan.slots.as_slice(), [Input::Hole(_), Input::Hole(_)]);
            let collect = dispatch.is_some_and(|d| d.receiver == "Result" && d.method == "collect");
            let partition_map =
                dispatch.is_some_and(|d| d.receiver == "Array" && d.method == "partitionMap");
            let mapper_hole = partition_map && matches!(plan.slots.get(1), Some(Input::Hole(_)));
            let array_hole = matches!(plan.slots.first(), Some(Input::Hole(_)));
            docs.push(pretty::str(partial_prefix(
                collect || mapper_hole,
                mapper_hole && array_hole,
                generic_pair,
            )));
            let mut holes: Vec<_> = plan
                .slots
                .iter()
                .enumerate()
                .filter_map(|(slot, input)| match input {
                    Input::Hole(i) => Some((*i, slot)),
                    _ => None,
                })
                .collect();
            holes.sort_unstable();
            docs.push(separated(holes.iter().enumerate().map(
                |(index, (i, slot))| {
                    let ty = if bindings.contains(&Input::Callee) {
                        contextual_holes.get(index).and_then(Option::as_ref).cloned()
                            .unwrap_or_else(|| {
                                // Receiver captures take an inference witness.
                                let callable = if inference {
                                    "Parameters<Parameters<typeof $fn>[0]>[0][\"call\"]"
                                } else {
                                    "typeof $fn"
                                };
                                format!("Parameters<{callable}>[{slot}]")
                            })
                    } else if collect {
                        "Array<{ ok: true; value: $Value } | { ok: false; error: $Error }>".into()
                    } else if mapper_hole {
                        if *slot == 0 {
                            "Array<$Item>".into()
                        } else {
                            let item = if array_hole {
                                "$Item".into()
                            } else {
                                format!("(typeof {})[number]", name(plan.slots[0]))
                            };
                            format!("(item: {item}) => {{ ok: true; value: $Value }} | {{ ok: false; error: $Error }}")
                        }
                    } else if generic_pair {
                        if *slot == 0 { "ReadonlyArray<$Item>".into() } else { "(item: $Item) => boolean".into() }
                    } else if array_predicate && *slot == 1 {
                        // Preserve the actual element type, including imported aliases and tagged unions.
                        format!("(item: (typeof {})[number]) => boolean", name(plan.slots[0]))
                    } else if array_predicate && bindings.contains(&plan.slots[1]) {
                        format!("ReadonlyArray<typeof {} extends (item: infer $Item) => boolean ? $Item : never>", name(plan.slots[1]))
                    } else if let Some(annotation) = intrinsic_holes.get(index) {
                        annotation.clone()
                    } else {
                        "unknown".into()
                    };
                    pretty::str(format!("$hole{i}: {ty}"))
                },
            )));
            docs.push(pretty::str(") => "));
        }
        let mut slots = plan.slots.iter().copied();
        if let Some(template) = template {
            let values = slots
                .map(|s| Self::doc_to_string(&operand(s, false)))
                .collect::<Vec<_>>();
            let code = self.emit_call_template(callee, dispatch, template, &values);
            docs.push(pretty::str(code));
        } else {
            if plan.target == Target::Trait {
                let dispatch = &ctx.resolution.dispatch[&callee.id];
                docs.push(operand(slots.next().expect("trait receiver"), false));
                docs.push(pretty::str(format!(".{}", dispatch.method)));
            } else {
                if matches!(
                    ctx.resolution.constructors.get(&stage.id),
                    Some(crate::hir::Constructor::Foreign { construct: true })
                ) {
                    docs.push(pretty::str("new "));
                }
                docs.push(operand(Input::Callee, false));
            }
            docs.push(pretty::str("("));
            if inference {
                let parameters = (0..plan.slots.len())
                    .map(|i| format!("$arg{i}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                docs.push(pretty::str(format!(
                    "($receiver, {parameters}) => $receiver.call({parameters})"
                )));
                if !plan.slots.is_empty() {
                    docs.push(pretty::str(", "));
                }
            }
            docs.push(separated(slots.map(|s| operand(s, false))));
            docs.push(pretty::str(")"));
        }
        if !bindings.is_empty() {
            docs.push(pretty::str("))"));
        }
        pretty::concat(docs)
    }

    /// Lower a whole, explicitly array-returning function to a loop. Other
    /// expression positions retain the generic helper and its TS inference.
    pub(super) fn emit_filter_map_function_body(
        &mut self,
        expr: &TypedExpr,
        return_type: &TypedTypeExpr,
    ) -> Option<Document> {
        let (array, param, body) = self.filter_map_statement_parts(expr, return_type)?;
        Some(self.emit_filter_map_statement(array, param, body, return_type))
    }

    fn filter_map_statement_parts<'a>(
        &self,
        expr: &'a TypedExpr,
        return_type: &TypedTypeExpr,
    ) -> Option<(&'a TypedExpr, &'a TypedParam, &'a TypedExpr)> {
        let array_return = match &return_type.kind {
            crate::parser::ast::TypeExprKind::Array(_) => true,
            crate::parser::ast::TypeExprKind::Named { name, .. } => name == "Array",
            _ => false,
        };
        if !array_return || crate::lowering::returns::needs_plan(expr) {
            return None;
        }
        let expr = match &expr.kind {
            ExprKind::Block(items) => {
                let [item] = items.as_slice() else {
                    return None;
                };
                let crate::parser::ast::ItemKind::Expr(expr) = &item.kind else {
                    return None;
                };
                expr
            }
            _ => expr,
        };
        let (stage, pipe) = match &expr.kind {
            ExprKind::Pipe { left, right } => (right.as_ref(), Some(left.as_ref())),
            ExprKind::Call { .. } => (expr, None),
            _ => return None,
        };
        let plan = self.ctx.lowering.calls.get(&stage.id)?;
        if plan.target != Target::Intrinsic {
            return None;
        }
        let ExprKind::Call { callee, args, .. } = &stage.kind else {
            return None;
        };
        let dispatch = self.ctx.resolution.dispatch.get(&callee.id)?;
        if self
            .ctx
            .stdlib
            .lookup(&dispatch.receiver, &dispatch.method)?
            .codegen
            != crate::stdlib::ARRAY_FILTER_MAP_CODEGEN
        {
            return None;
        }
        let operand = |input| match input {
            Input::Pipe => pipe,
            Input::Argument(i) => Some(value(&args[i])),
            _ => None,
        };
        let [array, mapper] = plan.slots.as_slice() else {
            return None;
        };
        let array = operand(*array)?;
        let mapper = operand(*mapper)?;
        let ExprKind::Arrow {
            async_fn: false,
            params,
            body,
        } = &mapper.kind
        else {
            return None;
        };
        let [param] = params.as_slice() else {
            return None;
        };
        if param.default.is_some()
            || param.destructure.is_some()
            || matches!(body.kind, ExprKind::Block(_))
            || crate::lowering::returns::needs_plan(body)
            || ["$mapped", "$result", "$array"]
                .iter()
                .any(|name| self.reserved_capture_names.contains(*name))
        {
            return None;
        }
        Some((array, param, body))
    }

    fn filter_map_step(&mut self, body: &TypedExpr) -> Document {
        use crate::optimizer::leaf;
        // Arithmetic results are present even when zero or NaN. Generic and
        // optional payloads still need the undefined check.
        if crate::optimizer::options().enabled
            && let ExprKind::If {
                branches,
                otherwise,
            } = &body.kind
            && let [branch] = branches.as_slice()
            && matches!(
                self.ctx.resolution.constructors.get(&leaf(otherwise).id),
                Some(crate::hir::Constructor::None)
            )
            && let mapped = leaf(&branch.body)
            && matches!(mapped.ty.as_ref(), Type::Number)
            && matches!(mapped.kind, ExprKind::Binary { .. })
        {
            return pretty::concat([
                pretty::str("const $mapped = ("),
                self.emit_to(
                    &branch.condition,
                    super::control_flow::Destination::Condition,
                ),
                pretty::str(") && ("),
                self.emit_expr(mapped),
                pretty::str("); if ($mapped !== false) $result.push($mapped);"),
            ]);
        }
        pretty::concat([
            pretty::str("const $mapped: (typeof $result)[number] | undefined = "),
            self.emit_expr(body),
            pretty::str("; if ($mapped !== undefined) $result.push($mapped);"),
        ])
    }

    fn emit_filter_map_statement(
        &mut self,
        array: &TypedExpr,
        param: &TypedParam,
        body: &TypedExpr,
        return_type: &TypedTypeExpr,
    ) -> Document {
        let result_type = self.emit_type_expr(return_type);
        let input_annotation = param.type_ann.as_ref().map(|ty| self.emit_type_expr(ty));
        let inline = matches!(&array.kind, ExprKind::Identifier(name) if name != &param.name);
        let (declarations, contents) = self.in_projection_scope(|this| {
            let array = this.emit_expr(array);
            let (setup, iterable) = if inline {
                let iterable = match input_annotation {
                    Some(ty) => pretty::concat([
                        array,
                        pretty::str(" satisfies Array<"),
                        ty,
                        pretty::str(">"),
                    ]),
                    None => array,
                };
                (pretty::nil(), iterable)
            } else {
                let (annotation, context) = input_annotation.map_or_else(
                    || (pretty::nil(), pretty::str(" satisfies unknown[]")),
                    |ty| {
                        (
                            pretty::concat([pretty::str(": Array<"), ty, pretty::str(">")]),
                            pretty::nil(),
                        )
                    },
                );
                let setup = pretty::concat([
                    pretty::str("const $array"),
                    annotation,
                    pretty::str(" = ("),
                    array,
                    pretty::str(")"),
                    context,
                    pretty::str("; "),
                ]);
                (setup, pretty::str("$array"))
            };
            pretty::concat([
                pretty::line(),
                setup,
                pretty::str("const $result: "),
                result_type,
                pretty::str(format!(" = []; for (const {} of ", param.name)),
                iterable,
                pretty::str(") { "),
                this.filter_map_step(body),
                pretty::str(" } return $result;"),
            ])
        });
        Self::function_block(declarations, contents)
    }

    fn captures_receiver(plan: &Invocation, callee: &TypedExpr) -> bool {
        plan.target == Target::Direct
            && matches!(
                callee.kind,
                ExprKind::Member { .. } | ExprKind::Index { .. }
            )
            && plan.bindings.contains(&Input::Callee)
    }

    pub(super) fn emit_callable_inputs<'input>(
        &mut self,
        plan: Option<&Invocation>,
        callee: &TypedExpr,
        types: &[TypedTypeExpr],
        capture: bool,
        arity: usize,
        source_type: &impl Fn(usize) -> Option<&'input crate::checker::Type>,
    ) -> Document {
        let target = plan.map_or(Target::Direct, |p| p.target);
        let inferred_capture = capture && plan.is_some_and(|p| Self::captures_receiver(p, callee));
        if let Some(adapted) = self.emit_abi_ref(callee, types, arity, source_type) {
            return if inferred_capture {
                Self::inference_ref(adapted)
            } else {
                adapted
            };
        }
        let function = if target == Target::Static {
            let d = &self.ctx.resolution.dispatch[&callee.id];
            let key = (d.receiver.clone(), d.method.clone());
            if let Some(entry) = self.ctx.for_block_fns.get(&key) {
                pretty::str(entry.emitted_name(&self.import_aliases))
            } else {
                self.emit_expr(callee)
            }
        } else if capture && let ExprKind::Index { object, index } = &callee.kind {
            pretty::concat([
                pretty::str(
                    "(<K extends PropertyKey, O extends Record<K, (...args: never[]) => unknown>>(o: O, key: K) => o[key].bind(o) as O[K])(",
                ),
                self.emit_expr(object),
                pretty::str(", "),
                self.emit_expr(index),
                pretty::str(")"),
            ])
        } else if capture && let ExprKind::Member { object, field } = &callee.kind {
            self.emit_bound_member(object, field)
        } else if let ExprKind::Identifier(id) = &callee.kind
            && let Some(alias) = self.import_aliases.get(id)
        {
            pretty::str(alias)
        } else {
            self.emit_expr(callee)
        };
        let reference = pretty::concat([function, self.emit_type_args(types)]);
        if inferred_capture {
            Self::inference_ref(reference)
        } else {
            reference
        }
    }
}

fn partial_prefix(result: bool, item: bool, predicate: bool) -> &'static str {
    if item {
        "<$Item, $Value, $Error,>("
    } else if result {
        "<$Value, $Error,>("
    } else if predicate {
        "<$Item extends unknown>("
    } else {
        "("
    }
}

pub(super) fn intrinsic_parameter(ty: &Type) -> String {
    match ty {
        Type::String => "string".into(),
        Type::Number => "number".into(),
        Type::Bool => "boolean".into(),
        Type::Null => "null".into(),
        Type::Array(inner) => format!("Array<{}>", intrinsic_parameter(inner)),
        Type::Union { .. } if ty.is_option() => format!(
            "({}) | undefined",
            intrinsic_parameter(ty.option_inner().expect("option payload"))
        ),
        Type::Union { .. } if ty.is_result() => format!(
            "{{ ok: true; value: {} }} | {{ ok: false; error: {} }}",
            intrinsic_parameter(ty.result_ok().expect("result success")),
            intrinsic_parameter(ty.result_err().expect("result error")),
        ),
        Type::Named(name) if name == "ParseError" => "{ message: string }".into(),
        Type::Named(name) => crate::record_resolution::display_name(name).to_owned(),
        _ => "unknown".into(),
    }
}
