//! An overloaded interface cannot be projected as a single union-returning
//! function. Ask TSRS to compare the checked overload set to the original type.
use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::path::Path;

use super::{TsrsResolver, probe_gen};
use crate::diagnostic::Diagnostic;
use crate::lexer::span::Span;
use crate::parser::ast::{ExprId, ItemKind, Program, TypedProgram};
use crate::resolve::ResolvedImports;

pub(crate) struct ContractProbe {
    source: String,
    checks: Vec<(ExprId, Span, String, Vec<Option<String>>)>,
}

impl ContractProbe {
    pub(crate) fn plan(
        program: &Program,
        imports: &HashMap<String, ResolvedImports>,
    ) -> Option<Self> {
        if !program.items.iter().any(|item| matches!(&item.kind, ItemKind::Function(f) if f.overload && !f.satisfies.is_empty())) { return None; }
        let mut source = String::new();
        let mut foreign = HashSet::new();
        for item in &program.items {
            match &item.kind {
                ItemKind::Import(decl) if !imports.contains_key(&decl.source) => {
                    let module = serde_json::Value::from(decl.source.as_str());
                    for spec in &decl.specifiers {
                        let local = spec.alias.as_ref().unwrap_or(&spec.name);
                        foreign.insert(local);
                        let _ = writeln!(
                            source,
                            "import type {{ {} as {local} }} from {module};",
                            spec.name
                        );
                    }
                    if let Some(local) = &decl.default_import {
                        foreign.insert(local);
                        let _ = writeln!(source, "import type {local} from {module};");
                    }
                }
                ItemKind::TypeDecl(decl) => {
                    let _ = writeln!(source, "{}", probe_gen::type_decl_to_ts(decl));
                }
                _ => {}
            }
        }
        let mut checks = Vec::new();
        for item in &program.items {
            if let ItemKind::Function(f) = &item.kind
                && f.overload
            {
                for name in &f.satisfies {
                    if foreign.contains(name) {
                        checks.push((
                            f.body.id,
                            item.span,
                            name.clone(),
                            f.params
                                .iter()
                                .map(|p| p.type_ann.as_ref().map(probe_gen::type_expr_to_ts))
                                .collect(),
                        ));
                    }
                }
            }
        }
        (!checks.is_empty()).then_some(Self { source, checks })
    }
}

impl TsrsResolver {
    pub(crate) fn check_overload_contracts(
        &mut self,
        dir: &Path,
        mut probe: ContractProbe,
        program: &TypedProgram,
    ) -> Result<Vec<Diagnostic>, String> {
        let mut regions = Vec::new();
        for (index, (id, span, name, annotations)) in probe.checks.into_iter().enumerate() {
            let Some(dispatch) = program.resolution.overloads.get(&id) else {
                continue;
            };
            let Some(function) = program.items.iter().find_map(|item| match &item.kind {
                ItemKind::Function(f) if f.body.id == id => Some(f),
                _ => None,
            }) else {
                continue;
            };
            let render = |ty: &crate::checker::Type| {
                crate::checker::inferred_type_annotation(ty, span, &mut |id| {
                    program
                        .resolution
                        .generic_names
                        .get(&id)
                        .cloned()
                        .unwrap_or_default()
                })
                .map(|ty| probe_gen::type_expr_to_ts(&ty))
                .ok_or_else(|| format!("cannot represent a signature of {}", function.name))
            };
            let start = probe.source.len();
            let generics = probe_gen::function_type_params_to_ts(&function.type_params);
            let last_required = function.params.iter().rposition(|p| p.default.is_none());
            for (key, result) in dispatch.signatures() {
                let mut params = Vec::new();
                for (i, p) in function.params.iter().enumerate() {
                    let ty = if i == dispatch.slot {
                        render(&key)?
                    } else {
                        annotations[i].clone().ok_or_else(|| {
                            format!("annotate parameter {} to check {name}", p.name)
                        })?
                    };
                    let optional = p.default.is_some() && last_required.is_none_or(|last| i > last);
                    params.push(format!("p{i}{}: {ty}", if optional { "?" } else { "" }));
                }
                let _ = writeln!(
                    probe.source,
                    "declare function $actual{index}{generics}({}): {};",
                    params.join(", "),
                    render(result)?
                );
            }
            let _ = writeln!(
                probe.source,
                "export const $check{index}: {name} = $actual{index};"
            );
            regions.push((start..probe.source.len(), span));
        }
        let project = super::super::native::Project::acquire(&mut self.native, &self.project_dir)?;
        let file = dir
            .canonicalize()
            .map_err(|e| e.to_string())?
            .join(".tangi-contracts.ts");
        let snapshot = project.snapshot_in_revision(&file, &probe.source)?;
        Ok(snapshot
            .diagnostics()?
            .into_iter()
            .filter_map(|problem| {
                let (_, span) = regions
                    .iter()
                    .find(|(range, _)| range.contains(&problem.start))?;
                Some(
                    Diagnostic::error(problem.message, *span)
                        .with_code(format!("TS{}", problem.code)),
                )
            })
            .collect())
    }
}
