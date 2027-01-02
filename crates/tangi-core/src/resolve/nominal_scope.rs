//! Preserve identities that cannot be structurally expanded out of producer scope.
use std::collections::{HashMap, HashSet};
use std::path::Path;

use super::ResolvedImports;
use crate::lexer::span::Span;
use crate::parser::ast::{RecordEntry, TypeDecl, TypeDef, TypeExpr, TypeExprKind};
use crate::record_resolution::is_scoped_alias;

pub(super) fn finish(
    imports: &mut ResolvedImports,
    types: &HashMap<String, TypeDecl>,
    declarations: &[TypeDecl],
    producer: &Path,
) {
    let recursive = recursive_names(types);
    let identities: HashMap<_, _> = types
        .iter()
        .filter(|(name, decl)| {
            !name.contains("::")
                && !is_scoped_alias(&decl.def)
                && (decl.opaque
                    || decl.attrs.brand
                    || matches!(decl.def, TypeDef::Union(_))
                    || (matches!(decl.def, TypeDef::Record(_)) && recursive.contains(*name)))
        })
        .map(|(name, _)| {
            let origin = imports
                .origins
                .get(name)
                .map_or(producer, |(path, _)| path.as_path());
            (name.clone(), format!("{}::{name}", origin.display()))
        })
        .collect();
    let validator_types = std::mem::take(&mut imports.brand_validator_types);
    for (name, mut signatures) in validator_types {
        let parameters = types
            .get(&name)
            .map_or(&[][..], |decl| decl.type_params.as_slice());
        for signature in &mut signatures {
            rewrite_expr(signature, &identities, parameters);
        }
        let identity = identities.get(&name).cloned().unwrap_or(name);
        imports.brand_validator_types.insert(identity, signatures);
    }
    capture_bindings(imports, types, declarations, &identities);
    if identities.is_empty() {
        return;
    }

    let mut scoped = Vec::new();
    for (name, identity) in &identities {
        let mut declaration = types[name].clone();
        declaration.name = identity.clone();
        declaration.exported = false;
        rewrite_definition(&mut declaration.def, &identities, &declaration.type_params);
        if let Some(origin) = imports.origins.get(name).cloned() {
            imports.origins.insert(identity.clone(), origin);
        }
        scoped.push(declaration);
    }
    for declaration in &mut imports.type_decls {
        rewrite_declaration(declaration, &identities);
    }
    for declaration in imports.record_bindings.values_mut() {
        rewrite_declaration(declaration, &identities);
    }
    for function in &mut imports.function_decls {
        if imports
            .value_type_scopes
            .get(&function.name)
            .is_some_and(|path| path == producer)
        {
            let parameters: Vec<_> = function
                .type_params
                .iter()
                .map(|param| param.name.clone())
                .collect();
            for param in &mut function.params {
                if let Some(annotation) = &mut param.type_ann {
                    rewrite_expr(annotation, &identities, &parameters);
                }
            }
            if let Some(annotation) = &mut function.return_type {
                rewrite_expr(annotation, &identities, &parameters);
            }
            if let Some((_, annotation)) = function.predicate.as_deref_mut() {
                rewrite_expr(annotation, &identities, &parameters);
            }
        }
    }
    for (name, annotation) in &mut imports.const_annotations {
        if imports
            .value_type_scopes
            .get(name)
            .is_some_and(|path| path == producer)
        {
            rewrite_expr(annotation, &identities, &[]);
        }
    }
    if let Some(scope) = imports.type_scopes.get_mut(producer) {
        for declaration in &mut scope.type_decls {
            rewrite_declaration(declaration, &identities);
        }
        scope.type_decls.extend(scoped.iter().cloned());
    }
    imports.type_decls.extend(scoped);
}

fn capture_bindings(
    imports: &mut ResolvedImports,
    types: &HashMap<String, TypeDecl>,
    declarations: &[TypeDecl],
    identities: &HashMap<String, String>,
) {
    for declaration in declarations
        .iter()
        .filter(|declaration| declaration.exported)
    {
        let captured =
            match crate::record_resolution::nominal_binding(declaration, identities, |name| {
                types.get(name).cloned()
            }) {
                Ok(Some(nominal)) => Some(nominal),
                Ok(None) => crate::record_resolution::capture(declaration, |name| {
                    if identities.contains_key(name) || name.contains("::") {
                        None
                    } else {
                        types.get(name).cloned()
                    }
                })
                .ok()
                .flatten(),
                Err(_) => None,
            };
        if let Some(captured) = captured {
            imports
                .record_bindings
                .insert(declaration.name.clone(), captured);
        }
    }
}

fn rewrite_declaration(declaration: &mut TypeDecl, identities: &HashMap<String, String>) {
    if !is_scoped_alias(&declaration.def)
        && let Some(identity) = identities.get(&declaration.name)
    {
        declaration.def = TypeDef::Alias(TypeExpr {
            kind: TypeExprKind::Named {
                name: identity.clone(),
                type_args: declaration
                    .type_params
                    .iter()
                    .map(|name| TypeExpr {
                        kind: TypeExprKind::Named {
                            name: name.clone(),
                            type_args: vec![],
                            bounds: vec![],
                        },
                        span: Span::new(0, 0, 0, 0),
                    })
                    .collect(),
                bounds: vec![],
            },
            span: Span::new(0, 0, 0, 0),
        });
    } else {
        rewrite_definition(&mut declaration.def, identities, &declaration.type_params);
    }
}

fn rewrite_definition(
    definition: &mut TypeDef,
    identities: &HashMap<String, String>,
    parameters: &[String],
) {
    match definition {
        TypeDef::Record(entries) => {
            for entry in entries {
                match entry {
                    RecordEntry::Field(field) => {
                        rewrite_expr(&mut field.type_ann, identities, parameters)
                    }
                    RecordEntry::Spread(spread) => {
                        if let Some(identity) = identities.get(&spread.type_name) {
                            spread.type_name.clone_from(identity);
                        }
                        if let Some(annotation) = &mut spread.type_expr {
                            rewrite_expr(annotation, identities, parameters);
                        }
                    }
                }
            }
        }
        TypeDef::Union(variants) => {
            for variant in variants {
                for field in &mut variant.fields {
                    rewrite_expr(&mut field.type_ann, identities, parameters);
                }
            }
        }
        TypeDef::Alias(annotation) => rewrite_expr(annotation, identities, parameters),
        TypeDef::StringLiteralUnion(_) => {}
    }
}

fn rewrite_expr(
    annotation: &mut TypeExpr,
    identities: &HashMap<String, String>,
    parameters: &[String],
) {
    match &mut annotation.kind {
        TypeExprKind::Named {
            name, type_args, ..
        } => {
            if !parameters.contains(name)
                && let Some(identity) = identities.get(name)
            {
                name.clone_from(identity);
            }
            for arg in type_args {
                rewrite_expr(arg, identities, parameters);
            }
        }
        TypeExprKind::Record(fields) => {
            for field in fields {
                rewrite_expr(&mut field.type_ann, identities, parameters);
            }
        }
        TypeExprKind::Function {
            params,
            return_type,
            type_params,
        } => {
            let mut parameters = parameters.to_vec();
            parameters.extend(type_params.iter().map(|p| p.name.clone()));
            for param in params {
                rewrite_expr(&mut param.type_ann, identities, &parameters);
            }
            rewrite_expr(return_type, identities, &parameters);
        }
        TypeExprKind::Array(inner) => rewrite_expr(inner, identities, parameters),
        TypeExprKind::Tuple(parts) | TypeExprKind::Intersection(parts) => {
            for part in parts {
                rewrite_expr(part, identities, parameters);
            }
        }
        TypeExprKind::TypeOf(_) | TypeExprKind::StringLiteral(_) => {}
    }
}

fn recursive_names(types: &HashMap<String, TypeDecl>) -> HashSet<String> {
    let mut graph = HashMap::new();
    for (name, declaration) in types {
        let mut dependencies = HashSet::new();
        super::collect_type_decl_type_names(declaration, &mut dependencies);
        dependencies
            .retain(|name| types.contains_key(name) && !declaration.type_params.contains(name));
        graph.insert(name.as_str(), dependencies);
    }
    let mut states = HashMap::new();
    let mut active = Vec::new();
    let mut recursive = HashSet::new();
    for name in graph.keys() {
        let mut work = vec![(*name, false)];
        while let Some((name, exiting)) = work.pop() {
            if exiting {
                active.pop();
                states.insert(name, 2);
                continue;
            }
            match states.get(name) {
                Some(1) => {
                    if let Some(start) = active.iter().position(|ancestor| *ancestor == name) {
                        recursive
                            .extend(active[start..].iter().map(|name: &&str| (*name).to_owned()));
                    }
                }
                Some(2) => {}
                _ => {
                    states.insert(name, 1);
                    active.push(name);
                    work.push((name, true));
                    work.extend(
                        graph[name]
                            .iter()
                            .map(|dependency| (dependency.as_str(), false)),
                    );
                }
            }
        }
    }
    recursive
}
