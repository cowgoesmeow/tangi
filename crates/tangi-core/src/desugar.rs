//! Desugar pass: transforms high-level AST constructs into simpler equivalents.
//!
//! Runs after the checker and before codegen. Each transform replaces a
//! language-level construct with lower-level AST nodes that codegen can
//! emit without needing semantic knowledge.
//!
//! Current transforms:
//! - `Some(x)` (Construct) → `x` (identity — Option is `T | undefined`)
//! - `None` (Construct or Identifier) → `Identifier("undefined")`
//! - Record constructors with omitted default fields → args filled in
//!
//! A transform that splices a copy of a declared default stamps
//! `ExprId::SYNTHETIC` on every node of the copy. The id keys the
//! checker's three maps, and the declaration can come from another file,
//! where the same number names a different expression (#1533).

use std::collections::HashMap;

use crate::parser::ast::{Arg, Expr, ExprId, ExprKind, ItemKind, Program, TypeDef};
use crate::resolve::ResolvedImports;
use crate::walk;
mod default_uses;
pub(crate) use default_uses::imported_default_uses;

fn default_type_defs(
    program: &Program,
    resolved: &HashMap<String, ResolvedImports>,
) -> HashMap<String, (Vec<String>, TypeDef)> {
    let mut type_defs: HashMap<String, (Vec<String>, TypeDef)> = HashMap::new();
    for item in &program.items {
        if let ItemKind::TypeDecl(decl) = &item.kind {
            type_defs.insert(
                decl.name.clone(),
                (decl.type_params.clone(), decl.def.clone()),
            );
        }
    }
    for imports in resolved.values() {
        for decl in &imports.type_decls {
            type_defs
                .entry(decl.name.clone())
                .or_insert_with(|| (decl.type_params.clone(), decl.def.clone()));
        }
    }
    for item in &program.items {
        let ItemKind::Import(import) = &item.kind else {
            continue;
        };
        let Some(module) = resolved.get(&import.source) else {
            continue;
        };
        for spec in &import.specifiers {
            if let Some(decl) = module.record_bindings.get(&spec.name).or_else(|| {
                module
                    .type_decls
                    .iter()
                    .rev()
                    .find(|decl| decl.exported && decl.name == spec.name)
            }) {
                type_defs.insert(
                    spec.alias.as_ref().unwrap_or(&spec.name).clone(),
                    (
                        decl.type_params.clone(),
                        imported_defaults(decl, spec.alias.as_ref().unwrap_or(&spec.name), module),
                    ),
                );
            }
        }
    }
    type_defs
}

/// Run the desugar pass over a program, transforming it in place.
pub fn desugar_program(program: &mut Program, resolved: &HashMap<String, ResolvedImports>) {
    let type_defs = default_type_defs(program, resolved);

    let resolution = program.resolution.clone();
    let mut expandable = HashMap::new();
    let mut desugar = |expr: &mut Expr| {
        if let ExprKind::Construct { type_name, .. } = &expr.kind
            && !*expandable.entry(type_name.clone()).or_insert_with(|| {
                crate::record_resolution::validate_default_initializers(type_name, |name| {
                    type_defs.get(name).cloned()
                })
                .is_ok()
            })
        {
            return false;
        }
        desugar_expr(expr, &resolution);
        expand_construct_defaults(expr, &type_defs, &resolution);
        true
    };
    walk::walk_program_mut(program, &mut desugar);
    for item in &mut program.items {
        let ItemKind::TypeDecl(decl) = &mut item.kind else {
            continue;
        };
        match &mut decl.def {
            TypeDef::Record(entries) => {
                for entry in entries {
                    if let crate::parser::ast::RecordEntry::Field(field) = entry
                        && let Some(value) = &mut field.default
                    {
                        walk::walk_expr_mut(value, &mut desugar);
                    }
                }
            }
            TypeDef::Alias(ty) => desugar_alias_defaults(ty, &mut desugar),
            TypeDef::Union(_) | TypeDef::StringLiteralUnion(_) => {}
        }
    }
}

fn desugar_alias_defaults(
    ty: &mut crate::parser::ast::TypeExpr,
    desugar: &mut impl FnMut(&mut Expr) -> bool,
) {
    use crate::parser::ast::TypeExprKind;
    match &mut ty.kind {
        TypeExprKind::Record(fields) => {
            for field in fields {
                if let Some(value) = &mut field.default {
                    walk::walk_expr_mut(value, desugar);
                }
            }
        }
        TypeExprKind::Intersection(parts) => {
            for part in parts {
                desugar_alias_defaults(part, desugar);
            }
        }
        TypeExprKind::Named { .. }
        | TypeExprKind::Function { .. }
        | TypeExprKind::Array(_)
        | TypeExprKind::Tuple(_)
        | TypeExprKind::TypeOf(_)
        | TypeExprKind::StringLiteral(_) => {}
    }
}

/// Runtime defaults stay in the producer's lexical scope. Only their thunks
/// cross module boundaries; constructing a record still calls them at the
/// original omitted-field position, after explicitly supplied arguments.
pub(crate) fn defaults_name(name: &str) -> String {
    format!("__tangi_defaults${name}")
}

pub(crate) fn has_runtime_defaults(
    decl: &crate::parser::ast::TypeDecl,
    module: &ResolvedImports,
) -> bool {
    producer_fields(decl, module).is_some_and(|fields| {
        fields.iter().any(|field| {
            field
                .default
                .as_ref()
                .is_some_and(|value| !matches!(value.kind, ExprKind::Unchanged))
        })
    })
}

fn producer_fields(
    decl: &crate::parser::ast::TypeDecl,
    module: &ResolvedImports,
) -> Option<Vec<crate::parser::ast::RecordField>> {
    crate::record_resolution::fields(&decl.name, |name| {
        let declaration = if name == decl.name {
            Some(decl)
        } else {
            module
                .type_decls
                .iter()
                .rev()
                .find(|declaration| declaration.name == name)
        }?;
        Some((declaration.type_params.clone(), declaration.def.clone()))
    })
}

pub(crate) fn default_uses_self<T>(value: &crate::parser::ast::Expr<T>) -> bool {
    let mut found = false;
    walk::walk_expr(value, &mut |expr| {
        found |= matches!(&expr.kind, ExprKind::Identifier(name) if name == "self");
    });
    found
}

pub(crate) fn imported_defaults(
    decl: &crate::parser::ast::TypeDecl,
    local: &str,
    module: &ResolvedImports,
) -> TypeDef {
    let Some(mut fields) = producer_fields(decl, module) else {
        return decl.def.clone();
    };
    for field in &mut fields {
        let Some(value) = &mut field.default else {
            continue;
        };
        if matches!(value.kind, ExprKind::Unchanged) {
            continue;
        }
        let span = value.span;
        let args = if default_uses_self(value) {
            vec![Arg::Positional(Expr::synthetic(
                ExprKind::Identifier("self".into()),
                span,
            ))]
        } else {
            vec![]
        };
        *value = Expr::synthetic(
            ExprKind::Call {
                callee: Box::new(Expr::synthetic(
                    ExprKind::Member {
                        object: Box::new(Expr::synthetic(
                            ExprKind::Identifier(defaults_name(local)),
                            span,
                        )),
                        field: field.name.clone(),
                    },
                    span,
                )),
                type_args: vec![],
                args,
            },
            span,
        );
    }
    if matches!(decl.def, TypeDef::Record(_)) {
        TypeDef::Record(
            fields
                .into_iter()
                .map(|field| crate::parser::ast::RecordEntry::Field(Box::new(field)))
                .collect(),
        )
    } else {
        TypeDef::Alias(crate::parser::ast::TypeExpr {
            kind: crate::parser::ast::TypeExprKind::Record(fields),
            span: crate::lexer::span::Span::new(0, 0, 0, 0),
        })
    }
}

/// Desugar is post-order: we need children desugared before transforming
/// the current node. `walk_program_mut` calls us in pre-order, but we
/// only transform leaf-like patterns (Some/None) that don't depend on
/// child desugaring order, so pre-order is safe here.
fn desugar_expr(expr: &mut Expr, resolution: &crate::hir::Resolution) {
    let span = expr.span;
    match &mut expr.kind {
        ExprKind::Call { callee, args, .. }
            if resolution
                .dispatch
                .get(&callee.id)
                .is_some_and(|dispatch| dispatch.receiver_argument)
                && matches!(callee.kind, ExprKind::Member { .. }) =>
        {
            // Preserve the selected callee's identity and move (not copy) its
            // receiver into the ordinary call's first argument position.
            if let ExprKind::Member { object, field } =
                std::mem::replace(&mut callee.kind, ExprKind::Unit)
            {
                callee.kind = ExprKind::Identifier(field);
                args.insert(0, Arg::Positional(*object));
            }
        }
        // Some(x) → x (Option is T | undefined at runtime)
        ExprKind::Construct {
            args, spread: None, ..
        } if matches!(
            resolution.constructors.get(&expr.id),
            Some(crate::hir::Constructor::Some)
        ) && args.len() == 1 =>
        {
            if let Some(Arg::Positional(inner) | Arg::Named { value: inner, .. }) = args.pop() {
                // Take the child's id with its kind. The id keys the type
                // map, so a node that carries the child's kind under the
                // parent's id reads back the `Option<T>` the parent had
                // instead of the `T` the emitted expression really is.
                expr.id = inner.id;
                expr.kind = inner.kind;
                expr.span = inner.span;
            }
        }
        // None → undefined (when used as a construct with no args)
        ExprKind::Construct {
            args, spread: None, ..
        } if matches!(
            resolution.constructors.get(&expr.id),
            Some(crate::hir::Constructor::None)
        ) && args.is_empty() =>
        {
            expr.kind = ExprKind::Identifier("undefined".to_string());
        }
        // None → undefined (when used as a bare identifier)
        ExprKind::Identifier(_)
            if matches!(
                resolution.constructors.get(&expr.id),
                Some(crate::hir::Constructor::None)
            ) =>
        {
            expr.kind = ExprKind::Identifier("undefined".to_string());
        }
        // Value(x) → x (Settable wraps value directly)
        ExprKind::Value(inner) => {
            let inner = std::mem::replace(inner.as_mut(), Expr::synthetic(ExprKind::Unit, span));
            expr.id = inner.id;
            expr.kind = inner.kind;
            expr.span = inner.span;
        }
        // Clear → null
        ExprKind::Clear => {
            expr.kind = ExprKind::Identifier("null".to_string());
        }
        // `None` and `Clear` keep their ids on purpose. The id still names
        // the same source expression, and the type the checker gave it is
        // still the right one for the node. `Clear` also needs it:
        // `attach_types` reads `shadowed_keyword_exprs` by id and rewrites
        // a shadowed `Clear` back into the local binding it names, which a
        // synthetic id would throw away.
        // Unchanged is NOT desugared — codegen omits it only for defaulted fields.
        // Ok/Err are now regular Construct expressions — codegen handles them
        // in the Construct branch (emitting `as const` for TS discriminated unions).
        _ => {}
    }
}

/// Stamp `ExprId::SYNTHETIC` on every node of a default expression that
/// a transform splices into the tree.
///
/// A default lives in a declaration, and the declaration can come from
/// another file (`resolve.rs` hands desugar the imported `TypeDecl`s and
/// `FunctionDecl`s). Its nodes carry the ids that file's `ExprIdGen`
/// handed out, and those ids mean something else in this file:
/// `attach_types` reads `ExprTypeMap`, `invalid_exprs` and
/// `shadowed_keyword_exprs` by id, so a foreign default takes this
/// file's answer for the same number. A default declared in this file
/// duplicates an id instead, which is benign but breaks the "one id, one
/// expression" rule the type map depends on.
///
/// `SYNTHETIC` is absent from all three maps, so a stamped node reads
/// back the `UNKNOWN` sentinel and keeps its own kind. It costs the
/// spliced copy its type; see the module tests.
fn stamp_synthetic(expr: &mut Expr) {
    walk::walk_expr_mut(expr, &mut |e| e.id = ExprId::SYNTHETIC);
}

fn omitted_default(field: &crate::parser::ast::RecordField, args: &[Arg]) -> bool {
    field.default.is_some()
        && !args
            .iter()
            .any(|arg| matches!(arg, Arg::Named { label, .. } if label == &field.name))
}

/// For record constructors with omitted fields that have defaults,
/// splice the default expressions into the arg list so codegen emits them.
/// Skipped when a spread is present — the spread provides all fields.
fn expand_construct_defaults(
    expr: &mut Expr,
    type_defs: &HashMap<String, (Vec<String>, TypeDef)>,
    resolution: &crate::hir::Resolution,
) {
    if matches!(resolution.constructors.get(&expr.id),
        Some(crate::hir::Constructor::Record { factory: Some(factory), .. }) if resolution.constructor_factories.contains(factory))
    {
        return;
    }
    let ExprKind::Construct {
        type_name,
        spread,
        args,
        ..
    } = &mut expr.kind
    else {
        return;
    };

    if spread.is_some() {
        return;
    }

    let Some(fields) = crate::record_resolution::fields_for_emission(type_name, |name| {
        type_defs.get(name).cloned()
    }) else {
        return;
    };

    let defaults: Vec<Arg> = fields
        .iter()
        .filter(|field| omitted_default(field, args))
        .map(|f| {
            let mut value = f.default.clone().unwrap();
            // Resolve producer-local syntax while its original ids still name
            // the defining expressions, then discard those ids on the copy.
            walk::walk_expr_mut(&mut value, &mut |expr| {
                desugar_expr(expr, resolution);
                expand_construct_defaults(expr, type_defs, resolution);
            });
            stamp_synthetic(&mut value);

            Arg::Named {
                label: f.name.clone(),
                value,
            }
        })
        .collect();

    args.extend(defaults);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checker::{Checker, lower_to_typed};
    use crate::codegen::Codegen;
    use crate::parser::Parser;
    use crate::parser::ast::ExprId;

    fn parse(source: &str) -> Program {
        Parser::new(source).parse_program().unwrap_or_else(|errs| {
            panic!(
                "parse failed:\n{}",
                errs.iter()
                    .map(std::string::ToString::to_string)
                    .collect::<Vec<_>>()
                    .join("\n")
            )
        })
    }

    /// Build what `resolve.rs` hands desugar for `import ... from "./dep"`.
    /// Every declaration keeps the ids `dep`'s own `ExprIdGen` gave it,
    /// and those ids start at 0 again, the same as this file's.
    fn imports_from(dep: &str) -> HashMap<String, ResolvedImports> {
        let mut imports = ResolvedImports::default();
        for item in parse(dep).items {
            match item.kind {
                ItemKind::TypeDecl(decl) => imports.type_decls.push(decl),
                ItemKind::Function(decl) => imports.function_decls.push((&decl).into()),
                _ => {}
            }
        }

        HashMap::from([("./dep".to_string(), imports)])
    }

    /// Run the production pipeline over `main`: check, desugar, attach
    /// types, emit TypeScript. `lower_to_typed` is the same call the CLI
    /// and the LSP make.
    fn emit_with_dep(main: &str, dep: &str) -> String {
        let resolved = imports_from(dep);
        let program = parse(main);
        let (_diags, expr_types, invalid, shadowed) =
            Checker::with_imports(resolved.clone()).check_full(&program);
        let typed = lower_to_typed(program, &expr_types, &invalid, &shadowed, &resolved);

        Codegen::with_imports(&resolved)
            .preview_lowering(&typed)
            .code
            .trim()
            .to_string()
    }

    /// Desugar over one file, with no imports.
    fn desugar(source: &str) -> Program {
        let mut program = parse(source);
        let (_, expr_types, _, _) = Checker::new().check_full(&program);
        program.resolution = std::sync::Arc::new(expr_types.resolution().clone());
        desugar_program(&mut program, &HashMap::new());

        program
    }

    // ── #1533: a spliced default carries no foreign id ──────────────

    #[test]
    fn a_foreign_parameter_default_keeps_its_own_value_when_an_id_collides() {
        // Same collision through `reorder_call_named_args`: `222` is
        // `ExprId(3)` in dep, and main's `Unchanged` is `ExprId(3)`.
        let out = emit_with_dep(
            r#"
import { h } from "./dep"
export fn f(): number { const unchanged = 7  const p1 = 1  const p2 = 2  Unchanged }
export fn g(): number { h(a: 9) }
"#,
            r#"
export fn pad(x: number = 1): number { x }
export fn h(a: number, b: number = 222): number { a + b }
"#,
        );
        assert!(
            out.contains("return h(9, undefined);"),
            "the imported function must evaluate its own default, got:\n{out}"
        );
    }

    #[test]
    fn every_node_of_a_spliced_default_is_synthetic() {
        let mut program = parse(
            r#"
import { Cfg } from "./dep"
export fn g(): Cfg { Cfg { a: 9 } }
"#,
        );
        let resolved = imports_from("export struct Cfg { a: number = 1, b: number = 2 + 3 }");
        desugar_program(&mut program, &resolved);

        let mut spliced = Vec::new();
        walk::walk_program_mut(&mut program, &mut |expr| {
            if let ExprKind::Construct { args, .. } = &expr.kind {
                for arg in args {
                    if let Arg::Named { label, value } = arg
                        && label == "b"
                    {
                        walk::walk_expr(value, &mut |e: &Expr| spliced.push(e.id));
                    }
                }
            }
        });
        assert_eq!(spliced.len(), 3, "expected `2 + 3` and its two operands");
        assert!(
            spliced.iter().all(|id| *id == ExprId::SYNTHETIC),
            "every spliced node needs the synthetic id, got {spliced:?}"
        );
    }

    #[test]
    fn some_hands_its_id_to_the_expression_it_unwraps() {
        let program = desugar("export fn f(x: number): Option<number> { Some(x) }");
        let mut ids = Vec::new();
        crate::walk::walk_program(&program, &mut |e: &Expr| {
            if matches!(&e.kind, ExprKind::Identifier(n) if n == "x") {
                ids.push(e.id);
            }
        });
        assert_eq!(ids.len(), 1, "expected one `x`, got {ids:?}");
        assert_ne!(
            ids[0],
            ExprId::SYNTHETIC,
            "the unwrapped node keeps the id the checker typed"
        );
    }

    #[test]
    fn a_shadowed_clear_keyword_survives_desugar() {
        // Desugar rewrites `Clear` to `null` without knowing about
        // shadowing, and `attach_types` puts the binding back by id.
        // A synthetic id here would emit `null` for a name the user
        // wrote, so `Clear` keeps its id.
        let out = emit_with_dep(
            "export fn f(): number { const Clear = 7  Clear }",
            "export struct Unused { a: number = 1 }",
        );
        assert!(
            out.contains("return Clear;"),
            "expected the shadowed binding, got:\n{out}"
        );
    }
}
