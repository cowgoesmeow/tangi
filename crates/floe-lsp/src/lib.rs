mod code_actions;
mod completion;
mod completions;
mod goto_def;
mod handlers;
mod hover;
mod index;
mod rename;
mod resolution;
mod stdlib_hover;

#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use tokio::sync::{Mutex, RwLock};
use tower_lsp::lsp_types::{
    CompletionItem, CompletionItemKind, Diagnostic, DiagnosticSeverity, InsertTextFormat, Location,
    MessageType, NumberOrString, Position, Range, SymbolKind, TextEdit, Url,
};
use tower_lsp::{Client, LspService, Server};

use floe_core::analyse::{self, ModuleInputs};
use floe_core::build::PackageCompiler;
use floe_core::checker::Type;
use floe_core::diagnostic::{self as floe_diag, Severity};
use floe_core::parser::Parser;
use floe_core::parser::ast::TypedProgram;
use floe_core::reference::ReferenceTracker;

use completion::is_pipe_compatible_typed;
use index::SymbolIndex;
use resolution::enrich_from_imports;

/// Find the resolved type and span width of the innermost expression at a byte offset.
/// Returns (span_width, type) of the tightest non-Unknown expression containing the offset.
fn find_expr_type_at_offset(program: &TypedProgram, offset: usize) -> Option<(usize, Type)> {
    use floe_core::parser::ast::TypedExpr;

    let mut best: Option<(usize, Type)> = None;

    let mut check = |expr: &TypedExpr| {
        if offset >= expr.span.start
            && offset <= expr.span.end
            && !matches!(&*expr.ty, Type::Unknown)
        {
            let width = expr.span.end - expr.span.start;
            if best.as_ref().is_none_or(|(w, _)| width < *w) {
                best = Some((width, (*expr.ty).clone()));
            }
        }
    };

    floe_core::walk::walk_program(program, &mut check);
    best
}

/// If the cursor is on the `field` of a Call's Member callee, return the
/// call's argument types and resolved return type. Used by hover to
/// synthesize a method signature when the Member's own stored type is
/// an internal chain-probe marker (like `Context.req.param`) rather
/// than a proper function type.
fn find_enclosing_call_method_sig(
    program: &TypedProgram,
    offset: usize,
    field_name: &str,
) -> Option<(Vec<Type>, Type)> {
    use floe_core::parser::ast::{Arg, ExprKind, TypedExpr};

    let mut best: Option<(usize, Vec<Type>, Type)> = None;

    let mut check = |expr: &TypedExpr| {
        let ExprKind::Call { callee, args, .. } = &expr.kind else {
            return;
        };
        let ExprKind::Member { field, .. } = &callee.kind else {
            return;
        };
        if field != field_name {
            return;
        }
        if offset < callee.span.start || offset > callee.span.end {
            return;
        }
        let callee_width = callee.span.end - callee.span.start;
        if best.as_ref().is_none_or(|(w, _, _)| callee_width < *w) {
            let arg_tys: Vec<Type> = args
                .iter()
                .map(|a| match a {
                    Arg::Positional(e) | Arg::Named { value: e, .. } => (*e.ty).clone(),
                })
                .collect();
            best = Some((callee_width, arg_tys, (*expr.ty).clone()));
        }
    };

    floe_core::walk::walk_program(program, &mut check);
    best.map(|(_, args, ret)| (args, ret))
}

/// Find the type of the left-hand side of a pipe expression at the given offset.
/// Used for hover on `|>` to show what value is being piped.
fn find_pipe_input_type_at_offset(program: &TypedProgram, offset: usize) -> Option<Type> {
    use floe_core::parser::ast::{ExprKind, TypedExpr};

    let mut best: Option<(usize, Type)> = None;

    let mut check = |expr: &TypedExpr| {
        if let ExprKind::Pipe { left, .. } = &expr.kind
            && offset >= expr.span.start
            && offset <= expr.span.end
            && !matches!(&*left.ty, Type::Unknown)
        {
            let width = expr.span.end - expr.span.start;
            if best.as_ref().is_none_or(|(w, _)| width < *w) {
                best = Some((width, (*left.ty).clone()));
            }
        }
    };

    floe_core::walk::walk_program(program, &mut check);
    best.map(|(_, ty)| ty)
}

// ── Helpers ─────────────────────────────────────────────────────

fn offset_to_range(source: &str, start: usize, end: usize) -> Range {
    let start_pos = offset_to_position(source, start);
    let end_pos = offset_to_position(source, end);
    Range {
        start: start_pos,
        end: end_pos,
    }
}

fn offset_to_position(source: &str, offset: usize) -> Position {
    let mut line = 0u32;
    let mut col = 0u32;
    for (i, ch) in source.char_indices() {
        if i >= offset {
            break;
        }
        if ch == '\n' {
            line += 1;
            col = 0;
        } else {
            col += ch.len_utf16() as u32;
        }
    }
    Position::new(line, col)
}

fn position_to_offset(source: &str, position: Position) -> usize {
    let mut line = 0u32;
    let mut col = 0u32;
    for (i, ch) in source.char_indices() {
        if line == position.line && col >= position.character {
            return i;
        }
        if ch == '\n' {
            if line == position.line {
                return i;
            }
            line += 1;
            col = 0;
        } else {
            if line == position.line && col + ch.len_utf16() as u32 > position.character {
                return i;
            }
            col += ch.len_utf16() as u32;
        }
    }
    source.len()
}

fn word_at_offset(source: &str, offset: usize) -> &str {
    match word_range_at_offset(source, offset) {
        Some((start, end)) => &source[start..end],
        None => "",
    }
}

fn word_range_at_offset(source: &str, offset: usize) -> Option<(usize, usize)> {
    let bytes = source.as_bytes();
    if offset > bytes.len() {
        return None;
    }
    let mut start = offset;
    while start > 0 && is_word_char(bytes[start - 1]) {
        start -= 1;
    }
    let mut end = offset;
    while end < bytes.len() && is_word_char(bytes[end]) {
        end += 1;
    }
    if start == end {
        None
    } else {
        Some((start, end))
    }
}

/// Get the word prefix before the cursor (for completion filtering).
fn word_prefix_at_offset(source: &str, offset: usize) -> String {
    let bytes = source.as_bytes();
    let mut start = offset;
    while start > 0 && is_word_char(bytes[start - 1]) {
        start -= 1;
    }
    source[start..offset].to_string()
}

fn is_word_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Check if the cursor is on the definition name itself (not in the body).
///
/// The symbol's start..end covers the entire declaration (e.g. the whole
/// function including its body). We only want to skip goto-def when the
/// cursor is literally on the name token at the definition site, not when
/// it's on a usage of that name inside the declaration body.
fn is_cursor_on_def_name(source: &str, cursor_offset: usize, sym: &index::Symbol) -> bool {
    // The name must appear somewhere near the start of the declaration.
    // Search for the first occurrence of the name within the item span.
    let end = sym.end.min(source.len());
    if sym.start >= end {
        return false;
    }
    let span_slice = &source[sym.start..end];
    if let Some(rel_pos) = span_slice.find(&sym.name) {
        let name_start = sym.start + rel_pos;
        let name_end = name_start + sym.name.len();
        cursor_offset >= name_start && cursor_offset < name_end
    } else {
        false
    }
}

use floe_core::find_project_dir;

// ── Document State ──────────────────────────────────────────────

/// State for an open document.
#[derive(Debug, Clone)]
struct Document {
    content: String,
    version: i32,
    dts: HashMap<String, Vec<floe_core::interop::DtsExport>>,
    project: Option<PathBuf>,
    index: SymbolIndex,
    /// Type map from the checker: variable/function name -> inferred type display name.
    /// Used for completions, dot-access, and pipe type resolution.
    type_map: HashMap<String, String>,
    /// Typed AST — every Expr has its resolved `Arc<Type>` in `expr.ty`.
    /// Used as the single source of truth for hover on expressions.
    typed_program: Option<TypedProgram>,
    /// Per-module reference tracker built by `analyse`. Goto-definition
    /// consults it for precise definition spans so intra-module jumps
    /// don't rely on name-based index lookups.
    references: ReferenceTracker,
    /// Canonical paths of every `.fl` file this document transitively
    /// imports. Used to maintain the reverse-dependency index so edits
    /// to an imported file re-check the files that depend on it.
    dep_paths: HashSet<PathBuf>,
}

// ── LSP Protocol Constants ──────────────────────────────────────

/// Floe keywords and builtins for completion.
const KEYWORDS: &[(&str, &str)] = &[
    ("const", "let ${1:name} = ${0:value}"),
    (
        "function",
        "function ${1:name}(${2:params}): ${3:ReturnType} {\n\t$0\n}",
    ),
    ("export", "export "),
    ("import", "import { ${1:name} } from \"${0:module}\""),
    (
        "match",
        "match ${1:expr} {\n\t${2:pattern} -> ${3:body},\n\t_ -> ${0:default},\n}",
    ),
    ("type", "type ${1:Name} = {\n\t${0:field}: ${2:Type},\n}"),
    ("return", "return ${0:expr}"),
    ("opaque", "opaque type ${1:Name} = ${0:BaseType}"),
];

const BUILTINS: &[(&str, &str, &str)] = &[
    ("Ok", "Ok(${0:value})", "Ok(value: T) -> Result<T, E>"),
    ("Err", "Err(${0:error})", "Err(error: E) -> Result<T, E>"),
    ("Some", "Some(${0:value})", "Some(value: T) -> Option<T>"),
    ("None", "None", "None -> Option<T>"),
    (
        "parse",
        "parse<${1:Type}>(${0:value})",
        "parse<T>(value) -> Result<T, Error>",
    ),
    (
        "mock",
        "mock<${0:Type}>",
        "mock<T> -> T (compiler-generated test data)",
    ),
    ("true", "true", "bool literal"),
    ("false", "false", "bool literal"),
];

// ── The Floe Language Server ────────────────────────────────────

#[derive(Default)]
struct Projects {
    can_register: bool,
    watching: bool,
    watch_roots: Vec<Url>,
    roots: HashMap<PathBuf, (AmbientFingerprint, PackageCompiler)>,
}

/// The Floe Language Server.
pub struct FloeLsp {
    client: Client,
    documents: Arc<RwLock<HashMap<Url, Document>>>,
    // Serialize the entire edit + dependent publication, not individual cache accesses.
    projects: Mutex<Projects>,
    /// Project directories we've already logged startup info for
    logged_projects: Arc<RwLock<HashSet<PathBuf>>>,
    /// Reverse-dependency index: canonical file path → open documents
    /// that transitively import it. Edits to a dependency trigger a
    /// re-check of every dependent so diagnostics don't go stale.
    reverse_deps: Arc<RwLock<HashMap<PathBuf, HashSet<Url>>>>,
}

/// Stamp of the path that moves when a project's packages change.
///
/// npm writes `node_modules/.package-lock.json` and pnpm writes
/// `node_modules/.modules.yaml`. Both rewrite that file on an install, an
/// add and a remove. A tree that carries neither, such as one a script
/// assembled by hand, falls back to `node_modules/@types` and then to
/// `node_modules` itself. A directory's modification time moves when an
/// entry in it appears or disappears, and the last fallback is also what
/// reports a whole `node_modules` that somebody deleted.
///
/// The stamp reads metadata and never file bytes. A lockfile of several
/// megabytes then costs one `stat`, and only the package manager writes
/// these paths, so the same-tick rewrite that rules out a modification
/// time for a hand-edited tsconfig cannot happen here.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct InstallStamp {
    /// The path this stamp watches, or `None` when the project has no
    /// `node_modules` at all.
    path: Option<PathBuf>,
    /// Modification time of that path.
    modified: Option<SystemTime>,
    /// Size of that path's directory entry.
    len: u64,
}

impl InstallStamp {
    /// Read the current stamp for `project_dir`.
    fn read(project_dir: &Path) -> Self {
        let node_modules = project_dir.join("node_modules");
        let candidates = [
            node_modules.join(".package-lock.json"),
            node_modules.join(".modules.yaml"),
            node_modules.join("@types"),
            node_modules,
        ];
        for path in candidates {
            let Ok(meta) = std::fs::metadata(&path) else {
                continue;
            };

            return Self {
                path: Some(path),
                modified: meta.modified().ok(),
                len: meta.len(),
            };
        }

        Self::default()
    }
}

/// Identity of the files that an ambient cache entry was built from.
///
/// `load_ambient_types` reads the tsconfig, then the TypeScript lib files
/// that `compilerOptions.lib` names, then the `@types/*` packages. This
/// fingerprint tracks both sources: the tsconfig by content, and the
/// installed packages by their install stamp. Any move retires the entry.
///
/// Two holes stay. A TypeScript upgrade that rewrites the lib files in
/// place moves no path this reads, unless the package manager also
/// rewrites its lockfile, which npm and pnpm both do. And a tsconfig that
/// pulls its `lib` list from an `extends` base does not react to an edit
/// of that base, because the loader itself never reads `extends` (#1467).
#[derive(Clone, Debug, PartialEq, Eq)]
struct AmbientFingerprint {
    /// The tsconfig the project resolves to, or `None` when it has none.
    tsconfig_path: Option<PathBuf>,
    /// Hash of that file's bytes, or `None` when the read failed.
    tsconfig_hash: Option<u64>,
    /// Stamp of the installed packages under `node_modules`.
    install: InstallStamp,
    /// Bun writes its lockfile at the workspace root, outside node_modules.
    bun_lock: Option<u64>,
    package: Option<u64>,
}

impl AmbientFingerprint {
    /// Read the current fingerprint for `project_dir`. The tsconfig is
    /// small, so hashing it costs far less than the ambient load it
    /// guards, and the install stamp adds one `stat` per candidate it
    /// tries. The whole read measures 8.3 microseconds on this repo,
    /// against about 945 ms for the load it guards.
    fn read(project_dir: &Path) -> Self {
        let tsconfig_path = floe_core::resolve::find_tsconfig_from(project_dir);
        let tsconfig_hash = tsconfig_path
            .as_ref()
            .and_then(|p| std::fs::read(p).ok())
            .map(|bytes| floe_core::build::ModuleInterface::fingerprint(&bytes));

        Self {
            tsconfig_path,
            tsconfig_hash,
            install: InstallStamp::read(project_dir),
            bun_lock: project_dir.ancestors().find_map(|dir| {
                std::fs::read(dir.join("bun.lock"))
                    .ok()
                    .map(|bytes| floe_core::build::ModuleInterface::fingerprint(&bytes))
            }),
            package: std::fs::read(project_dir.join("package.json"))
                .ok()
                .map(|bytes| floe_core::build::ModuleInterface::fingerprint(&bytes)),
        }
    }
}

impl FloeLsp {
    fn new(client: Client) -> Self {
        Self {
            client,
            documents: Arc::new(RwLock::new(HashMap::new())),
            projects: Mutex::default(),
            logged_projects: Arc::new(RwLock::new(HashSet::new())),
            reverse_deps: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    /// Log project directory, tsconfig, and path alias info (once per project).
    async fn log_project_info(
        &self,
        project_dir: &Path,
        tsconfig_paths: &floe_core::resolve::TsconfigPaths,
    ) {
        let canonical = project_dir.to_path_buf();
        {
            let logged = self.logged_projects.read().await;
            if logged.contains(&canonical) {
                return;
            }
        }
        self.logged_projects.write().await.insert(canonical);

        self.client
            .log_message(
                MessageType::INFO,
                format!("Project directory: {}", project_dir.display()),
            )
            .await;

        let parsed = floe_core::resolve::ParsedTsconfig::from_project_dir(project_dir);
        match parsed {
            Some(ref ts) => {
                self.client
                    .log_message(
                        MessageType::INFO,
                        format!("tsconfig.json: {}", ts.tsconfig_path.display()),
                    )
                    .await;
            }
            None => {
                self.client
                    .log_message(MessageType::INFO, "tsconfig.json: not found")
                    .await;
            }
        }

        let alias_count = tsconfig_paths.mappings.len();
        self.client
            .log_message(
                MessageType::INFO,
                format!("Path alias mappings: {alias_count}"),
            )
            .await;
    }

    async fn update_document(&self, projects: &mut Projects, uri: Url, source: &str, version: i32) {
        let (program, parse_diags, full_parse_ok) =
            if let Ok(program) = Parser::new(source).parse_program() {
                (program, Vec::new(), true)
            } else {
                // Full parse failed — use lossy parse to get a partial AST so
                // we can still build a symbol index for completions/hover.
                let (program, parse_errors) = Parser::parse_lossy(source);
                let diags = floe_diag::from_parse_errors(&parse_errors);
                (program, diags, false)
            };

        let mut project = None;
        let mut context = None;
        let (analysed, dep_paths) = if let Ok(path) = uri.to_file_path() {
            let dir = path.parent().unwrap_or(Path::new(".")).to_owned();
            let root = find_project_dir(&dir);
            let stamp = AmbientFingerprint::read(&root);
            let entry = projects.roots.entry(root.clone());
            let compiler = match entry {
                std::collections::hash_map::Entry::Occupied(entry) if entry.get().0 == stamp => {
                    &mut entry.into_mut().1
                }
                entry => {
                    let compiler = PackageCompiler::new(root.clone());
                    // Without watcher registration we cannot assume that TS files
                    // stayed put between two editor notifications.
                    let compiler = if projects.watching {
                        compiler.in_revision()
                    } else {
                        compiler
                    };
                    &mut entry.insert_entry((stamp, compiler)).into_mut().1
                }
            };
            self.log_project_info(&root, compiler.paths()).await;
            project = Some(root.clone());
            if full_parse_ok {
                let documents = self.documents.read().await;
                let pass = compiler.analyse_parsed(&path, program, |path| {
                    documents
                        .get(&Url::from_file_path(path).ok()?)
                        .map(|d| d.content.as_str())
                });
                context = Some((root, dir, compiler.paths()));
                (pass.analysed, pass.dep_paths)
            } else {
                (compiler.analyse_partial(program), HashSet::new())
            }
        } else {
            (
                analyse::analyse_parsed(program, ModuleInputs::default()),
                HashSet::new(),
            )
        };

        let mut typed_program = analysed.program;
        floe_core::checker::mark_async_functions(&mut typed_program);

        let mut index = SymbolIndex::build(
            &typed_program,
            &analysed.name_types,
            &analysed.name_type_map,
        );

        let (import_diags, dts) = match context {
            Some((root, dir, paths)) => enrich_from_imports(
                &typed_program,
                &root,
                &dir,
                &mut index,
                paths,
                &analysed.resolved_imports,
            ),
            None => Default::default(),
        };

        // Add imported for-block functions to the symbol index.
        index.add_imported_for_blocks(&analysed.resolved_imports);

        let mut combined = parse_diags;
        combined.extend(analysed.diagnostics);
        combined.extend(import_diags);
        let diagnostics = self.convert_diagnostics(source, &combined);
        let type_map = analysed.name_types;
        let references = analysed.references;
        let typed_program = Some(typed_program);

        self.update_reverse_deps(&uri, &dep_paths).await;

        self.documents.write().await.insert(
            uri.clone(),
            Document {
                content: source.to_string(),
                version,
                dts,
                project,
                index,
                type_map,
                typed_program,
                references,
                dep_paths,
            },
        );

        self.client
            .publish_diagnostics(uri, diagnostics, Some(version))
            .await;
    }

    /// Update the reverse-dependency index so that `uri` is listed as a
    /// dependent for every path in `new_deps`, and removed from paths it
    /// no longer imports.
    async fn update_reverse_deps(&self, uri: &Url, new_deps: &HashSet<PathBuf>) {
        let old_deps = self
            .documents
            .read()
            .await
            .get(uri)
            .map(|d| d.dep_paths.clone())
            .unwrap_or_default();
        // Keystroke edits typically don't change the import set. Skip the
        // write lock when nothing changed so hover/completion handlers
        // don't contend with us on every keypress.
        if old_deps == *new_deps {
            return;
        }
        let mut reverse = self.reverse_deps.write().await;
        for path in old_deps.difference(new_deps) {
            if let Some(set) = reverse.get_mut(path) {
                set.remove(uri);
                if set.is_empty() {
                    reverse.remove(path);
                }
            }
        }
        for path in new_deps.difference(&old_deps) {
            reverse.entry(path.clone()).or_default().insert(uri.clone());
        }
    }

    /// Files whose diagnostics depend on `changed_uri`. Looked up via the
    /// reverse-dependency index so we can re-check them after an edit.
    async fn dependents_of(&self, changed_uri: &Url) -> Vec<Url> {
        let Ok(path) = changed_uri.to_file_path() else {
            return Vec::new();
        };
        let canonical = path.canonicalize().unwrap_or(path);
        self.reverse_deps
            .read()
            .await
            .get(&canonical)
            .map(|set| set.iter().cloned().collect())
            .unwrap_or_default()
    }

    async fn recheck(&self, projects: &mut Projects, urls: impl IntoIterator<Item = Url>) {
        for uri in urls {
            let input = self
                .documents
                .read()
                .await
                .get(&uri)
                .map(|d| (d.content.clone(), d.version));
            if let Some((source, version)) = input {
                self.update_document(projects, uri, &source, version).await;
            }
        }
    }

    async fn edit_document(&self, uri: Url, source: &str, version: i32, opening: bool) {
        let mut projects = self.projects.lock().await;
        if !opening
            && self
                .documents
                .read()
                .await
                .get(&uri)
                .is_none_or(|old| old.version >= version)
        {
            return;
        }
        self.update_document(&mut projects, uri.clone(), source, version)
            .await;
        let dependents = self.dependents_of(&uri).await;
        self.recheck(&mut projects, dependents).await;
    }

    /// Drop the document's state and remove it from the reverse-dependency
    /// index so closed files no longer receive cascade rechecks.
    pub(crate) async fn forget_document(&self, uri: &Url) {
        let mut projects = self.projects.lock().await;
        let removed = self.documents.write().await.remove(uri);
        if let Some(doc) = removed {
            if let Some(root) = doc.project
                && !self
                    .documents
                    .read()
                    .await
                    .values()
                    .any(|d| d.project.as_ref() == Some(&root))
            {
                projects.roots.remove(&root);
            }
            let mut reverse = self.reverse_deps.write().await;
            for path in &doc.dep_paths {
                if let Some(set) = reverse.get_mut(path) {
                    set.remove(uri);
                    if set.is_empty() {
                        reverse.remove(path);
                    }
                }
            }
        }
        self.client
            .publish_diagnostics(uri.clone(), Vec::new(), None)
            .await;
        let dependents = self.dependents_of(uri).await;
        self.recheck(&mut projects, dependents).await;
    }

    /// Convert Floe diagnostics to LSP diagnostics.
    #[allow(clippy::unused_self)]
    fn convert_diagnostics(
        &self,
        source: &str,
        floe_diagnostics: &[floe_diag::Diagnostic],
    ) -> Vec<Diagnostic> {
        floe_diagnostics
            .iter()
            .map(|d| {
                let severity = match d.severity {
                    Severity::Error => DiagnosticSeverity::ERROR,
                    Severity::Warning => DiagnosticSeverity::WARNING,
                    Severity::Help => DiagnosticSeverity::HINT,
                };

                let range = offset_to_range(source, d.span.start, d.span.end);

                Diagnostic {
                    range,
                    severity: Some(severity),
                    code: d.code.as_ref().map(|c| NumberOrString::String(c.clone())),
                    source: Some("floe".to_string()),
                    message: d.message.clone(),
                    related_information: None,
                    tags: None,
                    code_description: None,
                    data: None,
                }
            })
            .collect()
    }

    /// Generate pipe-aware completions.
    /// Only shows functions (not keywords/types/consts), ranked by first-param compatibility.
    #[allow(clippy::unused_self)]
    fn pipe_completions(
        &self,
        docs: &HashMap<Url, Document>,
        current_uri: &Url,
        prefix: &str,
        piped_type: Option<&str>,
    ) -> Vec<CompletionItem> {
        let mut matched: Vec<CompletionItem> = Vec::new();
        let mut unmatched: Vec<CompletionItem> = Vec::new();

        // Collect functions from all open documents
        for (doc_uri, doc) in docs {
            let is_current = doc_uri == current_uri;

            for sym in &doc.index.symbols {
                // Only suggest functions in pipe context
                if sym.kind != SymbolKind::FUNCTION {
                    continue;
                }
                // Must have at least one parameter to be pipe-compatible
                let Some(first_param) = sym.first_param_type.as_deref() else {
                    continue;
                };
                // Filter by prefix
                if !prefix.is_empty() && !sym.name.starts_with(prefix) {
                    continue;
                }
                // Skip re-exports
                if !is_current && sym.import_source.is_some() {
                    continue;
                }

                let compatible =
                    piped_type.is_some_and(|pt| is_pipe_compatible_typed(first_param, pt));

                let sort_prefix = if compatible { "0" } else { "1" };

                let mut item = CompletionItem {
                    label: sym.name.clone(),
                    kind: Some(CompletionItemKind::FUNCTION),
                    detail: Some(sym.detail.clone()),
                    insert_text: Some(sym.name.clone()),
                    insert_text_format: Some(InsertTextFormat::PLAIN_TEXT),
                    sort_text: Some(format!("{sort_prefix}{}", sym.name)),
                    ..Default::default()
                };

                // Add auto-import for cross-file functions
                if !is_current {
                    let relative_path = doc_uri
                        .path_segments()
                        .and_then(|mut s| s.next_back())
                        .unwrap_or("unknown")
                        .trim_end_matches(".fl");

                    item.detail = Some(format!(
                        "{} (auto-import from {})",
                        sym.detail, relative_path
                    ));
                    item.additional_text_edits = Some(vec![TextEdit {
                        range: Range {
                            start: Position::new(0, 0),
                            end: Position::new(0, 0),
                        },
                        new_text: format!(
                            "import {{ {} }} from \"./{}\"\n",
                            sym.name, relative_path
                        ),
                    }]);
                    // Cross-file sorts after same-file
                    item.sort_text = Some(format!("{sort_prefix}1{}", sym.name));
                }

                if compatible {
                    matched.push(item);
                } else {
                    unmatched.push(item);
                }
            }
        }

        // Add stdlib functions to pipe completions using bare names
        // (pipes use type-directed resolution: `|> map(...)` not `|> Array.map(...)`)
        let stdlib = floe_core::stdlib::StdlibRegistry::new();
        for f in stdlib.all_functions() {
            if !prefix.is_empty() && !f.name.starts_with(prefix) {
                continue;
            }
            // Skip if a user-defined function with the same name is already listed
            if matched
                .iter()
                .chain(unmatched.iter())
                .any(|i| i.label == f.name)
            {
                continue;
            }
            let first_param_str = f.params.first().map(stdlib_hover::format_type);
            let compatible = piped_type
                .zip(first_param_str.as_deref())
                .is_some_and(|(pt, fpt)| completion::is_pipe_compatible(fpt, pt));

            let sort_prefix = if compatible { "0" } else { "1" };
            let ret = stdlib_hover::format_type(&f.return_type);
            let detail = format!(
                "(for {}) ({}) -> {}",
                f.module,
                stdlib_hover::format_params(f),
                ret
            );
            let name = f.name.to_string();

            let item = CompletionItem {
                label: name.clone(),
                kind: Some(CompletionItemKind::FUNCTION),
                detail: Some(detail),
                insert_text: Some(name),
                insert_text_format: Some(InsertTextFormat::PLAIN_TEXT),
                sort_text: Some(format!("{sort_prefix}2{}", f.name)),
                ..Default::default()
            };

            if compatible {
                matched.push(item);
            } else {
                unmatched.push(item);
            }
        }

        matched.extend(unmatched);
        matched
    }

    /// Use the same candidate ordering as the analysis graph, including open overlays.
    fn resolve_editor_import(
        documents: &HashMap<Url, Document>,
        source_uri: &Url,
        specifier: &str,
    ) -> Option<PathBuf> {
        let source_path = source_uri.to_file_path().ok()?;
        let source_dir = source_path.parent()?;
        let root = find_project_dir(source_dir);
        let paths = floe_core::resolve::TsconfigPaths::from_project_dir(&root);
        if let floe_core::resolve::ImportSource::Floe(path) =
            floe_core::resolve::classify_import_with(source_dir, specifier, &paths, |candidate| {
                candidate.is_file()
                    || Url::from_file_path(candidate).is_ok_and(|uri| documents.contains_key(&uri))
            })
        {
            return Some(path.canonicalize().unwrap_or(path));
        }
        if specifier.starts_with('.') {
            return resolution::resolve_relative_import(specifier, source_dir);
        }
        paths
            .resolve(specifier)
            .or_else(|| {
                floe_core::resolve::workspace::resolve(source_dir, specifier)
                    .ok()
                    .flatten()
            })
            .or_else(|| resolution::resolve_npm_dts(specifier, &root))
    }

    fn resolve_import_location(
        documents: &HashMap<Url, Document>,
        source_uri: &Url,
        specifier: &str,
        symbol_name: &str,
    ) -> Option<Location> {
        let resolved_path = Self::resolve_editor_import(documents, source_uri, specifier)?;

        let target_uri = Url::from_file_path(&resolved_path).ok()?;
        let disk_content;
        let file_content = if let Some(doc) = documents.get(&target_uri) {
            if let Some(sym) = doc
                .index
                .find_by_name(symbol_name)
                .into_iter()
                .find(|sym| sym.import_source.is_none())
            {
                return Some(Location {
                    uri: target_uri.clone(),
                    range: offset_to_range(&doc.content, sym.start, sym.end),
                });
            }
            &doc.content
        } else {
            disk_content = std::fs::read_to_string(&resolved_path).ok()?;
            &disk_content
        };

        // Search for the export line containing the symbol name
        for (line_num, line) in file_content.lines().enumerate() {
            let trimmed = line.trim();
            // Match patterns like: export function symbolName, export const symbolName,
            // export type symbolName, export interface symbolName, export declare ...
            let is_export_of_symbol = trimmed.contains("export")
                && (trimmed.contains(&format!("function {symbol_name}"))
                    || trimmed.contains(&format!("const {symbol_name}"))
                    || trimmed.contains(&format!("let {symbol_name}"))
                    || trimmed.contains(&format!("type {symbol_name}"))
                    || trimmed.contains(&format!("interface {symbol_name}"))
                    || trimmed.contains(&format!("fn {symbol_name}")));

            if is_export_of_symbol {
                // Find the column where the symbol name starts on this line
                let col = line.find(symbol_name).unwrap_or(0);
                let pos = Position::new(line_num as u32, line[..col].encode_utf16().count() as u32);
                let end_pos = Position::new(
                    line_num as u32,
                    pos.character + symbol_name.encode_utf16().count() as u32,
                );
                return Some(Location {
                    uri: target_uri,
                    range: Range {
                        start: pos,
                        end: end_pos,
                    },
                });
            }
        }

        // Fallback: jump to the top of the resolved file
        Some(Location {
            uri: target_uri,
            range: Range {
                start: Position::new(0, 0),
                end: Position::new(0, 0),
            },
        })
    }

    /// Resolve an import path string to a Location at line 1 of the target file.
    /// Used when the cursor is on the path string itself (e.g., `"../types"`).
    fn resolve_import_path_location(
        documents: &HashMap<Url, Document>,
        source_uri: &Url,
        specifier: &str,
    ) -> Option<Location> {
        let resolved_path = Self::resolve_editor_import(documents, source_uri, specifier)?;

        let target_uri = Url::from_file_path(&resolved_path).ok()?;

        // Jump to the start of the file
        Some(Location {
            uri: target_uri,
            range: Range {
                start: Position::new(0, 0),
                end: Position::new(0, 0),
            },
        })
    }
}

/// Start the LSP server on stdin/stdout.
pub async fn run_lsp() {
    let stdin = tokio::io::stdin();
    let stdout = tokio::io::stdout();

    let (service, socket) = LspService::new(FloeLsp::new);
    Server::new(stdin, stdout, socket).serve(service).await;
}
