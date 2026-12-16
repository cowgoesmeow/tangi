//! Direct named calls with representable input expressions. Decide eligibility
//! for the entire file first: mixing partial evidence from two engines can
//! accidentally give every use of a generic the first call's result.
use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::ops::Range;
use std::path::Path;

use crate::diagnostic::Diagnostic;
use crate::interop::{DtsExport, ObjectField, TsType, native::Project, packages};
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
    end: usize,
}

#[derive(Default)]
struct Plan<'a> {
    source: String,
    regions: Vec<(Range<usize>, Span)>,
    calls: Vec<Call<'a>>,
}

pub(super) fn resolve(
    root: &Path,
    native: &mut Option<Project>,
    program: &Program,
    resolved: &HashMap<String, ResolvedImports>,
    dir: &Path,
    paths: &TsconfigPaths,
) -> Option<TsrsResult> {
    let mut plan = Plan::default();
    let imports = plan.collect_imports(program, resolved, dir, paths)?;
    plan.collect_calls(program, &imports)?;
    let mut result = TsrsResult::default();
    if let Err((span, message)) = plan.run(root, native, dir, &mut result) {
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

type Imports<'a> = HashMap<&'a str, (&'a str, &'a str)>;

impl<'a> Plan<'a> {
    fn collect_imports(
        &mut self,
        program: &'a Program,
        resolved: &HashMap<String, ResolvedImports>,
        dir: &Path,
        paths: &TsconfigPaths,
    ) -> Option<Imports<'a>> {
        let mut imports = HashMap::new();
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
                let start = self.source.len();
                writeln!(
                    self.source,
                    "import {{ {} as {local} }} from {};",
                    spec.name,
                    serde_json::Value::from(decl.source.as_str())
                )
                .ok()?;
                self.regions.push((start..self.source.len(), spec.span));
            }
        }
        (!imports.is_empty()).then_some(imports)
    }

    fn open_scope<'s>(
        &mut self,
        item: &'s ItemKind,
        index: usize,
        imports: &Imports<'_>,
    ) -> Option<Vec<&'s str>> {
        let ItemKind::Function(function) = item else {
            return None;
        };
        if !function.type_params.is_empty() {
            return None;
        }
        let mut scope = Vec::with_capacity(function.params.len());
        write!(self.source, "function $scope{index}(").ok()?;
        for param in &function.params {
            let annotation = param.type_ann.as_ref()?;
            if param.destructure.is_some() || imports.contains_key(param.name.as_str()) {
                return None;
            }
            write!(
                self.source,
                "{}:{},",
                param.name,
                type_expr_to_ts(annotation)
            )
            .ok()?;
            scope.push(param.name.as_str());
        }
        self.source.push_str("){\n");
        Some(scope)
    }

    fn render_arguments(&mut self, args: &[Arg], scope: &[&str]) -> Option<()> {
        self.source.push('(');
        for arg in args {
            let Arg::Positional(arg) = arg else {
                return None;
            };
            let adapt = !matches!(arg.kind, ExprKind::Arrow { .. });
            if adapt {
                self.source.push_str("$out(");
            }
            let offset = self.source.len();
            render(&mut self.source, arg, scope)?;
            self.regions.push((offset..self.source.len(), arg.span));
            if adapt {
                self.source.push(')');
            }
            self.source.push(',');
        }
        self.source.push_str(");\n");
        Some(())
    }

    fn collect_calls(&mut self, program: &Program, imports: &Imports<'a>) -> Option<()> {
        self.source
            .push_str("type FloeOption<T> = T | null | undefined;\n");
        self.source.push_str("type $Present<T> = T extends null | undefined ? never : T extends (...args: never[]) => unknown ? T : T extends object ? { [K in keyof T]: $Present<T[K]> } : T;\ndeclare function $out<T>(value: T): $Present<T>;\n");
        let mut references = HashSet::new();
        let mut unused: HashSet<_> = imports.keys().copied().collect();
        for (index, item) in program.items.iter().enumerate() {
            if let ItemKind::TypeDecl(decl) = &item.kind {
                self.source.push_str(&type_decl_to_ts(decl));
                self.source.push('\n');
                continue;
            }
            let mut valid = true;
            let mut scope = None;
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
                if scope.is_none() {
                    scope = self.open_scope(&item.kind, index, imports);
                }
                let Some(scope) = &scope else {
                    valid = false;
                    return;
                };
                unused.remove(name.as_str());
                let start = self.source.len();
                self.source.push_str("const ");
                let _ = write!(self.source, "$result{} = {name}", callee.id.0);
                if let Some(field) = member {
                    self.source.push('.');
                    self.source.push_str(field);
                }
                if !type_args.is_empty() {
                    self.source.push('<');
                    for t in type_args {
                        self.source.push_str(&type_expr_to_ts(t));
                        self.source.push(',');
                    }
                    self.source.pop();
                    self.source.push('>');
                }
                if self.render_arguments(args, scope).is_none() {
                    valid = false;
                    return;
                }
                let end = self.source.len() - 2;
                self.regions.push((start..self.source.len(), expr.span));
                self.calls.push(Call {
                    module,
                    export,
                    callee: binding.id,
                    member: member.cloned(),
                    span: expr.span,
                    end,
                });
            });
            if !valid {
                return None;
            }
            if scope.is_some() {
                self.source.push_str("}\n");
            }
        }
        if !unused.is_empty()
            || self.calls.len() != references.len()
            || !self.calls.iter().all(|c| references.contains(&c.callee))
        {
            return None;
        }
        Some(())
    }

    fn run(
        &self,
        root: &Path,
        native: &mut Option<Project>,
        dir: &Path,
        result: &mut TsrsResult,
    ) -> Result<(), (Span, String)> {
        let fallback = self.calls[0].span;
        let file = dir.join(".floe-foreign.ts");
        let project = match native {
            Some(project) => project,
            None => native.insert(Project::open(root).map_err(|e| (fallback, e))?),
        };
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
            let ts_type = snapshot
                .call_signature(call.end)
                .map_err(|e| (call.span, e))?;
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

// Render only supported source expressions; all type evidence comes from formals.
fn render(out: &mut String, expr: &Expr, scope: &[&str]) -> Option<()> {
    match &expr.kind {
        ExprKind::Identifier(name) if scope.contains(&name.as_str()) => out.push_str(name),
        ExprKind::Number(n) => out.push_str(n),
        ExprKind::String(s) => out.push_str(&serde_json::to_string(s).ok()?),
        ExprKind::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        ExprKind::Member { object, field } => {
            render(out, object, scope)?;
            out.push('.');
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
            out.push('(');
            for p in params {
                if p.default.is_some() || p.destructure.is_some() {
                    return None;
                }
                inner.push(&p.name);
                out.push_str(&p.name);
                if let Some(ty) = &p.type_ann {
                    out.push(':');
                    out.push_str(&type_expr_to_ts(ty));
                }
                out.push(',');
            }
            out.push(')');
            out.push_str("=>{const ");
            out.push_str("$body = ");
            render(out, body, &inner)?;
            out.push_str(";return $body;}");
            return Some(());
        }
        _ => return None,
    }
    Some(())
}
