//! Check API reachability before a declaration file can publish a hidden binding.
use std::collections::{HashMap, HashSet};

use super::{Checker, ErrorCode, Type, type_any_nested};
use crate::parser::ast::{ConstBinding, FunctionDecl, ItemKind, Program, TypeExpr};
use crate::resolve::{collect_fn_type_names, collect_type_decl_type_names, collect_type_names};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Access {
    File,
    Package,
    Public,
}

impl Access {
    fn of(exported: bool, internal: bool) -> Self {
        if internal {
            Self::Package
        } else if exported {
            Self::Public
        } else {
            Self::File
        }
    }
}

struct ApiVisibility<'a> {
    owners: HashMap<&'a str, Access>,
    hidden: HashSet<&'a str>,
    default: Option<&'a str>,
}

impl Checker {
    fn visibility_bindings<'a>(&self, program: &'a Program) -> ApiVisibility<'a> {
        let mut owners = HashMap::new();
        let mut hidden = HashSet::new();
        let mut default = None;
        for item in &program.items {
            match &item.kind {
                ItemKind::TypeDecl(d) => {
                    owners.insert(d.name.as_str(), Access::of(d.exported, d.internal));
                    if d.internal {
                        hidden.insert(d.name.as_str());
                    }
                }
                ItemKind::DefaultExport(d) => default = Some(d.name.as_str()),
                ItemKind::TraitDecl(d) if d.internal => {
                    hidden.insert(d.name.as_str());
                }
                ItemKind::Function(d) if d.internal => {
                    hidden.insert(d.name.as_str());
                }
                ItemKind::Const(d) if d.internal => match &d.binding {
                    ConstBinding::Name(n) => {
                        hidden.insert(n.as_str());
                    }
                    ConstBinding::Object(fields) => {
                        hidden.extend(fields.iter().map(|f| f.bound_name()))
                    }
                    ConstBinding::Tuple(names) => hidden.extend(names.iter().map(String::as_str)),
                },
                ItemKind::Import(d) => {
                    if let Some(module) = self.resolved_imports.get(&d.source) {
                        for spec in &d.specifiers {
                            if module.internal_names.contains(&spec.name) {
                                let local = spec.alias.as_ref().unwrap_or(&spec.name).as_str();
                                owners.insert(local, Access::Package);
                                hidden.insert(local);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        if !hidden.is_empty() {
            // Propagate backwards through aliases and record fields. Each node is
            // queued once even when nominal types are mutually recursive.
            let mut dependents: HashMap<String, Vec<&str>> = HashMap::new();
            for item in &program.items {
                let ItemKind::TypeDecl(decl) = &item.kind else {
                    continue;
                };
                let mut refs = HashSet::new();
                collect_type_decl_type_names(decl, &mut refs);
                for name in refs {
                    if !decl.type_params.contains(&name) {
                        dependents.entry(name).or_default().push(&decl.name);
                    }
                }
            }
            let mut pending = hidden.iter().copied().collect::<Vec<_>>();
            while let Some(name) = pending.pop() {
                for &parent in dependents.get(name).into_iter().flatten() {
                    if hidden.insert(parent) {
                        pending.push(parent);
                    }
                }
            }
        }
        ApiVisibility {
            owners,
            hidden,
            default,
        }
    }

    pub(super) fn check_visibility(&mut self, program: &Program) {
        let ApiVisibility {
            owners,
            hidden,
            default,
        } = self.visibility_bindings(program);
        for item in &program.items {
            match &item.kind {
                ItemKind::ForBlock(b) if b.trait_name.is_none() => {
                    let Some(owner) = b.type_name.base_name() else {
                        continue;
                    };
                    let access = owners
                        .get(owner.as_str())
                        .copied()
                        .unwrap_or(Access::Public);
                    for f in &b.functions {
                        if Access::of(f.exported, f.internal) > access {
                            self.emit_error_with_help(
                                format!("method `{}` is more visible than `{owner}`", f.name),
                                item.span,
                                ErrorCode::ExportNotFound,
                                "the owner is less visible",
                                "reduce method visibility or expose the owner",
                            );
                        } else if !hidden.is_empty() && f.exported && !f.internal {
                            self.check_function_surface(f, Some(&b.type_name), &hidden, item.span);
                        }
                    }
                }
                ItemKind::ReExport(d) => {
                    for spec in &d.specifiers {
                        if self
                            .resolved_imports
                            .get(&d.source)
                            .is_some_and(|m| m.internal_names.contains(&spec.name))
                        {
                            self.hidden_api(&spec.name, spec.span);
                        }
                    }
                }
                _ if hidden.is_empty() => {}
                ItemKind::DefaultExport(d) if hidden.contains(d.name.as_str()) => {
                    self.hidden_api(&d.name, d.name_span)
                }
                ItemKind::Function(d)
                    if !d.internal && (d.exported || default == Some(d.name.as_str())) =>
                {
                    self.check_function_surface(d, None, &hidden, item.span)
                }
                ItemKind::Const(d)
                    if !d.internal
                        && (d.exported
                            || matches!(&d.binding, ConstBinding::Name(n) if default == Some(n.as_str()))) =>
                {
                    let mut refs = HashSet::new();
                    if let Some(ty) = &d.type_ann {
                        collect_type_names(ty, &mut refs);
                    } else {
                        self.inferred_hidden(d.value.id, &hidden, &mut refs);
                    }
                    self.check_hidden(&refs, &hidden, item.span);
                }
                ItemKind::TypeDecl(d) if d.exported && !d.internal => {
                    let mut refs = HashSet::new();
                    collect_type_decl_type_names(d, &mut refs);
                    refs.retain(|n| !d.type_params.contains(n));
                    self.check_hidden(&refs, &hidden, item.span);
                }
                ItemKind::TraitDecl(d) if d.exported && !d.internal => {
                    let mut refs = HashSet::new();
                    for m in &d.methods {
                        for ty in m
                            .params
                            .iter()
                            .filter_map(|p| p.type_ann.as_ref())
                            .chain(&m.return_type)
                        {
                            collect_type_names(ty, &mut refs);
                        }
                    }
                    self.check_hidden(&refs, &hidden, item.span);
                }
                _ => {}
            }
        }
    }

    fn check_function_surface(
        &mut self,
        f: &FunctionDecl,
        owner: Option<&TypeExpr>,
        hidden: &HashSet<&str>,
        span: super::Span,
    ) {
        let mut refs = HashSet::new();
        collect_fn_type_names(f, &mut refs);
        if f.params.first().is_some_and(|param| param.name == "self")
            && let Some(receiver) = owner
        {
            collect_type_names(receiver, &mut refs);
        }
        let owner_params = owner
            .and_then(TypeExpr::base_name)
            .and_then(|name| self.env.lookup_type(&name))
            .filter(|info| {
                matches!(
                    info.def,
                    super::TypeDef::Record(_) | super::TypeDef::Union(_)
                )
            })
            .map_or(&[][..], |info| info.type_params.as_slice());
        for param in owner_params {
            refs.remove(param);
        }
        for param in &f.type_params {
            refs.remove(&param.name);
            refs.extend(param.bounds.iter().cloned());
        }
        if f.return_type.is_none() {
            self.inferred_hidden(f.body.id, hidden, &mut refs);
        }
        self.check_hidden(&refs, hidden, span);
    }

    fn inferred_hidden(
        &self,
        id: super::ExprId,
        hidden: &HashSet<&str>,
        refs: &mut HashSet<String>,
    ) {
        if let Some(ty) = self.expr_types.get(&id) {
            for &name in hidden {
                if type_any_nested(
                    ty,
                    &|t| matches!(t, Type::Named(n) | Type::Applied {name:n,..} | Type::Union {name:n,..} | Type::Opaque {name:n,..} if n == name),
                ) {
                    refs.insert(name.to_owned());
                }
            }
        }
    }

    fn check_hidden(&mut self, refs: &HashSet<String>, hidden: &HashSet<&str>, span: super::Span) {
        if let Some(name) = refs.iter().filter(|n| hidden.contains(n.as_str())).min() {
            self.hidden_api(name, span);
        }
    }

    fn hidden_api(&mut self, name: &str, span: super::Span) {
        self.emit_error_with_help(
            format!("public API exposes internal binding `{name}`"),
            span,
            ErrorCode::ExportNotFound,
            "only visible inside this package",
            "use a public type or mark this declaration as internal",
        );
    }
}
