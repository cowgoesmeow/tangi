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
use super::probe_gen::{type_decl_with_variants_to_ts, type_expr_to_ts, unambiguous_variants};
use super::render::{render_type_args, render_variants as render};

#[derive(Clone, Copy)]
struct NamedBinding<'a> {
    name: &'a str,
    annotation: Option<&'a crate::parser::ast::TypeExpr>,
}

struct Call<'a> {
    id: ExprId,
    import: Option<(&'a str, &'a str)>,
    args: super::render::Arguments<'a>,
    callee: ExprId,
    member: Option<&'a str>,
    function: ExprId,
    construct: bool,
    receiver: &'a Expr,
    span: Span,
    end: usize,
}

#[derive(Default)]
struct Plan<'a> {
    source: String,
    regions: Vec<(Range<usize>, Span)>,
    bound_args: HashMap<ExprId, Range<usize>>,
    jsx: Vec<(Range<usize>, Span)>,
    calls: Vec<Call<'a>>,
    nested: HashMap<ExprId, usize>,
    pipe_results: HashSet<ExprId>,
    reads: FieldReads<'a>,
    unit_variants: Vec<&'a str>,
    globals: HashSet<&'a str>,
    explicit_new: HashSet<ExprId>,
    constructors_only: bool,
    used_imports: HashSet<ExprId>,
    extracted: Vec<(&'a Expr, usize)>,
    iterables: Vec<(&'a Expr, usize)>,
    binding_reads: Vec<(&'a Expr, usize, (&'a str, &'a str))>,
    local_type_names: Vec<&'a str>,
}

#[derive(Default)]
struct FieldReads<'a> {
    bindings: Vec<(&'a str, Option<ExprId>)>,
    callbacks: Vec<(Span, &'a [crate::parser::ast::Param])>,
    method: Option<ExprId>,
    receiver: Option<ExprId>,
    whole: HashSet<ExprId>,
    by_source: HashMap<ExprId, Vec<&'a Expr>>,
    contextual_reads: Vec<&'a Expr>,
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

    fn observe(&mut self, expr: &'a Expr, names: &HashMap<ExprId, NamedBinding<'a>>, module: bool) {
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
        if binding.is_some_and(|binding| module || binding.annotation.is_some()) {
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
            if let ExprKind::Identifier(name) = &object.kind
                && self
                    .callbacks
                    .iter()
                    .any(|(_, params)| params.iter().any(|p| p.name == *name))
            {
                self.contextual_reads.push(expr);
            }
            let source = self.source(object);
            self.receiver = Some(object.id);
            self.by_source.entry(source).or_default().push(expr);
        }
        if let Some(NamedBinding { name, .. }) = binding {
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
    let stdlib = crate::stdlib::StdlibRegistry::new();
    let mut candidates = HashSet::new();
    for item in &program.items {
        walk_item(item, &mut |expr| {
            let (mut root, member) = match &expr.kind {
                ExprKind::Call { callee, .. } => (
                    callee.as_ref(),
                    matches!(callee.kind, ExprKind::Member { .. }),
                ),
                ExprKind::Construct { type_name, .. } => {
                    if !matches!(&item.kind, ItemKind::Function(f) if f.params.iter().any(|p| p.name == *type_name))
                    {
                        candidates.insert(type_name.as_str());
                    }
                    return;
                }
                _ => return,
            };
            while let ExprKind::Member { object, .. } = &root.kind {
                root = object;
            }
            if let ExprKind::Identifier(name) = &root.kind
                && !(member && stdlib.is_module(name))
                && !matches!(&item.kind, ItemKind::Function(f) if f.params.iter().any(|p| p.name == *name))
            {
                candidates.insert(name.as_str());
            }
        });
    }
    // Imported bindings shadow ambient names. Querying globals for them
    // switches the native project away from its incremental import snapshot.
    for item in &program.items {
        if candidates.is_empty() {
            break;
        }
        match &item.kind {
            ItemKind::Function(function) => {
                candidates.remove(function.name.as_str());
            }
            ItemKind::Const(decl) => match &decl.binding {
                ConstBinding::Name(name) => {
                    candidates.remove(name.as_str());
                }
                ConstBinding::Tuple(names) => {
                    for name in names {
                        candidates.remove(name.as_str());
                    }
                }
                ConstBinding::Object(fields) => {
                    for field in fields {
                        candidates.remove(field.bound_name());
                    }
                }
            },
            ItemKind::Import(decl) => {
                if let Some(local) = &decl.default_import {
                    candidates.remove(local.as_str());
                }
                for spec in &decl.specifiers {
                    candidates.remove(spec.alias.as_ref().unwrap_or(&spec.name).as_str());
                }
            }
            _ => {}
        }
    }
    if !candidates.is_empty() {
        let names = candidates.iter().copied().collect::<Vec<_>>().join(" ");
        match resolver.globals(&names, false) {
            Ok(ambient) => {
                plan.globals = candidates
                    .into_iter()
                    .filter(|name| {
                        ambient.globals.iter().any(|(global, _)| global == name)
                            || ambient.namespaces.contains(*name)
                    })
                    .collect();
            }
            Err(message) => {
                return Some(TsrsResult {
                    diagnostics: vec![Diagnostic::error(message, program.span).with_code("E059")],
                    ..TsrsResult::default()
                });
            }
        }
    }
    let imports = plan.collect_imports(program, resolved, dir, paths)?;
    // A native call can be the only foreign reference in a Tangi module.
    // Keep synthesized declarations local even without any TS imports.
    if imports.is_empty() {
        plan.source.push_str("export {};\n");
    }
    plan.source
        .push_str(&super::probe_gen::imported_type_context(
            program, resolved, dir,
        ));
    let prelude = plan.source.len();
    let direct = plan.collect_calls(program, &imports).is_some();
    if !plan.jsx.is_empty() {
        // Check component props in the same lexical module as their input values.
        let mut result = resolver.symbol_imports(program, resolved, dir, paths);
        if result.diagnostics.is_empty() {
            plan.check_jsx(resolver, dir, &mut result);
        }
        return Some(result);
    }
    // The symbol query supplies ordinary imports when the whole function
    // cannot be projected. A symbol alone cannot distinguish the call and
    // construct overloads of the same value (e.g. Date). Project explicit
    // constructions in their lexical scopes before selecting that query.
    if !direct && !plan.explicit_new.is_empty() {
        let mut constructors = Plan {
            globals: plan.globals,
            source: plan.source[..prelude].to_owned(),
            constructors_only: true,
            ..Plan::default()
        };
        constructors.collect_calls(program, &imports);
        let mut result = resolver.symbol_imports(program, resolved, dir, paths);
        if !constructors.calls.is_empty() && result.diagnostics.is_empty() {
            let mut selected = TsrsResult::default();
            if let Err((span, message)) = constructors.run(
                &resolver.project_dir,
                &mut resolver.native,
                dir,
                &mut selected,
            ) {
                result
                    .diagnostics
                    .push(Diagnostic::error(message, span).with_code("E059"));
            } else {
                result.calls.extend(selected.calls);
                result.constructs.extend(selected.constructs);
                result.diagnostics.extend(selected.diagnostics);
                result.expression_types.extend(selected.expression_types);
                if let Some(project) = &mut resolver.native {
                    result.dependencies.extend(project.take_dependencies());
                }
            }
        }
        return Some(result);
    }
    // A type-only dependency needs its declaration shape, not just a
    // placeholder name beside the selected property occurrences.
    if !direct
        || (plan.calls.is_empty()
            && plan.iterables.is_empty()
            && plan.extracted.is_empty()
            && plan.used_imports.is_empty()
            && !imports.is_empty())
    {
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
    // Plain imported data bindings use the symbol view. It projects demanded
    // fields first and retains sibling labels for editor completions. Detached
    // methods still need the occurrence-specific signature and this warning.
    if plan.calls.is_empty()
        && result.diagnostics.is_empty()
        && !plan.extracted.is_empty()
        && plan.extracted.iter().all(|(expr, _)| {
            matches!(&expr.kind, ExprKind::Member { object, .. } if plan.used_imports.contains(&object.id))
                && !matches!(result.calls.get(&expr.id), Some(TsType::Function { .. }))
        })
    {
        return None;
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
        let value_names = crate::codegen::collect_value_used_names(program);
        for item in &program.items {
            let ItemKind::Import(decl) = &item.kind else {
                continue;
            };
            if let Some(module) = resolved.get(&decl.source) {
                for spec in &decl.specifiers {
                    if module.type_decls.iter().any(|ty| ty.name == spec.name) {
                        self.local_type_names
                            .push(spec.alias.as_ref().unwrap_or(&spec.name));
                    }
                }
            }
            if resolved.contains_key(&decl.source)
                || matches!(
                    classify_import(dir, &decl.source, paths),
                    ImportSource::Tangi(_)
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
                    "import {}{{ {} as {local} }} from {};",
                    if value_names.contains(local) {
                        ""
                    } else {
                        "type "
                    },
                    exported,
                    serde_json::Value::from(decl.source.as_str())
                )
                .ok()?;
                self.regions.push((start..self.source.len(), span));
            }
        }
        (!imports.is_empty() || !self.globals.is_empty()).then_some(imports)
    }

    fn open_scope<'s>(
        &mut self,
        item: &'s ItemKind,
        index: usize,
        imports: &Imports<'_>,
    ) -> Option<Vec<&'s str>> {
        if let ItemKind::Const(decl) = item
            && matches!(decl.binding, crate::parser::ast::ConstBinding::Name(_))
            && matches!(
                decl.value.kind,
                ExprKind::Call { .. }
                    | ExprKind::Construct { .. }
                    | ExprKind::Member { .. }
                    | ExprKind::Unary {
                        op: crate::parser::ast::UnaryOp::New,
                        ..
                    }
                    | ExprKind::Pipe { .. }
            )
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

    fn render_arguments(
        &mut self,
        args: super::render::Arguments<'_>,
        scope: &[&str],
        _generic: bool,
    ) -> Option<()> {
        self.source.push('(');
        for arg in args.iter() {
            if self.pipe_results.contains(&arg.id) {
                let start = self.source.len();
                write!(self.source, "$result{}", arg.id.0).ok()?;
                self.regions.push((start..self.source.len(), arg.span));
                self.source.push(',');
                continue;
            }
            let offset = self.source.len();
            super::render::render_argument(
                &mut self.source,
                arg,
                scope,
                &mut self.nested,
                &mut self.regions,
                &self.unit_variants,
                &mut Some(&mut self.bound_args),
            )?;
            self.regions.push((offset..self.source.len(), arg.span));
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
            for (index, param) in f.params.iter().enumerate() {
                write!(
                    self.source,
                    "{},",
                    super::probe_gen::parameter_to_ts(
                        param,
                        f.params[index..]
                            .iter()
                            .all(|param| param.default.is_some()),
                    )
                )
                .ok()?;
            }
            let result = type_expr_to_ts(ret);
            if f.async_fn && !result.starts_with("Promise<") {
                writeln!(self.source, "):Promise<{result}>;").ok()?;
            } else {
                writeln!(self.source, "):{result};").ok()?;
            }
        }
        Some(())
    }

    fn declare_module<'s: 'a>(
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
            .push_str("type TangiOption<T> = T | undefined;\n");
        let mut bindings: Vec<_> = imports.keys().copied().collect();
        self.declare_locals(program, &mut bindings)?;
        let bare_variants =
            unambiguous_variants(program.items.iter().filter_map(|item| match &item.kind {
                ItemKind::TypeDecl(decl) => Some(decl),
                _ => None,
            }));
        for item in &program.items {
            if let ItemKind::TypeDecl(decl) = &item.kind {
                self.local_type_names.push(decl.name.as_str());
                self.source
                    .push_str(&type_decl_with_variants_to_ts(decl, &bare_variants));
                self.source.push('\n');
                if let crate::parser::ast::TypeDef::Union(variants) = &decl.def {
                    self.unit_variants.extend(
                        variants
                            .iter()
                            .filter(|variant| variant.fields.is_empty())
                            .map(|variant| variant.name.as_str()),
                    );
                    if variants.iter().any(|variant| variant.fields.is_empty()) {
                        bindings.push(decl.name.as_str());
                    }
                    bindings.extend(variants.iter().filter_map(|variant| {
                        bare_variants
                            .contains(variant.name.as_str())
                            .then_some(variant.name.as_str())
                    }));
                }
            }
        }
        Some(bindings)
    }

    // Only simple, lexically visible bindings can become receivers in a later query.
    fn binding_names(item: &crate::parser::ast::Item) -> Option<HashMap<ExprId, NamedBinding<'_>>> {
        fn binding(item: &ItemKind) -> Option<(ExprId, NamedBinding<'_>)> {
            let ItemKind::Const(decl) = item else {
                return None;
            };
            let ConstBinding::Name(name) = &decl.binding else {
                return None;
            };
            Some((
                match &decl.value.kind {
                    ExprKind::Unary {
                        op: crate::parser::ast::UnaryOp::New,
                        operand,
                    } => operand.id,
                    _ => decl.value.id,
                },
                NamedBinding {
                    name,
                    annotation: decl.type_ann.as_ref(),
                },
            ))
        }
        let mut bindings = binding(&item.kind).into_iter().collect::<HashMap<_, _>>();
        let mut counts = HashMap::new();
        if let ItemKind::Function(function) = &item.kind {
            for parameter in &function.params {
                counts.insert(parameter.name.as_str(), 1);
            }
        }
        walk_item(item, &mut |expr| {
            if let ExprKind::Block(items) = &expr.kind {
                for item in items {
                    if let Some((id, binding)) = binding(&item.kind) {
                        *counts.entry(binding.name).or_insert(0) += 1;
                        bindings.insert(id, binding);
                    }
                }
            }
        });
        // Never flatten a shadowed name into the wrong native receiver scope.
        counts.values().all(|count| *count == 1).then_some(bindings)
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
            self.bound_args.retain(|_, range| range.end <= start);
        }
        result
    }

    fn render_call(
        &mut self,
        expr: &Expr,
        binding: Option<NamedBinding<'_>>,
        scope: &[&str],
        generic: bool,
    ) -> Option<usize> {
        // Preorder traversal: use the contextual signature already rendered by
        // the enclosing call, including calls inside callbacks.
        let (call, input) = match &expr.kind {
            ExprKind::Pipe { left, right } => (right.as_ref(), Some(left.as_ref())),
            _ => (expr, None),
        };
        if let Some(end) = self.nested.remove(&call.id) {
            return Some(end);
        }
        let start = self.source.len();
        if let Some(NamedBinding {
            name, annotation, ..
        }) = binding
        {
            if scope.contains(&name) {
                return None;
            }
            write!(self.source, "const {name}").ok()?;
            if let Some(annotation) = annotation {
                write!(self.source, ":{}", type_expr_to_ts(annotation)).ok()?;
            }
            self.source.push_str(" = ");
        } else {
            write!(self.source, "const $result{} = ", expr.id.0).ok()?;
        }
        self.source
            .push_str(if self.explicit_new.contains(&call.id) {
                "new "
            } else {
                "    "
            });
        let args = match &call.kind {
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
                    &self.unit_variants,
                    &mut Some(&mut self.bound_args),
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
        self.render_arguments(super::render::Arguments::new(args, input)?, scope, generic)?;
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

    fn foreign_receiver(item: &ItemKind, root: &str, imports: &Imports<'_>) -> bool {
        let ItemKind::Function(function) = item else {
            return false;
        };
        function.params.iter().any(|param| {
            param.name == root
                && param.type_ann.as_ref().is_some_and(|ty| {
                    matches!(&ty.kind, crate::parser::ast::TypeExprKind::Named { name, .. }
                    if imports.contains_key(name.as_str()))
                })
        })
    }

    fn probe_root<'e>(expr: &'e Expr, binding: &'e Expr) -> Option<&'e str> {
        if let ExprKind::Construct { type_name, .. } = &expr.kind {
            Some(type_name)
        } else {
            call_root(binding)
        }
    }

    fn observe_stage(
        &mut self,
        expr: &'a Expr,
        imports: &Imports<'a>,
        references: &mut HashSet<ExprId>,
        names: &HashMap<ExprId, NamedBinding<'a>>,
        module_scope: bool,
        pipe_stages: &mut HashMap<ExprId, &'a Expr>,
    ) -> Option<(&'a Expr, Option<&'a Expr>)> {
        if let ExprKind::Identifier(name) = &expr.kind
            && imports.contains_key(name.as_str())
        {
            references.insert(expr.id);
        }
        self.reads.observe(expr, names, module_scope);
        // walk_item visits the left operand before the stage. Emit
        // each stage once, even when the next stage repeats `_`.
        if let ExprKind::Pipe { right, .. } = &expr.kind {
            if matches!(right.kind, ExprKind::Call { .. }) {
                pipe_stages.insert(right.id, expr);
            }
            return None;
        }
        match pipe_stages.remove(&expr.id) {
            Some(pipe) => {
                let ExprKind::Pipe { left, .. } = &pipe.kind else {
                    unreachable!()
                };
                Some((pipe, Some(left)))
            }
            None => Some((expr, None)),
        }
    }

    fn direct_import(
        &mut self,
        binding: &Expr,
        root: &str,
        import: Option<(&'a str, &'a str)>,
        unused: &mut HashSet<&'a str>,
        references: &mut HashSet<ExprId>,
    ) -> Option<(&'a str, &'a str)> {
        let import = import?;
        let mut base = binding;
        while let ExprKind::Member { object, .. } = &base.kind {
            base = object;
        }
        if !matches!(
            base.kind,
            ExprKind::Identifier(_) | ExprKind::Construct { .. }
        ) {
            return None;
        }
        unused.remove(root);
        references.insert(base.id);
        self.used_imports.insert(base.id);
        Some(import)
    }

    fn collect_calls(&mut self, program: &'a Program, imports: &Imports<'a>) -> Option<()> {
        let mut references = HashSet::new();
        let mut unused: HashSet<_> = imports.keys().copied().collect();
        let mut bindings = self.declare_module(program, imports)?;
        let declared = bindings.len();
        let mut valid = true;
        for (index, item) in program.items.iter().enumerate() {
            valid &= self.collect_item_calls(
                (index, item),
                imports,
                (&mut bindings, declared),
                (&mut unused, &mut references),
            );
        }
        valid.then_some(())?;
        self.all_imports_accounted_for(program, &unused, references.len())
    }

    fn collect_item_calls(
        &mut self,
        (index, item): (usize, &'a crate::parser::ast::Item),
        imports: &Imports<'a>,
        (bindings, declared): (&mut Vec<&'a str>, usize),
        (unused, references): (&mut HashSet<&'a str>, &mut HashSet<ExprId>),
    ) -> bool {
        let mut valid = true;
        // Duplicate locals in separate branches preclude a flattened value
        // scope, but not independent constructor probes. Keep walking so we
        // discover explicit new expressions without binding either local.
        let names = Self::binding_names(item).unwrap_or_else(|| {
            valid = false;
            HashMap::new()
        });
        let mut pipe_stages = HashMap::new();
        let module_scope = matches!(item.kind, ItemKind::Const(_));
        let inherited = bindings.len();
        let inherited_reads = self.reads.bindings.len();
        let constructors_only = self.constructors_only;
        self.reads.enter_scope(&item.kind);
        let generic = matches!(&item.kind, ItemKind::Function(f) if !f.type_params.is_empty());
        let mut scope = None;
        walk_item(item, &mut |expr| {
            if constructors_only
                && !self.explicit_new.contains(&expr.id)
                && !matches!(
                    &expr.kind,
                    ExprKind::Unary {
                        op: crate::parser::ast::UnaryOp::New,
                        ..
                    }
                )
            {
                return;
            }
            if let ExprKind::Identifier(name) = &expr.kind
                && let Some(import) = imports.get(name.as_str()).copied()
                && !self.used_imports.contains(&expr.id)
                && let Some(names) = self.scope(&mut scope, &item.kind, index, imports, bindings)
            {
                let byte = self.attempt(|plan| {
                    write!(plan.source, "const $bindingRead{} = ", expr.id.0).ok()?;
                    render(
                        &mut plan.source,
                        expr,
                        names,
                        &mut plan.nested,
                        &mut plan.regions,
                        &plan.unit_variants,
                        &mut Some(&mut plan.bound_args),
                    )?;
                    let byte = plan.source.len() - 1;
                    plan.source.push_str(";\n");
                    Some(byte)
                });
                if let Some(byte) = byte {
                    self.binding_reads.push((expr, byte, import));
                    self.direct_import(expr, name, Some(import), unused, references);
                }
            }
            if self.observe_noncall(expr, &mut scope, (&item.kind, index), imports, bindings) {
                return;
            }
            let stage = expr;
            let Some((expr, input)) = self.observe_stage(
                stage,
                imports,
                references,
                &names,
                module_scope,
                &mut pipe_stages,
            ) else {
                return;
            };
            if matches!(stage.kind, ExprKind::Member { .. })
                && let Some(binding) = names.get(&stage.id).copied()
                && let Some(root) = call_root(stage)
                && (imports.contains_key(root)
                    || bindings[declared..].contains(&root)
                    || Self::foreign_receiver(&item.kind, root, imports))
            {
                valid &= (|| {
                    let scope = self.scope(&mut scope, &item.kind, index, imports, bindings)?;
                    self.extract_member(
                        (stage, binding, root),
                        scope,
                        imports,
                        bindings,
                        unused,
                        references,
                    )
                })()
                .is_some();
                return;
            }
            let parts = Self::call_parts(stage, imports).or_else(|| self.global_construct(stage));
            let Some((binding, member, args)) = parts else {
                return;
            };
            let Some(root) = Self::probe_root(expr, binding) else {
                return;
            };
            let import = imports.get(root).copied();
            if import.is_none()
                && !bindings[declared..].contains(&root)
                && !(member.is_some() && Self::foreign_receiver(&item.kind, root, imports))
                && self.global_shadowed(root)
            {
                return;
            }
            let direct = self.direct_import(binding, root, import, unused, references);
            valid &= (|| {
                let scope = self.scope(&mut scope, &item.kind, index, imports, bindings)?;
                let args = super::render::Arguments::new(args, input)?;
                let name = names.get(&expr.id).copied();
                let end = self.attempt(|plan| plan.render_call(expr, name, scope, generic))?;
                if let Some(NamedBinding { name, .. }) = name {
                    scope.push(name);
                    bindings.push(name);
                }
                if input.is_some() && name.is_none() {
                    self.pipe_results.insert(expr.id);
                }
                self.calls.push(Call {
                    id: expr.id,
                    import: direct,
                    args,
                    callee: binding.id,
                    receiver: binding,
                    function: match &stage.kind {
                        ExprKind::Call { callee, .. } => callee.id,
                        _ => binding.id,
                    },
                    construct: self.explicit_new.contains(&stage.id),
                    member,
                    span: expr.span,
                    end,
                });
                Some(())
            })()
            .is_some();
        });
        walk_item(item, &mut |expr| {
            let elements = match &expr.kind {
                ExprKind::Array(elements) => elements.as_slice(),
                _ => &[],
            };
            for target in std::iter::once(expr).chain(elements) {
                let (iterable, is_async) = match &target.kind {
                    ExprKind::For {
                        iterable, is_async, ..
                    } => (iterable, *is_async),
                    ExprKind::Spread(iterable) if !elements.is_empty() => (iterable, false),
                    _ => continue,
                };
                let Some(names) = self.scope(&mut scope, &item.kind, index, imports, bindings)
                else {
                    continue;
                };
                let end = self.attempt(|plan| {
                    let input = if is_async { "AsyncIterable<T> | Iterable<T>" } else { "Iterable<T>" };
                    let output = if is_async { "Awaited<T>" } else { "T" };
                    write!(plan.source, "const $iterableItem{} = (<T,>($value: {input}) => undefined as unknown as {output})(", target.id.0).ok()?;
                    render(&mut plan.source, iterable, names, &mut plan.nested, &mut plan.regions, &plan.unit_variants, &mut Some(&mut plan.bound_args))?;
                    plan.source.push_str(");\n");
                    write!(plan.source, "$iterableItem{};\n", target.id.0).ok()?;
                    Some(plan.source.len() - 3)
                });
                if let Some(end) = end {
                    self.regions.push((end..end + 1, iterable.span));
                    self.iterables.push((target, end));
                    crate::walk::walk_expr(iterable, &mut |value| {
                        if let ExprKind::Identifier(name) = &value.kind {
                            if !self.used_imports.contains(&value.id)
                                && let Some(import) = imports.get(name.as_str()).copied()
                                && let Some((range, _)) =
                                    self.regions.iter().rfind(|(_, span)| *span == value.span)
                            {
                                self.binding_reads.push((value, range.end - 1, import));
                            }
                            self.direct_import(
                                value,
                                name,
                                imports.get(name.as_str()).copied(),
                                unused,
                                references,
                            );
                        }
                    });
                }
            }
        });
        if !module_scope {
            bindings.truncate(inherited);
            self.reads.bindings.truncate(inherited_reads);
            if scope.is_some() {
                self.source.push_str("}\n");
            }
        }
        valid
    }

    fn observe_noncall(
        &mut self,
        expr: &'a Expr,
        scope: &mut Option<Vec<&'a str>>,
        (item, index): (&'a ItemKind, usize),
        imports: &Imports<'a>,
        bindings: &[&'a str],
    ) -> bool {
        if let ExprKind::Unary {
            op: crate::parser::ast::UnaryOp::New,
            operand,
        } = &expr.kind
        {
            self.explicit_new.insert(operand.id);
        }
        if let ExprKind::Jsx(element) = &expr.kind {
            if let Some(names) = self.scope(scope, item, index, imports, bindings) {
                self.check_element(element, names, imports);
            }
            return true;
        }
        false
    }

    fn extract_member(
        &mut self,
        (stage, binding, root): (&'a Expr, NamedBinding<'a>, &'a str),
        scope: &mut Vec<&'a str>,
        imports: &Imports<'a>,
        bindings: &mut Vec<&'a str>,
        unused: &mut HashSet<&'a str>,
        references: &mut HashSet<ExprId>,
    ) -> Option<()> {
        let start = self.source.len();
        write!(self.source, "const {} = ", binding.name).ok()?;
        render(
            &mut self.source,
            stage,
            scope,
            &mut self.nested,
            &mut self.regions,
            &self.unit_variants,
            &mut Some(&mut self.bound_args),
        )?;
        self.extracted.push((stage, self.source.len() - 1));
        self.source.push_str(";\n");
        self.regions.push((start..self.source.len(), stage.span));
        self.direct_import(stage, root, imports.get(root).copied(), unused, references);
        scope.push(binding.name);
        bindings.push(binding.name);
        Some(())
    }

    fn global_construct(&self, stage: &'a Expr) -> Option<(&'a Expr, Option<&'a str>, &'a [Arg])> {
        if let ExprKind::Construct {
            type_name,
            args,
            spread: None,
            syntax: crate::parser::ast::ConstructSyntax::Paren,
        } = &stage.kind
            && self.globals.contains(type_name.as_str())
        {
            Some((stage, None, args.as_slice()))
        } else {
            None
        }
    }

    fn global_shadowed(&self, root: &str) -> bool {
        !self.globals.contains(root)
            || self.reads.bindings.iter().any(|(name, _)| *name == root)
            || self
                .reads
                .callbacks
                .iter()
                .any(|(_, params)| params.iter().any(|p| p.name == root))
    }

    fn all_imports_accounted_for(
        &self,
        program: &Program,
        unused: &HashSet<&str>,
        reference_count: usize,
    ) -> Option<()> {
        ((!self.calls.is_empty()
            || !self.extracted.is_empty()
            || !self.iterables.is_empty()
            || !self.binding_reads.is_empty())
            && unused.iter().all(|name| references_type(program, name))
            && self.used_imports.len() == reference_count)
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
            names.extend(self.globals.iter().copied());
            *scope = Some(names);
        }
        scope.as_mut()
    }

    fn check_jsx(&self, resolver: &mut super::TsrsResolver, dir: &Path, result: &mut TsrsResult) {
        let file = dir.join(".tangi-foreign.tsx");
        let problems =
            Project::acquire(&mut resolver.native, &resolver.project_dir).and_then(|project| {
                project
                    .snapshot_in_revision(&file, &self.source)?
                    .diagnostics()
            });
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

    fn missing_undefined_field(
        &self,
        snapshot: &crate::interop::native::Snapshot<'_>,
        span: Span,
    ) -> Option<String> {
        for call in &self.calls {
            for (index, arg) in call.args.iter().enumerate() {
                if arg.span != span && call.span != span {
                    continue;
                }
                let ExprKind::Object(values) = &arg.kind else {
                    continue;
                };
                if values
                    .iter()
                    .any(|(_, value)| matches!(value.kind, ExprKind::Spread(_)))
                {
                    continue;
                }
                let (params, _) = snapshot
                    .project_signature(call.end, call.args.iter(), Some(index))
                    .ok()?;
                let TsType::Object(fields) = &params.get(index)?.ty else {
                    continue;
                };
                if let Some(field) = fields.iter().find(|field| {
                    !field.optional
                        && matches!(field.ty, TsType::Undefined)
                        && !values.iter().any(|(name, _)| name == &field.name)
                }) {
                    return Some(field.name.clone());
                }
            }
        }
        None
    }

    fn origin(&self, byte: usize) -> Option<Span> {
        self.regions
            .iter()
            .find(|(range, _)| range.contains(&byte))
            .map(|(_, span)| *span)
    }

    fn optional_none_fields(
        &self,
        expr: &Expr,
        ty: &TsType,
        source: &str,
        omissions: &mut Vec<Range<usize>>,
    ) {
        let expr = super::render::ungrouped(expr);
        match (&expr.kind, ty) {
            (_, TsType::Union(parts)) => {
                for part in parts {
                    self.optional_none_fields(expr, part, source, omissions);
                }
            }
            (ExprKind::Object(values), TsType::Object(fields)) => {
                for (key, value) in values {
                    if matches!(value.kind, ExprKind::Spread(_)) {
                        continue;
                    }
                    let Some(field) = fields.iter().find(|field| field.name == *key) else {
                        continue;
                    };
                    let value = super::render::ungrouped(value);
                    if field.optional
                        && matches!(&value.kind, ExprKind::Identifier(name) if name == crate::type_layout::VARIANT_NONE)
                    {
                        if let Some((range, _)) = self.regions.iter().find(|(range, span)| {
                            *span == value.span && source.as_bytes().get(range.start) == Some(&b'"')
                        }) {
                            omissions.push(range.start..range.end + 1);
                        }
                    } else {
                        self.optional_none_fields(value, &field.ty, source, omissions);
                    }
                }
            }
            (ExprKind::Array(values), TsType::Array(element)) => {
                for value in values {
                    self.optional_none_fields(value, element, source, omissions);
                }
            }
            (ExprKind::Array(values) | ExprKind::Tuple(values), TsType::Tuple(elements)) => {
                for (value, element) in values.iter().zip(elements) {
                    self.optional_none_fields(value, element, source, omissions);
                }
            }
            _ => {}
        }
    }

    // Keep source offsets stable across retries. The first query uses the
    // original argument, so an exact overload always wins. On TS2379 model
    // just the keys the selected ABI omits when their value is undefined.
    fn adapt_optional_writes(
        &self,
        snapshot: &crate::interop::native::Snapshot<'_>,
        problems: &[crate::interop::native::Problem],
        source: &str,
    ) -> Option<String> {
        let mut adjusted = None;
        let mut adapted = HashSet::new();
        for problem in problems.iter().filter(|p| matches!(p.code, 2379 | 2769)) {
            for call in &self.calls {
                for (slot, arg) in call.args.iter().enumerate() {
                    let Some(range) = self.bound_args.get(&arg.id) else {
                        continue;
                    };
                    if !range.contains(&problem.start) || source.as_bytes()[range.start] != b' ' {
                        continue;
                    }
                    let Ok((params, _)) =
                        snapshot.project_signature(call.end, call.args.iter(), Some(slot))
                    else {
                        continue;
                    };
                    let Some(TsType::Object(fields) | TsType::NamedIntersection { fields, .. }) =
                        params.get(slot).map(|p| &p.ty)
                    else {
                        continue;
                    };
                    let keys: Vec<_> = fields
                        .iter()
                        .filter(|f| f.optional)
                        .map(|f| serde_json::to_string(&f.name).expect("field names are strings"))
                        .collect();
                    if keys.is_empty() || !adapted.insert(arg.id) {
                        continue;
                    }
                    let out = adjusted.get_or_insert_with(|| source.to_owned());
                    let prefix = format!("$w{}(", arg.id.0);
                    out.replace_range(range.start..range.start + prefix.len(), &prefix);
                    out.replace_range(range.end - 1..range.end, ")");
                    let keys = keys.join(" | ");
                    writeln!(out, "\ndeclare function $w{}<T>(arg:T): Omit<T, {keys}> & {{ [P in keyof T & ({keys})]?: Exclude<T[P], undefined> }};", arg.id.0).expect("infallible write");
                }
            }
        }
        adjusted
    }

    fn optional_omissions(
        &self,
        snapshot: &crate::interop::native::Snapshot<'_>,
        problems: &[crate::interop::native::Problem],
        source: &str,
    ) -> Vec<Range<usize>> {
        let mut omissions = Vec::new();
        if problems
            .iter()
            .any(|p| matches!(p.code, 2375 | 2379 | 2769))
        {
            for call in &self.calls {
                if let Ok((params, _)) = snapshot.call_signature(call.end, call.args.iter()) {
                    for (arg, param) in call.args.iter().zip(&params) {
                        if self.regions.iter().any(|(range, span)| {
                            *span == arg.span
                                && problems.iter().any(|p| {
                                    matches!(p.code, 2375 | 2379 | 2769) && range.contains(&p.start)
                                })
                        }) {
                            self.optional_none_fields(arg, &param.ty, source, &mut omissions);
                        }
                    }
                }
            }
        }
        omissions
    }

    fn run(
        &self,
        root: &Path,
        native: &mut Option<Project>,
        dir: &Path,
        result: &mut TsrsResult,
    ) -> Result<(), (Span, String)> {
        let fallback = self.calls.first().map_or_else(
            || {
                self.extracted
                    .first()
                    .or_else(|| self.iterables.first())
                    .map(|(expr, _)| expr.span)
                    .or_else(|| self.binding_reads.first().map(|(expr, _, _)| expr.span))
                    .expect("foreign query has a projection")
            },
            |call| call.span,
        );
        let file = dir.join(".tangi-foreign.ts");
        let project = Project::acquire(native, root).map_err(|e| (fallback, e))?;
        let mut snapshot = project
            .snapshot_in_revision(&file, &self.source)
            .map_err(|e| (fallback, e))?;
        let mut adjusted: Option<String> = None;
        // A callable/constructible value uses its ordinary call signature.
        // Only construct-only values acquire an implicit `new`.
        let mut constructed: HashSet<_> = self
            .calls
            .iter()
            .filter(|call| call.construct)
            .map(|call| call.callee)
            .collect();
        for _ in 0..self.calls.len() {
            let mut construction_source = None;
            for call in &self.calls {
                if constructed.contains(&call.callee) {
                    continue;
                }
                if let Some(start) = snapshot
                    .implicit_construct(call.end)
                    .map_err(|e| (call.span, e))?
                {
                    let source = construction_source.get_or_insert_with(|| {
                        adjusted.as_deref().unwrap_or(&self.source).to_owned()
                    });
                    if start < 4 || &source[start - 4..start] != "    " {
                        return Err((call.span, "missing foreign construction prefix".into()));
                    }
                    source.replace_range(start - 4..start, "new ");
                    constructed.insert(call.callee);
                }
            }
            let Some(source) = construction_source else {
                break;
            };
            adjusted = Some(source);
            snapshot = project
                .snapshot_in_revision(&file, adjusted.as_deref().unwrap_or(&self.source))
                .map_err(|e| (fallback, e))?;
        }
        let mut problems = snapshot.diagnostics().map_err(|e| (fallback, e))?;
        // Optional None fields may be omitted under exact optional types.
        for _ in 0..self.regions.len() {
            let source = adjusted.as_deref().unwrap_or(&self.source);
            let omissions = self.optional_omissions(&snapshot, &problems, source);
            let writes = if omissions.is_empty() {
                self.adapt_optional_writes(&snapshot, &problems, source)
            } else {
                None
            };
            let progress = writes.is_some() || !omissions.is_empty();
            if !progress {
                break;
            }
            if writes.is_some() {
                adjusted = writes;
            }
            for range in omissions {
                adjusted
                    .get_or_insert_with(|| self.source.clone())
                    .replace_range(range.clone(), &" ".repeat(range.len()));
            }
            snapshot = project
                .snapshot_in_revision(&file, adjusted.as_deref().unwrap_or(&self.source))
                .map_err(|e| (fallback, e))?;
            problems = snapshot.diagnostics().map_err(|e| (fallback, e))?;
        }
        result.queried = true;
        for problem in problems {
            let span = self.origin(problem.start).unwrap_or(fallback);
            let message = if matches!(problem.code, 2580 | 2591) {
                problem.message.replace("npm i --save-dev", "bun add --dev")
            } else if matches!(problem.code, 2345 | 2379 | 2741)
                && let Some(field) = self.missing_undefined_field(&snapshot, span)
            {
                format!(
                    "{} Use a typed TypeScript wrapper to supply `{field}: undefined`.",
                    problem.message
                )
            } else {
                problem.message
            };
            result
                .diagnostics
                .push(Diagnostic::error(message, span).with_code(format!("TS{}", problem.code)));
        }
        snapshot
            .resolve_imported_types(&mut result.exports)
            .map_err(|e| (fallback, e))?;
        // Keep imported data available when another method rejects an argument.
        for &(expr, byte, (module, export)) in &self.binding_reads {
            let native = snapshot.type_at(byte).map_err(|error| (expr.span, error))?;
            if matches!(native.flags(), 1 | 2) {
                return Err((
                    expr.span,
                    "foreign result is any or unknown; validate it in a typed wrapper".into(),
                ));
            }
            let ty = match native
                .project_declaration()
                .map_err(|error| (expr.span, error))?
            {
                Some(ty) => ty,
                None => self.project_result(expr.id, expr.span, &native, result)?,
            };
            self.cache_result(expr.id, expr.span, &native, result);
            self.resolve_reads(expr.id, &native, &ty, result)?;
            result.calls.insert(expr.id, ty.clone());
            result
                .exports
                .entry(module.to_owned())
                .or_default()
                .push(DtsExport {
                    name: export.to_owned(),
                    ts_type: ty,
                });
        }
        if result
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.severity == crate::diagnostic::Severity::Error)
        {
            // Preserve a valid inner call even when its outer member is unfinished.
            for call in &self.calls {
                if let Ok(receiver) = snapshot.type_at(call.end - 1) {
                    self.cache_result(call.id, call.span, &receiver, result);
                }
            }
            for &(expr, byte) in &self.extracted {
                if let Ok(receiver) = snapshot.type_at(byte) {
                    self.cache_result(expr.id, expr.span, &receiver, result);
                }
            }
            return Ok(());
        }
        self.project_extracted(&snapshot, result)?;
        for &(expr, byte) in &self.iterables {
            let native = snapshot.type_at(byte).map_err(|error| (expr.span, error))?;
            let item = self.project_result(expr.id, expr.span, &native, result)?;
            result.calls.insert(expr.id, item);
        }
        self.project_calls(&snapshot, &constructed, result)?;
        self.project_contextual_reads(&snapshot, result)
    }

    fn project_extracted(
        &self,
        snapshot: &crate::interop::native::Snapshot<'_>,
        result: &mut TsrsResult,
    ) -> Result<(), (Span, String)> {
        for &(expr, byte) in &self.extracted {
            let (id, span) = (expr.id, expr.span);
            if snapshot.receiver_sensitive(byte).map_err(|e| (span, e))? {
                result.diagnostics.push(Diagnostic::warning(
                    "extracting this JavaScript method loses its receiver; use an explicit forwarding callback",
                    span,
                ).with_code("W021"));
            }
            let receiver = snapshot.type_at(byte).map_err(|e| (span, e))?;
            let ty = self.project_result(id, span, &receiver, result)?;
            result.calls.insert(id, ty);
            // Non-callable member results are checked through their receiver.
            // Carry that occurrence's native fields as well as the extracted
            // value, rather than leaving an opaque imported binding behind.
            if !matches!(result.calls.get(&id), Some(TsType::Function { .. }))
                && let ExprKind::Member { object, .. } = &expr.kind
                // Aliases are projected via their original producer, not here:
                // eagerly expanding them would demand unrelated SDK fields.
                && self.reads.by_source.contains_key(&object.id)
                && let Some((range, _)) = self.regions.iter().find(|(_, span)| *span == object.span)
            {
                let receiver = snapshot
                    .type_at(range.end - 1)
                    .map_err(|e| (object.span, e))?;
                let ty = self.project_result(object.id, object.span, &receiver, result)?;
                result.calls.insert(object.id, ty);
            }
        }
        Ok(())
    }

    fn project_calls(
        &self,
        snapshot: &crate::interop::native::Snapshot<'_>,
        constructed: &HashSet<ExprId>,
        result: &mut TsrsResult,
    ) -> Result<(), (Span, String)> {
        for call in &self.calls {
            let (params, returned) = snapshot
                .call_signature(call.end, call.args.iter())
                .map_err(|e| (call.span, e))?;
            let value = self.project_result(call.id, call.span, &returned, result)?;
            let ts_type = TsType::Function {
                params,
                return_type: Box::new(value),
            };
            // A nested path uses this invocation's selected overload, not a
            // second lookup through an incomplete outer object projection.
            if call.function != call.callee {
                result.calls.insert(call.function, ts_type.clone());
            }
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
                let mut export_type = ts_type.clone();
                let mut receiver = call.receiver;
                while let ExprKind::Member { object, field } = &receiver.kind {
                    export_type = TsType::Object(vec![ObjectField {
                        name: field.clone(),
                        ty: export_type,
                        optional: false,
                    }]);
                    receiver = object;
                }
                let exports = result.exports.entry(module.into()).or_default();
                if !exports.iter().any(|e| e.name == export) {
                    exports.push(DtsExport {
                        name: export.into(),
                        ts_type: export_type,
                    });
                }
            }
            result.calls.insert(call.callee, ts_type);
            if constructed.contains(&call.callee) {
                result.constructs.insert(call.callee);
                result.constructs.insert(call.function);
            }
        }
        Ok(())
    }

    fn project_contextual_reads(
        &self,
        snapshot: &crate::interop::native::Snapshot<'_>,
        result: &mut TsrsResult,
    ) -> Result<(), (Span, String)> {
        // Callback primitives retain their Tangi type, but member selection is
        // owned by the native contextual signature, not Tangi's record rules.
        // Attach evidence only to this receiver occurrence.
        for member in &self.reads.contextual_reads {
            let ExprKind::Member { object, field } = &member.kind else {
                unreachable!()
            };
            let Some((range, _)) = self.regions.iter().find(|(_, span)| *span == object.span)
            else {
                continue;
            };
            let receiver = snapshot
                .type_at(range.start)
                .map_err(|e| (member.span, e))?;
            if let Some(map) = receiver.standard_map().map_err(|e| (member.span, e))? {
                result.calls.insert(object.id, map);
                continue;
            }
            let Some((selected, optional)) = receiver
                .lookup_property(field)
                .map_err(|e| (member.span, e))?
            else {
                continue;
            };
            let ty = self.project_result(member.id, member.span, &selected, result)?;
            result.calls.insert(
                object.id,
                TsType::Object(vec![ObjectField {
                    name: field.clone(),
                    ty,
                    optional,
                }]),
            );
        }
        Ok(())
    }

    fn cache_result(
        &self,
        id: ExprId,
        span: Span,
        receiver: &ForeignType<'_>,
        result: &mut TsrsResult,
    ) {
        if let Some(reference) = receiver.reference() {
            result.expression_types.insert(span, reference.clone());
            if let Some(members) = self.reads.by_source.get(&id) {
                for member in members {
                    if let ExprKind::Member { object, .. } = &member.kind {
                        result
                            .expression_types
                            .insert(object.span, reference.clone());
                    }
                }
            }
        }
    }

    fn project_result(
        &self,
        id: ExprId,
        span: Span,
        receiver: &ForeignType<'_>,
        result: &mut TsrsResult,
    ) -> Result<TsType, (Span, String)> {
        if matches!(receiver.flags(), 1 | 2) {
            return Err((
                span,
                "foreign result is any or unknown; validate it in a typed wrapper".into(),
            ));
        }
        self.cache_result(id, span, receiver, result);
        if let Some(map) = receiver.standard_map().map_err(|e| (span, e))? {
            return Ok(map);
        }
        // Only narrow a producer when every use selects a field. In particular,
        // nullable receivers and values that escape must keep their contracts.
        if let Some(members) = self.reads.by_source.get(&id)
            && !self.reads.whole.contains(&id)
            && receiver.can_select_result_fields().map_err(|e| (span, e))?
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
        let projected = receiver
            .project_preserving(&self.local_type_names)
            .map_err(|e| (span, e))?;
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
        let opaque = matches!(
            projected,
            TsType::Named(_) | TsType::NamedIntersection { .. }
        );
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
        ExprKind::Call { callee, .. } | ExprKind::Unwrap(callee) => call_root(callee),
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
            if let Some(default) = &param.default {
                out.push_str(" = ");
                out.push_str(&super::probe_gen::type_expr_to_ts(default));
            }
            out.push(',');
        }
        out.push('>');
    }
    Some(())
}
