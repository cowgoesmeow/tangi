use crate::parser::ast::{
    Arg, BinOp, ExprKind, ItemKind, JsxChild, JsxElementKind, JsxProp, TemplatePart, TypedExpr,
    TypedItem, TypedJsxElement, TypedMatchArm, TypedProgram,
};

/// Structured, target-independent control flow for the fallible expressions in a
/// function. In particular, a failure is a return, not a host exception.
#[derive(Debug)]
pub struct Returns {
    resolution: std::sync::Arc<crate::hir::Resolution>,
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
        name: String,
        value: TypedExpr,
    },
    Item(TypedItem),
    Callable {
        name: String,
        value: TypedExpr,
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
        branches: Vec<(Plan, Plan)>,
        otherwise: Plan,
    },
    Match {
        name: String,
        subject: TypedExpr,
        arms: Vec<Arm>,
    },
}

impl Returns {
    pub fn new(program: &TypedProgram) -> Self {
        Self {
            resolution: program.resolution.clone(),
        }
    }

    pub fn plan(&self, expr: &TypedExpr) -> Option<Plan> {
        if !has_unwrap(expr) {
            return None;
        }
        let mut builder = Builder {
            next: 0,
            resolution: &self.resolution,
        };
        Some(match &expr.kind {
            ExprKind::Block(items) => builder.block(expr, items),
            _ => builder.lower(expr),
        })
    }
}

struct Builder<'a> {
    next: usize,
    resolution: &'a crate::hir::Resolution,
}

impl Builder<'_> {
    fn name(&mut self) -> String {
        let name = format!("$return{}", self.next);
        self.next += 1;
        name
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

    fn call_parts(&mut self, expr: &TypedExpr, steps: &mut Vec<Step>) -> TypedExpr {
        let mut value = expr.clone();
        if let ExprKind::Call { callee, args, .. } = &mut value.kind {
            if !self.resolution.dispatch.contains_key(&callee.id)
                && !self.resolution.constructors.contains_key(&callee.id)
            {
                let plan = self.lower(callee);
                steps.extend(plan.steps);
                let name = self.name();
                steps.push(Step::Callable {
                    name: name.clone(),
                    value: plan.value,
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
                    let plan = self.lower(&decl.value);
                    body_steps.extend(plan.steps);
                    let mut item = item.clone();
                    if let ItemKind::Const(decl) = &mut item.kind {
                        decl.value = plan.value;
                    }
                    body_steps.push(Step::Item(item));
                }
                ItemKind::Assign { name, target, value } => {
                    let plan = self.lower(value);
                    body_steps.extend(plan.steps);
                    body_steps.push(Step::Item(TypedItem {
                        kind: ItemKind::Assign { name: name.clone(), target: *target, value: plan.value },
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
                branches,
                otherwise,
            }],
            value,
        }
    }

    fn lower(&mut self, expr: &TypedExpr) -> Plan {
        if !has_unwrap(expr) {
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
            ExprKind::Call { .. } => value = self.call_parts(expr, &mut steps),
            ExprKind::Pipe { left, right } => {
                let left = self.capture(left, &mut steps);
                let right = if matches!(right.kind, ExprKind::Call { .. }) {
                    self.call_parts(right, &mut steps)
                } else if let ExprKind::Unwrap(inner) = &right.kind {
                    // Parser normally puts the unwrap outside the pipe. Keep
                    // the stage shape intact if it is attached to the stage.
                    let mut right = right.as_ref().clone();
                    right.kind = ExprKind::Unwrap(Box::new(self.call_parts(inner, &mut steps)));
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

/// Stop at function and collect boundaries: those own their `?` operators.
pub(crate) fn has_unwrap(expr: &TypedExpr) -> bool {
    match &expr.kind {
        ExprKind::Unwrap(_) => true,
        ExprKind::Block(items) => items.iter().any(|item| match &item.kind {
            ItemKind::Const(decl) => has_unwrap(&decl.value),
            ItemKind::Expr(value) | ItemKind::Assign { value, .. } => has_unwrap(value),
            _ => false,
        }),
        ExprKind::Binary { left, right, .. } | ExprKind::Pipe { left, right } => {
            has_unwrap(left) || has_unwrap(right)
        }
        ExprKind::Unary { operand, .. } => has_unwrap(operand),
        ExprKind::Value(inner) | ExprKind::Grouped(inner) | ExprKind::Spread(inner) => {
            has_unwrap(inner)
        }
        ExprKind::Call { callee, args, .. } => {
            has_unwrap(callee) || args.iter().any(arg_has_unwrap)
        }
        ExprKind::Construct { spread, args, .. } => {
            spread.as_ref().is_some_and(|value| has_unwrap(value))
                || args.iter().any(arg_has_unwrap)
        }
        ExprKind::Member { object, .. } => has_unwrap(object),
        ExprKind::Index { object, index } => has_unwrap(object) || has_unwrap(index),
        ExprKind::If {
            branches,
            otherwise,
        } => {
            branches
                .iter()
                .any(|branch| has_unwrap(&branch.condition) || has_unwrap(&branch.body))
                || has_unwrap(otherwise)
        }
        ExprKind::Match { subject, arms } => {
            has_unwrap(subject)
                || arms
                    .iter()
                    .any(|arm| arm.guard.as_ref().is_some_and(has_unwrap) || has_unwrap(&arm.body))
        }
        ExprKind::Parse { value, .. } => has_unwrap(value),
        ExprKind::Mock { overrides, .. } => overrides.iter().any(arg_has_unwrap),
        ExprKind::Array(values) | ExprKind::Tuple(values) => values.iter().any(has_unwrap),
        ExprKind::Object(fields) => fields.iter().any(|(_, value)| has_unwrap(value)),
        ExprKind::TemplateLiteral(parts) => parts.iter().any(part_has_unwrap),
        ExprKind::TaggedTemplate { tag, parts } => {
            has_unwrap(tag) || parts.iter().any(part_has_unwrap)
        }
        ExprKind::Jsx(element) => jsx_has_unwrap(element),
        _ => false,
    }
}

fn arg_has_unwrap(arg: &crate::parser::ast::TypedArg) -> bool {
    let (Arg::Positional(value) | Arg::Named { value, .. }) = arg;
    has_unwrap(value)
}

fn part_has_unwrap(part: &crate::parser::ast::TypedTemplatePart) -> bool {
    matches!(part, TemplatePart::Expr(value) if has_unwrap(value))
}

fn jsx_has_unwrap(element: &TypedJsxElement) -> bool {
    let children = match &element.kind {
        JsxElementKind::Element {
            props, children, ..
        } => {
            if props.iter().any(|prop| match prop {
                JsxProp::Named { value, .. } => value.as_ref().is_some_and(has_unwrap),
                JsxProp::Spread { expr, .. } => has_unwrap(expr),
            }) {
                return true;
            }
            children
        }
        JsxElementKind::Fragment { children } => children,
    };
    children.iter().any(|child| match child {
        JsxChild::Expr(value) => has_unwrap(value),
        JsxChild::Element(element) => jsx_has_unwrap(element),
        JsxChild::Text(_) => false,
    })
}
