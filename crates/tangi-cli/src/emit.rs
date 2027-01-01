use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail, ensure};
use oxc_allocator::Allocator;
use oxc_ast::ast::{
    AccessorProperty, Argument, CallExpression, Expression, FormalParameters, FunctionBody,
    PropertyDefinition, TryStatement,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_sourcemap::{SourceMap, SourceMapBuilder};
use oxc_span::SourceType;
use tangi_core::build::{CompiledFile, PackageCompiler};
use tangi_core::environment::{Environment, Runtime};
use tangi_core::interop::native::Project;

use super::{compile_checked, read_fl_file, source_relative_to_cwd};

#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub(super) enum Emit {
    Ts,
    Js,
    Dts,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, clap::ValueEnum)]
pub(super) enum Dependencies {
    #[default]
    Preserve,
    Emit,
}

type Files = BTreeMap<PathBuf, String>;
type Sources<'a> = BTreeMap<PathBuf, Cow<'a, str>>;

struct SourceInput<'a> {
    path: PathBuf,
    code: Cow<'a, str>,
    declaration_code: Option<Cow<'a, str>>,
    has_jsx: bool,
}

impl From<CompiledFile> for SourceInput<'static> {
    fn from(input: CompiledFile) -> Self {
        Self {
            path: input.source_path,
            code: Cow::Owned(input.code),
            declaration_code: input.declaration_code.map(Cow::Owned),
            has_jsx: input.has_jsx,
        }
    }
}

impl<'a> From<&'a CompiledFile> for SourceInput<'a> {
    fn from(input: &'a CompiledFile) -> Self {
        Self {
            path: input.source_path.clone(),
            code: Cow::Borrowed(&input.code),
            declaration_code: input.declaration_code.as_deref().map(Cow::Borrowed),
            has_jsx: input.has_jsx,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct OutputLayout<'a> {
    pub prefix: &'a Path,
    pub directory: &'a Path,
    pub dependencies: Dependencies,
}

fn output_path<'a>(path: &'a Path, prefix: &Path) -> Result<&'a Path> {
    path.strip_prefix(prefix).with_context(|| {
        format!(
            "{} is outside --root-dir {}; use --root-dir . to include sibling sources",
            path.display(),
            prefix.display()
        )
    })
}

#[derive(Clone, Copy)]
enum Requests {
    All,
    Runtime,
}

// Follow local runtime edges even when the checker selected a declaration companion.
pub(super) fn peer_dependencies(file: &Path) -> Result<BTreeSet<PathBuf>> {
    let mut code = std::fs::read_to_string(file)?;
    let mut targets = BTreeSet::new();
    commonjs_dependencies(file, &code, &mut targets, false, None)?;
    rewrite(file, &mut code, Requests::All, |name| {
        deployment_target(file, name, &mut targets)
    })?;
    Ok(targets)
}

// The checker stops at TypeScript boundaries. Complete those edges for watch,
// including Tangi modules reached again through a peer.
pub(super) fn watch_dependencies(dependencies: &mut BTreeSet<PathBuf>) -> Result<()> {
    let mut pending = dependencies.clone();
    let mut visited = BTreeSet::new();
    let mut complete = true;
    while let Some(file) = pending.pop_first() {
        if !visited.insert(file.clone()) {
            continue;
        }
        if !matches!(
            file.extension().and_then(|ext| ext.to_str()),
            Some("ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs")
        ) {
            continue;
        }
        let Ok(mut code) = std::fs::read_to_string(&file) else {
            complete = false;
            continue;
        };
        let mut targets = BTreeSet::new();
        if commonjs_dependencies(&file, &code, &mut targets, true, None).is_err() {
            complete = false;
        }
        // References can introduce ambient types without a module edge. Fall
        // back globally, but still observe path references outside the project.
        for line in code
            .lines()
            .filter_map(|line| line.trim_start().strip_prefix("///"))
        {
            if !line.trim_start().starts_with("<reference") {
                continue;
            }
            complete = false;
            if let Some((_, value)) = line.split_once("path")
                && let Some(value) = value.trim_start().strip_prefix('=')
            {
                let value = value.trim_start();
                if let Some(quote @ ('\'' | '"')) = value.chars().next()
                    && let Some(end) = value[1..].find(quote)
                    && let Some(parent) = file.parent()
                {
                    let target = parent.join(&value[1..end + 1]);
                    targets.insert(target.canonicalize().unwrap_or(target));
                }
            }
        }
        let result = rewrite(&file, &mut code, Requests::All, |name| {
            if !name.starts_with("./") && !name.starts_with("../") {
                complete = false;
                return Ok(None);
            }
            if let Ok(target) = deployment_target(&file, name, &mut targets) {
                Ok(target)
            } else {
                complete = false;
                Ok(None)
            }
        });
        complete &= result.is_ok();
        for target in targets {
            if target.extension().is_some_and(|ext| ext == "tg") && visited.insert(target.clone()) {
                let compiler = PackageCompiler::new(super::source_project(&target));
                let Ok(source) = read_fl_file(&target) else {
                    dependencies.insert(target);
                    complete = false;
                    continue;
                };
                let output = compiler.compile_file(&target, source);
                pending.extend(output.dependencies.iter().cloned());
                dependencies.extend(output.dependencies);
            } else {
                pending.insert(target.clone());
            }
            dependencies.insert(target);
        }
    }
    ensure!(
        complete,
        "watch dependencies require conservative invalidation"
    );
    Ok(())
}

struct SourceGraph<'a> {
    sources: Sources<'a>,
    declarations: Sources<'a>,
    originals: BTreeMap<PathBuf, PathBuf>,
    edges: BTreeMap<PathBuf, BTreeSet<PathBuf>>,
    rewrite_maps: BTreeMap<PathBuf, SourceMap>,
    has_external_requests: bool,
}

impl SourceGraph<'_> {
    fn selected(&self, cwd: &Path, cache: &Cache, dirty: &BTreeSet<PathBuf>) -> BTreeSet<PathBuf> {
        let _selection = tangi_core::timings::SELECTION.start();
        let original = |path: &Path| {
            self.originals
                .get(path)
                .map(|path| Cow::Borrowed(path.as_path()))
                .unwrap_or_else(|| Cow::Owned(cwd.join(path)))
        };
        // All graph identities and dirty paths outlive traversal. Borrow them
        // through the frontier as well as the final membership checks.
        let mut affected: BTreeSet<Cow<'_, Path>> = dirty
            .iter()
            .map(|path| Cow::Borrowed(path.as_path()))
            .collect();
        let mut pending: Vec<_> = affected.iter().cloned().collect();
        for (path, code) in &self.sources {
            if cache.sources.get(path).map(String::as_str) != Some(code.as_ref()) {
                let path = original(path);
                if affected.insert(path.clone()) {
                    pending.push(path);
                }
            }
        }
        if pending.is_empty() {
            return BTreeSet::new();
        }
        // Walk each reverse edge once. Repeated whole-graph scans make a
        // dependency-first chain quadratic when its leaf changes.
        let mut importers: BTreeMap<&Path, Vec<&Path>> = BTreeMap::new();
        for (path, dependencies) in &self.edges {
            for dependency in dependencies {
                importers.entry(dependency).or_default().push(path);
            }
        }
        while let Some(path) = pending.pop() {
            if let Some(parents) = importers.get(path.as_ref()) {
                for parent in parents {
                    let parent = original(parent);
                    if affected.insert(parent.clone()) {
                        pending.push(parent);
                    }
                }
            }
        }
        self.sources
            .keys()
            .filter(|path| affected.contains(original(path).as_ref()))
            .cloned()
            .collect()
    }
}

// CommonJS loaders are runtime artifacts, not TypeScript compilation roots.
// In particular napi loaders can contain dynamic require calls.
fn copied_module(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == "cjs") || path.to_string_lossy().ends_with(".d.cts")
}

fn copy_module(path: &Path, code: &str, include_sources: bool) -> Result<String> {
    if include_sources || !code.contains("sourceMappingURL") {
        return Ok(code.to_owned());
    }
    // Only remove actual directives, never strings containing map-like text.
    let arena = Allocator::default();
    let kind = if path.extension().is_some_and(|ext| ext == "cjs") {
        SourceType::cjs()
    } else {
        SourceType::ts()
    };
    let parsed = Parser::new(&arena, code, kind).parse();
    if let Some(error) = parsed.errors.first() {
        bail!("{}: {error}", path.display());
    }
    let mut output = code.to_owned();
    for comment in parsed.program.comments.iter().rev() {
        let span = comment.span;
        let text = &code[span.start as usize + 2..span.end as usize];
        if let Some(directive) = text.trim_start().strip_prefix(['#', '@'])
            && let Some(url) = directive.trim_start().strip_prefix("sourceMappingURL")
            && let Some(value) = url.trim_start().strip_prefix('=')
            && value
                .trim_start()
                .get(..5)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("data:"))
        {
            let replacement = if text.contains(['\n', '\r', '\u{2028}', '\u{2029}']) {
                "\n"
            } else {
                " "
            };
            output.replace_range(span.start as usize..span.end as usize, replacement);
        }
    }
    Ok(output)
}

#[derive(Default)]
struct CommonJsRequests {
    requests: Vec<(String, bool)>,
    caught: bool,
    deferred_initializer: Option<oxc_span::Span>,
}

impl<'a> Visit<'a> for CommonJsRequests {
    fn visit_property_definition(&mut self, node: &PropertyDefinition<'a>) {
        let deferred = self.deferred_initializer;
        if !node.r#static {
            self.deferred_initializer = node.value.as_ref().map(oxc_span::GetSpan::span);
        }
        walk::walk_property_definition(self, node);
        self.deferred_initializer = deferred;
    }

    fn visit_accessor_property(&mut self, node: &AccessorProperty<'a>) {
        let deferred = self.deferred_initializer;
        if !node.r#static {
            self.deferred_initializer = node.value.as_ref().map(oxc_span::GetSpan::span);
        }
        walk::walk_accessor_property(self, node);
        self.deferred_initializer = deferred;
    }

    fn visit_expression(&mut self, node: &Expression<'a>) {
        let caught = self.caught;
        if self.deferred_initializer == Some(oxc_span::GetSpan::span(node)) {
            self.caught = false;
        }
        walk::walk_expression(self, node);
        self.caught = caught;
    }

    fn visit_function_body(&mut self, node: &FunctionBody<'a>) {
        let caught = std::mem::replace(&mut self.caught, false);
        walk::walk_function_body(self, node);
        self.caught = caught;
    }

    fn visit_formal_parameters(&mut self, node: &FormalParameters<'a>) {
        let caught = std::mem::replace(&mut self.caught, false);
        walk::walk_formal_parameters(self, node);
        self.caught = caught;
    }

    fn visit_try_statement(&mut self, node: &TryStatement<'a>) {
        let caught = self.caught;
        self.caught |= node.handler.is_some();
        self.visit_block_statement(&node.block);
        self.caught = caught;
        if let Some(handler) = &node.handler {
            self.visit_catch_clause(handler);
        }
        if let Some(finalizer) = &node.finalizer {
            self.visit_block_statement(finalizer);
        }
    }

    fn visit_call_expression(&mut self, node: &CallExpression<'a>) {
        let require = match &node.callee {
            Expression::Identifier(name) => name.name == "require",
            Expression::StaticMemberExpression(member) => {
                matches!(&member.object, Expression::Identifier(name) if name.name == "module")
                    && member.property.name == "require"
            }
            Expression::ComputedMemberExpression(member) => {
                matches!(&member.object, Expression::Identifier(name) if name.name == "module")
                    && matches!(&member.expression, Expression::StringLiteral(name) if name.value == "require")
            }
            _ => false,
        };
        let name = match node.arguments.first() {
            Some(Argument::StringLiteral(name)) => Some(name.value.as_str()),
            Some(Argument::TemplateLiteral(template)) if template.expressions.is_empty() => {
                template
                    .quasis
                    .first()
                    .and_then(|quasi| quasi.value.cooked.as_ref())
                    .map(|name| name.as_str())
            }
            _ => None,
        };
        if require
            && let Some(name) = name
            && name.ends_with(".cjs")
        {
            self.requests.push((name.to_owned(), self.caught));
        }
        walk::walk_call_expression(self, node);
    }
}

fn commonjs_dependencies(
    file: &Path,
    code: &str,
    targets: &mut BTreeSet<PathBuf>,
    observe_missing: bool,
    root: Option<&Path>,
) -> Result<()> {
    if !file.extension().is_some_and(|ext| ext == "cjs") {
        return Ok(());
    }
    let companion = file.with_extension("d.cts");
    if companion.is_file() {
        targets.insert(canonical_module(&companion)?);
    }
    let arena = Allocator::default();
    let parsed = Parser::new(&arena, code, SourceType::cjs()).parse();
    if let Some(error) = parsed.errors.first() {
        bail!("{}: {error}", file.display());
    }
    let mut requires = CommonJsRequests::default();
    requires.visit_program(&parsed.program);
    for (name, optional) in requires.requests {
        ensure!(!Path::new(&name).is_absolute(), "absolute import: {name}");
        if let Some(root) = root {
            validate_deployment_request(file, &name, root)?;
        }
        if name.starts_with("./") || name.starts_with("../") {
            ensure!(
                !name.contains(['\\', '?', '#', '\0']),
                "unsupported relative module specifier: {name}"
            );
            let target = file
                .parent()
                .context("missing module directory")?
                .join(&name);
            if optional && !target.try_exists()? {
                if observe_missing {
                    // A missing optional target can appear later. Watching it
                    // makes dependency discovery conservative until it exists.
                    targets.insert(target);
                }
                continue;
            }
        }
        deployment_target(file, &name, targets)?;
    }
    Ok(())
}

// A preserved request must stay inside the emitted tree at every step. Merely
// canonicalizing its final target permits escapes such as ../src/dep.cjs.
fn validate_deployment_request(file: &Path, name: &str, root: &Path) -> Result<()> {
    if !name.starts_with("./") && !name.starts_with("../") {
        return Ok(());
    }
    let parent = file.parent().context("missing module directory")?;
    let mut depth = parent
        .strip_prefix(root)
        .context("module is outside deployment root")?
        .components()
        .count();
    for component in Path::new(name).components() {
        match component {
            std::path::Component::ParentDir => {
                ensure!(
                    depth > 0,
                    "{}: relative module {name} escapes --root-dir {}",
                    file.display(),
                    root.display()
                );
                depth -= 1;
            }
            std::path::Component::Normal(_) => depth += 1,
            _ => {}
        }
    }
    Ok(())
}

fn canonical_module(path: &Path) -> Result<PathBuf> {
    let canonical = path.canonicalize()?;
    if copied_module(path) && path != canonical {
        // Inspect lexical components rather than comparing absolute spellings:
        // Windows canonical paths can add a verbatim prefix to an ordinary path.
        // Checking each component also rejects aliases in parent directories.
        let mut ancestor = PathBuf::new();
        for component in path.components() {
            ancestor.push(component);
            if matches!(component, std::path::Component::Prefix(_)) {
                continue;
            }
            ensure!(
                !std::fs::symlink_metadata(&ancestor)?
                    .file_type()
                    .is_symlink(),
                "symlinked CommonJS module aliases are unsupported: {}",
                path.display()
            );
        }
    }
    Ok(canonical)
}

// A retained migration original is harmless until both implementations
// are selected for the same output in a single graph.
fn reserve_output(outputs: &mut BTreeSet<PathBuf>, rel: &Path) -> Result<()> {
    let output = if copied_module(rel) {
        rel.to_owned()
    } else if matches!(
        rel.extension().and_then(|ext| ext.to_str()),
        Some("tg" | "ts" | "tsx" | "js")
    ) {
        rel.with_extension("js")
    } else {
        return Ok(());
    };
    ensure!(
        outputs.insert(output.clone()),
        "multiple modules emit {}",
        output.display()
    );
    Ok(())
}

fn graph_compiler(file: &Path, environment: Option<&Environment>) -> Result<PackageCompiler> {
    let mut compiler = PackageCompiler::new(super::source_project(file));
    if let Some(environment) = environment {
        let target = compiler
            .config()
            .map_err(|error| anyhow::anyhow!("{error}"))?
            .map(|config| config.select(file))
            .transpose()
            .map_err(anyhow::Error::msg)?
            .and_then(|targets| {
                targets
                    .iter()
                    .find(|target| target.name == environment.name)
                    .or_else(|| {
                        targets
                            .iter()
                            .find(|target| target.runtime == environment.runtime)
                    })
                    .or_else(|| targets.iter().find(|target| target.runtime == Runtime::Es))
                    .map(|target| target.name.clone())
            });
        if let Some(target) = target {
            compiler = compiler.with_emit_target(target);
        }
    }
    Ok(compiler)
}

fn generated_output(
    path: &Path,
    project: &Path,
    generated: &mut BTreeMap<PathBuf, BTreeSet<PathBuf>>,
) -> Result<bool> {
    // A sibling import can contain `..`. Compare the existing file against the
    // same physical paths the publisher records, never a lexical ancestor of `..`.
    let canonical;
    let path = if path
        .components()
        .any(|c| c == std::path::Component::ParentDir)
    {
        canonical = path.canonicalize()?;
        canonical.as_path()
    } else {
        path
    };
    for directory in path
        .parent()
        .into_iter()
        .flat_map(Path::ancestors)
        .take_while(|directory| directory.starts_with(project))
    {
        if !directory.join(".tangi-manifest.json").is_file() {
            continue;
        }
        if !generated.contains_key(directory) {
            generated.insert(
                directory.to_owned(),
                crate::publish::generated_paths(directory)?.collect(),
            );
        }
        if generated[directory].contains(path) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn check_host_identity(
    source: &Path,
    project: &Path,
    generated: &mut BTreeMap<PathBuf, BTreeSet<PathBuf>>,
) -> Result<()> {
    for extension in ["ts", "tsx"] {
        let host = source.with_extension(extension);
        if !host.is_file() {
            continue;
        }
        let owned = generated_output(&host, project, generated)?;
        ensure!(
            owned,
            "cannot emit Tangi module {} beside existing host module {}: their generated TypeScript module identities conflict\nhelp: rename or move one of these modules; an explicit .tg import selects Tangi but cannot give both modules the same virtual TypeScript identity",
            source.display(),
            host.display()
        );
    }
    Ok(())
}

fn source_graph<'a>(
    cwd: &Path,
    inputs: impl IntoIterator<Item = SourceInput<'a>>,
    traverse: Option<Requests>,
    prefix: &Path,
    environment: Option<&Environment>,
) -> Result<SourceGraph<'a>> {
    source_graph_with_dependencies(
        cwd,
        inputs,
        traverse,
        prefix,
        environment,
        Dependencies::Emit,
    )
}

fn source_graph_with_dependencies<'a>(
    cwd: &Path,
    inputs: impl IntoIterator<Item = SourceInput<'a>>,
    traverse: Option<Requests>,
    prefix: &Path,
    environment: Option<&Environment>,
    dependencies: Dependencies,
) -> Result<SourceGraph<'a>> {
    let _graph = tangi_core::timings::GRAPH.start();
    let mut sources = Sources::new();
    let mut declarations = Sources::new();
    let mut originals = BTreeMap::new();
    let mut pending = BTreeSet::new();
    let mut visited = BTreeSet::new();
    let mut edges = BTreeMap::new();
    let mut rewrite_maps = BTreeMap::new();
    let mut has_external_requests = traverse.is_none();
    let mut resolutions = DeploymentRequests::default();
    let mut generated = BTreeMap::new();
    for input in inputs {
        let source = input.path.canonicalize()?;
        check_host_identity(&source, cwd, &mut generated)?;
        let path = source_relative_to_cwd(&source, cwd)?.with_extension(if input.has_jsx {
            "tsx"
        } else {
            "ts"
        });
        if let Some(code) = input.declaration_code {
            declarations.insert(path.clone(), code);
        }
        originals.insert(path.clone(), source.clone());
        ensure!(
            sources.insert(path, input.code).is_none(),
            "duplicate input {}",
            source.display()
        );
        pending.insert(source);
    }
    if let Some(requests) = traverse {
        let mut outputs = BTreeSet::new();
        let root = cwd.join(prefix);
        while let Some(file) = pending.pop_first() {
            if !visited.insert(file.clone()) {
                continue;
            }
            let rel = source_relative_to_cwd(&file, cwd)?;
            if matches!(requests, Requests::All) {
                ensure!(
                    !tangi_core::build::package_compiler::is_test_module(&file),
                    "production module cannot import test-only module {}",
                    file.display()
                );
            }
            output_path(rel, prefix)?;
            reserve_output(&mut outputs, rel)?;
            let path = if file.extension().is_some_and(|ext| ext == "tg") {
                let mut path = rel.with_extension("ts");
                if sources.contains_key(&rel.with_extension("tsx")) {
                    path.set_extension("tsx");
                }
                if !sources.contains_key(&path) {
                    check_host_identity(&file, cwd, &mut generated)?;
                    let compiler = graph_compiler(&file, environment)?;
                    let compiled = compile_checked(&compiler, &file, read_fl_file(&file)?)?;
                    if compiled.has_jsx {
                        path.set_extension("tsx");
                    }
                    originals.insert(path.clone(), file.clone());
                    if let Some(code) = compiled.declaration_code {
                        declarations.insert(path.clone(), Cow::Owned(code));
                    }
                    sources.insert(path.clone(), Cow::Owned(compiled.code));
                }
                path
            } else {
                originals.insert(rel.to_owned(), file.clone());
                sources.insert(rel.to_owned(), Cow::Owned(std::fs::read_to_string(&file)?));
                tangi_core::timings::record_path("read", &file);
                rel.to_owned()
            };
            let code = sources.get_mut(&path).context("missing module body")?;
            let mut targets = BTreeSet::new();
            if dependencies == Dependencies::Emit {
                commonjs_dependencies(&file, code, &mut targets, false, Some(&root))?;
            }
            let mut resolve = |name: &str, _: bool| {
                let mut resolved = BTreeSet::new();
                let target = resolutions.resolve(&file, name, &mut resolved)?;
                has_external_requests |= resolved.is_empty();
                if dependencies == Dependencies::Preserve
                    && resolved
                        .iter()
                        .any(|path| !path.extension().is_some_and(|ext| ext == "tg"))
                {
                    has_external_requests = true;
                    targets.extend(resolved);
                    return Ok(None);
                }
                targets.extend(resolved);
                validate_deployment_request(&file, target.as_deref().unwrap_or(name), &root)?;
                Ok(target)
            };
            let jsx = path.extension().is_some_and(|ext| ext == "tsx");
            let map = rewrite_inner(
                &file,
                jsx,
                code,
                requests,
                &mut resolve,
                matches!(
                    file.extension().and_then(|ext| ext.to_str()),
                    Some("ts" | "tsx" | "mts" | "cts")
                ) && !copied_module(&file),
            )?;
            if let Some(code) = declarations.get_mut(&path) {
                rewrite_inner(&file, jsx, code, requests, resolve, false)?;
            }
            if let Some(map) = map {
                rewrite_maps.insert(path.clone(), map);
            }
            pending.extend(
                targets
                    .iter()
                    .filter(|target| {
                        dependencies == Dependencies::Emit
                            || target.extension().is_some_and(|ext| ext == "tg")
                    })
                    .cloned(),
            );
            edges.insert(path, targets);
        }
    }
    Ok(SourceGraph {
        sources,
        declarations,
        originals,
        edges,
        rewrite_maps,
        has_external_requests,
    })
}

/// Compile an isolated test graph to ordinary ESM for every host.
pub(super) fn test_artifacts(
    cwd: &Path,
    input: CompiledFile,
    environment: Option<&Environment>,
    direct_typescript: bool,
    directory: &Path,
    coverage: bool,
) -> Result<(Files, BTreeMap<PathBuf, PathBuf>)> {
    let mut graph = source_graph(
        cwd,
        [SourceInput::from(input)],
        Some(Requests::Runtime),
        Path::new(""),
        environment,
    )?;
    let mut sources: Files = std::mem::take(&mut graph.sources)
        .into_iter()
        .map(|(path, code)| (path, code.into_owned()))
        .collect();
    if direct_typescript {
        pin_portable_imports(
            cwd,
            &mut sources,
            &graph.originals,
            environment,
            directory,
            &mut graph.rewrite_maps,
        )?;
        if coverage {
            crate::test_runner::coverage::instrument(&mut sources, &graph.originals)?;
        }
        for (path, map) in graph.rewrite_maps {
            sources.insert(path.with_added_extension("map"), map.to_json_string());
        }
        return Ok((sources, graph.originals));
    }
    let project = match environment {
        Some(environment) => Project::configured(cwd, environment),
        None => Project::open(cwd),
    }
    .map_err(anyhow::Error::msg)?;
    let borrowed = sources
        .iter()
        .filter(|(path, _)| {
            !copied_module(path)
                && matches!(
                    path.extension().and_then(|ext| ext.to_str()),
                    Some("ts" | "tsx" | "mts" | "cts")
                )
        })
        .map(|(path, code)| (path.clone(), code.as_str()))
        .collect();
    let mut emitted = project
        .emit_batch(&borrowed, true, None)
        .map_err(anyhow::Error::msg)?;
    let mut outputs = Files::new();
    let mut helper_maps = BTreeMap::new();
    for (path, code) in sources {
        if !copied_module(&path)
            && matches!(
                path.extension().and_then(|ext| ext.to_str()),
                Some("ts" | "tsx" | "mts" | "cts")
            )
        {
            let js = path.with_extension("js");
            let javascript = emitted.remove(&js).context("missing test JavaScript")?;
            if let Some(map) = emitted.remove(&path.with_extension("js.map")) {
                let map = if graph
                    .originals
                    .get(&path)
                    .is_some_and(|p| p.extension().is_some_and(|e| e == "tg"))
                {
                    compose(&js, &code, map, None, true, None)?
                } else if let Some(inner) = graph.rewrite_maps.get(&path) {
                    relocate_helper_sources(&compose_maps(&js, inner, &map, true, true)?)?
                } else {
                    relocate_helper_sources(&map)?
                };
                if graph
                    .originals
                    .get(&path)
                    .is_some_and(|p| p.extension().is_some_and(|e| e != "tg"))
                {
                    helper_maps.insert(js.clone(), SourceMap::from_json_string(&map)?);
                }
                outputs.insert(path.with_extension("js.map"), map);
            }
            outputs.insert(js, javascript);
        } else {
            outputs.insert(path, code);
        }
    }
    pin_portable_imports(
        cwd,
        &mut outputs,
        &graph.originals,
        environment,
        directory,
        &mut helper_maps,
    )?;
    for (path, map) in helper_maps {
        outputs.insert(path.with_added_extension("map"), map.to_json_string());
    }
    if coverage {
        crate::test_runner::coverage::instrument(&mut outputs, &graph.originals)?;
    }
    Ok((outputs, graph.originals))
}

// Native TS emission describes sources relative to .tangi-emit. Each suite
// relocates its graph, including helpers whose imports needed no rewriting.
fn relocate_helper_sources(map: &str) -> Result<String> {
    let mut map: serde_json::Value = serde_json::from_str(map)?;
    for source in map["sources"]
        .as_array_mut()
        .context("missing helper map sources")?
    {
        let name = Path::new(source.as_str().context("invalid helper map source")?)
            .file_name()
            .context("missing helper map source filename")?
            .to_str()
            .context("invalid helper map source filename")?;
        *source = serde_json::json!(name);
    }
    Ok(serde_json::to_string(&map)?)
}

fn pin_portable_imports(
    cwd: &Path,
    sources: &mut Files,
    originals: &BTreeMap<PathBuf, PathBuf>,
    environment: Option<&Environment>,
    directory: &Path,
    maps: &mut BTreeMap<PathBuf, SourceMap>,
) -> Result<()> {
    if environment.is_some_and(|env| env.runtime != Runtime::Es) {
        return Ok(());
    }
    let conditions = environment.map_or_else(
        || vec!["import".into(), "default".into()],
        Environment::effective_conditions,
    );
    for (path, code) in sources {
        if !matches!(
            path.extension().and_then(|ext| ext.to_str()),
            Some("ts" | "tsx" | "js" | "mjs" | "cjs")
        ) {
            continue;
        }
        let original = originals
            .get(path)
            .or_else(|| originals.get(&path.with_extension("ts")))
            .or_else(|| originals.get(&path.with_extension("tsx")))
            .cloned()
            .unwrap_or_else(|| {
                ["ts", "tsx"]
                    .iter()
                    .map(|ext| cwd.join(path.with_extension(ext)))
                    .find(|candidate| candidate.is_file())
                    .unwrap_or_else(|| cwd.join(path))
            });
        let base = original
            .parent()
            .context("missing original module directory")?;
        let output = directory.join(path);
        let from = output
            .parent()
            .context("missing generated module directory")?;
        let rewrite = rewrite_inner(
            &original,
            path.extension().is_some_and(|ext| ext == "tsx"),
            code,
            Requests::Runtime,
            |name, _| {
                let target =
                    tangi_core::resolve::workspace::resolve_runtime(base, name, &conditions)
                        .map_err(anyhow::Error::msg)?;
                target
                    .map(|target| relative_request(from, &target))
                    .transpose()
            },
            matches!(
                original.extension().and_then(|ext| ext.to_str()),
                Some("ts" | "tsx" | "mts" | "cts")
            ),
        )?;
        if let Some(rewrite) = rewrite {
            let map = match maps.remove(path) {
                Some(map) => relocate_map(
                    &map,
                    &rewrite,
                    path.extension().is_some_and(|ext| ext != "js"),
                )?,
                None => rewrite,
            };
            maps.insert(path.clone(), map);
        }
    }
    Ok(())
}

// A second import pass (workspace/package pinning) moves generated coordinates,
// not original ones. Relocate existing tokens rather than composing in reverse.
fn relocate_map(map: &SourceMap, rewrite: &SourceMap, interpolate: bool) -> Result<SourceMap> {
    let mut builder = SourceMapBuilder::default();
    if let Some(file) = map.get_file() {
        builder.set_file(file);
    }
    let sources: Vec<_> = map.get_sources().collect();
    let contents = map
        .get_source_contents()
        .map(|content| content.map(AsRef::as_ref))
        .collect();
    let boundaries: Vec<_> = rewrite.get_tokens().collect();
    let mut tokens = Vec::new();
    for token in map.get_tokens() {
        let point = (token.get_dst_line(), token.get_dst_col());
        let index = boundaries
            .partition_point(|boundary| (boundary.get_src_line(), boundary.get_src_col()) <= point);
        let Some(boundary) = index.checked_sub(1).map(|index| &boundaries[index]) else {
            continue;
        };
        let row = boundary.get_dst_line() + point.0 - boundary.get_src_line();
        let column = if point.0 == boundary.get_src_line() {
            boundary.get_dst_col() + point.1 - boundary.get_src_col()
        } else {
            point.1
        };
        tokens.push((
            row,
            column,
            token.get_src_line(),
            token.get_src_col(),
            token.get_source_id(),
            token
                .get_name_id()
                .and_then(|id| map.get_name(id))
                .map(|name| builder.add_name(name)),
        ));
    }
    if interpolate {
        let table = map.generate_lookup_table();
        for boundary in &boundaries {
            if let Some(origin) =
                map.lookup_token(&table, boundary.get_src_line(), boundary.get_src_col())
            {
                tokens.push((
                    boundary.get_dst_line(),
                    boundary.get_dst_col(),
                    origin.get_src_line(),
                    origin.get_src_col() + boundary.get_src_col() - origin.get_dst_col(),
                    origin.get_source_id(),
                    origin
                        .get_name_id()
                        .and_then(|id| map.get_name(id))
                        .map(|name| builder.add_name(name)),
                ));
            }
        }
    }
    tokens.sort_unstable_by_key(|token| (token.0, token.1));
    tokens.dedup_by_key(|token| (token.0, token.1));
    for (row, column, src_row, src_column, source, name) in tokens {
        builder.add_token(row, column, src_row, src_column, source, name);
    }
    let mut output = builder.into_sourcemap();
    output.set_sources(sources);
    output.set_source_contents(contents);
    Ok(output)
}

fn relative_request(from: &Path, target: &Path) -> Result<String> {
    let common = from
        .components()
        .zip(target.components())
        .take_while(|(a, b)| a == b)
        .count();
    ensure!(
        common > 0,
        "runtime package and test graph must share a filesystem root"
    );
    let mut relative = PathBuf::new();
    for _ in from.components().skip(common) {
        relative.push("..");
    }
    relative.extend(target.components().skip(common));
    let path = relative
        .to_string_lossy()
        .replace('\\', "/")
        .replace('%', "%25")
        .replace('#', "%23")
        .replace('?', "%3F");
    Ok(if path.starts_with("../") || path.starts_with("./") {
        path
    } else {
        format!("./{path}")
    })
}

struct SourceMapLocation<'a> {
    parent: &'a Path,
    module: &'a Path,
    package: &'a Path,
}

impl SourceMapLocation<'_> {
    fn source_name(&self, source: &Path, index: Option<usize>) -> Result<String> {
        let parent = tangi_core::environment::absolute(self.parent);
        let source = tangi_core::environment::absolute(source);
        if parent.components().next() == source.components().next() {
            return relative_request(&parent, &source);
        }
        self.virtual_name(&source, index)
    }

    fn virtual_name(&self, source: &Path, index: Option<usize>) -> Result<String> {
        // No filesystem-relative path exists across Windows volumes. Preserve
        // embedded-source identity without exposing the build machine's paths.
        let module = tangi_core::environment::absolute(self.module);
        let package = tangi_core::environment::absolute(self.package);
        let relative = source_relative_to_cwd(&module, &package)?;
        let mut path = relative.to_string_lossy().replace('\\', "/");
        if source != module {
            let index = index.context("missing upstream source index")?;
            let filename = source.file_name().context("missing upstream filename")?;
            path.push_str(&format!("/sources/{index}/{}", filename.to_string_lossy()));
        }
        let mut identity = url::Url::parse("tangi:///")?;
        identity.set_path(&path);
        Ok(identity.into())
    }

    fn sources(&self, map: &SourceMap) -> Result<Vec<String>> {
        if self.module.extension().is_some_and(|ext| ext == "tg") {
            return Ok(vec![self.source_name(self.module, None)?]);
        }
        let module = tangi_core::environment::absolute(self.module);
        let mut base = url::Url::from_file_path(&module)
            .map_err(|()| anyhow!("invalid source-map module path {}", module.display()))?;
        if let Some(root) = map.get_source_root().filter(|root| !root.is_empty()) {
            let path = Path::new(root);
            base = if path.is_absolute() {
                url::Url::from_directory_path(tangi_core::environment::absolute(path))
                    .map_err(|()| anyhow!("invalid source-map root {root}"))?
            } else {
                let root = if root.ends_with('/') {
                    root.to_owned()
                } else {
                    format!("{root}/")
                };
                base.join(&root)?
            };
        }
        map.get_sources()
            .enumerate()
            .map(|(index, source)| {
                // File paths omit URL query and fragment identifiers. A single
                // component can supply several independently mapped modules.
                let tail = source.strip_prefix(r"\\?\").unwrap_or(source);
                let suffix = tail
                    .find(['?', '#'])
                    .map_or(source.len(), |i| source.len() - tail.len() + i);
                let path = Path::new(&source[..suffix]);
                let resolved = if base.scheme() == "file" && path.is_absolute() {
                    let file = url::Url::from_file_path(tangi_core::environment::absolute(path))
                        .map_err(|()| anyhow!("invalid source-map path {source}"))?;
                    file.join(&source[suffix..])?
                } else {
                    base.join(source)?
                };
                if resolved.scheme() != "file" {
                    return Ok(resolved.into());
                }
                let mut name = match resolved.to_file_path() {
                    Ok(path) => self.source_name(&path, Some(index)),
                    Err(()) => self.virtual_name(Path::new(resolved.path()), Some(index)),
                }?;
                name.push_str(&resolved[url::Position::AfterPath..]);
                Ok(name)
            })
            .collect()
    }
}

pub(super) fn artifacts(
    cwd: &Path,
    inputs: Vec<CompiledFile>,
    mode: Emit,
    layout: OutputLayout<'_>,
) -> Result<Files> {
    artifacts_with_selection(
        cwd,
        inputs.into_iter().map(SourceInput::from).collect(),
        mode,
        layout,
        None,
        &BTreeSet::new(),
        None,
    )
    .map(Cow::into_owned)
}

pub(super) fn artifacts_reusing(
    cwd: &Path,
    inputs: Vec<CompiledFile>,
    mode: Emit,
    layout: OutputLayout<'_>,
    selected: BTreeSet<PathBuf>,
    outputs: Files,
) -> Result<Files> {
    let mut cache = Cache {
        outputs,
        ..Cache::default()
    };
    artifacts_with_selection(
        cwd,
        inputs.into_iter().map(SourceInput::from).collect(),
        mode,
        layout,
        Some(&mut cache),
        &BTreeSet::new(),
        Some(selected),
    )
    .map(Cow::into_owned)
}

#[derive(Default)]
pub(super) struct Cache {
    sources: Files,
    outputs: Files,
    layout: Option<(PathBuf, PathBuf, Dependencies)>,
    #[cfg(test)]
    pub(super) selected: BTreeSet<PathBuf>,
}

pub(super) fn artifacts_borrowed<'cache>(
    cwd: &Path,
    inputs: Vec<&CompiledFile>,
    mode: Emit,
    layout: OutputLayout<'_>,
    cache: &'cache mut Cache,
    dirty: &BTreeSet<PathBuf>,
) -> Result<Cow<'cache, Files>> {
    artifacts_with_selection(
        cwd,
        inputs.into_iter().map(SourceInput::from).collect(),
        mode,
        layout,
        Some(cache),
        dirty,
        None,
    )
}

fn selected_sources(graph: &SourceGraph, selected: &BTreeSet<PathBuf>) -> BTreeSet<PathBuf> {
    graph
        .sources
        .keys()
        .filter(|path| {
            graph
                .originals
                .get(*path)
                .is_some_and(|path| selected.contains(path))
        })
        .cloned()
        .collect()
}

fn expected_outputs(sources: &Sources<'_>, prefix: &Path, mode: Emit) -> Result<BTreeSet<PathBuf>> {
    let mut expected = BTreeSet::new();
    for path in sources.keys() {
        if mode == Emit::Dts && path.extension().is_some_and(|ext| ext == "cjs") {
            continue;
        }
        if copied_module(path) {
            expected.insert(output_path(path, prefix)?.to_owned());
            continue;
        }
        let path = output_path(path, prefix)?;
        match mode {
            Emit::Ts => {
                expected.insert(path.to_owned());
                expected.insert(path.with_extension("d.tg.ts"));
                expected.insert(path.with_extension("d.tg.ts.map"));
            }
            Emit::Dts => {
                for extension in ["d.ts", "d.ts.map"] {
                    expected.insert(path.with_extension(extension));
                }
            }
            Emit::Js => {
                for extension in ["js", "js.map", "d.ts", "d.ts.map"] {
                    expected.insert(path.with_extension(extension));
                }
            }
        }
    }
    Ok(expected)
}

impl Cache {
    fn select_layout(&mut self, layout: &OutputLayout<'_>) {
        if let Some((prefix, directory, dependencies)) = &self.layout {
            if prefix == layout.prefix
                && directory == layout.directory
                && *dependencies == layout.dependencies
            {
                return;
            }
            self.sources.clear();
            self.outputs.clear();
        }
        self.layout = Some((
            layout.prefix.to_owned(),
            layout.directory.to_owned(),
            layout.dependencies,
        ));
    }
}

fn check_helper_collision(sources: &Sources<'_>, prefix: &Path) -> Result<()> {
    for path in sources.keys() {
        if copied_module(path) {
            continue;
        }
        let path = output_path(path, prefix)?.with_extension("js");
        ensure!(
            path != Path::new("tangi-helpers.js"),
            "helper output collision: {}",
            path.display()
        );
    }
    Ok(())
}

fn emit_typescript_sources(
    companion_roots: Option<(&Path, &Path)>,
    cwd: &Path,
    graph: &SourceGraph,
    mode: Emit,
    selected: Option<&BTreeSet<PathBuf>>,
) -> Result<Files> {
    if selected.is_some_and(BTreeSet::is_empty) {
        // The in-memory cache already validated this complete source graph.
        return Ok(Files::new());
    }
    let emit = |declarations: bool, javascript: bool| {
        Project::open(cwd)
            .map_err(anyhow::Error::msg)?
            .emit_configured_sources(
                companion_roots,
                graph
                    .sources
                    .iter()
                    .filter(|(path, _)| !copied_module(path))
                    .map(|(path, code)| {
                        (
                            path,
                            if declarations {
                                graph.declarations.get(path).unwrap_or(code).as_ref()
                            } else {
                                code.as_ref()
                            },
                        )
                    }),
                &graph.originals,
                javascript,
                selected,
            )
            .map_err(anyhow::Error::msg)
    };
    if graph.declarations.is_empty() {
        return emit(false, mode == Emit::Js);
    }
    let mut outputs = emit(true, false)?;
    if mode == Emit::Js {
        outputs.extend(emit(false, true)?.into_iter().filter(|(path, _)| {
            !path.to_string_lossy().ends_with(".d.ts")
                && !path.to_string_lossy().ends_with(".d.ts.map")
        }));
    }
    Ok(outputs)
}

fn helper_outputs(helpers: bool) -> Result<Files> {
    let mut outputs = Files::new();
    crate::helpers::emit(helpers, &mut outputs)?;
    Ok(outputs)
}

// The CLI reads this process setting for deployment only. Cache keys include it.
pub(super) fn inline_sources() -> bool {
    std::env::var_os("TANGI_INLINE_SOURCES").is_some_and(|value| value == "1")
}

impl Cache {
    fn update_sources(&mut self, sources: Sources<'_>) {
        self.sources.retain(|path, _| sources.contains_key(path));
        for (path, code) in sources {
            if self.sources.get(&path).map(String::as_str) != Some(code.as_ref()) {
                self.sources.insert(path, code.into_owned());
            }
        }
    }
}

fn artifacts_with_selection<'cache>(
    cwd: &Path,
    inputs: Vec<SourceInput<'_>>,
    mode: Emit,
    layout: OutputLayout<'_>,
    mut cache: Option<&'cache mut Cache>,
    dirty: &BTreeSet<PathBuf>,
    selected: Option<BTreeSet<PathBuf>>,
) -> Result<Cow<'cache, Files>> {
    let prefix = layout.prefix;
    if let Some(cache) = cache.as_deref_mut() {
        cache.select_layout(&layout);
    }
    let helpers = mode == Emit::Js && crate::helpers::enabled_at(cwd)?;
    if inputs.is_empty() {
        return helper_outputs(helpers).map(Cow::Owned);
    }
    // JS deployment also produces declarations, which need type-only dependencies.
    let traverse = (mode != Emit::Ts).then_some(Requests::All);
    let graph =
        source_graph_with_dependencies(cwd, inputs, traverse, prefix, None, layout.dependencies)?;
    let standalone = selected.is_some();
    let selected = match selected {
        Some(selected) => Some(selected_sources(&graph, &selected)),
        None => cache
            .as_ref()
            .map(|cache| graph.selected(cwd, cache, dirty)),
    };
    if helpers {
        check_helper_collision(&graph.sources, prefix)?;
    }
    // A closed Tangi graph can use the combined native emit. Otherwise TSRS
    // must check host dependencies without publishing their JS or declarations.
    let preserve_hosts =
        layout.dependencies == Dependencies::Preserve && graph.has_external_requests;
    let roots =
        (preserve_hosts && selected.is_none()).then(|| graph.sources.keys().cloned().collect());
    let mut emitted = emit_typescript_sources(
        (mode == Emit::Ts).then_some((prefix, layout.directory)),
        cwd,
        &graph,
        mode,
        selected.as_ref().or(roots.as_ref()),
    )?;
    let SourceGraph {
        sources,
        declarations,
        originals,
        mut rewrite_maps,
        ..
    } = graph;
    let include_sources = mode == Emit::Js && inline_sources();
    let mut outputs = Files::new();
    for (path, code) in &sources {
        if selected
            .as_ref()
            .is_some_and(|selected| !selected.contains(path))
        {
            continue;
        }
        let original = originals
            .get(path)
            .context("missing original module path")?;
        tangi_core::timings::record_path("emitted", original);
        if copied_module(path) {
            if mode == Emit::Dts && path.extension().is_some_and(|ext| ext == "cjs") {
                continue;
            }
            let target = output_path(path, prefix)?.to_owned();
            outputs.insert(target, copy_module(path, code, include_sources)?);
            continue;
        }
        let mut take = |ext: &str| {
            let name = path.with_extension(ext);
            emitted
                .remove(&name)
                .with_context(|| format!("missing emitted file {}", name.display()))
        };
        let source_rewrite = rewrite_maps.remove(path);
        let mut declaration = take("d.ts")?;
        let declaration_map = take("d.ts.map")?;
        let declaration_code = declarations
            .get(path)
            .map_or(code.as_ref(), |code| code.as_ref());
        let path = output_path(path, prefix)?;
        let destination = cwd.join(layout.directory).join(path);
        let location = SourceMapLocation {
            parent: destination.parent().context("missing output parent")?,
            module: original,
            package: cwd,
        };
        let declaration_path =
            path.with_extension(if mode == Emit::Ts { "d.tg.ts" } else { "d.ts" });
        let map_path = declaration_path.with_extension("ts.map");
        // TSRS maps both ends of a declaration name. Preserve that range
        // when composing through Oxc's point mappings.
        let mut declaration_map = compose_with_ranges(
            Some(&declaration),
            &declaration_path,
            declaration_code,
            declaration_map,
            Some(&location),
            false,
            None,
        )?;
        if preserve_hosts && mode != Emit::Ts {
            if let Some(rewrite) = rewrite_inner(
                &declaration_path,
                false,
                &mut declaration,
                Requests::All,
                |name, _| preserved_request(&location, prefix, name),
                true,
            )? {
                let original = SourceMap::from_json_string(&declaration_map)?;
                declaration_map = deployment_map(relocate_map(&original, &rewrite, true)?, false)?;
            }
        }
        // TypeScript uses the JS spelling; the preserved TS companion has a
        // different declaration filename and therefore a different map URL.
        if mode == Emit::Ts {
            declaration = declaration.replace(
                &format!(
                    "sourceMappingURL={}",
                    path.with_extension("d.ts.map")
                        .file_name()
                        .context("missing map filename")?
                        .to_string_lossy()
                ),
                &format!(
                    "sourceMappingURL={}",
                    map_path
                        .file_name()
                        .context("missing map filename")?
                        .to_string_lossy()
                ),
            );
        }
        outputs.insert(map_path, declaration_map);
        match mode {
            Emit::Ts => {
                insert_typescript(&mut outputs, path, code, declaration, &location, prefix)?
            }
            Emit::Dts => {
                outputs.insert(declaration_path, declaration);
            }
            Emit::Js => {
                let js = path.with_extension("js");
                let outer = take("js.map")?;
                let mut body = take("js")?;
                let mut map = compose(
                    &js,
                    code,
                    outer,
                    Some(&location),
                    include_sources,
                    source_rewrite,
                )?;
                if preserve_hosts {
                    let rebase = |name: &str| preserved_request(&location, prefix, name);
                    if let Some(rewrite) = rewrite_inner(
                        &js,
                        false,
                        &mut body,
                        Requests::All,
                        |name, _| rebase(name),
                        true,
                    )? {
                        let original =
                            SourceMap::from_json_string(&map).map_err(anyhow::Error::msg)?;
                        let moved = relocate_map(&original, &rewrite, true)?;
                        // Keep deployment metadata (including source freshness)
                        // while moving only generated coordinates and names.
                        let mut metadata: serde_json::Value = serde_json::from_str(&map)?;
                        let mut coordinates: serde_json::Value =
                            serde_json::from_str(&moved.to_json_string())?;
                        metadata["mappings"] = coordinates["mappings"].take();
                        metadata["names"] = coordinates["names"].take();
                        map = metadata.to_string();
                    }
                }
                outputs.insert(path.with_extension("js.map"), map);
                outputs.insert(path.with_extension("d.ts"), declaration);
                outputs.insert(js, body);
            }
        }
    }
    ensure!(
        mode == Emit::Ts || emitted.is_empty(),
        "unexpected files outside the deployment graph: {:?}",
        emitted.keys()
    );
    if let Some(cache) = cache {
        let mut expected = expected_outputs(&sources, prefix, mode)?;
        crate::helpers::emit(helpers, &mut outputs)?;
        expected.extend(outputs.keys().cloned());
        cache.outputs.retain(|path, _| expected.contains(path));
        cache.outputs.extend(outputs);
        if !standalone {
            cache.update_sources(sources);
        }
        #[cfg(test)]
        {
            cache.selected = selected.unwrap();
        }
        if standalone {
            return Ok(Cow::Owned(std::mem::take(&mut cache.outputs)));
        }
        return Ok(Cow::Borrowed(&cache.outputs));
    }
    crate::helpers::emit(helpers, &mut outputs)?;
    Ok(Cow::Owned(outputs))
}

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
pub(super) enum Platform {
    Client,
    Ssr,
    Bun,
}

pub(super) fn module_target<'a>(
    compiler: &'a PackageCompiler,
    file: &Path,
    platform: Option<Platform>,
    name: Option<&str>,
) -> Result<Option<&'a Environment>> {
    let Some(config) = compiler.config().map_err(|error| anyhow!("{error}"))? else {
        ensure!(
            name.is_none(),
            "named environments require tangi.config.tg or tangi.jsonc"
        );
        return Ok(None);
    };
    let selected = config.select(file).map_err(anyhow::Error::msg)?;
    let mut matches = selected.into_iter().filter(|env| {
        name.is_none_or(|name| name == env.name)
            && (config.is_portable()
                || match platform {
                    Some(Platform::Client) => env.runtime == Runtime::Browser,
                    Some(Platform::Ssr) => env.runtime != Runtime::Browser,
                    Some(Platform::Bun) => env.runtime == Runtime::Bun,
                    None => true,
                })
    });
    let target = matches.next().with_context(|| {
        format!(
            "{} is unavailable for {}{}; check tangi env and {}",
            file.display(),
            platform.map_or("this module", |p| match p {
                Platform::Client => "client",
                Platform::Ssr => "SSR",
                Platform::Bun => "Bun",
            }),
            name.map_or_else(String::new, |n| format!(" environment {n}")),
            config.path.display()
        )
    })?;
    ensure!(
        matches.next().is_none(),
        "ambiguous runtime for {}; set --environment or the Vite plugin's environments mapping",
        file.display()
    );
    Ok(Some(target))
}

// Bun only dispatches extension-bearing requests to runtime plugin hooks.
pub(super) fn bundler_imports(
    file: &Path,
    module: &mut tangi_core::build::package_compiler::CompiledFile,
    compiler: &PackageCompiler,
    conditions: &[String],
    resolve_imports: bool,
) -> Result<BTreeMap<String, PathBuf>> {
    use tangi_core::resolve::{ImportSource, classify_import, classify_source_for};
    let mut resolutions = BTreeMap::new();
    let dir = file.parent().context("missing module directory")?;
    rewrite_inner(
        file,
        module.has_jsx,
        &mut module.code,
        Requests::All,
        |name, _| {
            if !name.starts_with('.') {
                if let Some(target) =
                    classify_source_for(dir, name, compiler.paths(), conditions, Path::is_file)
                        .map_err(anyhow::Error::msg)?
                    && !target.to_string_lossy().ends_with(".d.ts")
                {
                    let target = target.canonicalize()?;
                    if resolve_imports {
                        return Ok(Some(
                            target.to_str().context("non-UTF-8 import path")?.to_owned(),
                        ));
                    }
                    resolutions.insert(name.to_owned(), target);
                }
                return Ok(None);
            }
            if !name.ends_with(".tg")
                && let ImportSource::Tangi(path) = classify_import(dir, name, compiler.paths())
            {
                let suffix = if path == dir.join(name).with_added_extension("tg") {
                    ".tg"
                } else {
                    "/index.tg"
                };
                return Ok(Some(format!("{name}{suffix}")));
            }
            Ok(None)
        },
        false,
    )?;
    Ok(resolutions)
}

// Only touch module-request spans. A literal in an expression or a comment
// must not change when an import with identical text gets a .js suffix.
fn rewrite(
    file: &Path,
    code: &mut String,
    requests: Requests,
    mut target: impl FnMut(&str) -> Result<Option<String>>,
) -> Result<()> {
    let jsx = file
        .extension()
        .is_some_and(|ext| ext == "tsx" || ext == "jsx");
    rewrite_inner(file, jsx, code, requests, |name, _| target(name), false)?;
    Ok(())
}

trait ModuleCode: AsRef<str> {
    fn replace_span(&mut self, range: std::ops::Range<usize>, value: &str);
}

impl ModuleCode for String {
    fn replace_span(&mut self, range: std::ops::Range<usize>, value: &str) {
        self.replace_range(range, value);
    }
}

impl ModuleCode for Cow<'_, str> {
    fn replace_span(&mut self, range: std::ops::Range<usize>, value: &str) {
        self.to_mut().replace_range(range, value);
    }
}

fn rewrite_inner(
    file: &Path,
    jsx: bool,
    code: &mut impl ModuleCode,
    requests: Requests,
    mut target: impl FnMut(&str, bool) -> Result<Option<String>>,
    mapped: bool,
) -> Result<Option<SourceMap>> {
    let arena = Allocator::default();
    // The source is still named .tg, but the formatter may have removed
    // generic-arrow trailing commas in non-JSX TypeScript.
    let kind = SourceType::ts().with_jsx(jsx);
    let parsed = Parser::new(&arena, code.as_ref(), kind).parse();
    if let Some(error) = parsed.errors.first() {
        bail!("{}: {error}", file.display());
    }
    let mut edits = Vec::new();
    let mut request = |name: &str, span: oxc_span::Span, type_only: bool| -> Result<()> {
        ensure!(!Path::new(name).is_absolute(), "absolute import: {name}");
        if let Some(target) = target(name, type_only)? {
            edits.push((span, serde_json::to_string(&target)?));
        }
        Ok(())
    };
    for (name, imports) in &parsed.module_record.requested_modules {
        for import in imports {
            if matches!(requests, Requests::All) || !import.is_type {
                request(name.as_str(), import.span, import.is_type)?;
            }
        }
    }
    for import in &parsed.module_record.dynamic_imports {
        let span = import.module_request;
        let text = span.source_text(code.as_ref());
        let Some(quote @ (b'\'' | b'"')) = text.bytes().next() else {
            bail!("nonliteral dynamic import in {}", file.display());
        };
        ensure!(
            text.ends_with(quote as char) && !text.contains('\\'),
            "unsupported dynamic module specifier"
        );
        request(&text[1..text.len() - 1], span, false)?;
    }
    edits.sort_unstable_by_key(|(span, _)| span.start);
    let map = (mapped && !edits.is_empty()).then(|| rewrite_map(file, code.as_ref(), &edits));
    for (span, target) in edits.into_iter().rev() {
        code.replace_span(span.start as usize..span.end as usize, &target);
    }
    Ok(map)
}

// Import replacement changes only bounded spans. Keep line-start and edit-boundary
// mappings rather than allocating a token for every character of a helper.
fn rewrite_map(file: &Path, code: &str, edits: &[(oxc_span::Span, String)]) -> SourceMap {
    fn lines(mut text: &str) -> impl Iterator<Item = &str> {
        std::iter::from_fn(move || {
            if text.is_empty() {
                return None;
            }
            let end = text
                .find(['\r', '\n', '\u{2028}', '\u{2029}'])
                .map_or(text.len(), |index| {
                    let width = if text[index..].starts_with("\r\n") {
                        2
                    } else {
                        text[index..].chars().next().unwrap().len_utf8()
                    };
                    index + width
                });
            let (line, rest) = text.split_at(end);
            text = rest;
            Some(line)
        })
    }
    fn advance(position: &mut (u32, u32), text: &str) {
        for line in lines(text) {
            if line.ends_with(['\r', '\n', '\u{2028}', '\u{2029}']) {
                position.0 += 1;
                position.1 = 0;
            } else {
                position.1 += line.encode_utf16().count() as u32;
            }
        }
    }
    let mut map = SourceMapBuilder::default();
    let source = map.set_source_and_content(&file.to_string_lossy(), code);
    let mut generated = (0, 0);
    let mut original = (0, 0);
    let mut cursor = 0;
    for (span, replacement) in edits {
        for line in lines(&code[cursor..span.start as usize]) {
            map.add_token(
                generated.0,
                generated.1,
                original.0,
                original.1,
                Some(source),
                None,
            );
            advance(&mut generated, line);
            advance(&mut original, line);
        }
        map.add_token(
            generated.0,
            generated.1,
            original.0,
            original.1,
            Some(source),
            None,
        );
        advance(&mut generated, replacement);
        advance(&mut original, span.source_text(code));
        map.add_token(
            generated.0,
            generated.1,
            original.0,
            original.1,
            Some(source),
            None,
        );
        cursor = span.end as usize;
    }
    for line in lines(&code[cursor..]) {
        map.add_token(
            generated.0,
            generated.1,
            original.0,
            original.1,
            Some(source),
            None,
        );
        advance(&mut generated, line);
        advance(&mut original, line);
    }
    map.into_sourcemap()
}

// A source request like ../app may resolve back to this package's own
// index. Keeping ../app/index.js would escape the deployed directory.
fn js_request(base: &Path, source: &Path, stem: &str, suffix: &str) -> Result<String> {
    if stem.split('/').any(|part| part == "..") {
        // Build receipts also resolve requests from package-relative paths.
        // Compare both sides in the same absolute coordinate system.
        let absolute;
        let parent = if base.is_absolute() {
            base
        } else {
            absolute = base.canonicalize()?;
            &absolute
        };
        relative_request(parent, &source.with_extension("js"))
    } else {
        Ok(format!("{stem}{suffix}.js"))
    }
}

fn insert_typescript(
    outputs: &mut Files,
    path: &Path,
    code: &str,
    mut declaration: String,
    location: &SourceMapLocation<'_>,
    prefix: &Path,
) -> Result<()> {
    let mut body = relocate_inline_map(code, location)?;
    if let Some(rewrite) = rebase_adapters(path, location, prefix, &mut body, &mut declaration)? {
        let map_path = path.with_extension("d.tg.ts.map");
        let map = outputs.get(&map_path).context("missing declaration map")?;
        let original = SourceMap::from_json_string(map)?;
        outputs.insert(
            map_path,
            deployment_map(relocate_map(&original, &rewrite, true)?, false)?,
        );
    }
    outputs.insert(path.with_extension("d.tg.ts"), declaration);
    outputs.insert(path.to_owned(), body);
    Ok(())
}

// Stripping the source prefix breaks the usual rootDirs overlay. Keep Tangi
// siblings together but point both outputs at the original handwritten adapter.
fn rebase_adapters(
    path: &Path,
    location: &SourceMapLocation<'_>,
    prefix: &Path,
    body: &mut String,
    declaration: &mut String,
) -> Result<Option<SourceMap>> {
    let rebase = |name: &str, type_only: bool| {
        let mut targets = BTreeSet::new();
        resolve_target(location.module, name, &mut targets, type_only)?;
        let Some(target) = targets.first() else {
            return Ok(None);
        };
        if target.extension().is_some_and(|ext| ext == "tg") {
            validate_deployment_request(location.module, name, &location.package.join(prefix))?;
            return Ok(None);
        }
        if let Some(stem) = target.to_str().and_then(|path| path.strip_suffix(".d.ts")) {
            let request = if name.ends_with(".js") {
                format!("{stem}.js")
            } else {
                stem.to_owned()
            };
            return relative_request(location.parent, Path::new(&request)).map(Some);
        }
        let request = match target.extension().and_then(|ext| ext.to_str()) {
            Some("ts" | "tsx") if name.ends_with(".js") => target.with_extension("js"),
            Some("ts" | "tsx") if !name.ends_with(".ts") && !name.ends_with(".tsx") => {
                target.with_extension("")
            }
            _ => return relative_request(location.parent, target).map(Some),
        };
        relative_request(location.parent, &request).map(Some)
    };
    let jsx = path.extension().is_some_and(|ext| ext == "tsx");
    rewrite_inner(path, jsx, body, Requests::All, rebase, false)?;
    rewrite_inner(
        &path.with_extension("d.ts"),
        false,
        declaration,
        Requests::All,
        |name, _| rebase(name, true),
        true,
    )
}

fn preserved_request(
    location: &SourceMapLocation<'_>,
    prefix: &Path,
    name: &str,
) -> Result<Option<String>> {
    // A rewritten explicit .tg edge can have a handwritten .ts facade beside
    // it. Do not resolve the emitted .js spelling again and make it ambiguous.
    if let Some(stem) = name.strip_suffix(".js") {
        let target = location
            .module
            .parent()
            .context("missing module directory")?
            .join(format!("{stem}.tg"));
        if target.is_file() {
            validate_deployment_request(location.module, name, &location.package.join(prefix))?;
            return Ok(None);
        }
    }
    let mut targets = BTreeSet::new();
    deployment_target(location.module, name, &mut targets)?;
    let Some(target) = targets.first() else {
        return Ok(None);
    };
    if target.extension().is_some_and(|ext| ext == "tg") {
        validate_deployment_request(location.module, name, &location.package.join(prefix))?;
        return Ok(None);
    }
    relative_request(location.parent, target).map(Some)
}

// Sibling modules commonly share a request (the scale fixture has 999 edges
// to file-0). Resolve each directory/request pair once per graph, including
// all ambiguity and alias checks. Never retain these results across builds.
type DirectoryRequests = BTreeMap<String, (Option<String>, BTreeSet<PathBuf>)>;

#[derive(Default)]
struct DeploymentRequests {
    directories: BTreeMap<PathBuf, DirectoryRequests>,
}

impl DeploymentRequests {
    fn resolve(
        &mut self,
        file: &Path,
        name: &str,
        pending: &mut BTreeSet<PathBuf>,
    ) -> Result<Option<String>> {
        // Declaration companions have different .cjs resolution semantics.
        if (!name.starts_with("./") && !name.starts_with("../"))
            || file.to_string_lossy().ends_with(".d.cts")
        {
            return deployment_target(file, name, pending);
        }
        let directory = file.parent().context("missing module directory")?;
        if let Some((request, targets)) = self.directories.get(directory).and_then(|r| r.get(name))
        {
            pending.extend(targets.iter().cloned());
            return Ok(request.clone());
        }
        let mut targets = BTreeSet::new();
        let request = deployment_target(file, name, &mut targets)?;
        pending.extend(targets.iter().cloned());
        self.directories
            .entry(directory.to_owned())
            .or_default()
            .insert(name.to_owned(), (request.clone(), targets));
        Ok(request)
    }
}

pub(super) fn deployment_target(
    file: &Path,
    name: &str,
    pending: &mut BTreeSet<PathBuf>,
) -> Result<Option<String>> {
    resolve_target(file, name, pending, false)
}

fn resolve_target(
    file: &Path,
    name: &str,
    pending: &mut BTreeSet<PathBuf>,
    type_only: bool,
) -> Result<Option<String>> {
    if !name.starts_with("./") && !name.starts_with("../") {
        return Ok(None);
    }
    ensure!(
        !name.contains(['\\', '?', '#', '\0']),
        "unsupported relative module specifier: {name}"
    );
    let base = file.parent().context("missing module directory")?;
    if file.to_string_lossy().ends_with(".d.cts") && name.ends_with(".cjs") {
        let declaration = base.join(name).with_extension("d.cts");
        if declaration.is_file() {
            pending.insert(canonical_module(&declaration)?);
            return Ok(None);
        }
    }
    let explicit = [".tg", ".ts", ".tsx"]
        .iter()
        .find_map(|ext| name.strip_suffix(ext));
    if explicit.is_some()
        || name.ends_with(".mjs")
        || name.ends_with(".cjs")
        || name.ends_with(".d.cts")
    {
        let target = base.join(name);
        ensure!(
            target.is_file(),
            "{}: unresolved relative module {name}",
            file.display()
        );
        let source = canonical_module(&target)?;
        let request = explicit
            .map(|stem| js_request(base, &source, stem, ""))
            .transpose()?;
        pending.insert(source);
        return Ok(request);
    }
    let stem = name.strip_suffix(".js").unwrap_or(name);
    let mut found = None;
    let cwd = std::env::current_dir()?;
    let project = if file.starts_with(&cwd) {
        cwd
    } else {
        super::source_project(file)
    };
    let mut generated = BTreeMap::new();
    for suffix in ["", "/index"] {
        for ext in ["tg", "ts", "tsx"] {
            let path = base.join(format!("{stem}{suffix}.{ext}"));
            if path.is_file()
                && (ext == "tg" || !generated_output(&path, &project, &mut generated)?)
            {
                ensure!(
                    found.is_none(),
                    "{}: ambiguous relative module {name}; both TypeScript and Tangi candidates may exist after migration. Pin the intended source with an explicit .ts, .tsx or .tg extension (including /index for directory imports)",
                    file.display()
                );
                let source = path.canonicalize()?;
                let request = js_request(base, &source, stem, suffix)?;
                found = Some((source, request));
            }
        }
    }
    if type_only && found.is_none() {
        for suffix in ["", "/index"] {
            let declaration = base.join(format!("{stem}{suffix}.d.ts"));
            if declaration.is_file() && !generated_output(&declaration, &project, &mut generated)? {
                pending.insert(canonical_module(&declaration)?);
                return Ok(None);
            }
        }
    }
    if found.is_none() {
        for suffix in ["", "/index"] {
            for ext in ["js", "mjs", "cjs"] {
                let target = format!("{stem}{suffix}.{ext}");
                let path = base.join(&target);
                if path.is_file() && !generated_output(&path, &project, &mut generated)? {
                    ensure!(found.is_none(), "ambiguous relative module {name}");
                    found = Some((canonical_module(&path)?, target));
                }
            }
        }
    }
    let (source, target) =
        found.with_context(|| format!("{}: unresolved relative module {name}", file.display()))?;
    pending.insert(source);
    Ok((name != target).then_some(target))
}

pub(super) fn inline_map(code: &str) -> Result<Option<SourceMap>> {
    let Some(data) = code
        .trim_end()
        .lines()
        .next_back()
        .and_then(|line| line.strip_prefix("//# sourceMappingURL=data:application/json;"))
    else {
        return Ok(None);
    };
    let encoded = data
        .split_once("base64,")
        .context("invalid inline source map")?
        .1
        .trim();
    let bytes = base64_simd::STANDARD
        .decode_to_vec(encoded)
        .map_err(|_| anyhow!("invalid base64 source map"))?;
    Ok(Some(SourceMap::from_json_string(std::str::from_utf8(
        &bytes,
    )?)?))
}

fn relocate_inline_map(code: &str, location: &SourceMapLocation<'_>) -> Result<String> {
    let Some(mut map) = inline_map(code)? else {
        return Ok(code.to_owned());
    };
    map.set_sources(location.sources(&map)?);
    let end = code
        .rfind("//# sourceMappingURL=")
        .context("missing inline map trailer")?;
    let mut output = code[..end].to_owned();
    output.push_str("//# sourceMappingURL=");
    output.push_str(&map.to_data_url());
    output.push('\n');
    Ok(output)
}

fn compose(
    js: &Path,
    code: &str,
    outer: String,
    location: Option<&SourceMapLocation<'_>>,
    include_sources: bool,
    rewrite: Option<SourceMap>,
) -> Result<String> {
    compose_with_ranges(None, js, code, outer, location, include_sources, rewrite)
}

fn compose_with_ranges(
    declaration: Option<&str>,
    js: &Path,
    code: &str,
    outer: String,
    location: Option<&SourceMapLocation<'_>>,
    include_sources: bool,
    rewrite: Option<SourceMap>,
) -> Result<String> {
    let _maps = tangi_core::timings::MAPS.start();
    let Some(mut inner) = inline_map(code)? else {
        if let Some(location) = location {
            if let Some(mut rewrite) = rewrite {
                rewrite.set_sources([location.source_name(location.module, None)?]);
                return compose_maps(js, &rewrite, &outer, true, include_sources);
            }
            let mut map = SourceMap::from_json_string(&outer)?;
            map.set_sources([location.source_name(location.module, None)?]);
            return deployment_map(map, include_sources);
        }
        return Ok(outer);
    };
    if let Some(location) = location {
        inner.set_sources(location.sources(&inner)?);
    }
    let ranges = declaration
        .zip(inner.get_source_content(0))
        .map(|(output, source)| DeclarationRanges {
            output: output.lines().collect(),
            source: source.lines().collect(),
        });
    compose_mapped(js, &inner, &outer, false, include_sources, ranges)
}

// Keep a per-source freshness check for editor navigation without publishing source text.
fn deployment_map(mut map: SourceMap, include_sources: bool) -> Result<String> {
    if include_sources {
        return Ok(map.to_json_string());
    }
    let fingerprints = map
        .get_source_contents()
        .map(|content| {
            content.map(|text| {
                format!(
                    "{:016x}",
                    tangi_core::build::ModuleInterface::fingerprint(text.as_bytes())
                )
            })
        })
        .collect::<Vec<_>>();
    map.set_source_contents(Vec::new());
    let mut json = map.to_json_string();
    ensure!(json.pop() == Some('}'), "invalid source map object");
    json.push_str(r#","x_tangi_fingerprints":"#);
    json.push_str(&serde_json::to_string(&fingerprints)?);
    json.push('}');
    Ok(json)
}

struct DeclarationRanges<'a> {
    output: Vec<&'a str>,
    source: Vec<&'a str>,
}

impl<'a> DeclarationRanges<'a> {
    fn suffix(line: &'a str, col: u32) -> Option<&'a str> {
        if line.is_ascii() {
            return line.get(col as usize..);
        }
        let mut units = 0;
        for (byte, ch) in line.char_indices() {
            if units == col {
                return Some(&line[byte..]);
            }
            units += ch.len_utf16() as u32;
        }
        None
    }

    fn identifier(&self, row: u32, col: u32, line: u32, column: u32) -> Option<(u32, u32, u32)> {
        let output = Self::suffix(self.output.get(row as usize)?, col)?;
        let end = output
            .find(|c: char| !c.is_alphanumeric() && c != '_' && c != '$')
            .unwrap_or(output.len());
        let name = output.get(..end).filter(|s| !s.is_empty())?;
        let source = Self::suffix(self.source.get(line as usize)?, column)?;
        let matches = |s: &str| {
            s.strip_prefix(name)
                .is_some_and(|tail| !tail.starts_with(|c: char| c.is_alphanumeric() || c == '_'))
        };
        let width = name.encode_utf16().count() as u32;
        if matches(source) {
            return Some((line, column, width));
        }
        // Generated members have no identifier of their own. Their owner
        // (e.g. the struct carrying derive(Patch)) is the definition site.
        if source.starts_with("#[") && output[end..].starts_with(':') {
            for (index, text) in self.source.iter().enumerate().skip(line as usize) {
                let text = text.trim_start();
                if text.starts_with("#[") || text.is_empty() {
                    continue;
                }
                let rest = text
                    .strip_prefix("export ")
                    .unwrap_or(text)
                    .strip_prefix("struct ")?;
                let owner = rest
                    .split(|c: char| !c.is_alphanumeric() && c != '_')
                    .next()?;
                return Some((
                    index as u32,
                    (self.source[index].len() - rest.len()) as u32,
                    owner.encode_utf16().count() as u32,
                ));
            }
        }
        if source.starts_with("impl ") {
            let needle = format!("fn {name}(");
            for (index, text) in self.source.iter().enumerate().skip(line as usize) {
                if let Some(prefix) = text.split_once(&needle).map(|pair| pair.0) {
                    return Some((
                        index as u32,
                        prefix.encode_utf16().count() as u32 + 3,
                        width,
                    ));
                }
                if text.trim() == "}" {
                    break;
                }
            }
        }
        None
    }
}

fn compose_maps(
    js: &Path,
    inner: &SourceMap,
    outer: &str,
    interpolate: bool,
    include_sources: bool,
) -> Result<String> {
    compose_mapped(js, inner, outer, interpolate, include_sources, None)
}

fn compose_mapped(
    js: &Path,
    inner: &SourceMap,
    outer: &str,
    interpolate: bool,
    include_sources: bool,
    ranges: Option<DeclarationRanges<'_>>,
) -> Result<String> {
    let outer = SourceMap::from_json_string(outer)?;
    let table = inner.generate_lookup_table();
    let mut map = SourceMapBuilder::default();
    map.set_file(
        js.file_name()
            .and_then(|n| n.to_str())
            .context("invalid JS filename")?,
    );
    let mut end = None;
    let mut namespace = None;
    let mut previous_row = None;
    for token in outer.get_tokens() {
        let position = (token.get_dst_line(), token.get_dst_col());
        if let Some(ranges) = &ranges
            && previous_row != Some(position.0)
        {
            previous_row = Some(position.0);
            let line = ranges
                .output
                .get(position.0 as usize)
                .copied()
                .unwrap_or_default();
            if !line.starts_with(char::is_whitespace) {
                namespace = None;
            }
            // TSRS may omit a namespace member's own segment when the
            // generated helper shares its origin with the previous helper.
            if let Some((source_row, source_col, width)) = namespace
                && let Some(binding) = line
                    .trim_start()
                    .strip_prefix("var ")
                    .or_else(|| line.trim_start().strip_prefix("type "))
                && let Some((symbol, _)) = binding.split_once([':', ' ', '<'])
            {
                let start = (line.len() - binding.len()) as u32;
                let finish = start + symbol.encode_utf16().count() as u32;
                if finish < position.1 {
                    map.add_token(position.0, start, source_row, source_col, Some(0), None);
                    map.add_token(
                        position.0,
                        finish,
                        source_row,
                        source_col + width,
                        Some(0),
                        None,
                    );
                }
            }
        }
        if let Some((at, line, column, source)) = end.take()
            && at == position
        {
            map.add_token(position.0, position.1, line, column, source, None);
            continue;
        }
        if let Some(origin) = inner.lookup_token(&table, token.get_src_line(), token.get_src_col())
        {
            let name = origin
                .get_name_id()
                .and_then(|id| inner.get_name(id))
                .or_else(|| token.get_name_id().and_then(|id| outer.get_name(id)))
                .map(|name| map.add_name(name));
            if let Some(ranges) = &ranges
                && origin.get_source_id() == Some(0)
                && let Some((line, column, width)) = ranges.identifier(
                    position.0,
                    position.1,
                    origin.get_src_line(),
                    origin.get_src_col(),
                )
            {
                map.add_token(
                    position.0,
                    position.1,
                    line,
                    column,
                    origin.get_source_id(),
                    name,
                );
                let output =
                    DeclarationRanges::suffix(ranges.output[position.0 as usize], position.1)
                        .expect("mapped identifier");
                if ranges.output[position.0 as usize]
                    .strip_suffix(output)
                    .is_some_and(|prefix| prefix.ends_with("namespace "))
                {
                    namespace = Some((line, column, width));
                }
                let length = output
                    .chars()
                    .take_while(|c| c.is_alphanumeric() || matches!(c, '_' | '$'))
                    .map(char::len_utf16)
                    .sum::<usize>() as u32;
                end = Some((
                    (position.0, position.1 + length),
                    line,
                    column + width,
                    origin.get_source_id(),
                ));
                continue;
            }
            map.add_token(
                token.get_dst_line(),
                token.get_dst_col(),
                origin.get_src_line(),
                origin.get_src_col()
                    + if interpolate {
                        token.get_src_col() - origin.get_dst_col()
                    } else {
                        0
                    },
                origin.get_source_id(),
                name,
            );
        }
    }
    let mut output = map.into_sourcemap();
    output.set_sources(inner.get_sources());
    output.set_source_contents(
        inner
            .get_source_contents()
            .map(|content| content.map(AsRef::as_ref))
            .collect(),
    );
    deployment_map(output, include_sources)
}

#[cfg(test)]
mod commonjs_dependency_tests {
    use super::*;

    #[test]
    fn copied_maps_respect_opt_in_and_only_strip_directives() {
        let source = "const text = '//# sourceMappingURL=data:keep';\n/*# sourceMappingURL=data:private */\n//@ sourceMappingURL=DATA:secret\n";
        for path in [Path::new("loader.cjs"), Path::new("loader.d.cts")] {
            assert_eq!(copy_module(path, source, true).unwrap(), source);
            let public = copy_module(path, source, false).unwrap();
            assert!(public.contains("data:keep"));
            assert!(!public.contains("private") && !public.contains("secret"));
        }
    }

    #[test]
    fn ordinary_and_canonical_absolute_loader_paths_resolve_identically() {
        let directory = tempfile::tempdir().unwrap();
        let ordinary = directory.path().join("loader.cjs");
        std::fs::write(&ordinary, "exports.value = 42;").unwrap();
        let canonical = ordinary.canonicalize().unwrap();
        assert_eq!(canonical_module(&ordinary).unwrap(), canonical);
        assert_eq!(canonical_module(&canonical).unwrap(), canonical);
    }

    #[test]
    fn only_caught_missing_requires_are_optional() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("index.cjs");
        for code in [
            "require('./missing.cjs');",
            "try { require('./missing.cjs'); } finally {}",
            "try {} catch { require('./missing.cjs'); }",
        ] {
            assert!(commonjs_dependencies(&file, code, &mut BTreeSet::new(), false, None).is_err());
        }
        let code = "try { require('./missing.cjs'); } catch {}";
        let mut targets = BTreeSet::new();
        commonjs_dependencies(&file, code, &mut targets, false, None).unwrap();
        assert!(targets.is_empty());
        commonjs_dependencies(&file, code, &mut targets, true, None).unwrap();
        assert!(targets.contains(&directory.path().join("./missing.cjs")));
    }

    #[test]
    fn reservation_keeps_non_javascript_extensions_out_of_js_collisions() {
        let mut outputs = BTreeSet::new();
        for path in [
            "index.cts",
            "index.mts",
            "index.mjs",
            "index.ts",
            "index.cjs",
            "index.d.cts",
        ] {
            reserve_output(&mut outputs, Path::new(path)).unwrap();
        }
        assert!(reserve_output(&mut outputs, Path::new("index.tg")).is_err());
        assert_eq!(
            outputs,
            BTreeSet::from([
                PathBuf::from("index.js"),
                PathBuf::from("index.cjs"),
                PathBuf::from("index.d.cts"),
            ])
        );
    }
}

#[cfg(test)]
mod selection_tests {
    use super::*;
    #[test]
    fn shared_deployment_requests_preserve_edges_and_directory_boundaries() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let sibling = root.join("nested");
        std::fs::create_dir(&sibling).unwrap();
        for directory in [&root, &sibling] {
            std::fs::write(directory.join("shared.tg"), "export const value = 1").unwrap();
        }
        let mut requests = DeploymentRequests::default();
        for (file, target) in [
            (root.join("first.tg"), root.join("shared.tg")),
            (root.join("second.tg"), root.join("shared.tg")),
            (sibling.join("third.tg"), sibling.join("shared.tg")),
        ] {
            let mut pending = BTreeSet::new();
            assert_eq!(
                requests.resolve(&file, "./shared", &mut pending).unwrap(),
                Some("./shared.js".to_owned())
            );
            assert_eq!(pending, BTreeSet::from([target]));
        }
        // A new build must recheck all candidates, not reuse an old success.
        std::fs::write(root.join("shared.ts"), "export const value = 2").unwrap();
        let error = DeploymentRequests::default()
            .resolve(&root.join("first.tg"), "./shared", &mut BTreeSet::new())
            .unwrap_err();
        assert!(error.to_string().contains("ambiguous relative module"));
    }

    #[test]
    fn declaration_companions_do_not_reuse_runtime_resolution() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::write(root.join("shared.cjs"), "exports.value = 1").unwrap();
        std::fs::write(
            root.join("shared.d.cts"),
            "export declare const value: number",
        )
        .unwrap();
        let mut requests = DeploymentRequests::default();
        for (file, target) in [("first.ts", "shared.cjs"), ("second.d.cts", "shared.d.cts")] {
            let mut pending = BTreeSet::new();
            assert_eq!(
                requests
                    .resolve(&root.join(file), "./shared.cjs", &mut pending)
                    .unwrap(),
                None
            );
            assert_eq!(pending, BTreeSet::from([root.join(target)]));
        }
    }

    #[test]
    #[ignore = "small shared-import profiling; run explicitly with --nocapture"]
    fn profile_shared_deployment_requests() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(
            root.join("file-0.tg"),
            "export fn step(x: number): number { x }",
        )
        .unwrap();
        // Same directory and shared-import shape as performance-scale.ts, but
        // bounded to 64 consumers for a focused resolver measurement.
        let files: Vec<_> = (1..=64)
            .map(|n| root.join(format!("file-{n}.tg")))
            .collect();
        let expected = BTreeSet::from([root.join("file-0.tg").canonicalize().unwrap()]);
        let baseline = std::time::Instant::now();
        for _ in 0..20 {
            for file in &files {
                let mut actual = BTreeSet::new();
                let result = deployment_target(file, "./file-0", &mut actual).unwrap();
                assert_eq!(actual, expected);
                assert_eq!(result.as_deref(), Some("./file-0.js"));
            }
        }
        let baseline = baseline.elapsed();
        let optimized = std::time::Instant::now();
        for _ in 0..20 {
            let mut requests = DeploymentRequests::default();
            for file in &files {
                let mut actual = BTreeSet::new();
                let result = requests.resolve(file, "./file-0", &mut actual).unwrap();
                assert_eq!(actual, expected);
                assert_eq!(result.as_deref(), Some("./file-0.js"));
            }
        }
        eprintln!(
            "64 shared imports x20: uncached {baseline:?}; graph-local {:?}",
            optimized.elapsed()
        );
    }

    #[test]
    fn borrowed_emission_matches_owned_and_retains_unchanged_sources() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let file = root.join("value.tg");
        let source = "export fn value(): number { 1 }\n";
        std::fs::write(&file, source).unwrap();
        let compiler = PackageCompiler::new(root.to_owned());
        let mut input = compiler.compile_file(&file, source.to_owned());
        assert!(!input.has_errors());
        let mut cache = Cache::default();
        for mode in [Emit::Ts, Emit::Js] {
            cache.select_layout(&OutputLayout {
                prefix: Path::new(""),
                directory: Path::new("reset"),
                dependencies: Dependencies::Emit,
            });
            let layout = OutputLayout {
                prefix: Path::new(""),
                directory: Path::new("out"),
                dependencies: Dependencies::Emit,
            };
            let first = artifacts_borrowed(
                root,
                vec![&input],
                mode,
                layout,
                &mut cache,
                &BTreeSet::new(),
            )
            .unwrap()
            .into_owned();
            let body = cache.sources[Path::new("value.ts")].as_ptr();
            let second = artifacts_borrowed(
                root,
                vec![&input],
                mode,
                layout,
                &mut cache,
                &BTreeSet::new(),
            )
            .unwrap();
            assert!(matches!(second, Cow::Borrowed(_)));
            assert_eq!(*second, first);
            assert_eq!(
                *second,
                artifacts(
                    root,
                    vec![compiler.compile_file(&file, source.to_owned())],
                    mode,
                    layout
                )
                .unwrap()
            );
            assert!(cache.selected.is_empty());
            assert_eq!(cache.sources[Path::new("value.ts")].as_ptr(), body);
        }
        let changed = "export fn value(): number { 200 }\n";
        std::fs::write(&file, changed).unwrap();
        input = compiler.compile_file(&file, changed.to_owned());
        let layout = OutputLayout {
            prefix: Path::new(""),
            directory: Path::new("out"),
            dependencies: Dependencies::Emit,
        };
        let changed_outputs = artifacts_borrowed(
            root,
            vec![&input],
            Emit::Js,
            layout,
            &mut cache,
            &BTreeSet::from([file.clone()]),
        )
        .unwrap();
        assert_eq!(
            *changed_outputs,
            artifacts(
                root,
                vec![compiler.compile_file(&file, changed.to_owned())],
                Emit::Js,
                layout
            )
            .unwrap()
        );
        assert!(changed_outputs[Path::new("value.js")].contains("200"));
    }

    #[test]
    fn measure_borrowed_generated_bodies() {
        let dir = tempfile::tempdir().unwrap();
        let inputs: Vec<_> = (0..32)
            .map(|index| {
                let file = dir.path().join(format!("module-{index}.tg"));
                std::fs::write(&file, "").unwrap();
                CompiledFile {
                    source_path: file,
                    code: format!("// {}\nexport const value = {index};\n", "x".repeat(8192)),
                    declaration_code: None,
                    dependencies: Default::default(),
                    diagnostics: Vec::new(),
                    source: String::new(),
                    has_jsx: false,
                }
            })
            .collect();
        let start = std::time::Instant::now();
        for _ in 0..100 {
            let graph = source_graph(
                dir.path(),
                inputs.iter().map(SourceInput::from),
                None,
                Path::new(""),
                None,
            )
            .unwrap();
            assert_eq!(
                graph
                    .sources
                    .values()
                    .filter(|body| matches!(body, Cow::Owned(_)))
                    .count(),
                0
            );
            std::hint::black_box(graph);
        }
        let borrowed = start.elapsed();
        let start = std::time::Instant::now();
        for _ in 0..100 {
            let graph = source_graph(
                dir.path(),
                inputs
                    .iter()
                    .map(|input| SourceInput::from(crate::watch::emission_input(input))),
                None,
                Path::new(""),
                None,
            )
            .unwrap();
            std::hint::black_box(graph);
        }
        eprintln!(
            "32 x 8 KiB generated bodies, 100 graphs: borrowed {borrowed:?}, clone preparation {:?}; avoided {} body bytes per revision",
            start.elapsed(),
            inputs.iter().map(|input| input.code.len()).sum::<usize>()
        );
    }

    fn chain(count: usize) -> SourceGraph<'static> {
        let sources = (0..count)
            .map(|i| (PathBuf::from(format!("{i:04}.ts")), Cow::Borrowed("")))
            .collect();
        let edges = (0..count - 1)
            .map(|i| {
                (
                    PathBuf::from(format!("{i:04}.ts")),
                    BTreeSet::from([PathBuf::from(format!("/project/{:04}.tg", i + 1))]),
                )
            })
            .collect();
        let originals = (0..count)
            .map(|i| {
                (
                    PathBuf::from(format!("{i:04}.ts")),
                    PathBuf::from(format!("/project/{i:04}.tg")),
                )
            })
            .collect();
        SourceGraph {
            sources,
            declarations: Sources::new(),
            originals,
            edges,
            rewrite_maps: BTreeMap::new(),
            has_external_requests: false,
        }
    }

    #[test]
    fn leaf_change_selects_transitive_importers_not_unrelated_modules() {
        let mut graph = chain(8);
        graph
            .sources
            .insert("unrelated.ts".into(), Cow::Borrowed(""));
        // Include a cycle: traversal must terminate without losing its importers.
        graph.edges.insert(
            "0007.ts".into(),
            BTreeSet::from([PathBuf::from("/project/0006.tg")]),
        );
        let cache = Cache {
            sources: graph
                .sources
                .iter()
                .map(|(path, code)| (path.clone(), code.to_string()))
                .collect(),
            ..Cache::default()
        };
        let selected = graph.selected(
            Path::new("/project"),
            &cache,
            &BTreeSet::from([PathBuf::from("/project/0007.tg")]),
        );
        assert_eq!(selected, chain(8).sources.into_keys().collect());
        graph.sources.insert("0007.ts".into(), "changed".into());
        assert_eq!(
            graph.selected(Path::new("/project"), &cache, &BTreeSet::new()),
            selected
        );
    }

    #[test]
    #[ignore = "scaled micro-measurement"]
    fn measure_thousand_file_selection() {
        let graph = chain(1000);
        let cache = Cache {
            sources: graph
                .sources
                .iter()
                .map(|(path, code)| (path.clone(), code.to_string()))
                .collect(),
            ..Cache::default()
        };
        let dirty = BTreeSet::from([PathBuf::from("/project/0999.tg")]);
        let start = std::time::Instant::now();
        for _ in 0..3 {
            assert_eq!(
                std::hint::black_box(graph.selected(Path::new("/project"), &cache, &dirty)).len(),
                1000
            );
        }
        let optimized = start.elapsed();
        let start = std::time::Instant::now();
        for _ in 0..3 {
            let mut affected = dirty.clone();
            loop {
                let mut changed = false;
                for (path, dependencies) in &graph.edges {
                    if !dependencies.is_disjoint(&affected) {
                        changed |= affected.insert(graph.originals[path].clone());
                    }
                }
                if !changed {
                    break;
                }
            }
            assert_eq!(std::hint::black_box(affected).len(), 1000);
        }
        eprintln!(
            "1000-file leaf selection, 3 iterations: reverse {optimized:?}, whole-graph scans {:?}",
            start.elapsed()
        );
    }
}

#[cfg(test)]
mod source_map_tests {
    use super::*;

    #[test]
    fn composition_and_relocation_preserve_original_symbol_names() {
        let mut inner = SourceMapBuilder::default();
        let source =
            inner.set_source_and_content("../../src/nested/worker.tg", "fn original() { 1 }");
        let name = inner.add_name("original");
        inner.add_token(0, 0, 0, 3, Some(source), Some(name));
        let mut outer = SourceMapBuilder::default();
        let source = outer.set_source_and_content("worker.ts", "function original() { return 1; }");
        outer.add_token(0, 0, 0, 0, Some(source), None);
        let composed = compose_maps(
            Path::new("worker.js"),
            &inner.into_sourcemap(),
            &outer.into_sourcemap().to_json_string(),
            false,
            true,
        )
        .unwrap();
        let composed = SourceMap::from_json_string(&composed).unwrap();
        let token = composed
            .lookup_token(&composed.generate_lookup_table(), 0, 0)
            .unwrap();
        assert_eq!(
            composed
                .get_name(token.get_name_id().unwrap())
                .unwrap()
                .as_ref(),
            "original"
        );
        assert_eq!(
            composed.get_source(0).unwrap().as_ref(),
            "../../src/nested/worker.tg"
        );
        let mut rewrite = SourceMapBuilder::default();
        rewrite.add_token(0, 10, 0, 0, None, None);
        let relocated = relocate_map(&composed, &rewrite.into_sourcemap(), false).unwrap();
        let token = relocated
            .lookup_token(&relocated.generate_lookup_table(), 0, 10)
            .unwrap();
        assert_eq!(
            relocated
                .get_name(token.get_name_id().unwrap())
                .unwrap()
                .as_ref(),
            "original"
        );
        assert_eq!((token.get_src_line(), token.get_src_col()), (0, 3));
    }

    #[test]
    fn virtual_source_identities_are_private_and_distinguish_upstream_roots() {
        let package = tangi_core::environment::absolute(Path::new("source-map-test-package"));
        let module = package.join("generated/peer.ts");
        let parent = package.join("dist");
        let location = SourceMapLocation {
            parent: &parent,
            module: &module,
            package: &package,
        };
        let first = location
            .virtual_name(Path::new("/private/one/original.tg"), Some(0))
            .unwrap();
        let second = location
            .virtual_name(Path::new("/private/two/original.tg"), Some(1))
            .unwrap();
        assert_eq!(first, "tangi:///generated/peer.ts/sources/0/original.tg");
        assert_eq!(second, "tangi:///generated/peer.ts/sources/1/original.tg");
        let module_identity = location.virtual_name(&module, None).unwrap();
        assert_eq!(module_identity, "tangi:///generated/peer.ts");
    }

    #[cfg(windows)]
    #[test]
    fn windows_map_names_normalize_verbatim_prefixes_and_allow_other_drives() {
        let package = Path::new(r"\\?\C:\package");
        let module = Path::new(r"\\?\C:\package\src\worker.tg");
        let location = SourceMapLocation {
            parent: Path::new(r"C:\package\dist"),
            module,
            package,
        };
        assert_eq!(
            location.source_name(module, None).unwrap(),
            "../src/worker.tg"
        );
        let remote_output = SourceMapLocation {
            parent: Path::new(r"D:\dist"),
            module,
            package,
        };
        assert_eq!(
            remote_output.source_name(module, None).unwrap(),
            "tangi:///src/worker.tg"
        );
        let unc = SourceMapLocation {
            parent: Path::new(r"\\server\share\package\dist"),
            module: Path::new(r"\\?\UNC\server\share\package\src\worker.tg"),
            package: Path::new(r"\\?\UNC\server\share\package"),
        };
        assert_eq!(
            unc.source_name(unc.module, None).unwrap(),
            "../src/worker.tg"
        );
        for (root, path) in [
            (&location, r"\\?\C:\package\src\Component.vue?type=script"),
            (
                &unc,
                r"\\?\UNC\server\share\package\src\Component.vue?type=script",
            ),
        ] {
            let json = serde_json::json!({
                "version": 3, "sources": [path], "names": [], "mappings": "AAAA"
            });
            let map = SourceMap::from_json_string(&json.to_string()).unwrap();
            let peer = SourceMapLocation {
                parent: root.parent,
                module: &root.module.with_extension("ts"),
                package: root.package,
            };
            assert_eq!(
                peer.sources(&map).unwrap(),
                ["../src/Component.vue?type=script"]
            );
        }
    }

    #[test]
    fn upstream_component_sections_keep_distinct_source_identities() {
        let package = tangi_core::environment::absolute(Path::new("component-project"));
        let module = package.join("src/peer.ts");
        let parent = package.join("dist");
        let location = SourceMapLocation {
            parent: &parent,
            module: &module,
            package: &package,
        };
        let map = SourceMap::from_json_string(
            r#"{
                "version":3,
                "sources":["./Component.vue?type=script#setup","./Component.vue?type=template","./Component.vue#style"],
                "sourcesContent":["script","template","style"],
                "names":[],"mappings":"AAAA;ACAA;ACAA"
            }"#,
        )
        .unwrap();
        assert_eq!(
            location.sources(&map).unwrap(),
            [
                "../src/Component.vue?type=script#setup",
                "../src/Component.vue?type=template",
                "../src/Component.vue#style",
            ]
        );
    }

    #[test]
    fn upstream_urls_preserve_identity_without_requiring_embedded_content() {
        let package = tangi_core::environment::absolute(Path::new("source-map-url-package"));
        let module = package.join("generated/peer.ts");
        let parent = package.join("dist");
        let location = SourceMapLocation {
            parent: &parent,
            module: &module,
            package: &package,
        };
        let map = SourceMap::from_json_string(
            r#"{
            "version":3,
            "sourceRoot":"https://example.test/sources/",
            "sources":["../original.tg"],
            "names":[],
            "mappings":"AAAA"
        }"#,
        )
        .unwrap();
        let names = location.sources(&map).unwrap();
        assert_eq!(names, ["https://example.test/original.tg"]);
        let mut inner = map;
        inner.set_sources(names);
        let mut outer = SourceMapBuilder::default();
        let source = outer.set_source_and_content("peer.ts", "export const value = 1;");
        outer.add_token(0, 0, 0, 0, Some(source), None);
        let composed = compose_maps(
            Path::new("peer.js"),
            &inner,
            &outer.into_sourcemap().to_json_string(),
            false,
            true,
        )
        .unwrap();
        let composed = SourceMap::from_json_string(&composed).unwrap();
        assert_eq!(
            composed.get_source(0).unwrap().as_ref(),
            "https://example.test/original.tg"
        );
        assert!(composed.get_source_content(0).is_none());
    }
}

#[cfg(test)]
mod project_reuse_measurement {
    use super::*;
    use std::time::Instant;

    #[test]
    #[ignore = "manual small-input measurement; no timing thresholds"]
    fn profile_native_emit_project_reuse() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let iterations = 6;
        let measure = |reuse: bool| {
            let started = Instant::now();
            let shared = reuse.then(|| Project::open(root).unwrap());
            for value in 0..iterations {
                let fresh;
                let project = match &shared {
                    Some(project) => project,
                    None => {
                        fresh = Project::open(root).unwrap();
                        &fresh
                    }
                };
                let sources = BTreeMap::from([(
                    PathBuf::from("value.ts"),
                    format!("export const value: number = {value};\n"),
                )]);
                let outputs = project.emit_batch(&sources, true, None).unwrap();
                assert!(outputs[Path::new("value.js")].contains(&format!("= {value};")));
                assert!(outputs[Path::new("value.d.ts")].contains("value: number"));
            }
            started.elapsed()
        };
        let fresh = measure(false);
        let reused = measure(true);
        eprintln!(
            "{iterations} changed one-module JS/declaration emits: fresh Project {fresh:?}; shared Project/session {reused:?}; both create a fresh TS snapshot per emit"
        );
    }
}
