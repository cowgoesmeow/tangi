use super::{Checker, ErrorCode, Type};
use crate::lexer::span::Span;
use crate::parser::ast::{BinOp, Expr, ExprKind, FunctionDecl, ItemKind, PatternKind, Program};
use std::collections::HashMap;

#[derive(Clone)]
struct Effect {
    ty: Type,
    span: Span,
    rejection: bool,
    returned: bool,
}

impl Checker {
    pub(super) fn check_known_exceptions(&mut self, program: &Program) {
        let functions: HashMap<_, _> = program
            .items
            .iter()
            .filter_map(|item| {
                if let ItemKind::Function(function) = &item.kind {
                    Some((function.name.as_str(), (item.span, function)))
                } else {
                    None
                }
            })
            .collect();
        let mut summaries: HashMap<&str, Vec<Type>> = HashMap::new();
        // A finite monotone call-graph pass; recursive calls never recursively walk bodies.
        for _ in 0..=functions.len() {
            let mut changed = false;
            for (&name, (_, function)) in &functions {
                let mut effects = Vec::new();
                self.collect_known_effects(
                    &function.body,
                    false,
                    true,
                    &functions,
                    &summaries,
                    &mut effects,
                );
                let summary = summaries.entry(name).or_default();
                for effect in effects {
                    if (!effect.rejection || effect.returned) && !summary.contains(&effect.ty) {
                        summary.push(effect.ty);
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
        let mut called = std::collections::HashSet::new();
        let mut record_calls = |expr: &Expr| {
            crate::walk::walk_expr(expr, &mut |node| {
                if let ExprKind::Call { callee, .. } = &node.kind
                    && let ExprKind::Identifier(name) = &callee.kind
                    && let Some((definition, _)) = functions.get(name.as_str())
                    && self.references.definition_at(callee.span) == Some(*definition)
                {
                    called.insert(name.clone());
                }
                true
            });
        };
        for item in &program.items {
            match &item.kind {
                ItemKind::Function(function) => record_calls(&function.body),
                ItemKind::Const(decl) => record_calls(&decl.value),
                ItemKind::Expr(expr) => record_calls(expr),
                _ => {}
            }
        }
        for item in &program.items {
            let mut effects = Vec::new();
            match &item.kind {
                ItemKind::Function(function) => {
                    self.collect_known_effects(
                        &function.body,
                        false,
                        true,
                        &functions,
                        &summaries,
                        &mut effects,
                    );
                    if function.exported || called.contains(&function.name) {
                        effects.retain(|effect| effect.rejection && !effect.returned);
                    }
                }
                ItemKind::Const(decl) => self.collect_known_effects(
                    &decl.value,
                    false,
                    false,
                    &functions,
                    &summaries,
                    &mut effects,
                ),
                ItemKind::Expr(expr) => self.collect_known_effects(
                    expr,
                    false,
                    false,
                    &functions,
                    &summaries,
                    &mut effects,
                ),
                _ => {}
            }
            effects.sort_by_cached_key(|effect| {
                (effect.span.start, effect.span.end, effect.ty.to_string())
            });
            effects.dedup_by(|a, b| a.span == b.span);
            for effect in effects {
                self.emit_warning_with_help(
                    format!("known unhandled {} of `{}`", if effect.rejection { "rejection" } else { "exception" }, effect.ty),
                    effect.span, ErrorCode::KnownUnhandledException,
                    "this identifiable failure is not handled by a matching catch",
                    "catch the failure, convert it explicitly with Result.try, or expose it at an exported boundary",
                );
            }
        }
    }

    fn collect_known_effects<'a>(
        &self,
        expr: &Expr,
        awaited: bool,
        returned: bool,
        functions: &HashMap<&'a str, (Span, &'a FunctionDecl)>,
        summaries: &HashMap<&str, Vec<Type>>,
        out: &mut Vec<Effect>,
    ) {
        match &expr.kind {
            ExprKind::Arrow { .. } => return,
            ExprKind::Pipe { left, right } if matches!(&right.kind, ExprKind::Identifier(name) if name == "await") =>
            {
                self.collect_known_effects(left, true, returned, functions, summaries, out);
                return;
            }
            ExprKind::Grouped(inner) => {
                self.collect_known_effects(inner, awaited, returned, functions, summaries, out);
                return;
            }
            ExprKind::Throw(value) => {
                if let Some(ty) = self.expr_types.get(&value.id)
                    && !matches!(ty.as_ref(), Type::Unknown | Type::Error | Type::Never)
                {
                    out.push(Effect {
                        ty: ty.as_ref().clone(),
                        span: expr.span,
                        rejection: false,
                        returned: false,
                    });
                }
            }
            ExprKind::Try {
                body,
                catch,
                finally,
            } => {
                let mut effects = Vec::new();
                self.collect_known_effects(
                    body,
                    false,
                    returned,
                    functions,
                    summaries,
                    &mut effects,
                );
                effects.retain(|effect| {
                    effect.rejection
                        || !catch
                            .as_ref()
                            .is_some_and(|(_, handler)| self.catch_handles(handler, &effect.ty))
                });
                out.extend(effects);
                if let Some((_, handler)) = catch {
                    self.collect_known_effects(handler, false, returned, functions, summaries, out);
                }
                if let Some(finally) = finally {
                    self.collect_known_effects(finally, false, false, functions, summaries, out);
                }
                return;
            }
            ExprKind::Block(items) | ExprKind::Collect(items) => {
                for (index, item) in items.iter().enumerate() {
                    match &item.kind {
                        ItemKind::Expr(value) => self.collect_known_effects(
                            value,
                            awaited,
                            returned && index + 1 == items.len(),
                            functions,
                            summaries,
                            out,
                        ),
                        ItemKind::Const(decl) => self.collect_known_effects(
                            &decl.value,
                            false,
                            false,
                            functions,
                            summaries,
                            out,
                        ),
                        ItemKind::Assign { value, .. } => self
                            .collect_known_effects(value, false, false, functions, summaries, out),
                        _ => {}
                    }
                }
                return;
            }
            ExprKind::Member { object, field } if field == "await" => {
                self.collect_known_effects(object, true, returned, functions, summaries, out);
                return;
            }
            ExprKind::If {
                branches,
                otherwise,
            } => {
                for branch in branches {
                    self.collect_known_effects(
                        &branch.condition,
                        false,
                        false,
                        functions,
                        summaries,
                        out,
                    );
                    self.collect_known_effects(
                        &branch.body,
                        awaited,
                        returned,
                        functions,
                        summaries,
                        out,
                    );
                }
                self.collect_known_effects(otherwise, awaited, returned, functions, summaries, out);
                return;
            }
            ExprKind::Match { subject, arms } => {
                self.collect_known_effects(subject, false, false, functions, summaries, out);
                for arm in arms {
                    if let Some(guard) = &arm.guard {
                        self.collect_known_effects(guard, false, false, functions, summaries, out);
                    }
                    self.collect_known_effects(
                        &arm.body, awaited, returned, functions, summaries, out,
                    );
                }
                return;
            }
            ExprKind::Call { callee, .. } => {
                if let ExprKind::Identifier(name) = &callee.kind
                    && let Some((definition, function)) = functions.get(name.as_str())
                    && self.references.definition_at(callee.span) == Some(*definition)
                    && let Some(types) = summaries.get(name.as_str())
                {
                    for ty in types {
                        out.push(Effect {
                            ty: ty.clone(),
                            span: expr.span,
                            rejection: (function.async_fn
                                || self
                                    .expr_types
                                    .resolution
                                    .implicit_async
                                    .contains(&function.body.id))
                                && !awaited,
                            returned,
                        });
                    }
                }
            }
            _ => {}
        }
        crate::walk::walk_expr_children(expr, &mut |child| {
            self.collect_known_effects(child, false, false, functions, summaries, out);
            false
        });
    }

    fn catch_handles(&self, handler: &Expr, ty: &Type) -> bool {
        let ExprKind::Match { arms, .. } = &handler.kind else {
            return true;
        };
        arms.iter().any(|arm| {
            if matches!(arm.body.kind, ExprKind::Throw(_))
                && matches!(arm.pattern.kind, PatternKind::Wildcard)
            {
                return false;
            }
            match &arm.guard {
                None => true,
                Some(guard) => match &guard.kind {
                    ExprKind::Binary {
                        op: BinOp::Is,
                        right,
                        ..
                    } => self
                        .runtime_test_type(right)
                        .is_some_and(|target| self.runtime_member_matches(ty, &target)),
                    _ => false,
                },
            }
        })
    }
}
