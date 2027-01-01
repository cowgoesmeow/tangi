use std::collections::HashSet;

use crate::parser::ast::{
    ConstBinding, ExprKind, ItemKind, ParamDestructure, Pattern, PatternKind, RecordEntry,
    StringPatternSegment, TestStatement, TypeDef, TypedExpr, TypedItem, TypedParam, TypedProgram,
};

// Reserve the compiler's identifier namespace across the entire file, including
// nested scopes. A capture can be hoisted above a local declaration or parameter.
// Ordinary user names cannot collide with captures, so do not allocate for them.
pub(crate) fn reserved_names(program: &TypedProgram) -> HashSet<String> {
    let mut names = HashSet::new();
    for item in &program.items {
        item_bindings(item, &mut names);
        crate::walk::walk_item(item, &mut |expr| expression_bindings(expr, &mut names));
    }
    names
}

fn reserve(name: &str, names: &mut HashSet<String>) {
    if (name.starts_with('$')
        || name.starts_with("_$discard")
        || matches!(name, "globalThis" | "Promise" | "__v"))
        && !names.contains(name)
    {
        names.insert(name.to_owned());
    }
}

fn binding(binding: &ConstBinding, names: &mut HashSet<String>) {
    match binding {
        ConstBinding::Name(name) => reserve(name, names),
        ConstBinding::Object(fields) => {
            for field in fields {
                reserve(field.bound_name(), names);
            }
        }
        ConstBinding::Tuple(fields) => {
            for name in fields {
                reserve(name, names);
            }
        }
    }
}

fn parameters(params: &[TypedParam], names: &mut HashSet<String>) {
    for param in params {
        reserve(&param.name, names);
        match &param.destructure {
            Some(ParamDestructure::Object(fields)) => {
                for field in fields {
                    reserve(field.bound_name(), names);
                }
            }
            Some(ParamDestructure::Array(fields)) => {
                for name in fields {
                    reserve(name, names);
                }
            }
            None => {}
        }
        if let Some(default) = &param.default {
            crate::walk::walk_expr(default, &mut |expr| expression_bindings(expr, names));
        }
    }
}

fn item_bindings(item: &TypedItem, names: &mut HashSet<String>) {
    match &item.kind {
        ItemKind::Const(decl) => binding(&decl.binding, names),
        ItemKind::Function(decl) => {
            reserve(&decl.name, names);
            parameters(&decl.params, names);
        }
        ItemKind::Import(decl) => {
            if let Some(name) = &decl.default_import {
                reserve(name, names);
            }
            for spec in &decl.specifiers {
                reserve(spec.alias.as_deref().unwrap_or(&spec.name), names);
            }
        }
        ItemKind::ForBlock(block) => {
            for function in &block.functions {
                reserve(&function.name, names);
                parameters(&function.params, names);
            }
        }
        ItemKind::TypeDecl(decl) => {
            reserve(&decl.name, names);
            if let TypeDef::Record(entries) = &decl.def {
                for entry in entries {
                    if let RecordEntry::Field(field) = entry
                        && let Some(default) = &field.default
                    {
                        crate::walk::walk_expr(default, &mut |expr| {
                            expression_bindings(expr, names)
                        });
                    }
                }
            }
        }
        ItemKind::TestBlock(test) => {
            parameters(&test.params, names);
            for statement in &test.body {
                if let TestStatement::Let(decl, _) = statement {
                    binding(&decl.binding, names);
                }
            }
        }
        ItemKind::ReExport(_)
        | ItemKind::DefaultExport(_)
        | ItemKind::TraitDecl(_)
        | ItemKind::Expr(_)
        | ItemKind::Assign { .. } => {}
    }
}

fn expression_bindings(expr: &TypedExpr, names: &mut HashSet<String>) {
    match &expr.kind {
        ExprKind::Identifier(name) => reserve(name, names),
        ExprKind::Arrow { params, .. } => parameters(params, names),
        ExprKind::For { bindings, .. } => {
            for name in bindings {
                reserve(name, names);
            }
        }
        ExprKind::Block(items) | ExprKind::Collect(items) => {
            for item in items {
                item_bindings(item, names);
            }
        }
        ExprKind::Match { arms, .. } => {
            for arm in arms {
                pattern_bindings(&arm.pattern, names);
            }
        }
        _ => {}
    }
}

fn pattern_bindings(pattern: &Pattern, names: &mut HashSet<String>) {
    match &pattern.kind {
        PatternKind::Binding(name) => reserve(name, names),
        PatternKind::Variant { fields, .. } => {
            for (_, _, pattern) in fields.entries() {
                pattern_bindings(pattern, names);
            }
        }
        PatternKind::Record { fields } => {
            for (_, pattern) in fields {
                pattern_bindings(pattern, names);
            }
        }
        PatternKind::Tuple(patterns) => {
            for pattern in patterns {
                pattern_bindings(pattern, names);
            }
        }
        PatternKind::Array { elements, rest } => {
            for pattern in elements {
                pattern_bindings(pattern, names);
            }
            if let Some(name) = rest {
                reserve(name, names);
            }
        }
        PatternKind::StringPattern { segments } => {
            for segment in segments {
                if let StringPatternSegment::Capture(name) = segment {
                    reserve(name, names);
                }
            }
        }
        PatternKind::Literal(_) | PatternKind::Range { .. } | PatternKind::Wildcard => {}
    }
}
