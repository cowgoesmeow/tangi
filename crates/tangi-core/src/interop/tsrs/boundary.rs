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

#[derive(Clone, Copy)]
enum NativeReceiver<'a> {
    Annotated(&'a crate::parser::ast::TypeExpr),
    Module(&'static str),
}

fn literal_receiver(expr: &Expr) -> Option<NativeReceiver<'static>> {
    Some(NativeReceiver::Module(match expr.kind {
        ExprKind::Array(_) => "Array",
        ExprKind::String(_) => "String",
        ExprKind::Number(_) => "Number",
        ExprKind::Bool(_) => "Boolean",
        _ => return None,
    }))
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
    indexed: Vec<&'a Expr>,
    record_checks: Vec<(&'a Expr, usize)>,
    foreign_bindings: HashSet<&'a str>,
    module_literals: HashMap<&'a str, NativeReceiver<'a>>,
}

#[derive(Default)]
struct FieldReads<'a> {
    bindings: Vec<(&'a str, Option<ExprId>)>,
    callbacks: Vec<(Span, &'a [crate::parser::ast::Param])>,
    method: Option<ExprId>,
    receiver: Option<ExprId>,
    whole: HashSet<ExprId>,
    schema_inputs: HashSet<ExprId>,
    by_source: HashMap<ExprId, Vec<&'a Expr>>,
    contextual_reads: Vec<&'a Expr>,
    index_receivers: HashMap<ExprId, Vec<&'a Expr>>,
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
        if let ExprKind::Call { callee, args, .. } = &expr.kind {
            if matches!(&callee.kind, ExprKind::Member { object, field }
                if field == "validate" && matches!(&object.kind, ExprKind::Identifier(name) if name == "StandardSchema"))
                && let Some(Arg::Positional(schema)) = args.first()
            {
                self.schema_inputs.insert(self.source(schema));
            }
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
        if let ExprKind::Index { object, .. } = &expr.kind {
            let source = self.source(object);
            self.receiver = Some(object.id);
            self.index_receivers.entry(source).or_default().push(expr);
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
    let native_traits: HashSet<_> = program
        .items
        .iter()
        .filter_map(|item| match &item.kind {
            ItemKind::TraitDecl(decl) => Some(decl.name.as_str()),
            _ => None,
        })
        .chain(
            resolved
                .values()
                .flat_map(|module| module.trait_decls.iter().map(|decl| decl.name.as_str())),
        )
        .collect();
    if program.items.iter().any(|item| matches!(&item.kind, ItemKind::Function(function)
        if function.type_params.iter().any(|param|
            param.bounds.iter().any(|bound| native_traits.contains(bound.as_str()))
            || param.constraint.as_ref().is_some_and(|ty| native_traits.contains(type_expr_to_ts(ty).as_str())))))
    {
        // Native trait bounds are resolved by Tangi, not ambient TS names.
        return None;
    }
    let native_methods: HashSet<_> = program
        .items
        .iter()
        .filter_map(|item| match &item.kind {
            ItemKind::ForBlock(block) => Some(block),
            _ => None,
        })
        .chain(
            resolved
                .values()
                .flat_map(|module| module.for_blocks.iter()),
        )
        .flat_map(|block| {
            block
                .functions
                .iter()
                .map(|function| function.name.as_str())
        })
        .collect();
    if !native_methods.is_empty()
        && program.items.iter().any(|item| {
            let mut native = false;
            walk_item(item, &mut |expr| {
                if let ExprKind::Call { callee, .. } = &expr.kind
                    && let ExprKind::Member { field, .. } = &callee.kind
                    && native_methods.contains(field.as_str())
                {
                    native = true;
                }
            });
            native
        })
    {
        // Before native inference, a method name may belong to a Tangi impl.
        // Keep native dispatch first and query imported symbol identities,
        // rather than checking a nonexistent JavaScript prototype member.
        return None;
    }
    let mut plan = Plan::default();
    let stdlib = crate::stdlib::StdlibRegistry::new();
    let mut candidates = HashSet::new();
    let mut member_access = false;
    for item in &program.items {
        // A primitive annotation isn't a use of the ambient `Object` value.
        // Only plan receiver probes for members; resolving a synthetic global
        // would displace the incremental import snapshot on every edit.
        walk_item(item, &mut |expr| {
            member_access |= matches!(expr.kind, ExprKind::Member { .. });
            let (mut root, member) = match &expr.kind {
                ExprKind::Call { callee, .. } => (
                    callee.as_ref(),
                    matches!(callee.kind, ExprKind::Member { .. }),
                ),
                ExprKind::Construct { type_name, .. } => {
                    let (root, _) = constructor_target(type_name);
                    if !matches!(&item.kind, ItemKind::Function(f) if f.params.iter().any(|p| p.name == root))
                    {
                        candidates.insert(root);
                    }
                    return;
                }
                _ => return,
            };
            while let ExprKind::Member { object, .. } | ExprKind::Index { object, .. } = &root.kind
            {
                root = object;
            }
            if let ExprKind::Identifier(name) = &root.kind
                && !(member && stdlib.is_module(name) && !native_static_operation(expr, name))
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
            ItemKind::TypeDecl(decl)
                if matches!(decl.def, crate::parser::ast::TypeDef::Union(_)) =>
            {
                candidates.remove(decl.name.as_str());
            }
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
    // A module binding can supply a receiver to a different item. The call
    // planner below tracks scopes and shadowing, so only gate on syntax here.
    if imports.is_empty() && plan.globals.is_empty() && !member_access {
        return None;
    }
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
    // construct overloads of the same value (e.g. Date), or resolve a
    // qualified uppercase call such as Date.UTC in the owner's namespace.
    if !direct
        && (!plan.explicit_new.is_empty()
            || plan
                .extracted
                .iter()
                .any(|(expr, _)| matches!(expr.kind, ExprKind::Construct { .. }))
            || plan.calls.iter().any(|call| {
                call.member.is_some() && matches!(call.receiver.kind, ExprKind::Construct { .. })
            }))
    {
        let mut constructors = Plan {
            globals: plan.globals,
            source: plan.source[..prelude].to_owned(),
            constructors_only: true,
            ..Plan::default()
        };
        constructors.collect_calls(program, &imports);
        let mut result = resolver.symbol_imports(program, resolved, dir, paths);
        if (!constructors.calls.is_empty() || !constructors.extracted.is_empty())
            && result.diagnostics.is_empty()
        {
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
            && plan.record_checks.is_empty()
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
        result.predicates.clear();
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
        Some(imports)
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
                    | ExprKind::Index { .. }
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

    fn declare_locals<'s: 'a>(
        &mut self,
        program: &'s Program,
        bindings: &mut Vec<&'s str>,
    ) -> Option<()> {
        for item in &program.items {
            // `typeof` aliases in the probe may refer to a local table,
            // even when the foreign call itself never reads the table.
            if let ItemKind::Const(decl) = &item.kind
                && let ConstBinding::Name(name) = &decl.binding
                && let Some(literal) = crate::resolve::literal_contract(&decl.value)
            {
                let ty = decl.type_ann.as_ref().unwrap_or(&literal);
                writeln!(
                    self.source,
                    "declare const {name}: {};",
                    type_expr_to_ts(ty)
                )
                .ok()?;
                bindings.push(name);
                if let Some(receiver) = literal_receiver(&decl.value) {
                    self.module_literals.insert(
                        name,
                        decl.type_ann
                            .as_ref()
                            .map_or(receiver, NativeReceiver::Annotated),
                    );
                }
            }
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
                let inherited_base = decl.attrs.class.as_deref().filter(|base| !base.is_empty())
                    .filter(|base| imports.contains_key(base) || self.globals.contains(base))
                    .filter(|_| !program.items.iter().any(|item| matches!(&item.kind,
                        ItemKind::ForBlock(block) if block.type_name.base_name().as_deref() == Some(decl.name.as_str())
                            && block.functions.iter().any(|function| function.name == "constructor"))));
                if let Some(base) = inherited_base {
                    // Native extends inherits every construct signature, unlike
                    // ConstructorParameters, which keeps only the last overload.
                    writeln!(self.source, "declare class {} extends {base} {{", decl.name).ok()?;
                    for field in decl.def.record_fields() {
                        if decl.attrs.private_fields.contains(&field.name) {
                            continue;
                        }
                        let annotation = match &field.type_ann.kind {
                            crate::parser::ast::TypeExprKind::Named {
                                name, type_args, ..
                            } if name == "__ReadonlyField" && type_args.len() == 1 => &type_args[0],
                            _ => &field.type_ann,
                        };
                        writeln!(
                            self.source,
                            "{}: {};",
                            serde_json::Value::from(field.name.as_str()),
                            type_expr_to_ts(annotation)
                        )
                        .ok()?;
                    }
                    self.source.push_str("}\n");
                    self.globals.insert(decl.name.as_str());
                } else {
                    self.source
                        .push_str(&type_decl_with_variants_to_ts(decl, &bare_variants));
                    self.source.push('\n');
                }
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
                if let Some(method) = self.date_receiver_method(call) {
                    // The factory is checked by Tangi. TSRS should resolve the
                    // instance method, not a fictional Date.fromMillis static.
                    write!(self.source, "(null! as Date).{method}").ok()?;
                } else {
                    render(
                        &mut self.source,
                        callee,
                        scope,
                        &mut self.nested,
                        &mut self.regions,
                        &self.unit_variants,
                        &mut Some(&mut self.bound_args),
                    )?;
                }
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
            } => {
                let (root, member) = constructor_target(type_name);
                imports.contains_key(root).then_some((expr, member, args))
            }
            _ => None,
        }
    }

    fn foreign_receiver(item: &ItemKind, root: &str, imports: &Imports<'_>) -> bool {
        let ItemKind::Function(function) = item else {
            return false;
        };
        function.params.iter().any(|param| {
            param.name == root
                && param
                    .type_ann
                    .as_ref()
                    .is_some_and(|ty| foreign_receiver_type(ty, imports))
        })
    }

    fn probe_root<'e>(expr: &'e Expr, binding: &'e Expr) -> Option<&'e str> {
        if let ExprKind::Construct { type_name, .. } = &expr.kind {
            Some(constructor_target(type_name).0)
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
        while let ExprKind::Member { object, .. } | ExprKind::Index { object, .. } = &base.kind {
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
        let mut native_receivers: HashMap<_, _> = names
            .values()
            .filter_map(|binding| {
                binding
                    .annotation
                    .map(|ty| (binding.name, NativeReceiver::Annotated(ty)))
            })
            .collect();
        if let ItemKind::Function(function) = &item.kind {
            native_receivers.extend(function.params.iter().filter_map(|param| {
                param
                    .type_ann
                    .as_ref()
                    .map(|ty| (param.name.as_str(), NativeReceiver::Annotated(ty)))
            }));
        }
        walk_item(item, &mut |expr| {
            let Some(binding) = names
                .get(&expr.id)
                .filter(|binding| binding.annotation.is_none())
            else {
                return;
            };
            if let Some(receiver) = literal_receiver(expr) {
                native_receivers.insert(binding.name, receiver);
            }
        });
        let native_registry = crate::stdlib::StdlibRegistry::new();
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
                && !matches!(&expr.kind, ExprKind::Construct { type_name, .. } if type_name.contains('.'))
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
            let module_receiver = call_root(stage).filter(|root| {
                self.module_literals.contains_key(root)
                    && !matches!(&item.kind, ItemKind::Function(f) if f.params.iter().any(|p| p.name == *root))
                    && !bindings[declared..].contains(root)
            });
            if let Some(root) = module_receiver {
                native_receivers
                    .entry(root)
                    .or_insert(self.module_literals[root]);
            }
            if native_receiver_operation(stage, &native_receivers, imports, &native_registry) {
                return;
            }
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
            if names.contains_key(&stage.id)
                && matches!(
                    stage.kind,
                    ExprKind::Array(_)
                        | ExprKind::String(_)
                        | ExprKind::Number(_)
                        | ExprKind::Bool(_)
                )
                && let Some(binding) = names.get(&stage.id).copied()
            {
                // declare_locals already emitted the module's literal contract.
                if module_scope && self.module_literals.contains_key(binding.name) {
                    return;
                }
                valid &= (|| {
                    let scope = self.scope(&mut scope, &item.kind, index, imports, bindings)?;
                    self.extract_member(
                        (stage, binding, ""),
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
            if matches!(stage.kind, ExprKind::Member { .. } | ExprKind::Index { .. })
                && let Some(binding) = names.get(&stage.id).copied()
                && let Some(root) = call_root(stage)
                && (imports.contains_key(root)
                    || bindings[declared..].contains(&root)
                    || Self::foreign_receiver(&item.kind, root, imports))
                && (!matches!(stage.kind, ExprKind::Index { .. })
                    || self.foreign_root(&item.kind, root, imports))
            {
                let foreign = self.foreign_root(&item.kind, root, imports);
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
                if foreign {
                    self.foreign_bindings.insert(binding.name);
                }
                return;
            }
            if tangi_static_operation(stage, imports) && self.date_receiver_method(stage).is_none()
            {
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
                && !(member.is_some() && module_receiver == Some(root))
                && !(bindings.contains(&root) && matches!(member, Some("call" | "apply" | "bind")))
                && !(member.is_some() && Self::foreign_receiver(&item.kind, root, imports))
                && self.global_shadowed(root)
            {
                return;
            }
            let direct = self.direct_import(binding, root, import, unused, references);
            let foreign = self.foreign_root(&item.kind, root, imports);
            valid &= (|| {
                let scope = self.scope(&mut scope, &item.kind, index, imports, bindings)?;
                let args = super::render::Arguments::new(args, input)?;
                let name = names.get(&expr.id).copied();
                let Some(end) = self.attempt(|plan| plan.render_call(expr, name, scope, generic))
                else {
                    // A local argument may depend on native-only syntax. Ask
                    // TSRS for the callable itself, then check those arguments
                    // in the original scope rather than guessing their types.
                    if let ExprKind::Construct { type_name, .. } = &expr.kind
                        && member.is_some()
                        && !self.explicit_new.contains(&expr.id)
                    {
                        let start = self.source.len();
                        writeln!(self.source, "void {type_name};").ok()?;
                        self.extracted.push((expr, self.source.len() - 3));
                        self.regions.push((start..self.source.len(), expr.span));
                        return Some(());
                    }
                    return None;
                };
                if let Some(NamedBinding { name, .. }) = name {
                    scope.push(name);
                    bindings.push(name);
                    if foreign {
                        self.foreign_bindings.insert(name);
                    }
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
        let mut record_stages = HashSet::new();
        walk_item(item, &mut |expr| {
            if !imports.contains_key("Record")
                && let Some(input) = record_input(expr, &mut record_stages)
                && !tangi_static_operation(input, imports)
                && let Some(names) = self.scope(&mut scope, &item.kind, index, imports, bindings)
            {
                if let Some(byte) = self.attempt(|plan| {
                    plan.source.push_str("const ");
                    let byte = plan.source.len();
                    write!(plan.source, "$recordInput{} = ", input.id.0).ok()?;
                    render(
                        &mut plan.source,
                        input,
                        names,
                        &mut plan.nested,
                        &mut plan.regions,
                        &plan.unit_variants,
                        &mut Some(&mut plan.bound_args),
                    )?;
                    plan.source.push_str(";\n");
                    Some(byte)
                }) {
                    self.record_checks.push((input, byte));
                }
            }
            if matches!(expr.kind, ExprKind::Index { .. })
                && let Some(root) = call_root(expr)
                && self.foreign_root(&item.kind, root, imports)
            {
                // Query the connected expression, including unique-symbol keys.
                // A rendered callback already supplies its contextual scope.
                if self.regions.iter().any(|(_, span)| *span == expr.span) {
                    self.indexed.push(expr);
                } else if let Some(names) =
                    self.scope(&mut scope, &item.kind, index, imports, bindings)
                {
                    let rendered = self.attempt(|plan| {
                        plan.source.push_str("void (");
                        render(
                            &mut plan.source,
                            expr,
                            names,
                            &mut plan.nested,
                            &mut plan.regions,
                            &plan.unit_variants,
                            &mut Some(&mut plan.bound_args),
                        )?;
                        plan.source.push_str(");\n");
                        Some(())
                    });
                    if rendered.is_some() {
                        self.indexed.push(expr);
                    }
                }
            }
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
        write!(self.source, "const {}", binding.name).ok()?;
        if let Some(annotation) = binding.annotation {
            write!(self.source, ":{}", type_expr_to_ts(annotation)).ok()?;
        }
        self.source.push_str(" = ");
        render(
            &mut self.source,
            stage,
            scope,
            &mut self.nested,
            &mut self.regions,
            &self.unit_variants,
            &mut Some(&mut self.bound_args),
        )?;
        self.source.push_str(";\n");
        // Query a binding token, not a closing bracket: TSRS's token lookup
        // at `]` may select the last element (or no element for an empty array).
        write!(self.source, "const $extracted{} = ", stage.id.0).ok()?;
        let value_start = self.source.len();
        self.source.push_str(binding.name);
        self.extracted.push((stage, value_start));
        self.source.push_str(";\n");
        self.regions.push((start..self.source.len(), stage.span));
        self.direct_import(stage, root, imports.get(root).copied(), unused, references);
        scope.push(binding.name);
        bindings.push(binding.name);
        Some(())
    }

    fn date_receiver_method<'e>(&self, call: &'e Expr) -> Option<&'e str> {
        let ExprKind::Call { callee, .. } = &call.kind else {
            return None;
        };
        let ExprKind::Member { object, field } = &callee.kind else {
            return None;
        };
        let ExprKind::Call { callee, .. } = &object.kind else {
            return None;
        };
        let ExprKind::Member {
            object,
            field: factory,
        } = &callee.kind
        else {
            return None;
        };
        (matches!(factory.as_str(), "from" | "fromMillis")
            && matches!(&object.kind, ExprKind::Identifier(root) if root == "Date")
            && !self.global_shadowed("Date"))
        .then_some(field)
    }

    fn global_construct(&self, stage: &'a Expr) -> Option<(&'a Expr, Option<&'a str>, &'a [Arg])> {
        if let ExprKind::Construct {
            type_name,
            args,
            spread: None,
            syntax: crate::parser::ast::ConstructSyntax::Paren,
        } = &stage.kind
        {
            let (root, member) = constructor_target(type_name);
            self.globals
                .contains(root)
                .then_some((stage, member, args.as_slice()))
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
            || !self.record_checks.is_empty()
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
                    .or_else(|| self.record_checks.first().map(|(expr, _)| expr.span))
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
        for &(input, byte) in &self.record_checks {
            snapshot
                .type_at(byte)
                .and_then(|native| native.validate_record_input())
                .map_err(|error| (input.span, error))?;
        }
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
            let mut diagnostic =
                Diagnostic::error(message, span).with_code(format!("TS{}", problem.code));
            if problem.code == 2345
                && snapshot
                    .array_to_fixed_tuple_argument(problem.start)
                    .map_err(|error| (span, error))?
            {
                diagnostic = diagnostic.with_help(
                    "use a tuple literal such as `(first, second)` instead of an array; fixed tuple parameters require exactly their declared number of elements",
                );
            }
            result.diagnostics.push(diagnostic);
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
            let ty = if self.reads.schema_inputs.contains(&expr.id) {
                self.project_result(expr.id, expr.span, &native, result)?
            } else {
                match native
                    .project_declaration()
                    .map_err(|error| (expr.span, error))?
                {
                    Some(ty) => ty,
                    None => self.project_result(expr.id, expr.span, &native, result)?,
                }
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
        for expr in &self.indexed {
            if let Some((range, _)) = self.regions.iter().find(|(_, span)| *span == expr.span) {
                let selected = snapshot
                    .index_type_at_end(range.end)
                    .map_err(|e| (expr.span, e))?;
                let ty = self.project_result(expr.id, expr.span, &selected, result)?;
                result.calls.entry(expr.id).or_insert(ty);
            }
        }
        self.project_contextual_reads(&snapshot, result)
    }

    fn project_extracted(
        &self,
        snapshot: &crate::interop::native::Snapshot<'_>,
        result: &mut TsrsResult,
    ) -> Result<(), (Span, String)> {
        for &(expr, byte) in &self.extracted {
            let (id, span) = (expr.id, expr.span);
            let receiver = snapshot.type_at(byte).map_err(|e| (span, e))?;
            if let ExprKind::Construct {
                args, type_name, ..
            } = &expr.kind
            {
                let ty = receiver.common_call(args.len()).map_err(|e| (span, e))?;
                result
                    .calls
                    .insert(id, project_member(constructor_target(type_name).1, ty));
                continue;
            }
            if snapshot
                .receiver_sensitive(&receiver)
                .map_err(|e| (span, e))?
            {
                result.diagnostics.push(Diagnostic::warning(
                    "extracting this JavaScript method loses its receiver; use an explicit forwarding callback",
                    span,
                ).with_code("W021"));
            }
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
            if matches!(&value, TsType::Primitive(name) if name == "boolean")
                && let Some(predicate) = snapshot
                    .call_predicate(call.end)
                    .map_err(|e| (call.span, e))?
            {
                result.predicates.insert(call.id, predicate);
            }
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
            let ts_type = project_member(call.member, ts_type);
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
            let Some((selected, optional)) = receiver
                .lookup_property(field)
                .map_err(|e| (member.span, e))?
            else {
                continue;
            };
            let ty = self.project_result(member.id, member.span, &selected, result)?;
            if let Some(reference) = receiver
                .standard_reference()
                .map_err(|e| (member.span, e))?
            {
                result.calls.insert(object.id, reference);
                result.calls.insert(member.id, ty);
                continue;
            }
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
            if let Some(indices) = self.reads.index_receivers.get(&id) {
                for index in indices {
                    if let ExprKind::Index { object, .. } = &index.kind {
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
        if self.reads.schema_inputs.contains(&id)
            && let Some((protocol, _)) = receiver
                .lookup_property("~standard")
                .map_err(|e| (span, e))?
            && let Some((types, optional)) =
                protocol.lookup_property("types").map_err(|e| (span, e))?
        {
            // Only project the phantom input/output pair. Walking the validator
            // object also expands library internals unrelated to this call.
            let types = types
                .project_preserving(&self.local_type_names)
                .map_err(|e| (span, e))?;
            return Ok(TsType::Object(vec![ObjectField {
                name: "~standard".into(),
                optional: false,
                ty: TsType::Object(vec![ObjectField {
                    name: "types".into(),
                    optional,
                    ty: types,
                }]),
            }]));
        }
        if let Some(reference) = receiver
            .standard_reference_preserving(&self.local_type_names)
            .map_err(|e| (span, e))?
        {
            self.resolve_reads(id, receiver, &reference, result)?;
            return Ok(reference);
        }
        if self.reads.index_receivers.contains_key(&id)
            && !self.reads.whole.contains(&id)
            && !self.reads.by_source.contains_key(&id)
            && receiver.can_select_result_fields().map_err(|e| (span, e))?
        {
            // Index occurrences carry their selected native type separately.
            // Their receiver needs no reconstructed string-keyed fields; retain
            // its native reference above, including unique-symbol identity.
            return Ok(TsType::Object(Vec::new()));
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

fn project_member(member: Option<&str>, ty: TsType) -> TsType {
    let Some(name) = member else { return ty };
    TsType::Object(vec![ObjectField {
        name: name.into(),
        ty,
        optional: false,
    }])
}

fn call_root(expr: &Expr) -> Option<&str> {
    match &expr.kind {
        ExprKind::Identifier(name) => Some(name),
        ExprKind::Call { callee, .. } | ExprKind::Unwrap(callee) => call_root(callee),
        ExprKind::Member { object, .. } | ExprKind::Index { object, .. } => call_root(object),
        ExprKind::Unary {
            op: crate::parser::ast::UnaryOp::Optional,
            operand,
        }
        | ExprKind::Grouped(operand) => call_root(operand),
        _ => None,
    }
}

// Render only supported source expressions; all type evidence comes from formals.
fn references_type(program: &Program, name: &str) -> bool {
    if program.items.iter().any(|item| {
        matches!(&item.kind,
        ItemKind::TypeDecl(decl) if decl.attrs.class.as_deref() == Some(name))
    }) {
        return true;
    }
    let names = HashMap::from([(name.to_owned(), String::new())]);
    program.items.iter().any(|item| matches!(&item.kind, ItemKind::Function(f) if f.params.iter().filter_map(|p|p.type_ann.as_ref()).chain(&f.return_type).any(|ty| super::probe_gen::type_expr_references_imports(ty, &names))))
}

fn type_parameters(out: &mut String, params: &[crate::parser::ast::TypeParam]) -> Option<()> {
    out.push_str(&super::probe_gen::function_type_params_to_ts(params));
    Some(())
}

fn native_receiver(ty: &crate::parser::ast::TypeExpr) -> bool {
    use crate::parser::ast::TypeExprKind;
    match &ty.kind {
        TypeExprKind::Named { name, .. } => matches!(
            name.as_str(),
            "Array"
                | "ReadonlyArray"
                | "Map"
                | "ReadonlyMap"
                | "Set"
                | "ReadonlySet"
                | "Date"
                | "Promise"
                | "string"
                | "number"
                | "boolean"
        ),
        TypeExprKind::Array(_) | TypeExprKind::Tuple(_) | TypeExprKind::Function { .. } => true,
        _ => false,
    }
}

fn native_static_operation(expr: &Expr, root: &str) -> bool {
    if tangi_static_operation(expr, &HashMap::new()) {
        return false;
    }
    let ExprKind::Call { callee, .. } = &expr.kind else {
        return false;
    };
    let ExprKind::Member { field, .. } = &callee.kind else {
        return false;
    };
    match root {
        "Promise" => matches!(
            field.as_str(),
            "all" | "allSettled" | "any" | "race" | "resolve" | "reject"
        ),
        "Object" => matches!(
            field.as_str(),
            "hasOwn" | "entries" | "fromEntries" | "freeze" | "keys" | "values" | "assign"
        ),
        "Array" => matches!(field.as_str(), "isArray" | "from" | "of"),
        "Reflect" | "Date" | "String" | "Number" | "Math" => true,
        _ => false,
    }
}

// Qualified uppercase calls share an AST node with enum construction.
// Resolve the owner, but ask TSRS about the complete call.
fn constructor_target(name: &str) -> (&str, Option<&str>) {
    name.split_once('.')
        .map_or((name, None), |(root, member)| (root, Some(member)))
}

fn tangi_static_operation(expr: &Expr, imports: &Imports<'_>) -> bool {
    if !matches!(expr.kind, ExprKind::Call { .. }) {
        return false;
    }
    let registry = crate::stdlib::StdlibRegistry::new();
    let mut native = false;
    crate::walk::walk_expr(expr, &mut |node| {
        let ExprKind::Call { callee, .. } = &node.kind else {
            return;
        };
        let ExprKind::Member { object, field } = &callee.kind else {
            return;
        };
        let ExprKind::Identifier(root) = &object.kind else {
            return;
        };
        if imports.contains_key(root.as_str()) {
            return;
        }
        // The entire connected expression must stay native when any of its
        // inputs or callback bodies contains a Tangi-owned operation.
        let native_promise = root == "Promise"
            && matches!(
                field.as_str(),
                "all" | "allSettled" | "any" | "race" | "resolve" | "reject"
            );
        native |= !native_promise && registry.has_function(root, field);
    });
    native
}

fn foreign_receiver_type(ty: &crate::parser::ast::TypeExpr, imports: &Imports<'_>) -> bool {
    native_receiver(ty)
        || match &ty.kind {
            crate::parser::ast::TypeExprKind::Named { name, .. } => {
                imports.contains_key(name.as_str())
            }
            crate::parser::ast::TypeExprKind::Intersection(parts) => parts
                .iter()
                .any(|part| foreign_receiver_type(part, imports)),
            _ => false,
        }
}

impl Plan<'_> {
    fn foreign_root(&self, item: &ItemKind, root: &str, imports: &Imports<'_>) -> bool {
        if imports.contains_key(root) || self.foreign_bindings.contains(root) {
            return true;
        }
        let ItemKind::Function(function) = item else {
            return false;
        };
        function.params.iter().any(|param| {
            param.name == root
                && param
                    .type_ann
                    .as_ref()
                    .is_some_and(|ty| foreign_annotation(ty, imports))
        })
    }
}

fn foreign_annotation(ty: &crate::parser::ast::TypeExpr, imports: &Imports<'_>) -> bool {
    match &ty.kind {
        crate::parser::ast::TypeExprKind::Named { name, .. } => imports.contains_key(name.as_str()),
        crate::parser::ast::TypeExprKind::Intersection(parts) => {
            parts.iter().any(|part| foreign_annotation(part, imports))
        }
        _ => false,
    }
}

fn record_input<'a>(expr: &'a Expr, stages: &mut HashSet<ExprId>) -> Option<&'a Expr> {
    let (call, input) = match &expr.kind {
        ExprKind::Pipe { left, right } => (right.as_ref(), Some(left.as_ref())),
        ExprKind::Call { .. } if !stages.contains(&expr.id) => (expr, None),
        _ => return None,
    };
    let ExprKind::Call { callee, args, .. } = &call.kind else {
        return None;
    };
    let ExprKind::Member { object, field } = &callee.kind else {
        return None;
    };
    if !matches!(&object.kind, ExprKind::Identifier(name) if name == "Record")
        || !crate::stdlib::StdlibRegistry::new().has_function("Record", field)
    {
        return None;
    }
    if input.is_some() {
        stages.insert(call.id);
    }
    super::render::Arguments::new(args, input)?.iter().next()
}

fn native_receiver_operation(
    expr: &Expr,
    receivers: &HashMap<&str, NativeReceiver<'_>>,
    imports: &Imports<'_>,
    registry: &crate::stdlib::StdlibRegistry,
) -> bool {
    fn selected<'a>(
        expr: &Expr,
        receiver: NativeReceiver<'a>,
        imports: &Imports<'_>,
    ) -> Option<NativeReceiver<'a>> {
        use crate::parser::ast::TypeExprKind;
        match &expr.kind {
            ExprKind::Identifier(_) => Some(receiver),
            ExprKind::Grouped(inner) => selected(inner, receiver, imports),
            ExprKind::Unwrap(inner)
            | ExprKind::Unary {
                op: crate::parser::ast::UnaryOp::Optional,
                operand: inner,
            } => {
                let NativeReceiver::Annotated(ty) = selected(inner, receiver, imports)? else {
                    return None;
                };
                let TypeExprKind::Named {
                    name, type_args, ..
                } = &ty.kind
                else {
                    return None;
                };
                if imports.contains_key(name.as_str())
                    || !matches!(name.as_str(), "Option" | "Result")
                {
                    return None;
                }
                type_args.first().map(NativeReceiver::Annotated)
            }
            ExprKind::Call { callee, .. } => {
                let NativeReceiver::Annotated(ty) = selected(callee, receiver, imports)? else {
                    return None;
                };
                let TypeExprKind::Function { return_type, .. } = &ty.kind else {
                    return None;
                };
                Some(NativeReceiver::Annotated(return_type))
            }
            ExprKind::Index { object, index } => {
                let NativeReceiver::Annotated(ty) = selected(object, receiver, imports)? else {
                    return None;
                };
                let element = match &ty.kind {
                    TypeExprKind::Array(element) => element.as_ref(),
                    TypeExprKind::Named {
                        name, type_args, ..
                    } if !imports.contains_key(name.as_str())
                        && matches!(name.as_str(), "Array" | "ReadonlyArray") =>
                    {
                        type_args.first()?
                    }
                    TypeExprKind::Tuple(parts) => {
                        let ExprKind::Number(index) = &index.kind else {
                            return None;
                        };
                        parts.get(index.parse::<usize>().ok()?)?
                    }
                    _ => return None,
                };
                Some(NativeReceiver::Annotated(element))
            }
            ExprKind::Member { object, field } if field == "await" => {
                let NativeReceiver::Annotated(ty) = selected(object, receiver, imports)? else {
                    return None;
                };
                let TypeExprKind::Named {
                    name, type_args, ..
                } = &ty.kind
                else {
                    return None;
                };
                if name != "Promise" || imports.contains_key(name.as_str()) {
                    return None;
                }
                type_args.first().map(NativeReceiver::Annotated)
            }
            _ => None,
        }
    }
    fn supports(
        receiver: NativeReceiver<'_>,
        field: &str,
        imports: &Imports<'_>,
        registry: &crate::stdlib::StdlibRegistry,
    ) -> bool {
        use crate::parser::ast::TypeExprKind;
        let module = match receiver {
            NativeReceiver::Module(module) => module,
            NativeReceiver::Annotated(ty) => match &ty.kind {
                TypeExprKind::Named {
                    name, type_args, ..
                } if !imports.contains_key(name.as_str()) => {
                    if matches!(name.as_str(), "Promise" | "Readonly") {
                        return type_args.first().is_some_and(|inner| {
                            supports(NativeReceiver::Annotated(inner), field, imports, registry)
                        });
                    }
                    match name.as_str() {
                        "ReadonlyArray" => "Array",
                        "ReadonlyMap" => "Map",
                        "ReadonlySet" => "Set",
                        "string" => "String",
                        "number" => "Number",
                        "boolean" => "Boolean",
                        module => module,
                    }
                }
                TypeExprKind::Array(_) => "Array",
                TypeExprKind::Function { .. } if field == "try" => "Result",
                _ => return false,
            },
        };
        registry.has_function(module, field)
    }
    if !matches!(
        expr.kind,
        ExprKind::Call { .. } | ExprKind::Member { .. } | ExprKind::Pipe { .. }
    ) {
        return false;
    }
    let mut native = false;
    crate::walk::walk_expr(expr, &mut |node| {
        if let ExprKind::Member { object, field } = &node.kind
            && let Some(root) = call_root(object)
            && let Some(receiver) = receivers.get(root)
        {
            native |= selected(object, *receiver, imports)
                .is_some_and(|receiver| supports(receiver, field, imports, registry));
        }
    });
    native
}
