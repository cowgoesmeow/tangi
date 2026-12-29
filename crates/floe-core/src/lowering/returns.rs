use crate::parser::ast::{
    Arg, BinOp, ExprKind, ItemKind, JsxChild, JsxElementKind, JsxProp, TemplatePart, TypedExpr,
    TypedItem, TypedJsxElement, TypedMatchArm, TypedProgram,
};

/// Structured, target-independent control flow for the fallible expressions in a
/// function. In particular, a failure is a return, not a host exception.
#[derive(Debug)]
pub struct Returns {
    resolution: std::sync::Arc<crate::hir::Resolution>,
    pub(crate) reserved_names: std::collections::HashSet<String>,
    next: std::cell::Cell<usize>,
}

#[derive(Debug)]
pub struct Plan {
    pub steps: Vec<Step>,
    pub value: TypedExpr,
}

#[derive(Debug)]
pub struct Arm {
    pub original: TypedMatchArm,
    pub guard: Option<Plan>,
    pub body: Plan,
}

#[derive(Debug)]
pub enum Step {
    Bind {
        name: String,
        value: TypedExpr,
    },
    Unwrap {
        flow: bool,
        binding: Option<String>,
        name: String,
        value: TypedExpr,
    },
    Item(TypedItem),
    Callable {
        name: String,
        value: TypedExpr,
        inputs: Vec<Option<std::sync::Arc<crate::checker::Type>>>,
    },
    Scope {
        name: String,
        body: Plan,
    },
    ShortCircuit {
        name: String,
        left: TypedExpr,
        op: BinOp,
        right: Plan,
    },
    If {
        name: String,
        ty: std::sync::Arc<crate::checker::Type>,
        branches: Vec<(Plan, Plan)>,
        otherwise: Plan,
    },
    Match {
        name: String,
        ty: std::sync::Arc<crate::checker::Type>,
        subject: TypedExpr,
        arms: Vec<Arm>,
    },
}

impl Returns {
    pub fn new(program: &TypedProgram) -> Self {
        Self {
            resolution: program.resolution.clone(),
            reserved_names: crate::lowering::capture_names::reserved_names(program),
            next: std::cell::Cell::new(0),
        }
    }

    pub fn plan(&self, expr: &TypedExpr) -> Option<Plan> {
        if !needs_plan(expr) {
            return None;
        }
        Some(self.build(expr, false))
    }

    pub fn flow(&self, expr: &TypedExpr) -> Plan {
        self.build(expr, true)
    }

    fn build(&self, expr: &TypedExpr, flow: bool) -> Plan {
        let mut builder = Builder {
            flow,
            next: &self.next,
            reserved_names: &self.reserved_names,
            resolution: &self.resolution,
        };
        match &expr.kind {
            ExprKind::Block(items) => builder.block(expr, items),
            _ => builder.lower(expr),
        }
    }
}

struct Builder<'a> {
    flow: bool,
    next: &'a std::cell::Cell<usize>,
    reserved_names: &'a std::collections::HashSet<String>,
    resolution: &'a crate::hir::Resolution,
}

impl Builder<'_> {
    fn name(&mut self) -> String {
        loop {
            let next = self.next.get();
            self.next.set(next + 1);
            let name = format!("$return{next}");
            // Derived result bindings and control-flow labels share this
            // namespace. Reserve them together before choosing the base.
            if !self.reserved_names.contains(&name)
                && !self.reserved_names.contains(&format!("{name}$result"))
                && !self.reserved_names.contains(&format!("{name}$if"))
                && !self.reserved_names.contains(&format!("{name}$match"))
            {
                return name;
            }
        }
    }

    fn reference(expr: &TypedExpr, name: String) -> TypedExpr {
        TypedExpr::synthetic_with_type(ExprKind::Identifier(name), expr.ty.clone(), expr.span)
    }

    fn capture(&mut self, expr: &TypedExpr, steps: &mut Vec<Step>) -> TypedExpr {
        if let ExprKind::Spread(inner) = &expr.kind {
            let mut spread = expr.clone();
            spread.kind = ExprKind::Spread(Box::new(self.capture(inner, steps)));
            return spread;
        }
        if matches!(expr.kind, ExprKind::Placeholder) {
            return expr.clone();
        }
        let plan = self.lower(expr);
        steps.extend(plan.steps);
        if plan.value.id == crate::parser::ast::ExprId::SYNTHETIC
            && matches!(plan.value.kind, ExprKind::Identifier(_))
        {
            return plan.value;
        }
        let name = self.name();
        steps.push(Step::Bind {
            name: name.clone(),
            value: plan.value,
        });
        Self::reference(expr, name)
    }

    fn call_parts(
        &mut self,
        expr: &TypedExpr,
        pipe: Option<&TypedExpr>,
        steps: &mut Vec<Step>,
    ) -> TypedExpr {
        let mut value = expr.clone();
        if let ExprKind::Call { callee, args, .. } = &mut value.kind {
            // Intrinsic dot dispatch consumes the member object as argument
            // zero. It is an evaluated receiver, not the static module name
            // that ordinary dispatched callees intentionally skip.
            if super::Invocation::intrinsic_receiver(self.resolution, callee).is_some()
                && let ExprKind::Member { object, .. } = &mut callee.kind
            {
                **object = self.capture(object, steps);
            }
            if !self.resolution.dispatch.contains_key(&callee.id)
                && !self.resolution.constructors.contains_key(&callee.id)
            {
                let plan = self.lower(callee);
                steps.extend(plan.steps);
                let name = self.name();
                // Retain source absence semantics before `?` lifting replaces
                // the callee and its inputs with synthetic references.
                let invocation = super::Invocation::lower(self.resolution, expr, pipe);
                let inputs = invocation
                    .slots
                    .iter()
                    .map(|input| {
                        let argument = match input {
                            super::Input::Pipe => pipe?,
                            super::Input::Argument(index) => {
                                let (Arg::Positional(argument)
                                | Arg::Named {
                                    value: argument, ..
                                }) = &args[*index];
                                argument
                            }
                            _ => return None,
                        };
                        Some(argument.ty.clone())
                    })
                    .collect();
                steps.push(Step::Callable {
                    name: name.clone(),
                    value: plan.value,
                    inputs,
                });
                **callee = Self::reference(callee, name);
            }
            for arg in args {
                let (Arg::Positional(value) | Arg::Named { value, .. }) = arg;
                *value = self.capture(value, steps);
            }
        }
        value
    }

    fn block(&mut self, expr: &TypedExpr, items: &[TypedItem]) -> Plan {
        let mut body_steps = Vec::new();
        let mut result = TypedExpr::synthetic_with_type(ExprKind::Unit, expr.ty.clone(), expr.span);
        for (index, item) in items.iter().enumerate() {
            match &item.kind {
                ItemKind::Const(decl) => {
                    let mut plan = self.lower(&decl.value);
                    // The success payload can initialize its final immutable binding.
                    // Keep the synthetic name for the distinct failure carrier.
                    if !decl.mutable && !decl.exported && decl.type_ann.is_none()
                        && let crate::parser::ast::ConstBinding::Name(target) = &decl.binding
                        && let Some(Step::Unwrap { name, binding, value, .. }) = plan.steps.last_mut()
                        // A hoisted function cannot use narrowing of an outer Option.
                        && !value.ty.is_option() && !matches!(value.ty.as_ref(), crate::checker::Type::Promise(t) if t.is_option())
                        && matches!(&plan.value.kind, ExprKind::Identifier(id) if id == name)
                    {
                        *binding = Some(target.clone());
                        body_steps.extend(plan.steps);
                        continue;
                    }
                    body_steps.extend(plan.steps);
                    let mut item = item.clone();
                    if let ItemKind::Const(decl) = &mut item.kind {
                        decl.value = plan.value;
                    }
                    body_steps.push(Step::Item(item));
                }
                ItemKind::Assign {
                    name,
                    target,
                    value,
                } => {
                    let plan = self.lower(value);
                    body_steps.extend(plan.steps);
                    body_steps.push(Step::Item(TypedItem {
                        kind: ItemKind::Assign {
                            name: name.clone(),
                            target: *target,
                            value: plan.value,
                        },
                        span: item.span,
                    }));
                }
                ItemKind::Expr(inner) => {
                    let plan = self.lower(inner);
                    body_steps.extend(plan.steps);
                    if index + 1 == items.len() {
                        result = plan.value;
                    } else {
                        body_steps.push(Step::Item(TypedItem {
                            kind: ItemKind::Expr(plan.value),
                            span: item.span,
                        }));
                    }
                }
                _ => body_steps.push(Step::Item(item.clone())),
            }
        }
        Plan {
            steps: body_steps,
            value: result,
        }
    }

    fn lower_if(
        &mut self,
        expr: &TypedExpr,
        branches: &[crate::parser::ast::TypedIfBranch],
        otherwise: &TypedExpr,
    ) -> Plan {
        let branches = branches
            .iter()
            .map(|branch| (self.lower(&branch.condition), self.lower(&branch.body)))
            .collect();
        let otherwise = self.lower(otherwise);
        let name = self.name();
        let value = Self::reference(expr, name.clone());
        Plan {
            steps: vec![Step::If {
                name,
                ty: expr.ty.clone(),
                branches,
                otherwise,
            }],
            value,
        }
    }

    fn lower(&mut self, expr: &TypedExpr) -> Plan {
        if !matches!(expr.kind, ExprKind::Block(_)) && !needs_plan(expr) {
            return Plan {
                steps: Vec::new(),
                value: expr.clone(),
            };
        }
        let mut steps = Vec::new();
        let mut value = expr.clone();
        match &expr.kind {
            ExprKind::Unwrap(inner) => {
                let inner_plan = self.lower(inner);
                steps.extend(inner_plan.steps);
                let name = self.name();
                steps.push(Step::Unwrap {
                    flow: self.flow,
                    binding: None,
                    name: name.clone(),
                    value: inner_plan.value,
                });
                value = Self::reference(expr, name);
            }
            ExprKind::Binary {
                left,
                op: op @ (BinOp::And | BinOp::Or),
                right,
            } => {
                let left = self.capture(left, &mut steps);
                let right = self.lower(right);
                let name = self.name();
                steps.push(Step::ShortCircuit {
                    name: name.clone(),
                    left,
                    op: *op,
                    right,
                });
                value = Self::reference(expr, name);
            }
            ExprKind::If {
                branches,
                otherwise,
            } => return self.lower_if(expr, branches, otherwise),
            ExprKind::Match { subject, arms } => {
                let subject = self.capture(subject, &mut steps);
                let arms = arms
                    .iter()
                    .map(|arm| Arm {
                        original: arm.clone(),
                        guard: arm.guard.as_ref().map(|guard| self.lower(guard)),
                        body: self.lower(&arm.body),
                    })
                    .collect();
                let name = self.name();
                steps.push(Step::Match {
                    name: name.clone(),
                    ty: expr.ty.clone(),
                    subject,
                    arms,
                });
                value = Self::reference(expr, name);
            }
            ExprKind::Block(items) => {
                let name = self.name();
                steps.push(Step::Scope {
                    name: name.clone(),
                    body: self.block(expr, items),
                });
                value = Self::reference(expr, name);
            }
            ExprKind::Call { .. } => value = self.call_parts(expr, None, &mut steps),
            ExprKind::Pipe { left, right } => {
                let left = self.capture(left, &mut steps);
                let right = if matches!(right.kind, ExprKind::Call { .. }) {
                    self.call_parts(right, Some(&left), &mut steps)
                } else if let ExprKind::Unwrap(inner) = &right.kind {
                    // Parser normally puts the unwrap outside the pipe. Keep
                    // the stage shape intact if it is attached to the stage.
                    let mut right = right.as_ref().clone();
                    right.kind =
                        ExprKind::Unwrap(Box::new(self.call_parts(inner, Some(&left), &mut steps)));
                    right
                } else {
                    let plan = self.lower(right);
                    steps.extend(plan.steps);
                    plan.value
                };
                value.kind = ExprKind::Pipe {
                    left: Box::new(left),
                    right: Box::new(right),
                };
            }
            _ => {
                // The shared walker visits children in evaluation order. Each
                // child becomes a leaf, so it cannot descend into it twice.
                crate::walk::walk_expr_children_mut(&mut value, &mut |child| {
                    if !matches!(child.kind, ExprKind::Placeholder) {
                        *child = self.capture(child, &mut steps);
                    }
                });
            }
        }
        Plan { steps, value }
    }
}

/// Async branches need statement control flow rather than an async IIFE,
/// which would add suspension points and assimilate promise-valued arms.
pub(crate) fn needs_plan(expr: &TypedExpr) -> bool {
    contains_control_flow(expr, |value| {
        matches!(value.kind, ExprKind::Unwrap(_))
            || matches!(value.kind, ExprKind::Match { .. })
                && crate::checker::body_has_promise_await(value)
            || match &value.kind {
                ExprKind::If { branches, otherwise } => {
                    let async_block = |body: &TypedExpr| {
                        matches!(&body.kind, ExprKind::Block(items) if items.len() > 1)
                            && crate::checker::body_has_promise_await(body)
                    };
                    branches.iter().any(|b| async_block(&b.body)) || async_block(otherwise)
                }
                _ => false,
            }
    })
}

/// Stop at function and collect boundaries: those own their `?` operators.
pub(crate) fn has_unwrap(expr: &TypedExpr) -> bool {
    contains_control_flow(expr, |value| matches!(value.kind, ExprKind::Unwrap(_)))
}

fn contains_control_flow(expr: &TypedExpr, predicate: fn(&TypedExpr) -> bool) -> bool {
    if predicate(expr) {
        return true;
    }
    let contains = |value: &TypedExpr| contains_control_flow(value, predicate);
    let arg_contains = |arg: &crate::parser::ast::TypedArg| {
        let (Arg::Positional(value) | Arg::Named { value, .. }) = arg;
        contains(value)
    };
    let part_contains = |part: &crate::parser::ast::TypedTemplatePart| matches!(part, TemplatePart::Expr(value) if contains(value));
    match &expr.kind {
        ExprKind::Block(items) => items.iter().any(|item| match &item.kind {
            ItemKind::Const(decl) => contains(&decl.value),
            ItemKind::Expr(value) | ItemKind::Assign { value, .. } => contains(value),
            _ => false,
        }),
        ExprKind::Binary { left, right, .. } | ExprKind::Pipe { left, right } => {
            contains(left) || contains(right)
        }
        ExprKind::Unary { operand, .. } => contains(operand),
        ExprKind::Unwrap(inner)
        | ExprKind::Value(inner)
        | ExprKind::Grouped(inner)
        | ExprKind::Spread(inner) => contains(inner),
        ExprKind::Call { callee, args, .. } => contains(callee) || args.iter().any(arg_contains),
        ExprKind::Construct { spread, args, .. } => {
            spread.as_ref().is_some_and(|value| contains(value)) || args.iter().any(arg_contains)
        }
        ExprKind::Member { object, .. } => contains(object),
        ExprKind::Index { object, index } => contains(object) || contains(index),
        ExprKind::If {
            branches,
            otherwise,
        } => {
            branches
                .iter()
                .any(|branch| contains(&branch.condition) || contains(&branch.body))
                || contains(otherwise)
        }
        ExprKind::Match { subject, arms } => {
            contains(subject)
                || arms
                    .iter()
                    .any(|arm| arm.guard.as_ref().is_some_and(contains) || contains(&arm.body))
        }
        ExprKind::Parse { value, .. } => contains(value),
        ExprKind::Mock { overrides, .. } => overrides.iter().any(arg_contains),
        ExprKind::Array(values) | ExprKind::Tuple(values) => values.iter().any(contains),
        ExprKind::Object(fields) => fields.iter().any(|(_, value)| contains(value)),
        ExprKind::TemplateLiteral(parts) => parts.iter().any(part_contains),
        ExprKind::TaggedTemplate { tag, parts } => contains(tag) || parts.iter().any(part_contains),
        ExprKind::Jsx(element) => jsx_contains_control_flow(element, predicate),
        _ => false,
    }
}

fn jsx_contains_control_flow(element: &TypedJsxElement, predicate: fn(&TypedExpr) -> bool) -> bool {
    let contains = |value: &TypedExpr| contains_control_flow(value, predicate);
    let children = match &element.kind {
        JsxElementKind::Element {
            props, children, ..
        } => {
            if props.iter().any(|prop| match prop {
                JsxProp::Named { value, .. } => value.as_ref().is_some_and(contains),
                JsxProp::Spread { expr, .. } => contains(expr),
            }) {
                return true;
            }
            children
        }
        JsxElementKind::Fragment { children } => children,
    };
    children.iter().any(|child| match child {
        JsxChild::Expr(value) => contains(value),
        JsxChild::Element(element) => jsx_contains_control_flow(element, predicate),
        JsxChild::Text(_) => false,
    })
}
