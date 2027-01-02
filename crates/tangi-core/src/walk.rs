//! Shared AST walker for mutable expression traversal.
//!
//! Provides `walk_expr_mut` and `walk_item_mut` that handle the structural
//! recursion into all ExprKind/ItemKind variants. Callers supply a callback
//! for the action to perform at each expression node.
//!
//! Every function is generic over the AST phase type `T` so the same
//! walker services both `UntypedExpr = Expr<()>` (pre-check) and
//! `TypedExpr = Expr<Arc<Type>>` (post-check).

use crate::parser::ast::{
    Arg, Expr, ExprKind, FunctionDecl, Item, ItemKind, JsxChild, JsxElement, JsxElementKind,
    JsxProp, Program, TemplatePart, TestStatement,
};

/// Unit-returning visitors walk every child. Boolean-returning visitors can
/// prune lexical scopes by returning false, without a second structural walker.
pub trait WalkDecision {
    fn descend(self) -> bool;
}

impl WalkDecision for () {
    fn descend(self) -> bool {
        true
    }
}

impl WalkDecision for bool {
    fn descend(self) -> bool {
        self
    }
}

/// Walk all expressions in a program, calling `f` on each one.
/// The callback receives each `&mut Expr` in pre-order (parent before children).
pub fn walk_program_mut<T, R: WalkDecision>(
    program: &mut Program<T>,
    f: &mut impl FnMut(&mut Expr<T>) -> R,
) {
    for item in &mut program.items {
        walk_item_mut(item, f);
    }
}

pub fn walk_item_mut<T, R: WalkDecision>(
    item: &mut Item<T>,
    f: &mut impl FnMut(&mut Expr<T>) -> R,
) {
    match &mut item.kind {
        ItemKind::Expr(expr) => walk_expr_mut(expr, f),
        ItemKind::Assign { place, value, .. } => {
            if let Some(place) = place {
                walk_expr_mut(place, f);
            }
            walk_expr_mut(value, f);
        }
        ItemKind::Const(decl) => walk_expr_mut(&mut decl.value, f),
        ItemKind::Function(decl) => walk_function_mut(decl, f),
        ItemKind::ForBlock(block) => {
            for func in &mut block.functions {
                walk_function_mut(func, f);
            }
        }
        ItemKind::TestBlock(test) => {
            for stmt in &mut test.body {
                match stmt {
                    TestStatement::Assert(expr, _) | TestStatement::Expr(expr) => {
                        walk_expr_mut(expr, f);
                    }
                    TestStatement::Let(decl, _) => {
                        walk_expr_mut(&mut decl.value, f);
                    }
                }
            }
        }
        ItemKind::TypeDecl(decl) => {
            for validator in &mut decl.attrs.validators {
                walk_expr_mut(&mut validator.predicate, f);
            }
        }
        ItemKind::Import(_)
        | ItemKind::ReExport(_)
        | ItemKind::DefaultExport(_)
        | ItemKind::TraitDecl(_) => {}
    }
}

pub fn walk_function_mut<T, R: WalkDecision>(
    decl: &mut FunctionDecl<T>,
    f: &mut impl FnMut(&mut Expr<T>) -> R,
) {
    for clause in &mut decl.contracts {
        walk_expr_mut(&mut clause.condition, f);
    }
    walk_expr_mut(&mut decl.body, f);
    for param in &mut decl.params {
        if let Some(default) = &mut param.default {
            walk_expr_mut(default, f);
        }
    }
}

/// Walk an expression tree, calling `f` on each node in pre-order.
/// Recurses into all children after calling `f` on the current node.
pub fn walk_expr_mut<T, R: WalkDecision>(
    expr: &mut Expr<T>,
    f: &mut impl FnMut(&mut Expr<T>) -> R,
) {
    if f(expr).descend() {
        walk_expr_children_mut(expr, f);
    }
}

fn walk_args_mut<T, R: WalkDecision>(args: &mut [Arg<T>], f: &mut impl FnMut(&mut Expr<T>) -> R) {
    for arg in args {
        match arg {
            Arg::Positional(e) | Arg::Named { value: e, .. } => walk_expr_mut(e, f),
        }
    }
}

fn walk_template_parts_mut<T, R: WalkDecision>(
    parts: &mut [TemplatePart<T>],
    f: &mut impl FnMut(&mut Expr<T>) -> R,
) {
    for part in parts {
        if let TemplatePart::Expr(e) = part {
            walk_expr_mut(e, f);
        }
    }
}

/// Walk only the children of an expression (not the expression itself).
/// Useful when the caller needs post-order traversal (children first, then self).
pub fn walk_expr_children_mut<T, R: WalkDecision>(
    expr: &mut Expr<T>,
    f: &mut impl FnMut(&mut Expr<T>) -> R,
) {
    match &mut expr.kind {
        ExprKind::While { condition, body } => {
            walk_expr_mut(condition, f);
            walk_expr_mut(body, f);
        }
        ExprKind::Loop { body } => walk_expr_mut(body, f),
        ExprKind::Break(value) => {
            if let Some(value) = value {
                walk_expr_mut(value, f);
            }
        }
        ExprKind::Continue => {}
        ExprKind::For { iterable, body, .. } => {
            walk_expr_mut(iterable, f);
            walk_expr_mut(body, f);
        }
        ExprKind::Try {
            body,
            catch,
            finally,
        } => {
            walk_expr_mut(body, f);
            if let Some((_, handler)) = catch {
                walk_expr_mut(handler, f);
            }
            if let Some(cleanup) = finally {
                walk_expr_mut(cleanup, f);
            }
        }
        ExprKind::Binary { left, right, .. } | ExprKind::Pipe { left, right } => {
            walk_expr_mut(left, f);
            walk_expr_mut(right, f);
        }
        ExprKind::Unary { operand, .. } => walk_expr_mut(operand, f),
        ExprKind::Call { callee, args, .. } => {
            walk_expr_mut(callee, f);
            walk_args_mut(args, f);
        }
        ExprKind::Construct { args, spread, .. } => {
            if let Some(s) = spread {
                walk_expr_mut(s, f);
            }
            walk_args_mut(args, f);
        }
        ExprKind::Member { object, .. } => walk_expr_mut(object, f),
        ExprKind::Index { object, index } => {
            walk_expr_mut(object, f);
            walk_expr_mut(index, f);
        }
        ExprKind::Arrow { body, .. } => walk_expr_mut(body, f),
        ExprKind::If {
            branches,
            otherwise,
        } => {
            for branch in branches {
                walk_expr_mut(&mut branch.condition, f);
                walk_expr_mut(&mut branch.body, f);
            }
            walk_expr_mut(otherwise, f);
        }
        ExprKind::Match { subject, arms } => {
            walk_expr_mut(subject, f);
            for arm in arms {
                walk_expr_mut(&mut arm.body, f);
                if let Some(guard) = &mut arm.guard {
                    walk_expr_mut(guard, f);
                }
            }
        }
        ExprKind::Unwrap(inner)
        | ExprKind::Value(inner)
        | ExprKind::Grouped(inner)
        | ExprKind::Spread(inner) => walk_expr_mut(inner, f),
        ExprKind::Throw(value) | ExprKind::Parse { value, .. } => walk_expr_mut(value, f),
        ExprKind::Mock { overrides, .. } => walk_args_mut(overrides, f),
        ExprKind::Block(items) | ExprKind::Collect(items) => {
            for item in items {
                walk_item_mut(item, f);
            }
        }
        ExprKind::Jsx(element) => walk_jsx_mut(element, f),
        ExprKind::Array(elems) | ExprKind::Tuple(elems) => {
            for e in elems {
                walk_expr_mut(e, f);
            }
        }
        ExprKind::Object(fields) => {
            for (_, e) in fields {
                walk_expr_mut(e, f);
            }
        }
        ExprKind::TemplateLiteral(parts) => walk_template_parts_mut(parts, f),
        ExprKind::TaggedTemplate { tag, parts } => {
            walk_expr_mut(tag, f);
            walk_template_parts_mut(parts, f);
        }
        ExprKind::DotShorthand { predicate, .. } => {
            if let Some((_, rhs)) = predicate {
                walk_expr_mut(rhs, f);
            }
        }
        // Leaf nodes
        ExprKind::Number(_)
        | ExprKind::String(_)
        | ExprKind::Bool(_)
        | ExprKind::Identifier(_)
        | ExprKind::Placeholder
        | ExprKind::Clear
        | ExprKind::Unchanged
        | ExprKind::Todo
        | ExprKind::Unreachable
        | ExprKind::Null
        | ExprKind::Unit
        | ExprKind::Invalid => {}
    }
}

// ── Immutable walker (for read-only traversal) ──────────────────

/// Walk an entire program immutably, calling f on every expression.
pub fn walk_program<'a, T, R: WalkDecision>(
    program: &'a Program<T>,
    f: &mut impl FnMut(&'a Expr<T>) -> R,
) {
    for item in &program.items {
        walk_item(item, f);
    }
}

/// Walk an expression and all its children, calling f on each.
pub fn walk_expr<'a, T, R: WalkDecision>(expr: &'a Expr<T>, f: &mut impl FnMut(&'a Expr<T>) -> R) {
    if f(expr).descend() {
        walk_expr_children(expr, f);
    }
}

fn walk_args<'a, T, R: WalkDecision>(args: &'a [Arg<T>], f: &mut impl FnMut(&'a Expr<T>) -> R) {
    for arg in args {
        match arg {
            Arg::Positional(e) | Arg::Named { value: e, .. } => walk_expr(e, f),
        }
    }
}

fn walk_template_parts<'a, T, R: WalkDecision>(
    parts: &'a [TemplatePart<T>],
    f: &mut impl FnMut(&'a Expr<T>) -> R,
) {
    for part in parts {
        if let TemplatePart::Expr(e) = part {
            walk_expr(e, f);
        }
    }
}

/// Walk only the children of an expression (not the expression itself).
pub fn walk_expr_children<'a, T, R: WalkDecision>(
    expr: &'a Expr<T>,
    f: &mut impl FnMut(&'a Expr<T>) -> R,
) {
    match &expr.kind {
        ExprKind::While { condition, body } => {
            walk_expr(condition, f);
            walk_expr(body, f);
        }
        ExprKind::Loop { body } => walk_expr(body, f),
        ExprKind::Break(value) => {
            if let Some(value) = value {
                walk_expr(value, f);
            }
        }
        ExprKind::Continue => {}
        ExprKind::For { iterable, body, .. } => {
            walk_expr(iterable, f);
            walk_expr(body, f);
        }
        ExprKind::Try {
            body,
            catch,
            finally,
        } => {
            walk_expr(body, f);
            if let Some((_, handler)) = catch {
                walk_expr(handler, f);
            }
            if let Some(cleanup) = finally {
                walk_expr(cleanup, f);
            }
        }
        ExprKind::Binary { left, right, .. } | ExprKind::Pipe { left, right } => {
            walk_expr(left, f);
            walk_expr(right, f);
        }
        ExprKind::Unary { operand, .. } => walk_expr(operand, f),
        ExprKind::Call { callee, args, .. } => {
            walk_expr(callee, f);
            walk_args(args, f);
        }
        ExprKind::Construct { args, spread, .. } => {
            if let Some(s) = spread {
                walk_expr(s, f);
            }
            walk_args(args, f);
        }
        ExprKind::Member { object, .. } => walk_expr(object, f),
        ExprKind::Index { object, index } => {
            walk_expr(object, f);
            walk_expr(index, f);
        }
        ExprKind::Arrow { body, .. } => walk_expr(body, f),
        ExprKind::If {
            branches,
            otherwise,
        } => {
            for branch in branches {
                walk_expr(&branch.condition, f);
                walk_expr(&branch.body, f);
            }
            walk_expr(otherwise, f);
        }
        ExprKind::Match { subject, arms } => {
            walk_expr(subject, f);
            for arm in arms {
                walk_expr(&arm.body, f);
                if let Some(guard) = &arm.guard {
                    walk_expr(guard, f);
                }
            }
        }
        ExprKind::Unwrap(inner)
        | ExprKind::Value(inner)
        | ExprKind::Grouped(inner)
        | ExprKind::Spread(inner) => walk_expr(inner, f),
        ExprKind::Throw(value) | ExprKind::Parse { value, .. } => walk_expr(value, f),
        ExprKind::Mock { overrides, .. } => walk_args(overrides, f),
        ExprKind::Block(items) | ExprKind::Collect(items) => {
            for item in items {
                walk_item(item, f);
            }
        }
        ExprKind::Jsx(element) => walk_jsx_children(element, f),
        ExprKind::Array(elems) | ExprKind::Tuple(elems) => {
            for e in elems {
                walk_expr(e, f);
            }
        }
        ExprKind::Object(fields) => {
            for (_, e) in fields {
                walk_expr(e, f);
            }
        }
        ExprKind::TemplateLiteral(parts) => walk_template_parts(parts, f),
        ExprKind::TaggedTemplate { tag, parts } => {
            walk_expr(tag, f);
            walk_template_parts(parts, f);
        }
        ExprKind::DotShorthand { predicate, .. } => {
            if let Some((_, rhs)) = predicate {
                walk_expr(rhs, f);
            }
        }
        ExprKind::Number(_)
        | ExprKind::String(_)
        | ExprKind::Bool(_)
        | ExprKind::Identifier(_)
        | ExprKind::Placeholder
        | ExprKind::Clear
        | ExprKind::Unchanged
        | ExprKind::Todo
        | ExprKind::Unreachable
        | ExprKind::Null
        | ExprKind::Unit
        | ExprKind::Invalid => {}
    }
}

fn walk_function<'a, T, R: WalkDecision>(
    function: &'a FunctionDecl<T>,
    f: &mut impl FnMut(&'a Expr<T>) -> R,
) {
    for clause in &function.contracts {
        walk_expr(&clause.condition, f);
    }
    walk_expr(&function.body, f);
    for param in &function.params {
        if let Some(default) = &param.default {
            walk_expr(default, f);
        }
    }
}

pub fn walk_item<'a, T, R: WalkDecision>(item: &'a Item<T>, f: &mut impl FnMut(&'a Expr<T>) -> R) {
    match &item.kind {
        ItemKind::Const(decl) => {
            walk_expr(&decl.value, f);
        }
        ItemKind::Function(decl) => walk_function(decl, f),
        ItemKind::ForBlock(block) => {
            for func in &block.functions {
                walk_function(func, f);
            }
        }
        ItemKind::TestBlock(test) => {
            for stmt in &test.body {
                match stmt {
                    TestStatement::Assert(expr, _) | TestStatement::Expr(expr) => {
                        walk_expr(expr, f)
                    }
                    TestStatement::Let(decl, _) => walk_expr(&decl.value, f),
                }
            }
        }
        ItemKind::TypeDecl(decl) => {
            for validator in &decl.attrs.validators {
                walk_expr(&validator.predicate, f);
            }
        }
        ItemKind::Expr(expr) => walk_expr(expr, f),
        ItemKind::Assign { place, value, .. } => {
            if let Some(place) = place {
                walk_expr(place, f);
            }
            walk_expr(value, f);
        }
        _ => {}
    }
}

fn walk_jsx_children<'a, T, R: WalkDecision>(
    element: &'a JsxElement<T>,
    f: &mut impl FnMut(&'a Expr<T>) -> R,
) {
    match &element.kind {
        JsxElementKind::Element {
            props, children, ..
        } => {
            for prop in props {
                match prop {
                    JsxProp::Named { value, .. } => {
                        if let Some(value) = value {
                            walk_expr(value, f);
                        }
                    }
                    JsxProp::Spread { expr, .. } => {
                        walk_expr(expr, f);
                    }
                }
            }
            for child in children {
                match child {
                    JsxChild::Expr(e) => {
                        walk_expr(e, f);
                    }
                    JsxChild::Element(el) => walk_jsx_children(el, f),
                    JsxChild::Text(_) => {}
                }
            }
        }
        JsxElementKind::Fragment { children } => {
            for child in children {
                match child {
                    JsxChild::Expr(e) => {
                        walk_expr(e, f);
                    }
                    JsxChild::Element(el) => walk_jsx_children(el, f),
                    JsxChild::Text(_) => {}
                }
            }
        }
    }
}

fn walk_jsx_mut<T, R: WalkDecision>(
    element: &mut JsxElement<T>,
    f: &mut impl FnMut(&mut Expr<T>) -> R,
) {
    if let JsxElementKind::Element { props, .. } = &mut element.kind {
        for prop in props {
            match prop {
                JsxProp::Named { value, .. } => {
                    if let Some(value) = value {
                        walk_expr_mut(value, f);
                    }
                }
                JsxProp::Spread { expr, .. } => {
                    walk_expr_mut(expr, f);
                }
            }
        }
    }
    let children = match &mut element.kind {
        JsxElementKind::Element { children, .. } | JsxElementKind::Fragment { children } => {
            children
        }
    };
    for child in children {
        match child {
            JsxChild::Element(el) => walk_jsx_mut(el, f),
            JsxChild::Expr(e) => walk_expr_mut(e, f),
            JsxChild::Text(_) => {}
        }
    }
}
