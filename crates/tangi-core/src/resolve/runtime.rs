//! Runtime reachability uses the resolver's parsed Tangi graph, then breadth-first
//! traversal so diagnostics always carry a shortest offending import chain.
use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};

use super::{
    ImportGraph, ResolveCache, ResolvedImports, TsconfigPaths, import_diagnostic,
    resolve_single_import,
};
use crate::environment::{Config, Environment};
use crate::lexer::span::Span;
use crate::parser::ast::{ImportDecl, Program, TypeDef};

/// Check a configured runtime closure, reusing parsed dependency syntax and overlays.
pub fn diagnostics<'a>(
    file: &Path,
    program: &Program,
    paths: &TsconfigPaths,
    config: &Config,
    environment: &Environment,
    cache: &mut ResolveCache,
    overlay: impl Fn(&Path) -> Option<&'a str>,
) -> Vec<crate::diagnostic::Diagnostic> {
    super::resolve_imports_inner_with_cache(
        file,
        program,
        paths,
        Some(cache),
        overlay,
        Some((config, environment)),
        false,
    )
    .2
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Edge {
    pub source: String,
    pub path: Option<PathBuf>,
    pub span: Span,
    pub erased: bool,
}

pub(crate) fn enum_variants<'a>(
    resolved: &'a ResolvedImports,
    name: &str,
) -> Option<&'a [crate::parser::ast::Variant]> {
    let lookup = |name: &str| resolved.type_decls.iter().find(|ty| ty.name == name);
    let mut decl = lookup(name)?;
    if decl.opaque {
        return None;
    }
    if let TypeDef::Alias(alias) = &decl.def
        && crate::record_resolution::is_scoped_alias(&decl.def)
    {
        decl = lookup(&alias.base_name()?)?;
    }
    match &decl.def {
        TypeDef::Union(variants) if !decl.opaque => Some(variants),
        _ => None,
    }
}

pub(crate) fn uses_enum_factory(
    spec: &crate::parser::ast::ImportSpecifier,
    resolved: &ResolvedImports,
    values: &HashSet<String>,
) -> bool {
    let binding = spec.alias.as_ref().unwrap_or(&spec.name);
    enum_variants(resolved, &spec.name).is_some_and(|variants| {
        variants
            .iter()
            .any(|v| !v.fields.is_empty() && values.contains(&format!("{binding}.{}", v.name)))
    })
}

/// Shared with TypeScript emission: only an entirely type-only declaration is erased.
pub(crate) fn import_erased(
    decl: &ImportDecl,
    resolved: Option<&ResolvedImports>,
    value_names: &HashSet<String>,
) -> bool {
    decl.default_import.is_none()
        && decl.for_specifiers.is_empty()
        && !decl.specifiers.is_empty()
        && decl.specifiers.iter().all(|spec| {
            if let Some(resolved) = resolved {
                !uses_enum_factory(spec, resolved, value_names)
                    // Collection comparison can call an imported enum's Eq
                    // even when the source mentions only its variants.
                    && !resolved.type_decls.iter().any(|decl| {
                        decl.name == spec.name && decl.attrs.eq
                            && matches!(decl.def, TypeDef::Union(_))
                    })
                    && !(resolved.struct_constructors.contains(&spec.name)
                        && value_names.contains(spec.alias.as_ref().unwrap_or(&spec.name)))
                    && !(value_names.contains(spec.alias.as_ref().unwrap_or(&spec.name))
                        && resolved.type_decls.iter().any(|ty| {
                            ty.name == spec.name
                                && !ty.opaque
                                && (ty.attrs.brand
                                    || matches!(ty.def, TypeDef::Record(_)))
                        }))
                    && !value_names.contains(&crate::desugar::defaults_name(
                        spec.alias.as_ref().unwrap_or(&spec.name),
                    ))
                    && resolved.type_decls.iter().any(|ty| ty.name == spec.name)
                    && !resolved.function_decls.iter().any(|f| f.name == spec.name)
                    && !resolved.const_names.contains(&spec.name)
                    && !resolved.trait_decls.iter().any(|ty| ty.name == spec.name)
                    && !resolved.record_factories.contains_key(&spec.name)
                    && !resolved.for_blocks.iter().any(|block| {
                        crate::codegen::for_block_base_type_name(&block.type_name)
                            == Some(spec.name.as_str())
                    })
            } else {
                !value_names.contains(spec.alias.as_ref().unwrap_or(&spec.name))
            }
        })
}

pub(super) fn classify_edges(
    program: &Program,
    imports: &std::collections::HashMap<String, ResolvedImports>,
    edges: &mut [Edge],
) {
    let mut value_names = crate::codegen::collect_value_used_names(program);
    value_names.extend(crate::desugar::imported_default_uses(program, imports));
    for edge in edges {
        edge.erased = program
            .items
            .iter()
            .filter_map(|item| match &item.kind {
                crate::parser::ast::ItemKind::Import(decl) if decl.source == edge.source => {
                    Some(import_erased(decl, imports.get(&decl.source), &value_names))
                }
                crate::parser::ast::ItemKind::ReExport(decl) if decl.source == edge.source => {
                    Some(false)
                }
                _ => None,
            })
            .all(|erased| erased);
    }
}

fn compatible(
    path: &Path,
    config: &Config,
    environment: &Environment,
    dependencies: &mut HashSet<PathBuf>,
) -> Result<(), String> {
    // Discovery stops at package boundaries. An unconfigured producer is not forbidden.
    let owned;
    let dir = path.parent().unwrap_or(Path::new("."));
    // The host already watches the requesting package's config. Only discover
    // additional config inputs when crossing into another directory.
    let owner = if dir == config.root {
        config
    } else {
        let mut inputs = std::collections::BTreeSet::new();
        let loaded = Config::load_tracking(dir, &mut inputs);
        dependencies.extend(inputs);
        owned = loaded?;
        let Some(owner) = owned.as_ref() else {
            return Ok(());
        };
        owner
    };
    if owner.is_portable() {
        return Ok(());
    }
    let selected = owner.select(path)?;
    if selected.iter().any(|env| {
        env.runtime == environment.runtime
            && (owner.root != config.root || env.name == environment.name)
    }) {
        Ok(())
    } else {
        Err(format!(
            "{} is unavailable in environment {} ({})",
            path.display(),
            environment.name,
            environment.runtime.as_str()
        ))
    }
}

fn foreign_requests<'a>(
    path: &Path,
    overlay: &impl Fn(&Path) -> Option<&'a str>,
) -> Result<Vec<Option<String>>, String> {
    let disk;
    let text = if let Some(text) = overlay(path) {
        text
    } else {
        disk = std::fs::read_to_string(path).map_err(|error| {
            format!(
                "cannot inspect runtime dependency {}: {error}",
                path.display()
            )
        })?;
        &disk
    };
    super::foreign_edges::requests(path, text)
}

pub(super) fn check<'a>(
    root: &Path,
    config: &Config,
    environment: &Environment,
    graph: &mut ImportGraph,
    cache: &mut Option<&mut ResolveCache>,
    overlay: &impl Fn(&Path) -> Option<&'a str>,
) {
    let mut queue = VecDeque::from([(root.to_owned(), Vec::<String>::new(), None)]);
    let mut visited = HashSet::new();
    let mut failures = HashSet::new();
    while let Some((path, chain, root_span)) = queue.pop_front() {
        if !visited.insert(path.clone()) {
            continue;
        }
        if path.extension().is_some_and(|ext| ext != "tg") {
            let span = root_span.expect("foreign dependencies have a root import");
            let requests = match foreign_requests(&path, overlay) {
                Ok(requests) => requests,
                Err(error) => {
                    report(graph, root, span, &chain, error);
                    continue;
                }
            };
            if requests.is_empty() {
                continue;
            }
            let paths = TsconfigPaths::from_project_dir(path.parent().unwrap_or(Path::new(".")));
            for request in requests {
                let Some(source) = request else {
                    opaque(graph, span, &chain, "computed dynamic import");
                    continue;
                };
                resolve_single_import(&source, graph, &paths, cache, overlay, &path, span);
            }
        }
        let Some(edges) = graph.edges.remove(&path) else {
            continue;
        };
        for edge in edges {
            if edge.erased {
                continue;
            }
            let span = root_span.unwrap_or(edge.span);
            let mut next_chain = chain.clone();
            next_chain.push(format!("{} -> {}", path.display(), edge.source));
            // Root Tangi builtin policy is handled by the compiler's direct policy.
            if path != root
                && let Some(runtime) =
                    crate::interop::packages::unavailable_builtin(&edge.source, environment.runtime)
            {
                if failures.insert(PathBuf::from(&edge.source)) {
                    report(
                        graph,
                        root,
                        span,
                        &next_chain,
                        format!(
                            "{runtime} builtin {} is unavailable in {}",
                            edge.source, environment.name
                        ),
                    );
                }
                continue;
            }
            if let Some(target) = edge.path {
                if target.to_string_lossy().ends_with(".d.ts") {
                    opaque(graph, span, &next_chain, &edge.source);
                    continue;
                }
                if let Err(error) =
                    compatible(&target, config, environment, &mut graph.dependencies)
                {
                    if failures.insert(target) {
                        report(graph, root, span, &next_chain, error);
                    }
                } else {
                    queue.push_back((target, next_chain, Some(span)));
                }
            } else if !crate::interop::packages::is_node_builtin(&edge.source)
                && edge.source != "bun"
                && !edge.source.starts_with("bun:")
            {
                let dir = path.parent().unwrap_or(Path::new("."));
                if edge.source.starts_with('.')
                    || crate::interop::packages::required_package(&edge.source).is_some_and(
                        |package| {
                            !crate::interop::packages::uses_plug_n_play(dir)
                                && !crate::interop::packages::is_installed(package, dir)
                        },
                    )
                {
                    report(
                        graph,
                        root,
                        span,
                        &next_chain,
                        format!("missing runtime dependency {}", edge.source),
                    );
                } else {
                    opaque(graph, span, &next_chain, &edge.source);
                }
            }
        }
    }
}

fn opaque(graph: &mut ImportGraph, span: Span, chain: &[String], source: &str) {
    graph.diagnostics.push(
        crate::diagnostic::Diagnostic::warning(
            format!(
                "cannot verify runtime dependencies of {source}; import chain: {}",
                chain.join(" -> ")
            ),
            span,
        )
        .with_code("W_RUNTIME")
        .with_help("Check this dependency in the target bundle."),
    );
}

fn report(
    graph: &mut ImportGraph,
    root: &Path,
    span: Span,
    chain: &[String],
    message: impl std::fmt::Display,
) {
    graph.diagnostics.push(import_diagnostic(
        root,
        "runtime graph",
        span,
        format!("{message}; import chain: {}", chain.join(" -> ")),
    ));
}
