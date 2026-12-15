//! Direct named calls with representable input expressions. Decide eligibility
//! for the entire file first: mixing partial evidence from two engines can
//! accidentally give every use of a generic the first call's result.
use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::ops::Range;
use std::path::Path;

use crate::diagnostic::Diagnostic;
use crate::interop::{DtsExport, FunctionParam, ObjectField, TsType, native::Project, packages};
use crate::lexer::span::Span;
use crate::parser::ast::{Arg, Expr, ExprId, ExprKind, ItemKind, Program};
use crate::resolve::{ImportSource, ResolvedImports, TsconfigPaths, classify_import};
use crate::walk::walk_item;

use super::TsrsResult;
use super::probe_gen::{type_decl_to_ts, type_expr_to_ts};

struct Call<'a> {
    module: &'a str,
    export: &'a str,
    callee: ExprId,
    member: Option<String>,
    span: Span,
    result: usize,
    args: Vec<Cursor>,
}

enum Cursor {
    Value(usize),
    Callback(Vec<usize>, usize),
}

impl Cursor {
    fn project(&self, snapshot: &crate::interop::native::Snapshot<'_>) -> Result<TsType, String> {
        let query = |at| snapshot.type_at(at)?.project();
        match self {
            Self::Value(at) => query(*at),
            Self::Callback(inputs, body) => {
                let mut params = Vec::with_capacity(inputs.len());
                for &at in inputs {
                    params.push(FunctionParam {
                        ty: query(at)?,
                        optional: false,
                    });
                }
                Ok(TsType::Function {
                    params,
                    return_type: Box::new(query(*body)?),
                })
            }
        }
    }
}

#[derive(Default)]
struct Plan<'a> {
    source: String,
    regions: Vec<(Range<usize>, Span)>,
    calls: Vec<Call<'a>>,
}

pub(super) fn resolve(
    root: &Path,
    program: &Program,
    resolved: &HashMap<String, ResolvedImports>,
    dir: &Path,
    paths: &TsconfigPaths,
) -> Option<TsrsResult> {
    let mut imports = HashMap::new();
    let mut plan = Plan::default();
    for item in &program.items {
        let ItemKind::Import(decl) = &item.kind else {
            continue;
        };
        if resolved.contains_key(&decl.source)
            || matches!(
                classify_import(dir, &decl.source, paths),
                ImportSource::Floe(_)
            )
        {
            continue;
        }
        if decl.default_import.is_some()
            || !decl.for_specifiers.is_empty()
            || decl.specifiers.is_empty()
        {
            return None;
        }
        for spec in &decl.specifiers {
            let local = spec.alias.as_ref().unwrap_or(&spec.name);
            if imports
                .insert(local.as_str(), (decl.source.as_str(), spec.name.as_str()))
                .is_some()
            {
                return None;
            }
            let start = plan.source.len();
            writeln!(
                plan.source,
                "import {{ {} as {local} }} from {};",
                spec.name,
                serde_json::Value::from(decl.source.as_str())
            )
            .ok()?;
            plan.regions.push((start..plan.source.len(), spec.span));
        }
    }
    if imports.is_empty() {
        return None;
    }
    plan.source
        .push_str("type FloeOption<T> = T | null | undefined;\n");
    let mut references = HashSet::new();
    let mut unused: HashSet<_> = imports.keys().copied().collect();
    for (index, item) in program.items.iter().enumerate() {
        if let ItemKind::TypeDecl(decl) = &item.kind {
            plan.source.push_str(&type_decl_to_ts(decl));
            plan.source.push('\n');
            continue;
        }
        let mut valid = true;
        let mut scope = Vec::new();
        let mut opened = false;
        walk_item(item, &mut |expr| {
            if let ExprKind::Identifier(name) = &expr.kind
                && imports.contains_key(name.as_str())
            {
                references.insert(expr.id);
            }
            let ExprKind::Call {
                callee,
                args,
                type_args,
            } = &expr.kind
            else {
                return;
            };
            let (binding, member) = match &callee.kind {
                ExprKind::Member { object, field } => (object.as_ref(), Some(field)),
                _ => (callee.as_ref(), None),
            };
            let ExprKind::Identifier(name) = &binding.kind else {
                return;
            };
            let Some(&(module, export)) = imports.get(name.as_str()) else {
                return;
            };
            if !opened {
                let ItemKind::Function(function) = &item.kind else {
                    valid = false;
                    return;
                };
                if !function.type_params.is_empty() {
                    valid = false;
                    return;
                }
                let _ = write!(plan.source, "function $scope{index}(");
                for param in &function.params {
                    let Some(annotation) = &param.type_ann else {
                        valid = false;
                        return;
                    };
                    if param.destructure.is_some() || imports.contains_key(param.name.as_str()) {
                        valid = false;
                        return;
                    }
                    let _ = write!(
                        plan.source,
                        "{}:{},",
                        param.name,
                        type_expr_to_ts(annotation)
                    );
                    scope.push(param.name.as_str());
                }
                plan.source.push_str("){\n");
                opened = true;
            }
            unused.remove(name.as_str());
            let start = plan.source.len();
            plan.source.push_str("const ");
            let result = plan.source.len();
            let _ = write!(plan.source, "$result{} = {name}", callee.id.0);
            if let Some(field) = member {
                plan.source.push('.');
                plan.source.push_str(field);
            }
            if !type_args.is_empty() {
                plan.source.push('<');
                for t in type_args {
                    plan.source.push_str(&type_expr_to_ts(t));
                    plan.source.push(',');
                }
                plan.source.pop();
                plan.source.push('>');
            }
            plan.source.push('(');
            let mut offsets = Vec::new();
            let mut compounds = Vec::new();
            for arg in args {
                let Arg::Positional(arg) = arg else {
                    valid = false;
                    return;
                };
                let offset = plan.source.len();
                let Some(at) = render(&mut plan.source, arg, &scope) else {
                    valid = false;
                    return;
                };
                if matches!(
                    arg.kind,
                    ExprKind::Array(_) | ExprKind::Object(_) | ExprKind::Binary { .. }
                ) {
                    compounds.push((offsets.len(), offset..plan.source.len()));
                }
                offsets.push(at);
                plan.regions.push((offset..plan.source.len(), arg.span));
                plan.source.push(',');
            }
            plan.source.push_str(");\n");
            // Punctuation is not a queryable TS identifier. Keep the original
            // literal in its contextual position (including excess-property
            // checks), and bind only compound inputs for structural projection.
            for (index, range) in compounds {
                plan.source.push_str("const ");
                offsets[index] = Cursor::Value(plan.source.len());
                let _ = write!(plan.source, "$input{}_{index} = ", callee.id.0);
                plan.source.extend_from_within(range);
                plan.source.push_str(";\n");
            }
            plan.regions.push((start..plan.source.len(), expr.span));
            plan.calls.push(Call {
                module,
                export,
                callee: binding.id,
                member: member.cloned(),
                span: expr.span,
                result,
                args: offsets,
            });
        });
        if !valid {
            return None;
        }
        if opened {
            plan.source.push_str("}\n");
        }
    }
    if !unused.is_empty()
        || plan.calls.len() != references.len()
        || !plan.calls.iter().all(|c| references.contains(&c.callee))
    {
        return None;
    }
    let mut result = TsrsResult::default();
    if let Err((span, message)) = plan.run(root, dir, &mut result) {
        result.exports.clear();
        result.calls.clear();
        result
            .diagnostics
            .push(Diagnostic::error(message, span).with_code("E059"));
    }
    if result
        .diagnostics
        .iter()
        .any(|d| d.code.as_deref() == Some("TS2307"))
    {
        result.missing_npm_packages =
            packages::find_missing_packages(program, resolved, paths, dir, root);
    }
    Some(result)
}

impl Plan<'_> {
    fn run(&self, root: &Path, dir: &Path, result: &mut TsrsResult) -> Result<(), (Span, String)> {
        let fallback = self.calls[0].span;
        let file = dir.join(".floe-foreign.ts");
        let mut project = Project::open(root).map_err(|e| (fallback, e))?;
        let snapshot = project
            .snapshot(&file, &self.source)
            .map_err(|e| (fallback, e))?;
        for problem in snapshot.diagnostics().map_err(|e| (fallback, e))? {
            let span = self
                .regions
                .iter()
                .find(|(r, _)| r.contains(&problem.start))
                .map_or(fallback, |(_, s)| *s);
            let message = if problem.code == 2591 {
                problem.message.replace("npm i --save-dev", "bun add --dev")
            } else {
                problem.message
            };
            result
                .diagnostics
                .push(Diagnostic::error(message, span).with_code(format!("TS{}", problem.code)));
        }
        if !result.diagnostics.is_empty() {
            return Ok(());
        }
        for call in &self.calls {
            let return_type = Box::new(
                Cursor::Value(call.result)
                    .project(&snapshot)
                    .map_err(|e| (call.span, e))?,
            );
            let mut params = Vec::with_capacity(call.args.len());
            for arg in &call.args {
                params.push(FunctionParam {
                    ty: arg.project(&snapshot).map_err(|e| (call.span, e))?,
                    optional: false,
                });
            }
            let ts_type = TsType::Function {
                params,
                return_type,
            };
            // Only project the requested namespace member, not the entire
            // package (which can be recursive or contain unrelated overloads).
            let ts_type = if let Some(name) = &call.member {
                TsType::Object(vec![ObjectField {
                    name: name.clone(),
                    ty: ts_type,
                    optional: false,
                }])
            } else {
                ts_type
            };
            let exports = result.exports.entry(call.module.into()).or_default();
            if !exports.iter().any(|e| e.name == call.export) {
                exports.push(DtsExport {
                    name: call.export.into(),
                    ts_type: ts_type.clone(),
                });
            }
            result.calls.insert(call.callee, ts_type);
        }
        Ok(())
    }
}

// Return the cursor where TSRS can inspect the expression's contextual type.
fn render(out: &mut String, expr: &Expr, scope: &[&str]) -> Option<Cursor> {
    let mut at = out.len();
    match &expr.kind {
        ExprKind::Identifier(name) if scope.contains(&name.as_str()) => out.push_str(name),
        ExprKind::Number(n) => out.push_str(n),
        ExprKind::String(s) => out.push_str(&serde_json::to_string(s).ok()?),
        ExprKind::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        ExprKind::Member { object, field } => {
            render(out, object, scope)?;
            out.push('.');
            at = out.len();
            out.push_str(field);
        }
        ExprKind::Binary { left, op, right } => {
            out.push('(');
            render(out, left, scope)?;
            write!(out, " {} ", crate::codegen::binop_str(*op)).ok()?;
            render(out, right, scope)?;
            out.push(')');
        }
        ExprKind::Array(elements) => {
            out.push('[');
            for e in elements {
                render(out, e, scope)?;
                out.push(',');
            }
            out.push(']');
        }
        ExprKind::Object(fields) => {
            out.push('{');
            for (key, e) in fields {
                write!(out, "{}:", serde_json::to_string(key).ok()?).ok()?;
                render(out, e, scope)?;
                out.push(',');
            }
            out.push('}');
        }
        ExprKind::Arrow {
            async_fn: false,
            params,
            body,
        } => {
            let mut inner = scope.to_vec();
            let mut inputs = Vec::with_capacity(params.len());
            out.push('(');
            for p in params {
                if p.default.is_some() || p.destructure.is_some() {
                    return None;
                }
                inner.push(&p.name);
                inputs.push(out.len());
                out.push_str(&p.name);
                if let Some(ty) = &p.type_ann {
                    out.push(':');
                    out.push_str(&type_expr_to_ts(ty));
                }
                out.push(',');
            }
            out.push(')');
            out.push_str("=>{const ");
            let result = out.len();
            out.push_str("$body = ");
            render(out, body, &inner)?;
            out.push_str(";return $body;}");
            return Some(Cursor::Callback(inputs, result));
        }
        _ => return None,
    }
    Some(Cursor::Value(at))
}
