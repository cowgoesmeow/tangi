//! Direct named calls with representable input expressions. Decide eligibility
//! for the entire file first: mixing partial evidence from two engines can
//! accidentally give every use of a generic the first call's result.
mod jsx;
use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::ops::Range;
use std::path::Path;

use crate::diagnostic::Diagnostic;
use crate::interop::native::{ForeignType, Project};
use crate::interop::{DtsExport, ObjectField, TsType, packages};
use crate::lexer::span::Span;
use crate::parser::ast::{Arg, ConstBinding, Expr, ExprId, ExprKind, ItemKind, Program};
use crate::resolve::{ImportSource, ResolvedImports, TsconfigPaths, classify_import};
use crate::walk::walk_item;

use super::TsrsResult;
use super::probe_gen::{type_decl_to_ts, type_expr_to_ts};

struct Call<'a> {
    id: ExprId,
    import: Option<(&'a str, &'a str)>,
    args: &'a [Arg],
    callee: ExprId,
    member: Option<&'a str>,
    span: Span,
    end: usize,
}

#[derive(Default)]
struct Plan<'a> {
    source: String,
    regions: Vec<(Range<usize>, Span)>,
    jsx: Vec<(Range<usize>, Span)>,
    calls: Vec<Call<'a>>,
    nested: HashMap<ExprId, usize>,
    reads: FieldReads<'a>,
}

#[derive(Default)]
struct FieldReads<'a> {
    bindings: Vec<(&'a str, Option<ExprId>)>,
    callbacks: Vec<(Span, &'a [crate::parser::ast::Param])>,
    method: Option<ExprId>,
    receiver: Option<ExprId>,
    whole: HashSet<ExprId>,
    by_source: HashMap<ExprId, Vec<&'a Expr>>,
}

impl<'a> FieldReads<'a> {
    fn enter_scope(&mut self, item: &'a ItemKind) {
        if let ItemKind::Function(function) = item {
            self.bindings
                .extend(function.params.iter().map(|p| (p.name.as_str(), None)));
        }
    }

    fn source(&self, expr: &Expr) -> ExprId {
        if let ExprKind::Identifier(name) = &expr.kind
            && !self
                .callbacks
                .iter()
                .any(|(_, params)| params.iter().any(|p| p.name == *name))
            && let Some((_, id)) = self.bindings.iter().rev().find(|(n, _)| *n == name)
        {
            return id.unwrap_or(expr.id);
        }
        expr.id
    }

    fn observe(&mut self, expr: &'a Expr, names: &HashMap<ExprId, &'a str>, module: bool) {
        // The walker is preorder. Leave each callback before resolving the
        // next expression outside its body, including a sibling callback.
        while self
            .callbacks
            .last()
            .is_some_and(|(span, _)| !span.contains_span(expr.span))
        {
            self.callbacks.pop();
        }
        if let ExprKind::Arrow { params, body, .. } = &expr.kind {
            self.callbacks.push((body.span, params));
        }
        // A public binding or a use as a value needs its complete contract.
        // Never narrow a record just because another occurrence reads a field.
        let binding = names.get(&expr.id);
        if module && binding.is_some() {
            self.whole.insert(self.source(expr));
        } else if matches!(expr.kind, ExprKind::Identifier(_))
            && binding.is_none()
            && self.receiver != Some(expr.id)
        {
            let source = self.source(expr);
            if source != expr.id {
                self.whole.insert(source);
            }
        }
        // Preorder visits the callee immediately after its call. A method
        // invocation uses the selected signature instead of a field query.
        if let ExprKind::Call { callee, .. } = &expr.kind {
            self.method = Some(callee.id);
        } else if let ExprKind::Member { object, .. } = &expr.kind
            && self.method.take() != Some(expr.id)
        {
            let source = self.source(object);
            self.receiver = Some(object.id);
            self.by_source.entry(source).or_default().push(expr);
        }
        if let Some(name) = binding {
            self.bindings.push((name, Some(self.source(expr))));
        }
    }
}

pub(super) fn resolve(
    resolver: &mut super::TsrsResolver,
    program: &Program,
    resolved: &HashMap<String, ResolvedImports>,
    dir: &Path,
    paths: &TsconfigPaths,
) -> Option<TsrsResult> {
    let mut plan = Plan::default();
    let imports = plan.collect_imports(program, resolved, dir, paths)?;
    let direct = plan.collect_calls(program, &imports).is_some();
    if !plan.jsx.is_empty() {
        // Components still need declaration exports. Check their props in the
        // same lexical module as the calls that produced their local values.
        let mut result = resolver.declaration_imports(program, resolved, dir, paths);
        if result.diagnostics.is_empty() {
            plan.check_jsx(resolver, dir, &mut result);
        }
        return Some(result);
    }
    if !direct {
        return None;
    }
    let root = &resolver.project_dir;
    let native = &mut resolver.native;
    let mut result = TsrsResult::default();
    for (name, &(module, export)) in &imports {
        if references_type(program, name) {
            result
                .exports
                .entry(module.to_string())
                .or_default()
                .push(DtsExport {
                    name: export.into(),
                    ts_type: TsType::Named((*name).into()),
                });
        }
    }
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
    if let Some(project) = native {
        result.dependencies = project.take_dependencies();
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
            if !decl.for_specifiers.is_empty() {
                return None;
            }
            let default = decl
                .default_import
                .as_deref()
                .map(|name| (name, "default", item.span));
            for (local, exported, span) in
                default
                    .into_iter()
                    .chain(decl.specifiers.iter().map(|spec| {
                        (
                            spec.alias.as_ref().unwrap_or(&spec.name).as_str(),
                            spec.name.as_str(),
                            spec.span,
                        )
                    }))
            {
                if imports
                    .insert(local, (decl.source.as_str(), exported))
                    .is_some()
                {
                    return None;
                }
                let start = self.source.len();
                writeln!(
                    self.source,
                    "import {{ {} as {local} }} from {};",
                    exported,
                    serde_json::Value::from(decl.source.as_str())
                )
                .ok()?;
                self.regions.push((start..self.source.len(), span));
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
        if let ItemKind::Const(decl) = item
            && matches!(decl.binding, crate::parser::ast::ConstBinding::Name(_))
            && matches!(decl.value.kind, ExprKind::Call { .. })
        {
            return Some(Vec::new());
        }
        let ItemKind::Function(function) = item else {
            return None;
        };
        let mut scope = Vec::with_capacity(function.params.len());
        write!(self.source, "function $scope{index}").ok()?;
        type_parameters(&mut self.source, &function.type_params)?;
        self.source.push('(');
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

    fn render_arguments(&mut self, args: &[Arg], scope: &[&str], generic: bool) -> Option<()> {
        self.source.push('(');
        for arg in args {
            let Arg::Positional(arg) = arg else {
                return None;
            };
            // Mapping an unconstrained T through $Present leaves a conditional type,
            // not the scoped type parameter selected by the original call.
            // Deep mapped types erase private members and widen literals in schema factories.
            let mut needs_present = false;
            let mut opaque = false;
            crate::walk::walk_expr(arg, &mut |e| match e.kind {
                ExprKind::Identifier(_) => needs_present = true,
                ExprKind::Call { .. } | ExprKind::Arrow { .. } => opaque = true,
                _ => {}
            });
            let adapt = !generic && needs_present && !opaque;
            let offset = self.source.len();
            if adapt {
                self.source.push_str("$out(");
            }
            render(
                &mut self.source,
                arg,
                scope,
                &mut self.nested,
                &mut self.regions,
            )?;
            self.regions.push((offset..self.source.len(), arg.span));
            if adapt {
                self.source.push(')');
            }
            self.source.push(',');
        }
        self.source.push_str(");\n");
        Some(())
    }

    fn declare_locals<'s>(
        &mut self,
        program: &'s Program,
        bindings: &mut Vec<&'s str>,
    ) -> Option<()> {
        for item in &program.items {
            let ItemKind::Function(f) = &item.kind else {
                continue;
            };
            let Some(ret) = &f.return_type else { continue };
            if f.params
                .iter()
                .any(|p| p.type_ann.is_none() || p.destructure.is_some())
            {
                continue;
            }
            bindings.push(f.name.as_str());
            write!(self.source, "declare function {}", f.name).ok()?;
            type_parameters(&mut self.source, &f.type_params)?;
            self.source.push('(');
            for param in &f.params {
                write!(
                    self.source,
                    "{}:{},",
                    param.name,
                    type_expr_to_ts(param.type_ann.as_ref()?)
                )
                .ok()?;
            }
            writeln!(self.source, "):{};", type_expr_to_ts(ret)).ok()?;
        }
        Some(())
    }

    fn declare_module<'s>(
        &mut self,
        program: &'s Program,
        imports: &Imports<'s>,
    ) -> Option<Vec<&'s str>> {
        // Projected function signatures need the same React 19 namespace as emitted TSX.
        use crate::type_layout::{JSX_NAMESPACE, JSX_TYPE_IMPORT};
        if !imports.contains_key(JSX_NAMESPACE) && references_type(program, JSX_NAMESPACE) {
            writeln!(self.source, "{JSX_TYPE_IMPORT}").ok()?;
        }
        self.source
            .push_str("type FloeOption<T> = T | null | undefined;\n");
        self.source.push_str("type $Present<T> = T extends null | undefined ? never : T extends (...args: never[]) => unknown ? T : T extends object ? { [K in keyof T]: $Present<T[K]> } : T;\ndeclare function $out<T>(value: T): $Present<T>;\n");
        let mut bindings: Vec<_> = imports.keys().copied().collect();
        self.declare_locals(program, &mut bindings)?;
        for item in &program.items {
            if let ItemKind::TypeDecl(decl) = &item.kind {
                self.source.push_str(&type_decl_to_ts(decl));
                self.source.push('\n');
            }
        }
        Some(bindings)
    }

    // Only simple, lexically visible bindings can become receivers in a later query.
    fn binding_names(item: &ItemKind) -> HashMap<ExprId, &str> {
        fn binding(item: &ItemKind) -> Option<(ExprId, &str)> {
            let ItemKind::Const(decl) = item else {
                return None;
            };
            let ConstBinding::Name(name) = &decl.binding else {
                return None;
            };
            decl.type_ann
                .is_none()
                .then_some((decl.value.id, name.as_str()))
        }
        if let ItemKind::Function(function) = item
            && let ExprKind::Block(items) = &function.body.kind
        {
            return items.iter().filter_map(|s| binding(&s.kind)).collect();
        }
        binding(item).into_iter().collect()
    }

    // Unsupported expressions must not leave partial syntax or origins in
    // the module used to check later components.
    fn attempt<T>(&mut self, render: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        let start = self.source.len();
        let regions = self.regions.len();
        let result = render(self);
        if result.is_none() {
            self.source.truncate(start);
            self.regions.truncate(regions);
            self.nested.retain(|_, end| *end <= start);
        }
        result
    }

    fn render_call(
        &mut self,
        expr: &Expr,
        name: Option<&str>,
        scope: &[&str],
        generic: bool,
    ) -> Option<usize> {
        // Preorder traversal: use the contextual signature already rendered by
        // the enclosing call, including calls inside callbacks.
        if let Some(end) = self.nested.remove(&expr.id) {
            return Some(end);
        }
        let start = self.source.len();
        if let Some(name) = name {
            if scope.contains(&name) {
                return None;
            }
            write!(self.source, "const {name} = ").ok()?;
        } else {
            write!(self.source, "const $result{} = ", expr.id.0).ok()?;
        }
        let args = match &expr.kind {
            ExprKind::Call {
                callee,
                args,
                type_args,
            } => {
                render(
                    &mut self.source,
                    callee,
                    scope,
                    &mut self.nested,
                    &mut self.regions,
                )?;
                render_type_args(&mut self.source, type_args);
                args
            }
            ExprKind::Construct {
                type_name, args, ..
            } => {
                self.source.push_str(type_name);
                args
            }
            _ => return None,
        };
        self.render_arguments(args, scope, generic)?;
        self.regions.push((start..self.source.len(), expr.span));
        Some(self.source.len() - 2)
    }

    fn call_parts(
        expr: &'a Expr,
        imports: &Imports<'_>,
    ) -> Option<(&'a Expr, Option<&'a str>, &'a [Arg])> {
        match &expr.kind {
            ExprKind::Call { callee, args, .. } => match &callee.kind {
                ExprKind::Member { object, field } => Some((object, Some(field), args)),
                _ => Some((callee, None, args)),
            },
            ExprKind::Construct {
                type_name,
                spread: None,
                args,
                syntax: crate::parser::ast::ConstructSyntax::Paren,
            } if imports.contains_key(type_name.as_str()) => Some((expr, None, args)),
            _ => None,
        }
    }

    fn collect_calls(&mut self, program: &'a Program, imports: &Imports<'a>) -> Option<()> {
        let mut references = HashSet::new();
        let mut unused: HashSet<_> = imports.keys().copied().collect();
        let mut bindings = self.declare_module(program, imports)?;
        let declared = bindings.len();
        let mut valid = true;
        for (index, item) in program.items.iter().enumerate() {
            let names = Self::binding_names(&item.kind);
            let module_scope = matches!(item.kind, ItemKind::Const(_));
            let inherited = bindings.len();
            let inherited_reads = self.reads.bindings.len();
            self.reads.enter_scope(&item.kind);
            let generic = matches!(&item.kind, ItemKind::Function(f) if !f.type_params.is_empty());
            let mut scope = None;
            walk_item(item, &mut |expr| {
                if let ExprKind::Jsx(element) = &expr.kind {
                    if let Some(names) =
                        self.scope(&mut scope, &item.kind, index, imports, &bindings)
                    {
                        self.check_element(element, names, imports);
                    }
                    return;
                }
                // Early-return effects need the declaration projection of the whole pipeline.
                if matches!(expr.kind, ExprKind::Unwrap(_)) {
                    valid = false;
                    return;
                }
                if let ExprKind::Identifier(name) = &expr.kind
                    && imports.contains_key(name.as_str())
                {
                    references.insert(expr.id);
                }
                self.reads.observe(expr, &names, module_scope);
                let Some((binding, member, args)) = Self::call_parts(expr, imports) else {
                    return;
                };
                let root = if let ExprKind::Construct { type_name, .. } = &expr.kind {
                    references.insert(expr.id);
                    type_name.as_str()
                } else if let Some(root) = call_root(binding) {
                    root
                } else {
                    return;
                };
                let import = imports.get(root).copied();
                if import.is_none() && !bindings[declared..].contains(&root) {
                    return;
                }
                let direct = matches!(
                    binding.kind,
                    ExprKind::Identifier(_) | ExprKind::Construct { .. }
                );
                if direct && import.is_some() {
                    unused.remove(root);
                    references.insert(binding.id);
                }
                let Some(scope) = self.scope(&mut scope, &item.kind, index, imports, &bindings)
                else {
                    valid = false;
                    return;
                };
                let name = names.get(&expr.id).copied();
                let Some(end) = self.attempt(|plan| plan.render_call(expr, name, scope, generic))
                else {
                    valid = false;
                    return;
                };
                if let Some(name) = name {
                    scope.push(name);
                    bindings.push(name);
                }
                self.calls.push(Call {
                    id: expr.id,
                    import: if direct { import } else { None },
                    args,
                    callee: binding.id,
                    member,
                    span: expr.span,
                    end,
                });
            });
            if !module_scope {
                bindings.truncate(inherited);
                self.reads.bindings.truncate(inherited_reads);
            }
            if scope.is_some() && !module_scope {
                self.source.push_str("}\n");
            }
        }
        (valid
            && !self.calls.is_empty()
            && unused.iter().all(|name| references_type(program, name))
            && self.calls.iter().filter(|c| c.import.is_some()).count() == references.len())
        .then_some(())
    }

    fn scope<'s>(
        &mut self,
        scope: &'s mut Option<Vec<&'a str>>,
        item: &'a ItemKind,
        index: usize,
        imports: &Imports<'a>,
        bindings: &[&'a str],
    ) -> Option<&'s mut Vec<&'a str>> {
        if scope.is_none() {
            let start = self.source.len();
            let Some(mut names) = self.open_scope(item, index, imports) else {
                self.source.truncate(start);
                return None;
            };
            names.extend_from_slice(bindings);
            *scope = Some(names);
        }
        scope.as_mut()
    }

    fn check_jsx(&self, resolver: &mut super::TsrsResolver, dir: &Path, result: &mut TsrsResult) {
        let file = dir.join(".floe-foreign.tsx");
        let problems = Project::acquire(&mut resolver.native, &resolver.project_dir)
            .and_then(|project| project.snapshot(&file, &self.source)?.diagnostics());
        match problems {
            Err(message) => {
                let span = self.jsx[0].1;
                result
                    .diagnostics
                    .push(Diagnostic::error(message, span).with_code("E059"));
            }
            Ok(problems) => {
                for problem in problems {
                    if self
                        .jsx
                        .iter()
                        .any(|(range, _)| range.contains(&problem.start))
                        && let Some(span) = self.origin(problem.start)
                    {
                        result.diagnostics.push(
                            Diagnostic::error(problem.message, span)
                                .with_code(format!("TS{}", problem.code)),
                        );
                    }
                }
            }
        }
    }

    fn origin(&self, byte: usize) -> Option<Span> {
        self.regions
            .iter()
            .find(|(range, _)| range.contains(&byte))
            .map(|(_, span)| *span)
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
        let snapshot = Project::acquire(native, root)
            .map_err(|e| (fallback, e))?
            .snapshot(&file, &self.source)
            .map_err(|e| (fallback, e))?;
        for problem in snapshot.diagnostics().map_err(|e| (fallback, e))? {
            let span = self.origin(problem.start).unwrap_or(fallback);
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
            let (params, returned) = snapshot
                .call_signature(call.end, call.args)
                .map_err(|e| (call.span, e))?;
            let value = self.project_result(call.id, call.span, &returned, result)?;
            let ts_type = TsType::Function {
                params,
                return_type: Box::new(value),
            };
            // Only project the requested namespace member, not the entire
            // package (which can be recursive or contain unrelated overloads).
            let ts_type = if let Some(name) = call.member {
                TsType::Object(vec![ObjectField {
                    name: name.into(),
                    ty: ts_type,
                    optional: false,
                }])
            } else {
                ts_type
            };
            if let Some((module, export)) = call.import {
                let exports = result.exports.entry(module.into()).or_default();
                if !exports.iter().any(|e| e.name == export) {
                    exports.push(DtsExport {
                        name: export.into(),
                        ts_type: ts_type.clone(),
                    });
                }
            }
            result.calls.insert(call.callee, ts_type);
        }
        Ok(())
    }

    fn project_result(
        &self,
        id: ExprId,
        span: Span,
        receiver: &ForeignType<'_>,
        result: &mut TsrsResult,
    ) -> Result<TsType, (Span, String)> {
        // Only narrow a producer when every use selects a field. In particular,
        // nullable receivers and values that escape must keep their contracts.
        if let Some(members) = self.reads.by_source.get(&id)
            && !self.reads.whole.contains(&id)
            && receiver.can_select_fields()
        {
            let mut fields = Vec::with_capacity(members.len());
            for member in members {
                let ExprKind::Member { field, object } = &member.kind else {
                    unreachable!()
                };
                let selected = receiver
                    .lookup_property(field)
                    .map_err(|e| (member.span, e))?;
                let Some((ty, optional)) = selected else {
                    continue;
                };
                let selected = ObjectField {
                    name: field.clone(),
                    ty: self.project_result(member.id, member.span, &ty, result)?,
                    optional,
                };
                // Two reads of child may continue through different fields.
                if fields.iter().any(|f: &ObjectField| f.name == *field) {
                    result
                        .calls
                        .insert(object.id, TsType::Object(vec![selected]));
                } else {
                    fields.push(selected);
                }
            }
            return Ok(TsType::Object(fields));
        }
        let projected = receiver.project().map_err(|e| (span, e))?;
        self.resolve_reads(id, receiver, &projected, result)?;
        Ok(projected)
    }

    // Keep the full return type on the producer. Only the receiver occurrence
    // gets a selected field, so separate reads cannot overwrite each other.
    fn resolve_reads(
        &self,
        id: ExprId,
        receiver: &ForeignType<'_>,
        projected: &TsType,
        result: &mut TsrsResult,
    ) -> Result<(), (Span, String)> {
        let Some(members) = self.reads.by_source.get(&id) else {
            return Ok(());
        };
        let opaque = matches!(projected, TsType::Named(_));
        for member in members {
            let ExprKind::Member { object, field } = &member.kind else {
                unreachable!()
            };
            if !(opaque
                || matches!(projected, TsType::Object(_))
                    && self.reads.by_source.contains_key(&member.id))
            {
                continue;
            }
            let selected = receiver
                .lookup_property(field)
                .map_err(|e| (member.span, e))?;
            if let Some((ty, optional)) = selected {
                let value = self.project_result(member.id, member.span, &ty, result)?;
                if opaque {
                    result.calls.insert(
                        object.id,
                        TsType::Object(vec![ObjectField {
                            name: field.clone(),
                            ty: value,
                            optional,
                        }]),
                    );
                }
            } else if opaque {
                // Let the checker report the usual missing-field diagnostic.
                result.calls.insert(object.id, TsType::Object(Vec::new()));
            }
        }
        Ok(())
    }
}

fn call_root(expr: &Expr) -> Option<&str> {
    match &expr.kind {
        ExprKind::Identifier(name) => Some(name),
        ExprKind::Call { callee, .. } => call_root(callee),
        ExprKind::Member { object, .. } => call_root(object),
        _ => None,
    }
}

// Render only supported source expressions; all type evidence comes from formals.
fn references_type(program: &Program, name: &str) -> bool {
    let names = HashMap::from([(name.to_owned(), String::new())]);
    program.items.iter().any(|item| matches!(&item.kind, ItemKind::Function(f) if f.params.iter().filter_map(|p|p.type_ann.as_ref()).chain(&f.return_type).any(|ty| super::probe_gen::type_expr_references_imports(ty, &names))))
}

fn type_parameters(out: &mut String, params: &[crate::parser::ast::TypeParam]) -> Option<()> {
    if !params.is_empty() {
        out.push('<');
        for param in params {
            if !param.bounds.is_empty() {
                return None;
            }
            out.push_str(&param.name);
            out.push(',');
        }
        out.push('>');
    }
    Some(())
}

fn render_type_args(out: &mut String, type_args: &[crate::parser::ast::TypeExpr]) {
    if !type_args.is_empty() {
        out.push('<');
        for ty in type_args {
            out.push_str(&type_expr_to_ts(ty));
            out.push(',');
        }
        out.pop();
        out.push('>');
    }
}

fn render(
    out: &mut String,
    expr: &Expr,
    scope: &[&str],
    nested: &mut HashMap<ExprId, usize>,
    regions: &mut Vec<(Range<usize>, Span)>,
) -> Option<()> {
    match &expr.kind {
        ExprKind::Identifier(name) if scope.contains(&name.as_str()) => out.push_str(name),
        // Use the same present-value query as for an Option parameter. TSRS
        // selects the formal; the checker enforces optionality and codegen
        // chooses the formal's null or undefined representation.
        ExprKind::Identifier(name) if name == crate::type_layout::VARIANT_NONE => {
            out.push_str("undefined")
        }
        ExprKind::Call { args, .. }
        | ExprKind::Construct {
            args,
            spread: None,
            syntax: crate::parser::ast::ConstructSyntax::Paren,
            ..
        } => {
            match &expr.kind {
                ExprKind::Call {
                    callee, type_args, ..
                } => {
                    render(out, callee, scope, nested, regions)?;
                    render_type_args(out, type_args);
                }
                ExprKind::Construct { type_name, .. } if scope.contains(&type_name.as_str()) => {
                    out.push_str(type_name)
                }
                ExprKind::Construct { type_name, .. }
                    if type_name == crate::type_layout::VARIANT_SOME =>
                {
                    let [Arg::Positional(value)] = args.as_slice() else {
                        return None;
                    };
                    return render(out, value, scope, nested, regions);
                }
                _ => return None,
            }
            out.push('(');
            for arg in args {
                let Arg::Positional(arg) = arg else {
                    return None;
                };
                let start = out.len();
                render(out, arg, scope, nested, regions)?;
                regions.push((start..out.len(), arg.span));
                out.push(',');
            }
            out.push(')');
            nested.insert(expr.id, out.len());
        }
        ExprKind::Number(n) => out.push_str(n),
        ExprKind::String(s) => out.push_str(&serde_json::to_string(s).ok()?),
        ExprKind::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        ExprKind::Member { object, field } => {
            render(out, object, scope, nested, regions)?;
            out.push('.');
            out.push_str(field);
        }
        ExprKind::Binary { left, op, right } => {
            out.push('(');
            render(out, left, scope, nested, regions)?;
            write!(out, " {} ", crate::codegen::binop_str(*op)).ok()?;
            render(out, right, scope, nested, regions)?;
            out.push(')');
        }
        ExprKind::Array(elements) => {
            out.push('[');
            for e in elements {
                render(out, e, scope, nested, regions)?;
                out.push(',');
            }
            out.push(']');
        }
        ExprKind::Object(fields) => {
            out.push('{');
            for (key, e) in fields {
                write!(out, "{}:", serde_json::to_string(key).ok()?).ok()?;
                render(out, e, scope, nested, regions)?;
                out.push(',');
            }
            out.push('}');
        }
        ExprKind::Arrow {
            async_fn: false,
            params,
            body,
        } => {
            render_callback(out, params, body, scope, nested, regions)?;
        }
        _ => return None,
    }
    Some(())
}

fn render_callback(
    out: &mut String,
    params: &[crate::parser::ast::Param],
    body: &Expr,
    scope: &[&str],
    nested: &mut HashMap<ExprId, usize>,
    regions: &mut Vec<(Range<usize>, Span)>,
) -> Option<()> {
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
    out.push_str(")=>{const $body = ");
    render(out, body, &inner, nested, regions)?;
    out.push_str(";return $body;}");
    Some(())
}
