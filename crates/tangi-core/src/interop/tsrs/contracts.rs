//! Foreign contracts are compared by TSRS against the original declaration.
//! Projecting a foreign interface into a native record loses brands and overloads.
use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::path::Path;

use super::{TsrsResolver, probe_gen};
use crate::diagnostic::Diagnostic;
use crate::lexer::span::Span;
use crate::parser::ast::{FunctionDecl, ItemKind, Program, TypedProgram};
use crate::resolve::ResolvedImports;

pub(crate) struct ContractProbe {
    source: String,
    checks: Vec<(Span, String, FunctionDecl)>,
    values: Vec<(Span, String, crate::parser::ast::ExprId)>,
}

impl ContractProbe {
    pub(crate) fn plan(
        program: &Program,
        imports: &HashMap<String, ResolvedImports>,
    ) -> Option<Self> {
        if !program.items.iter().any(|item| match &item.kind {
            ItemKind::Function(f) => !f.satisfies.is_empty(),
            ItemKind::Const(c) => !c.satisfies.is_empty(),
            _ => false,
        }) {
            return None;
        }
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
        source.push_str("type TangiOption<T> = T | undefined;\n");
        let mut checks = Vec::new();
        let mut values = Vec::new();
        let is_foreign = |name: &str| {
            name.split(|c: char| !c.is_alphanumeric() && c != '_' && c != '$')
                .any(|part| foreign.iter().any(|name| name.as_str() == part))
        };
        for item in &program.items {
            if let ItemKind::Function(f) = &item.kind {
                for name in &f.satisfies {
                    if is_foreign(name) {
                        checks.push((item.span, name.clone(), f.clone()));
                    }
                }
            }
            if let ItemKind::Const(c) = &item.kind {
                for name in &c.satisfies {
                    if is_foreign(name) {
                        values.push((item.span, name.clone(), c.value.id));
                    }
                }
            }
        }
        (!checks.is_empty() || !values.is_empty()).then_some(Self {
            source,
            checks,
            values,
        })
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
        for (index, (span, name, function)) in probe.checks.into_iter().enumerate() {
            let start = probe.source.len();
            // Written overloads alone are public. Never manufacture contracts
            // from implementation branches or expose its broad signature.
            let signatures = if function.overload_signatures.is_empty() {
                std::slice::from_ref(&function)
            } else {
                function.overload_signatures.as_slice()
            };
            for signature in signatures {
                let generics = probe_gen::function_type_params_to_ts(&signature.type_params);
                let mut params = Vec::with_capacity(signature.params.len());
                for (i, param) in signature.params.iter().enumerate() {
                    let mut param = param.clone();
                    if param.type_ann.is_none() {
                        param.type_ann =
                            program.resolution.inferred_params.get(&param.span).cloned();
                    }
                    if param.type_ann.is_none() {
                        return Err(format!("annotate parameter {} to check {name}", param.name));
                    }
                    params.push(probe_gen::parameter_to_ts(
                        &param,
                        signature.params[i..].iter().all(|p| p.default.is_some()),
                    ));
                }
                let inferred;
                let result = if let Some(ty) = &signature.return_type {
                    ty
                } else if let Some(ty) = program.resolution.inferred_returns.get(&function.body.id)
                {
                    ty
                } else {
                    let body = program
                        .items
                        .iter()
                        .find_map(|item| match &item.kind {
                            ItemKind::Function(f) if f.body.id == function.body.id => {
                                Some(&f.body.ty)
                            }
                            _ => None,
                        })
                        .ok_or_else(|| format!("missing checked body of {}", function.name))?;
                    inferred = crate::checker::inferred_type_annotation(body, span, &mut |id| {
                        program
                            .resolution
                            .generic_names
                            .get(&id)
                            .cloned()
                            .unwrap_or_default()
                    })
                    .ok_or_else(|| {
                        format!("cannot represent the return type of {}", function.name)
                    })?;
                    &inferred
                };
                let result = probe_gen::type_expr_to_ts(result);
                let result = if signature.async_fn && !result.starts_with("Promise<") {
                    format!("Promise<{result}>")
                } else {
                    result
                };
                let _ = writeln!(
                    probe.source,
                    "declare function $actual{index}{generics}({}): {result};",
                    params.join(", ")
                );
            }
            let _ = writeln!(
                probe.source,
                "export const $check{index}: {name} = $actual{index};"
            );
            regions.push((start..probe.source.len(), span));
        }
        for (index, (span, name, id)) in probe.values.into_iter().enumerate() {
            let value = program
                .items
                .iter()
                .find_map(|item| match &item.kind {
                    ItemKind::Const(c) if c.value.id == id => Some(&c.value),
                    _ => None,
                })
                .ok_or_else(|| format!("missing checked value for {name}"))?;
            let annotation = crate::checker::inferred_type_annotation(&value.ty, span, &mut |id| {
                program
                    .resolution
                    .generic_names
                    .get(&id)
                    .cloned()
                    .unwrap_or_default()
            })
            .ok_or_else(|| format!("cannot represent the checked value for {name}"))?;
            let ty = probe_gen::type_expr_to_ts(&annotation);
            let start = probe.source.len();
            let _ = writeln!(
                probe.source,
                "declare const $value{index}: {ty};\nexport const $valueCheck{index}: {name} = $value{index};"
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
