mod attributes;
mod build_actions;
mod code_actions;
mod completion;
mod completions;
mod config;
mod contract_navigation;
mod goto_def;
mod handlers;
mod hover;
mod index;
mod inlay;
mod refactor;
mod rename;
mod resolution;
mod stdlib_hover;
mod validation;
mod watch;

#[cfg(test)]
mod tests {
    include!("tests.rs");
    include!("overlay_close_tests.rs");
    include!("pipe_lookup_tests.rs");
    include!("memory_tests.rs");
    include!("churn_memory_tests.rs");
}

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use tokio::sync::{Mutex, RwLock};
use tower::ServiceExt;
use tower_lsp::lsp_types::{
    CompletionItem, CompletionItemKind, Diagnostic, DiagnosticSeverity, InsertTextFormat, Location,
    MessageType, NumberOrString, Position, Range, SymbolKind, Url,
};
use tower_lsp::{Client, LspService, Server};

use tangi_core::analyse::{self, ModuleInputs};
use tangi_core::build::PackageCompiler;
use tangi_core::checker::Type;
use tangi_core::diagnostic::{self as tangi_diag, Severity};
use tangi_core::parser::Parser;
use tangi_core::parser::ast::TypedProgram;
use tangi_core::reference::ReferenceTracker;

use completion::is_pipe_compatible_typed;
use index::SymbolIndex;
use resolution::enrich_from_imports;

/// Find the resolved type and span width of the innermost expression at a byte offset.
/// Returns (span_width, type) of the tightest non-Unknown expression containing the offset.
fn find_expr_type_at_offset(program: &TypedProgram, offset: usize) -> Option<(usize, Type)> {
    use tangi_core::parser::ast::TypedExpr;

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

    tangi_core::walk::walk_program(program, &mut check);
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
    use tangi_core::parser::ast::{Arg, ExprKind, TypedExpr};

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

    tangi_core::walk::walk_program(program, &mut check);
    best.map(|(_, args, ret)| (args, ret))
}

/// Find the type of the left-hand side of a pipe expression at the given offset.
/// Used for hover on `|>` to show what value is being piped.
fn find_pipe_input_type_at_offset(program: &TypedProgram, offset: usize) -> Option<Type> {
    use tangi_core::parser::ast::{ExprKind, TypedExpr};

    let mut best: Option<(usize, Type)> = None;

    let mut check = |expr: &TypedExpr| {
        let input = match &expr.kind {
            ExprKind::Pipe { left, .. } => left,
            ExprKind::Match { subject, arms }
                if subject.span.end <= offset
                    && arms
                        .first()
                        .is_some_and(|arm| offset <= arm.body.span.start) =>
            {
                subject
            }
            _ => return,
        };
        if offset >= expr.span.start && offset <= expr.span.end && !input.ty.is_undetermined() {
            let width = expr.span.end - expr.span.start;
            if best.as_ref().is_none_or(|(w, _)| width < *w) {
                best = Some((width, (*input.ty).clone()));
            }
        }
    };

    tangi_core::walk::walk_program(program, &mut check);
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

/// Get the word prefix before the cursor (impl completion filtering).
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
    attributes::name_range(source, sym.start, sym.end, &sym.name)
        .is_some_and(|(start, end)| start <= cursor_offset && cursor_offset < end)
}

use tangi_core::find_project_dir;

type ImportedFields = HashMap<String, (PathBuf, HashMap<String, tangi_core::lexer::span::Span>)>;

// ── Document State ──────────────────────────────────────────────

/// State for an open document.
struct Document {
    content: Arc<str>,
    version: i32,
    /// Validate client diagnostic context without retaining message strings
    /// or running a second compiler under the documents read lock.
    action_diagnostics: Box<[u64]>,
    value_exports: Vec<String>,
    foreign: HashMap<String, tangi_core::interop::native::EditorSymbol>,
    /// Owns the dependency registrations of this published snapshot, even if
    /// the next edit selects a different project.
    owner: Option<Arc<Project>>,
    pub(crate) environment_globals: Arc<[String]>,
    environment_label: Option<String>,
    index: SymbolIndex,
    /// Type map from the checker: variable/function name -> inferred type display name.
    /// Used for completions, dot-access, and pipe type resolution.
    type_map: HashMap<String, String>,
    /// Typed AST — every Expr has its resolved `Arc<Type>` in `expr.ty`.
    /// Used as the single source of truth for hover on expressions.
    typed_program: Option<TypedProgram>,
    /// Member types remain addressable even when an unfinished field makes
    /// its enclosing expression invalid for code generation.
    members: Arc<[analyse::MemberAccess]>,
    imported_fields: Arc<ImportedFields>,
    /// Imported union/alias syntax needed by match snippets even for unopened modules.
    imported_match_decls: Arc<HashMap<String, tangi_core::parser::ast::TypeDecl>>,
    /// Per-module reference tracker built by `analyse`. Goto-definition
    /// consults it for precise definition spans so intra-module jumps
    /// don't rely on name-based index lookups.
    references: ReferenceTracker,
    /// Canonical paths of every `.tg` file this document transitively
    /// imports. Used to maintain the reverse-dependency index so edits
    /// to an imported file re-check the files that depend on it.
    dep_paths: HashSet<PathBuf>,
    linked_roots: HashSet<PathBuf>,
}

impl Document {
    fn overload_declaration_at(
        &self,
        offset: usize,
    ) -> Option<&tangi_core::parser::ast::FunctionDecl<Arc<Type>>> {
        fn in_items(
            items: &[tangi_core::parser::ast::TypedItem],
            offset: usize,
        ) -> Option<&tangi_core::parser::ast::FunctionDecl<Arc<Type>>> {
            use tangi_core::parser::ast::ItemKind;
            items.iter().find_map(|item| {
                let functions = match &item.kind {
                    ItemKind::Function(function) => std::slice::from_ref(function),
                    ItemKind::ForBlock(block) => block.functions.as_slice(),
                    _ => return None,
                };
                functions
                    .iter()
                    .flat_map(|function| &function.overload_signatures)
                    .find(|signature| {
                        signature.body.span.start <= offset && offset <= signature.body.span.end
                    })
            })
        }
        let program = self.typed_program.as_ref()?;
        let mut declaration = in_items(&program.items, offset);
        tangi_core::walk::walk_program(program, &mut |expr| {
            if declaration.is_none()
                && let tangi_core::parser::ast::ExprKind::Block(items) = &expr.kind
            {
                declaration = in_items(items, offset);
            }
        });
        declaration
    }
    fn overload_at_offset(&self, offset: usize) -> Option<&tangi_core::hir::OverloadCall> {
        self.typed_program
            .as_ref()?
            .resolution
            .overload_calls
            .values()
            .filter(|call| call.callee_span.start <= offset && offset <= call.callee_span.end)
            .min_by_key(|call| call.callee_span.len())
    }
    fn member_at_offset(&self, offset: usize) -> Option<&analyse::MemberAccess> {
        self.members
            .iter()
            .filter(|member| member.receiver_span.end < offset && offset <= member.span.end)
            .min_by_key(|member| member.span.len())
    }

    fn associated_type_at_offset(&self, offset: usize) -> Option<&index::Symbol> {
        let word = word_at_offset(&self.content, offset);
        let owner = completion::identifier_before_dot(&self.content, offset)?;
        self.index.symbols.iter().find(|symbol| {
            symbol.kind == SymbolKind::TYPE_PARAMETER
                && symbol.owner_type.as_deref() == Some(owner)
                && symbol.name == word
        })
    }

    fn method_at_offset(&self, offset: usize) -> Option<&index::Symbol> {
        let word = word_at_offset(&self.content, offset);
        let pipe = completion::is_pipe_context(&self.content, offset);
        let receiver;
        let associated_owner =
            completion::identifier_before_dot(&self.content, offset).filter(|name| {
                self.index
                    .symbols
                    .iter()
                    .any(|symbol| symbol.owner_type.as_deref() == Some(*name))
            });
        let owner = if let Some(owner) = associated_owner {
            owner
        } else if let Some(member) = self.member_at_offset(offset) {
            completion::type_base_name(&member.receiver_type)
        } else if pipe {
            receiver = completion::pipe_receiver_type(self, offset)?;
            completion::base_type_name(&receiver)
        } else {
            let name = completion::identifier_before_dot(&self.content, offset)?;
            receiver = self
                .type_map
                .get(name)
                .cloned()
                .unwrap_or_else(|| name.to_owned());
            completion::base_type_name(&receiver)
        };
        if pipe
            && self
                .index
                .completions_at(offset)
                .iter()
                .any(|symbol| symbol.name == word)
        {
            return None;
        }
        let qualified =
            !pipe && completion::identifier_before_dot(&self.content, offset) == Some(owner);
        if !pipe
            && !qualified
            && self.index.symbols.iter().any(|symbol| {
                symbol.kind == SymbolKind::PROPERTY
                    && symbol.name == word
                    && symbol.owner_type.as_deref() == Some(owner)
            })
        {
            return None;
        }
        self.index.symbols.iter().find(|symbol| {
            symbol.kind == SymbolKind::FUNCTION
                && symbol.name == word
                && symbol.owner_type.as_deref() == Some(owner)
                && (qualified || symbol.has_receiver)
        })
    }
}

/// Primitive expression types carry no module identity or inference state.
/// Share their allocations across snapshots; never intern compound types or
/// type variables, whose identity and lifetime belong to their analysis.
fn share_primitive_expression_types(program: &mut TypedProgram) {
    static TYPES: std::sync::LazyLock<[Arc<Type>; 9]> = std::sync::LazyLock::new(|| {
        [
            Type::Number,
            Type::String,
            Type::Bool,
            Type::Undefined,
            Type::Unknown,
            Type::Error,
            Type::Unit,
            Type::Never,
            Type::Null,
        ]
        .map(Arc::new)
    });
    tangi_core::walk::walk_program_mut(program, &mut |expr| {
        let index = match &*expr.ty {
            Type::Number => 0,
            Type::String => 1,
            Type::Bool => 2,
            Type::Undefined => 3,
            Type::Unknown => 4,
            Type::Error => 5,
            Type::Unit => 6,
            Type::Never => 7,
            Type::Null => 8,
            _ => return,
        };
        if !Arc::ptr_eq(&expr.ty, &TYPES[index]) {
            expr.ty = TYPES[index].clone();
        }
    });
}

// ── LSP Protocol Constants ──────────────────────────────────────

/// Tangi keywords and builtins for completion.
const KEYWORDS: &[(&str, &str)] = &[
    ("fn", "fn ${1:name}(${2:params}) {\n\t$0\n}"),
    ("const", "const ${1:name} = ${0:value}"),
    ("let", "let ${1:name} = ${0:value}"),
    ("for", "for "),
    ("while", "while ${1:condition} {\n\t$0\n}"),
    ("loop", "loop {\n\t$0\n}"),
    ("break", "break"),
    ("continue", "continue"),
    ("async", "async "),
    ("from", "from "),
    ("type", "type ${1:Name} = ${0:Type}"),
    ("trait", "trait ${1:Name} {\n\t$0\n}"),
    ("impl", "impl ${1:Type} {\n\t$0\n}"),
    ("assert", "assert ${0:condition}"),
    ("requires", "requires ${0:condition}"),
    ("ensures", "ensures ${0:result == value}"),
    ("invariant", "invariant ${0:condition}"),
    ("implies", "implies ${0:condition}"),
    (
        "property",
        "property \"${1:name}\" (${2:value}: ${3:number},) {\n\tassert ${0:value == value}\n}",
    ),
    ("when", "when "),
    ("collect", "collect "),
    ("typeof", "typeof ${0:value}"),
    ("export", "export "),
    ("import", "import { ${1:name} } from \"${0:module}\""),
    (
        "match",
        "match ${1:expr} {\n\t${2:pattern} -> ${3:body},\n\t_ -> ${0:default},\n}",
    ),
    (
        "if",
        "if ${1:condition} {\n\t${2:then}\n} else {\n\t${0:otherwise}\n}",
    ),
    ("else", "else {\n\t$0\n}"),
    ("struct", "struct ${1:Name} {\n\t${2:field}: ${0:Type},\n}"),
    ("enum", "enum ${1:Name} {\n\t${0:Variant},\n}"),
    ("todo", "todo"),
    ("unreachable", "unreachable"),
    ("brand", "brand ${1:Name} = ${0:BaseType}"),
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
    ("null", "null", "null literal"),
];

// ── The Tangi Language Server ────────────────────────────────────

#[derive(Clone, Default)]
struct Projects {
    can_register: bool,
    watching: bool,
    watch_roots: Vec<Url>,
    roots: HashMap<PathBuf, Arc<Project>>,
}

#[derive(Default)]
struct Project {
    analysis: Arc<Mutex<Option<(AmbientFingerprint, PackageCompiler)>>>,
    linked_exports: Arc<Mutex<tangi_core::interop::native::LinkedExports>>,
    local_exports: Arc<std::sync::Mutex<completion::workspace::LocalExports>>,
    syntax: std::sync::Mutex<SyntaxLiveness>,
    epoch: std::sync::atomic::AtomicU64,
    invalidate: std::sync::atomic::AtomicBool,
    logged: std::sync::atomic::AtomicBool,
    analyses: std::sync::atomic::AtomicUsize,
    publications: std::sync::atomic::AtomicUsize,
    active_workers: std::sync::atomic::AtomicUsize,
    completion_epoch: std::sync::atomic::AtomicU64,
    config_inputs: std::sync::Mutex<HashSet<PathBuf>>,
    #[cfg(test)]
    after_acquire: Mutex<
        Option<(
            tokio::sync::oneshot::Sender<()>,
            tokio::sync::oneshot::Receiver<()>,
        )>,
    >,
    #[cfg(test)]
    before_commit: Mutex<
        Option<(
            tokio::sync::oneshot::Sender<()>,
            tokio::sync::oneshot::Receiver<()>,
        )>,
    >,
}

#[derive(Default)]
struct AnalysisRequests {
    requested: std::sync::atomic::AtomicU64,
    completed: std::sync::atomic::AtomicU64,
}

#[derive(Clone)]
struct Input {
    source: Arc<str>,
    version: i32,
    project: Arc<Project>,
    root: PathBuf,
    // Wake every queued analysis as soon as its input is superseded.
    cancelled: tokio::sync::watch::Sender<bool>,
    requests: Arc<AnalysisRequests>,
}

struct CompletionInput {
    source: Arc<str>,
    project: Arc<Project>,
    epoch: u64,
    completion_epoch: u64,
}

impl PartialEq for CompletionInput {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.source, &other.source)
            && Arc::ptr_eq(&self.project, &other.project)
            && self.epoch == other.epoch
            && self.completion_epoch == other.completion_epoch
    }
}

type AnalysisGuard = tokio::sync::OwnedMutexGuard<Option<(AmbientFingerprint, PackageCompiler)>>;

impl Input {
    async fn compiler(&self) -> Option<AnalysisGuard> {
        let mut cancelled = self.cancelled.subscribe();
        tokio::select! {
            biased;
            _ = cancelled.wait_for(|cancelled| *cancelled) => None,
            cache = self.project.analysis.clone().lock_owned() => Some(cache),
        }
    }

    async fn coalesce_edit(mut cancelled: tokio::sync::watch::Receiver<bool>) -> bool {
        // Only edits accepted while this URI is already pending enter here.
        // Opens, isolated edits, retries and dependency cascades never wait.
        tokio::select! {
            biased;
            _ = cancelled.wait_for(|cancelled| *cancelled) => false,
            () = tokio::time::sleep(std::time::Duration::from_millis(5)) => true,
        }
    }
}

#[derive(Default)]
struct Inputs {
    validation: validation::Queue,
    open: HashMap<Url, Input>,
    // Readers share an immutable revision. Only overlapping writes copy the map.
    overlays: Arc<HashMap<Url, Arc<str>>>,
    pending: HashMap<Url, Arc<tokio::sync::Notify>>,
    // Keep ownership of installed barriers even if canonical paths change or
    // an edit is superseded before its dependency cascade starts.
    dependency_rechecks: HashMap<Url, HashSet<Url>>,
    // A first analysis has no reverse edges yet. Retain disk events only
    // until the analyses that could have missed them finish.
    next_analysis: u64,
    in_flight: HashMap<u64, HashSet<PathBuf>>,
}

impl Inputs {
    fn insert(&mut self, uri: Url, input: Input) -> Option<Input> {
        Arc::make_mut(&mut self.overlays).insert(uri.clone(), input.source.clone());
        self.open.insert(uri, input)
    }

    fn remove(&mut self, uri: &Url) -> Option<Input> {
        let input = self.open.remove(uri)?;
        let overlays = Arc::make_mut(&mut self.overlays);
        overlays.remove(uri);
        compact_dependency_map(overlays);
        compact_dependency_map(&mut self.open);
        compact_dependency_map(&mut self.pending);
        compact_dependency_map(&mut self.dependency_rechecks);
        Some(input)
    }

    fn current(&self, uri: &Url, input: &Input) -> bool {
        self.open
            .get(uri)
            .is_some_and(|current| Arc::ptr_eq(&current.source, &input.source))
    }

    fn dependencies_changed(
        &self,
        document: &Document,
        overlays: &HashMap<Url, Arc<str>>,
        changed: &HashSet<PathBuf>,
    ) -> bool {
        document.dep_paths.iter().any(|path| {
            if changed.contains(path) {
                return true;
            }
            let Ok(uri) = Url::from_file_path(path) else {
                return false;
            };
            match (overlays.get(&uri), self.open.get(&uri)) {
                (Some(old), Some(current)) => !Arc::ptr_eq(old, &current.source),
                (None, None) => false,
                _ => true,
            }
        })
    }
}

// Dependency churn must release bucket storage as well as payloads. Keep
// headroom and shrink geometrically so steady edits do not rehash live graphs.
fn compact_dependency_map<K: Eq + std::hash::Hash, V>(map: &mut HashMap<K, V>) {
    if map.capacity() > 64 && map.len() <= map.capacity() / 4 {
        map.shrink_to(map.len().saturating_mul(2));
    }
}

fn compact_dependency_set<T: Eq + std::hash::Hash>(set: &mut HashSet<T>) {
    if set.capacity() > 64 && set.len() <= set.capacity() / 4 {
        set.shrink_to(set.len().saturating_mul(2));
    }
}

#[derive(Default)]
struct SyntaxLiveness {
    dependencies: HashMap<PathBuf, usize>,
    dirty: bool,
}

impl SyntaxLiveness {
    fn remove(&mut self, path: &Path) {
        let count = self.dependencies.get_mut(path).expect("live dependency");
        *count -= 1;
        if *count == 0 {
            self.dependencies.remove(path);
            self.dirty = true;
        }
    }

    fn prune(&mut self, cache: &Option<(AmbientFingerprint, PackageCompiler)>) {
        if self.dirty {
            compact_dependency_map(&mut self.dependencies);
            if let Some((_, compiler)) = cache {
                compiler.retain_editor_syntax(|path| self.dependencies.contains_key(path));
            }
            self.dirty = false;
        }
    }
}

impl Project {
    fn epoch(&self) -> u64 {
        self.epoch.load(std::sync::atomic::Ordering::Relaxed)
    }

    fn refresh(&self, reset_compiler: bool) {
        // Expire in-flight snapshots before waiting for this project's worker.
        self.epoch
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        // Changed source is content-validated. Only discovery/configuration
        // events require discarding unrelated compiler sessions.
        if reset_compiler {
            self.invalidate
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }

    fn finish_analysis(
        &self,
        cache: tokio::sync::OwnedMutexGuard<Option<(AmbientFingerprint, PackageCompiler)>>,
        obsolete: bool,
    ) {
        let mut syntax = self.syntax.lock().unwrap();
        syntax.dirty |= obsolete;
        syntax.prune(&cache);
        // A close either updates liveness before this prune, or obtains the
        // compiler itself afterwards. Do not leave a gap between prune and unlock.
        drop(cache);
    }

    fn prune_idle_syntax(&self) {
        // Serialize liveness changes with the worker's prune-and-unlock.
        // Never delay close or ownership transfer behind synchronous analysis.
        let mut syntax = self.syntax.lock().unwrap();
        if let Ok(cache) = self.analysis.try_lock() {
            syntax.prune(&cache);
        }
    }
}

/// The Tangi Language Server.
pub struct TangiLsp {
    client: Client,
    shutdown: Arc<std::sync::OnceLock<()>>,
    snapshot_epoch: Arc<std::sync::atomic::AtomicU64>,
    snapshot_worker: Arc<tokio::sync::Semaphore>,
    documents: Arc<RwLock<HashMap<Url, Document>>>,
    // Metadata only: never held while analysing a project.
    projects: Mutex<Projects>,
    // Input acceptance and publication share a short gate, never analysis.
    inputs: Arc<Mutex<Inputs>>,
    code_action_support: std::sync::OnceLock<code_actions::ClientSupport>,
    refactor_roots: std::sync::OnceLock<Vec<PathBuf>>,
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
/// Include inherited configs, manifest and workspace lockfile contents.
#[derive(Clone, Debug, PartialEq, Eq)]
struct AmbientFingerprint {
    inputs: Vec<(PathBuf, Option<u64>)>,
    /// Stamp of the installed packages under `node_modules`.
    install: InstallStamp,
}

impl AmbientFingerprint {
    fn read(project_dir: &Path) -> Self {
        let inputs = tangi_core::resolve::project_inputs(project_dir)
            .into_iter()
            .map(|path| {
                let hash = std::fs::read(&path)
                    .ok()
                    .map(|bytes| tangi_core::build::ModuleInterface::fingerprint(&bytes));
                (path, hash)
            })
            .collect();
        Self {
            inputs,
            install: InstallStamp::read(project_dir),
        }
    }
}

impl TangiLsp {
    async fn live_state(&self, _: ()) -> tower_lsp::jsonrpc::Result<serde_json::Value> {
        use std::sync::atomic::Ordering::Relaxed;
        let projects = self.projects.lock().await;
        let inputs = self.inputs.lock().await;
        let documents = self.documents.read().await;
        let mut roots = Vec::new();
        for (root, project) in &projects.roots {
            let dependency_paths = project
                .syntax
                .lock()
                .map_err(|_| tower_lsp::jsonrpc::Error::internal_error())?
                .dependencies
                .len();
            roots.push(serde_json::json!({
                "liveTrees": documents.values().filter(|doc| doc.owner.as_ref()
                    .is_some_and(|owner| Arc::ptr_eq(owner, project)) && doc.typed_program.is_some()).count(),
                "textBytes": inputs.open.values().filter(|input| &input.root == root)
                    .map(|input| input.source.len()).sum::<usize>(),
                "symbolCount": documents.values().filter(|doc| doc.owner.as_ref()
                    .is_some_and(|owner| Arc::ptr_eq(owner, project)))
                    .map(|doc| doc.index.symbols.len()).sum::<usize>(),
                "activeWorkers": project.active_workers.load(Relaxed),
                "pendingWork": inputs.pending.keys().filter(|uri| inputs.open.get(*uri)
                    .is_some_and(|input| &input.root == root)).count(),
                "root": root,
                "analyses": project.analyses.load(Relaxed),
                "publications": project.publications.load(Relaxed),
                "compilerBusy": project.analysis.try_lock().is_err(),
                "dependencyPaths": dependency_paths,
            }));
        }
        let mut source_allocations = HashMap::new();
        for source in inputs
            .overlays
            .values()
            .chain(documents.values().map(|doc| &doc.content))
        {
            source_allocations.insert(source.as_ptr(), source.len());
        }
        Ok(serde_json::json!({
            "roots": roots,
            "openDocuments": inputs.open.len(),
            "publishedTrees": documents.values().filter(|doc| doc.typed_program.is_some()).count(),
            "sourceBytes": source_allocations.values().sum::<usize>(),
            "indexSymbols": documents.values().map(|doc| doc.index.symbols.len()).sum::<usize>(),
            "pendingDocuments": inputs.pending.len(),
            "analysisSnapshots": inputs.in_flight.len(),
            "workspaceWorkers": 1 - self.snapshot_worker.available_permits(),
        }))
    }

    async fn profile_state(&self) {
        if std::env::var("TANGI_LSP_PROFILE").is_ok_and(|value| value == "1")
            && let Ok(state) = self.live_state(()).await
        {
            eprintln!("TANGI_LSP_PROFILE {state}");
        }
    }

    fn new(client: Client) -> Self {
        Self {
            client,
            shutdown: Arc::default(),
            snapshot_epoch: Arc::default(),
            snapshot_worker: Arc::new(tokio::sync::Semaphore::new(1)),
            code_action_support: std::sync::OnceLock::new(),
            refactor_roots: std::sync::OnceLock::new(),
            documents: Arc::new(RwLock::new(HashMap::new())),
            projects: Mutex::default(),
            inputs: Arc::default(),
            reverse_deps: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    /// Log project directory, tsconfig, and path alias info (once per project).
    async fn log_project_info(&self, project_dir: &Path, project: &Project) {
        if project
            .logged
            .swap(true, std::sync::atomic::Ordering::Relaxed)
        {
            return;
        }

        self.client
            .log_message(
                MessageType::INFO,
                format!("Project directory: {}", project_dir.display()),
            )
            .await;

        let parsed = tangi_core::resolve::ParsedTsconfig::from_project_dir(project_dir);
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

        let alias_count = tangi_core::resolve::TsconfigPaths::from_project_dir(project_dir)
            .mappings
            .len();
        self.client
            .log_message(
                MessageType::INFO,
                format!("Path alias mappings: {alias_count}"),
            )
            .await;
    }

    fn imported_fields(
        imports: &HashMap<String, tangi_core::resolve::ResolvedImports>,
    ) -> ImportedFields {
        imports
            .values()
            .flat_map(|imports| {
                imports.type_decls.iter().filter_map(|decl| {
                    let (path, _) = imports.origins.get(&decl.name)?;
                    let fields: HashMap<_, _> = decl
                        .def
                        .record_fields()
                        .map(|field| (field.name.clone(), field.span))
                        .collect();
                    (!fields.is_empty()).then(|| (decl.name.clone(), (path.clone(), fields)))
                })
            })
            .collect()
    }

    // Retain union and alias contracts, not imported implementation trees.
    fn imported_match_decls(
        imports: HashMap<String, tangi_core::resolve::ResolvedImports>,
    ) -> HashMap<String, tangi_core::parser::ast::TypeDecl> {
        use tangi_core::parser::ast::TypeDef;
        imports
            .into_values()
            .flat_map(|imports| imports.type_decls)
            .filter(|decl| matches!(decl.def, TypeDef::Union(_) | TypeDef::Alias(_)))
            .map(|decl| (decl.name.clone(), decl))
            .collect()
    }

    fn prepare_editor_program(typed_program: &mut TypedProgram) {
        // Keep only the checked editor call projection, not emitter plans or the interner.
        let resolution = Arc::make_mut(&mut typed_program.resolution);
        let overload_calls = std::mem::take(&mut resolution.overload_calls);
        let selected_overloads = std::mem::take(&mut resolution.selected_overloads);
        typed_program.resolution = Arc::default();
        let resolution = Arc::make_mut(&mut typed_program.resolution);
        resolution.overload_calls = overload_calls;
        resolution.selected_overloads = selected_overloads;
        tangi_core::checker::mark_async_functions(typed_program);
        share_primitive_expression_types(typed_program);
    }

    fn analyse_document(
        compiler_cache: &mut Option<(AmbientFingerprint, PackageCompiler)>,
        overlays: &HashMap<Url, Arc<str>>,
        uri: &Url,
        source: &Arc<str>,
        version: i32,
        cancelled: impl Fn() -> bool,
    ) -> Option<(Document, Vec<Diagnostic>)> {
        Self::analyse_snapshot(
            compiler_cache,
            overlays,
            uri,
            source,
            version,
            cancelled,
            true,
        )
    }

    fn analyse_snapshot(
        compiler_cache: &mut Option<(AmbientFingerprint, PackageCompiler)>,
        overlays: &HashMap<Url, Arc<str>>,
        uri: &Url,
        source: &Arc<str>,
        version: i32,
        cancelled: impl Fn() -> bool,
        validate: bool,
    ) -> Option<(Document, Vec<Diagnostic>)> {
        if cancelled() {
            return None;
        }
        let (program, errors) = Parser::parse_lossy(source);
        if cancelled() {
            return None;
        }
        let full_parse_ok = errors.is_empty();
        let parse_diags = tangi_diag::from_parse_errors(&errors);
        drop(errors);

        let mut foreign = HashMap::new();
        let mut environment_globals = Arc::default();
        let mut environment_label = None;
        let path = uri.to_file_path().ok();
        let config_path = path
            .as_deref()
            .filter(|p| tangi_core::environment::is_config_file(p));
        let (analysed, dep_paths) =
            if let Some(path) = path.as_ref().filter(|_| config_path.is_none()) {
                let dir = path.parent().unwrap_or(Path::new(".")).to_owned();
                let root = find_project_dir(&dir);
                let stamp = AmbientFingerprint::read(&root);
                let compiler = match compiler_cache {
                    Some((previous, compiler)) if *previous == stamp => compiler,
                    cache => {
                        let compiler = PackageCompiler::new(root.clone()).in_revision();
                        &mut cache.insert((stamp, compiler)).1
                    }
                };
                // Recovery trees retain complete imports. Keep semantic answers, but
                // publish only parser errors until the buffer parses again.
                let overlay = |path: &Path| {
                    overlays
                        .get(&Url::from_file_path(path).ok()?)
                        .map(AsRef::as_ref)
                };
                let (mut pass, symbols) = compiler.analyse_editor(path, source, program, overlay);
                if validate && full_parse_ok && !cancelled() {
                    compiler.validate_overlay(path, source, &mut pass, overlay);
                }
                foreign = symbols;
                environment_globals = pass.environment_globals;
                environment_label = pass.environment_label;
                (pass.analysed, pass.dep_paths)
            } else {
                (
                    analyse::analyse_parsed(program, ModuleInputs::default()),
                    HashSet::new(),
                )
            };

        // The compiler is synchronous, but obsolete trees need not be indexed
        // or converted to protocol diagnostics after it returns.
        if cancelled() {
            return None;
        }
        let value_exports =
            tangi_core::suggestions::value_exports(&analysed.program, &analysed.resolved_imports);
        let mut typed_program = analysed.program;
        Self::prepare_editor_program(&mut typed_program);

        let mut index = SymbolIndex::build(
            &typed_program,
            &analysed.name_types,
            &analysed.name_type_map,
        );
        drop(analysed.name_type_map);

        enrich_from_imports(&mut index, &foreign);

        index.add_imported_for_blocks(&typed_program, &analysed.resolved_imports);
        // Published indexes are immutable for the lifetime of the snapshot.
        index.symbols.shrink_to_fit();
        let imported_fields = Self::imported_fields(&analysed.resolved_imports);
        let imported_match_decls = Self::imported_match_decls(analysed.resolved_imports);

        let combined = if !full_parse_ok {
            parse_diags
        } else if let Some(path) = config_path {
            config::diagnostics(path, source)
        } else {
            analysed.diagnostics
        };
        let diagnostics = Self::convert_diagnostics(source, &combined);
        drop(combined);
        let action_diagnostics = code_actions::diagnostic_keys(&diagnostics);
        let type_map = analysed.name_types;
        let mut references = analysed.references;
        for (site, definition) in attributes::patch_sites(source, &index) {
            if let Some(field) = index
                .symbols
                .iter()
                .find(|symbol| symbol.start == definition.start && symbol.end == definition.end)
            {
                let definition = references
                    .definitions()
                    .find_map(|(_, span)| {
                        (span.start == definition.start && span.end == definition.end)
                            .then_some(span)
                    })
                    .unwrap_or(definition);
                references.register_binding(&field.name, definition);
                references.record(definition, site);
            }
        }
        attributes::record_default_references(source, &typed_program, &mut references);
        let linked_roots = watch::linked_package_roots(uri, &typed_program);
        let typed_program = Some(typed_program);

        Some((
            Document {
                content: source.clone(),
                version,
                action_diagnostics,
                value_exports,
                foreign,
                owner: None,
                environment_globals,
                environment_label,
                index,
                type_map,
                typed_program,
                imported_fields: Arc::new(imported_fields),
                imported_match_decls: Arc::new(imported_match_decls),
                members: analysed.members.into(),
                references,
                dep_paths,
                linked_roots,
            },
            diagnostics,
        ))
    }

    /// Update the reverse-dependency index so that `uri` is listed as a
    /// dependent for every path in `new_deps`, and removed from paths it
    /// no longer imports.
    async fn update_reverse_deps(
        &self,
        uri: &Url,
        new_deps: &HashSet<PathBuf>,
        project: &Arc<Project>,
    ) -> Option<Arc<Project>> {
        // Publication holds the input gate, so the old snapshot cannot change.
        // Borrow its graph rather than copying every dependency on each edit.
        let documents = self.documents.read().await;
        let old = documents.get(uri);
        if old.is_some_and(|old| {
            old.dep_paths == *new_deps
                && old
                    .owner
                    .as_ref()
                    .is_some_and(|owner| Arc::ptr_eq(owner, project))
        }) {
            return None;
        }
        let empty = HashSet::new();
        let old_deps = old.map(|document| &document.dep_paths).unwrap_or(&empty);
        let old_owner = old.and_then(|document| document.owner.clone());
        let same_owner = old_owner
            .as_ref()
            .is_some_and(|owner| Arc::ptr_eq(owner, project));
        if same_owner {
            let mut syntax = project.syntax.lock().unwrap();
            for path in old_deps.difference(new_deps) {
                syntax.remove(path);
            }
            for path in new_deps.difference(old_deps) {
                *syntax.dependencies.entry(path.clone()).or_default() += 1;
            }
        } else {
            if let Some(owner) = &old_owner {
                let mut syntax = owner.syntax.lock().unwrap();
                for path in old_deps {
                    syntax.remove(path);
                }
            }
            let mut syntax = project.syntax.lock().unwrap();
            for path in new_deps {
                *syntax.dependencies.entry(path.clone()).or_default() += 1;
            }
        }
        let mut reverse = self.reverse_deps.write().await;
        for path in old_deps.difference(new_deps) {
            if let Some(set) = reverse.get_mut(path) {
                set.remove(uri);
                compact_dependency_set(set);
                if set.is_empty() {
                    reverse.remove(path);
                }
            }
        }
        for path in new_deps.difference(old_deps) {
            reverse.entry(path.clone()).or_default().insert(uri.clone());
        }
        compact_dependency_map(&mut reverse);
        old_owner.filter(|_| !same_owner)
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

    fn dependency_overlays(
        overlays: &HashMap<Url, Arc<str>>,
        dependencies: &HashSet<PathBuf>,
    ) -> HashMap<Url, Arc<str>> {
        // Use the resolver/validation direction. On Windows canonical paths
        // can have a verbatim prefix which file-URL-to-path removes.
        dependencies
            .iter()
            .filter_map(|path| Url::from_file_path(path).ok())
            .filter_map(|uri| overlays.get(&uri).map(|source| (uri, source.clone())))
            .collect()
    }

    async fn recheck(&self, urls: impl IntoIterator<Item = Url>) {
        // Queue one compiler acquisition per project at a time. This lets
        // independent projects progress without putting an entire background
        // batch ahead of a foreground edit on the same FIFO compiler mutex.
        let mut batches: HashMap<PathBuf, Vec<Url>> = HashMap::new();
        {
            let inputs = self.inputs.lock().await;
            for uri in urls {
                if let Some(input) = inputs.open.get(&uri) {
                    batches.entry(input.root.clone()).or_default().push(uri);
                }
            }
        }
        let mut work: Vec<_> = batches
            .into_values()
            .map(|batch| {
                Box::pin(async move {
                    for uri in batch {
                        self.update_document(uri).await;
                    }
                })
            })
            .collect();
        std::future::poll_fn(|cx| {
            work.retain_mut(|future| future.as_mut().poll(cx).is_pending());
            if work.is_empty() {
                std::task::Poll::Ready(())
            } else {
                std::task::Poll::Pending
            }
        })
        .await;
    }

    // Requests must wait for accepted edits to this URI or its dependencies.
    async fn await_document(&self, uri: &Url) {
        loop {
            let ready = {
                let inputs = self.inputs.lock().await;
                let documents = self.documents.read().await;
                let pending = inputs.pending.get(uri).or_else(|| {
                    documents.get(uri)?.dep_paths.iter().find_map(|path| {
                        let dependency = Url::from_file_path(path).ok()?;
                        inputs.pending.get(&dependency)
                    })
                });
                pending.map(|notify| notify.clone().notified_owned())
            };
            let Some(ready) = ready else { return };
            ready.await;
        }
    }

    // Providers are not dependencies until an import is inserted.
    async fn await_completion_providers(&self, uri: &Url) {
        loop {
            let ready = {
                let inputs = self.inputs.lock().await;
                let scope = completion::workspace::ProviderScope::new(
                    uri,
                    inputs.open.get(uri).map(|input| &input.project),
                );
                inputs.pending.iter().find_map(|(provider, notify)| {
                    let input = inputs.open.get(provider)?;
                    (provider == uri || scope.contains(provider, Some(&input.project)))
                        .then(|| notify.clone().notified_owned())
                })
            };
            let Some(ready) = ready else { return };
            ready.await;
        }
    }

    async fn completion_revision(&self, uri: &Url) -> Option<HashMap<Url, CompletionInput>> {
        use std::sync::atomic::Ordering::Relaxed;
        let inputs = self.inputs.lock().await;
        let documents = self.documents.read().await;
        let scope = completion::workspace::ProviderScope::new(
            uri,
            inputs.open.get(uri).map(|input| &input.project),
        );
        let dependencies: HashSet<_> = documents
            .get(uri)
            .into_iter()
            .flat_map(|doc| &doc.dep_paths)
            .filter_map(|path| Url::from_file_path(path).ok())
            .collect();
        let mut revision = HashMap::new();
        for (provider, input) in &inputs.open {
            if provider != uri
                && !dependencies.contains(provider)
                && !scope.contains(provider, Some(&input.project))
            {
                continue;
            }
            if inputs.pending.contains_key(provider) {
                return None;
            }
            revision.insert(
                provider.clone(),
                CompletionInput {
                    source: input.source.clone(),
                    project: input.project.clone(),
                    epoch: input.project.epoch(),
                    completion_epoch: input.project.completion_epoch.load(Relaxed),
                },
            );
        }
        Some(revision)
    }

    /// Called under the input gate so edits cannot race a version's publication.
    async fn publish_document(
        &self,
        inputs: &mut Inputs,
        uri: &Url,
        project: &Arc<Project>,
        mut document: Document,
        diagnostics: Vec<Diagnostic>,
    ) -> Option<Arc<Project>> {
        project
            .publications
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let retired = self
            .update_reverse_deps(uri, &document.dep_paths, project)
            .await;
        document.owner = Some(project.clone());
        let version = document.version;
        self.documents.write().await.insert(uri.clone(), document);
        if let Some(ready) = inputs.pending.remove(uri) {
            ready.notify_waiters();
        }
        compact_dependency_map(&mut inputs.pending);
        self.client
            .publish_diagnostics(uri.clone(), diagnostics, Some(version))
            .await;
        retired
    }

    async fn run_analysis(
        uri: &Url,
        input: &Input,
        cache: AnalysisGuard,
        overlays: Arc<HashMap<Url, Arc<str>>>,
    ) -> (
        AnalysisGuard,
        Option<(Document, Vec<Diagnostic>)>,
        HashMap<Url, Arc<str>>,
    ) {
        let worker_uri = uri.clone();
        let source = input.source.clone();
        let version = input.version;
        let input_project = input.project.clone();
        let cancellation = input.cancelled.clone();
        let (cache, result, overlays) = tokio::task::spawn_blocking(move || {
            let mut cache = cache;
            input_project
                .active_workers
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            input_project
                .analyses
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if input_project
                .invalidate
                .swap(false, std::sync::atomic::Ordering::Relaxed)
            {
                *cache = None;
            }
            let result = Self::analyse_snapshot(
                &mut cache,
                &overlays,
                &worker_uri,
                &source,
                version,
                || *cancellation.borrow(),
                false,
            );
            // Only imported overlays can affect publication validation.
            // Release unrelated buffers before waiting for the input gate.
            let retained = result
                .as_ref()
                .map(|(document, _)| Self::dependency_overlays(&overlays, &document.dep_paths))
                .unwrap_or_default();
            input_project
                .active_workers
                .fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
            (cache, result, retained)
        })
        .await
        .expect("LSP analysis worker panicked");
        #[cfg(test)]
        if let Some((reached, resume)) = input.project.before_commit.lock().await.take() {
            let _ = reached.send(());
            let _ = resume.await;
        }
        (cache, result, overlays)
    }

    async fn update_document(&self, uri: Url) {
        use std::sync::atomic::Ordering::Relaxed;

        let Some(requests) = self
            .inputs
            .lock()
            .await
            .open
            .get(&uri)
            .map(|input| input.requests.clone())
        else {
            return;
        };
        let request = requests.requested.fetch_add(1, Relaxed) + 1;
        loop {
            let Some(input) = self.inputs.lock().await.open.get(&uri).cloned() else {
                return;
            };
            if !Arc::ptr_eq(&requests, &input.requests) {
                return;
            }
            let Some(cache) = input.compiler().await else {
                return;
            };
            if requests.completed.load(Relaxed) >= request {
                input.project.finish_analysis(cache, false);
                return;
            }
            #[cfg(test)]
            if let Some((reached, resume)) = input.project.after_acquire.lock().await.take() {
                let _ = reached.send(());
                let _ = resume.await;
            }
            let (epoch, analysis, covered, overlays) = {
                let mut inputs = self.inputs.lock().await;
                if !inputs.current(&uri, &input) {
                    drop(inputs);
                    input.project.finish_analysis(cache, false);
                    return;
                }
                let analysis = inputs.next_analysis;
                inputs.next_analysis += 1;
                inputs.in_flight.insert(analysis, HashSet::new());
                (
                    input.project.epoch(),
                    analysis,
                    requests.requested.load(Relaxed),
                    inputs.overlays.clone(),
                )
            };
            let (cache, result, overlays) = Self::run_analysis(&uri, &input, cache, overlays).await;
            // Keep the configuration inputs actually consumed by the compiler.
            // Filesystem discovery alone loses a deleted config or extends file.
            if let (Some((stamp, _)), Ok(mut known)) =
                (cache.as_ref(), input.project.config_inputs.lock())
            {
                known.clear();
                known.extend(stamp.inputs.iter().map(|(path, _)| path.clone()));
            }
            let mut inputs = self.inputs.lock().await;
            let changed = inputs
                .in_flight
                .remove(&analysis)
                .expect("registered analysis");
            compact_dependency_map(&mut inputs.in_flight);
            // Obsolete workers may have populated trees without publishing edges.
            let Some((document, diagnostics)) = result.filter(|_| inputs.current(&uri, &input))
            else {
                drop(inputs);
                input.project.finish_analysis(cache, true);
                return;
            };
            let dependency_changed = inputs.dependencies_changed(&document, &overlays, &changed)
                || changed.iter().any(|path| {
                    document
                        .linked_roots
                        .iter()
                        .any(|package| path.starts_with(package))
                });
            let configuration_changed = cache.as_ref().is_some_and(|(stamp, _)| {
                stamp.inputs.iter().any(|(path, _)| changed.contains(path))
            });
            if dependency_changed || configuration_changed || epoch != input.project.epoch() {
                // Import syntax and native sessions validate the bytes they consumed
                // on every query. Retry against fresh inputs without throwing away
                // unrelated dependency trees or environment sessions.
                drop(inputs);
                input.project.finish_analysis(cache, true);
                continue;
            }
            let validate = diagnostics
                .iter()
                .all(|d| d.severity != Some(DiagnosticSeverity::ERROR));
            let retired = self
                .publish_document(&mut inputs, &uri, &input.project, document, diagnostics)
                .await;
            requests.completed.store(covered, Relaxed);
            if validate {
                self.schedule_validation(&mut inputs, &uri, &input, covered);
            }
            drop(inputs);
            input.project.finish_analysis(cache, false);
            if let Some(retired) = retired {
                retired.prune_idle_syntax();
            }
            if uri
                .to_file_path()
                .is_ok_and(|path| !tangi_core::environment::is_config_file(&path))
            {
                self.log_project_info(&input.root, &input.project).await;
                self.profile_state().await;
            }
            return;
        }
    }

    async fn watched_documents(
        &self,
        projects: &Projects,
        changes: Vec<tower_lsp::lsp_types::FileEvent>,
    ) -> HashSet<Url> {
        let mut affected = HashSet::new();
        let mut refresh = HashSet::new();
        let mut reset = HashSet::new();
        let configs: HashMap<_, _> = projects
            .roots
            .keys()
            .map(|root| (root.clone(), tangi_core::environment::Config::load(root)))
            .collect();
        // Reading reverse edges and marking in-flight work must be atomic
        // with publishing a new document and its first dependency set.
        let mut inputs = self.inputs.lock().await;
        let documents = self.documents.read().await;
        for change in changes {
            let Some(watch::Source {
                uri: changed_uri,
                path,
                changed,
                kind,
            }) = watch::Source::new(change)
            else {
                continue;
            };
            let config_file = kind == watch::Kind::Config;
            let tangi = kind == watch::Kind::Tangi;
            let source = kind.is_source();
            let dependents = self.dependents_of(&changed_uri).await;
            let metadata_roots: HashSet<_> = if source {
                HashSet::new()
            } else {
                projects
                    .roots
                    .keys()
                    .filter(|root| {
                        tangi_core::resolve::project_inputs(root).contains(&path)
                            || projects.roots[*root]
                                .config_inputs
                                .lock()
                                .is_ok_and(|known| known.contains(&path))
                            || (config_file && path.starts_with(root))
                            || path.starts_with(root.join("node_modules"))
                    })
                    .collect()
            };
            if tangi {
                for project in projects.roots.values() {
                    if inputs.open.iter().any(|(uri, input)| {
                        Arc::ptr_eq(project, &input.project)
                            && completion::workspace::ProviderScope::new(uri, Some(project))
                                .contains(&changed_uri, Some(project))
                    }) {
                        project
                            .completion_epoch
                            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    }
                }
            }
            for changed_files in inputs.in_flight.values_mut() {
                changed_files.insert(path.clone());
            }
            for (uri, input) in &inputs.open {
                let root = &input.root;
                let config = configs.get(root);
                let configured = !matches!(config, Some(Ok(None)) | None);
                let linked = documents.get(uri).is_some_and(|doc| {
                    doc.linked_roots
                        .iter()
                        .any(|package| path.starts_with(package))
                });
                if !configured {
                    if changed && tangi {
                        if dependents.contains(uri) || linked {
                            affected.insert(uri.clone());
                        }
                    } else if metadata_roots.contains(&root)
                        || dependents.contains(uri)
                        || linked
                        || (source && path.starts_with(root))
                        || uri == &changed_uri
                    {
                        affected.insert(uri.clone());
                        refresh.insert(root.clone());
                        if !changed || !source {
                            reset.insert(root.clone());
                        }
                    }
                    continue;
                }
                // Unrelated JSON writes are not configuration changes. Inherited
                // configs and workspace manifests may live outside this root.
                let metadata = metadata_roots.contains(&root);
                let (explicit, structural) = watch::configured_scope(
                    config
                        .and_then(|config| config.as_ref().ok())
                        .and_then(Option::as_ref),
                    uri,
                    &path,
                    changed,
                );
                let direct = uri == &changed_uri || dependents.contains(uri) || linked;
                if metadata || explicit || direct || structural {
                    affected.insert(uri.clone());
                    if !tangi || !changed || metadata || explicit || linked {
                        refresh.insert(root.clone());
                        if !changed || metadata {
                            reset.insert(root.clone());
                        }
                    }
                }
            }
        }
        for root in refresh {
            if let Some(project) = projects.roots.get(&root) {
                project.refresh(reset.contains(&root));
            }
        }
        // A request accepted after a disk edit must wait for the refreshed
        // snapshot, including the gap before the recheck batch starts.
        for uri in &affected {
            inputs.pending.entry(uri.clone()).or_default();
        }
        affected
    }

    async fn edit_document(
        &self,
        uri: Url,
        source: impl Into<Arc<str>>,
        version: i32,
        opening: bool,
    ) {
        let root = uri
            .to_file_path()
            .ok()
            .map(|path| find_project_dir(path.parent().unwrap_or(Path::new("."))))
            .unwrap_or_else(|| PathBuf::from(uri.as_str()));
        let burst = {
            let mut projects = self.projects.lock().await;
            let mut inputs = self.inputs.lock().await;
            if !opening
                && inputs
                    .open
                    .get(&uri)
                    .is_none_or(|old| old.version >= version)
            {
                return;
            }
            self.snapshot_epoch
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let project = projects.roots.entry(root.clone()).or_default().clone();
            let overlapping = !opening && inputs.pending.contains_key(&uri);
            inputs.pending.entry(uri.clone()).or_default();
            // Install dependent barriers under the same gate as the overlay.
            // Requests must not observe an older importer while this edit is
            // being analysed, before its cascade gets a compiler slot.
            let dependents = self.dependents_of(&uri).await;
            for dependent in &dependents {
                inputs.pending.entry(dependent.clone()).or_default();
            }
            inputs
                .dependency_rechecks
                .entry(uri.clone())
                .or_default()
                .extend(dependents);
            if let Some(previous) = inputs.open.get(&uri) {
                previous.cancelled.send_replace(true);
            }
            let previous = inputs.insert(
                uri.clone(),
                Input {
                    source: source.into(),
                    version,
                    project,
                    root,
                    cancelled: tokio::sync::watch::channel(false).0,
                    requests: Arc::default(),
                },
            );
            // Project discovery can change without closing the buffer (for
            // example when a nested tsconfig appears). Retire the old root
            // once no accepted input uses it; published snapshots and workers
            // keep their own owner alive until their dependencies are released.
            if previous.is_some_and(|previous| previous.root != inputs.open[&uri].root) {
                projects
                    .roots
                    .retain(|root, _| inputs.open.values().any(|input| &input.root == root));
                compact_dependency_map(&mut projects.roots);
            }
            overlapping.then(|| inputs.open[&uri].cancelled.subscribe())
        };
        if let Some(cancelled) = burst
            && !Input::coalesce_edit(cancelled).await
        {
            return;
        }
        self.update_document(uri.clone()).await;
        let dependents = {
            let mut inputs = self.inputs.lock().await;
            if inputs
                .open
                .get(&uri)
                .is_none_or(|input| input.version != version)
            {
                return;
            }
            let mut dependents = inputs.dependency_rechecks.remove(&uri).unwrap_or_default();
            compact_dependency_map(&mut inputs.dependency_rechecks);
            dependents.extend(self.dependents_of(&uri).await);
            dependents
        };
        self.recheck(dependents).await;
    }

    /// Drop the document's state and remove it from the reverse-dependency
    /// index so closed files no longer receive cascade rechecks.
    pub(crate) async fn forget_document(&self, uri: &Url) {
        let mut inputs = self.inputs.lock().await;
        self.snapshot_epoch
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut dependents = inputs.dependency_rechecks.remove(uri).unwrap_or_default();
        dependents.extend(self.dependents_of(uri).await);
        dependents.retain(|dependent| inputs.open.contains_key(dependent));
        // Closing an overlay changes importer inputs just like editing it.
        // Install barriers before releasing the input gate, not when the
        // asynchronous recheck eventually acquires a compiler slot.
        for dependent in &dependents {
            inputs.pending.entry(dependent.clone()).or_default();
        }
        if let Some(ready) = inputs.pending.remove(uri) {
            ready.notify_waiters();
        }
        if let Some(input) = inputs.remove(uri) {
            input.cancelled.send_replace(true);
        }
        let removed = {
            let mut documents = self.documents.write().await;
            let removed = documents.remove(uri);
            compact_dependency_map(&mut documents);
            removed
        };
        let mut owner = None;
        if let Some(mut doc) = removed {
            owner = doc.owner.take();
            if let Some(project) = &owner {
                let mut syntax = project.syntax.lock().unwrap();
                for path in &doc.dep_paths {
                    syntax.remove(path);
                }
            }
            let mut reverse = self.reverse_deps.write().await;
            for path in &doc.dep_paths {
                if let Some(set) = reverse.get_mut(path) {
                    set.remove(uri);
                    compact_dependency_set(set);
                    if set.is_empty() {
                        reverse.remove(path);
                    }
                }
            }
            compact_dependency_map(&mut reverse);
        }
        self.client
            .publish_diagnostics(uri.clone(), Vec::new(), None)
            .await;
        drop(inputs);
        if let Some(owner) = owner {
            // Discovery is not a document owner. Repopulate descriptors lazily
            // after close, without rechecking the remaining open documents.
            let mut exports = match owner.local_exports.lock() {
                Ok(exports) => exports,
                Err(poisoned) => poisoned.into_inner(),
            };
            *exports = Default::default();
            drop(exports);
            owner.prune_idle_syntax();
        }
        {
            let mut projects = self.projects.lock().await;
            let inputs = self.inputs.lock().await;
            projects
                .roots
                .retain(|root, _| inputs.open.values().any(|input| &input.root == root));
            compact_dependency_map(&mut projects.roots);
        }
        self.recheck(dependents).await;
        self.profile_state().await;
    }

    /// Convert Tangi diagnostics to LSP diagnostics.
    fn convert_diagnostics(
        source: &str,
        tangi_diagnostics: &[tangi_diag::Diagnostic],
    ) -> Vec<Diagnostic> {
        // Walk source once in byte order rather than rescanning its prefix for
        // each diagnostic endpoint. Preserve UTF-16 columns and offsets inside
        // a multi-byte character exactly as offset_to_position does.
        let mut offsets: Vec<_> = tangi_diagnostics
            .iter()
            .flat_map(|d| [d.span.start, d.span.end])
            .collect();
        offsets.sort_unstable();
        offsets.dedup();
        let mut positions = HashMap::with_capacity(offsets.len());
        let mut chars = source.char_indices().peekable();
        let mut position = Position::default();
        for offset in offsets {
            while let Some(&(index, ch)) = chars.peek() {
                if index >= offset {
                    break;
                }
                chars.next();
                if ch == '\n' {
                    position.line += 1;
                    position.character = 0;
                } else {
                    position.character += ch.len_utf16() as u32;
                }
            }
            positions.insert(offset, position);
        }
        tangi_diagnostics
            .iter()
            .map(|d| {
                let severity = match d.severity {
                    Severity::Error => DiagnosticSeverity::ERROR,
                    Severity::Warning => DiagnosticSeverity::WARNING,
                    Severity::Help => DiagnosticSeverity::HINT,
                };

                let range = Range::new(positions[&d.span.start], positions[&d.span.end]);

                Diagnostic {
                    range,
                    severity: Some(severity),
                    code: d.code.as_ref().map(|c| NumberOrString::String(c.clone())),
                    source: Some("tangi".to_string()),
                    message: if let Some(help) = &d.help {
                        format!("{}\nhelp: {help}", d.message)
                    } else {
                        d.message.clone()
                    },
                    related_information: None,
                    tags: None,
                    code_description: None,
                    data: None,
                }
            })
            .collect()
    }

    fn local_pipe_items(
        docs: &HashMap<Url, Document>,
        current_uri: &Url,
        prefix: &str,
        piped_type: Option<&str>,
    ) -> (Vec<CompletionItem>, Vec<CompletionItem>) {
        let mut matched: Vec<CompletionItem> = Vec::new();
        let mut unmatched: Vec<CompletionItem> = Vec::new();

        // Local bindings never need import edits.
        if let Some(doc) = docs.get(current_uri) {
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
                let compatible = if let Some(owner) = sym.owner_type.as_deref() {
                    if !sym.has_receiver
                        || piped_type.map(completion::base_type_name) != Some(owner)
                    {
                        continue;
                    }
                    true
                } else {
                    matches!(first_param, tangi_core::checker::Type::Var(_))
                        || piped_type.is_some_and(|pt| is_pipe_compatible_typed(first_param, pt))
                };

                let sort_prefix = if compatible { "0" } else { "1" };

                let item = CompletionItem {
                    label: sym.name.clone(),
                    kind: Some(CompletionItemKind::FUNCTION),
                    detail: Some(sym.detail.clone()),
                    insert_text: Some(sym.name.clone()),
                    insert_text_format: Some(InsertTextFormat::PLAIN_TEXT),
                    sort_text: Some(format!("{sort_prefix}{}", sym.name)),
                    ..Default::default()
                };

                if compatible {
                    matched.push(item);
                } else {
                    unmatched.push(item);
                }
            }
        }
        (matched, unmatched)
    }

    /// Generate pipe-aware completions.
    /// Only shows functions (not keywords/types/consts), ranked by first-param compatibility.
    fn pipe_completions(
        stdlib: &tangi_core::stdlib::StdlibRegistry,
        docs: &HashMap<Url, Document>,
        current_uri: &Url,
        prefix: &str,
        piped_type: Option<&str>,
    ) -> Vec<CompletionItem> {
        let (mut matched, mut unmatched) =
            Self::local_pipe_items(docs, current_uri, prefix, piped_type);

        // Bare dispatch prefers the receiver module, then the first global match.
        // If only the latter exists, spell out competing constructors so accepting
        // a suggestion never silently selects a different collection.
        let functions = stdlib.all_functions();
        let mut overloads = HashMap::new();
        if let Some(receiver) = piped_type.map(completion::base_type_name) {
            for f in functions.iter().filter(|f| f.name.starts_with(prefix)) {
                let (count, owned) = overloads.entry(f.name).or_insert((0usize, false));
                *count += 1;
                *owned |= receiver.eq_ignore_ascii_case(f.module);
            }
        }
        let compatible_receiver = |f: &&tangi_core::stdlib::StdlibFn| {
            piped_type.zip(f.params.first()).is_some_and(|(pt, first)| {
                completion::is_pipe_compatible(&stdlib_hover::format_type(first), pt)
            })
        };
        for f in functions
            .iter()
            .filter(compatible_receiver)
            .chain(functions.iter().filter(|f| !compatible_receiver(f)))
        {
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
            let qualify = matches!(overloads.get(f.name), Some((2.., false)));
            if qualify
                && (!compatible
                    || f.params
                        .first()
                        .zip(piped_type)
                        .is_some_and(|(first, pt)| !completion::accepts_array_elements(first, pt)))
            {
                continue;
            }
            let sort_prefix = if compatible { "0" } else { "1" };
            let ret = stdlib_hover::format_type(&f.return_type);
            let detail = format!(
                "(impl {}) ({}) -> {}",
                f.module,
                stdlib_hover::format_params(f),
                ret
            );
            let name = if qualify {
                format!("{}.{}", f.module, f.name)
            } else {
                f.name.to_owned()
            };

            let item = CompletionItem {
                label: name.clone(),
                kind: Some(CompletionItemKind::FUNCTION),
                detail: Some(detail),
                insert_text: Some(name),
                filter_text: qualify.then(|| f.name.to_owned()),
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
        let paths = tangi_core::resolve::TsconfigPaths::from_project_dir(&root);
        match tangi_core::environment::Config::load(&root) {
            Ok(Some(config)) => {
                let selected = config.select(&source_path).ok()?;
                let mut resolved = None;
                for environment in selected {
                    let path = tangi_core::resolve::classify_source_for(
                        source_dir,
                        specifier,
                        &paths,
                        &environment.effective_conditions(),
                        |candidate| {
                            candidate.is_file()
                                || Url::from_file_path(candidate)
                                    .is_ok_and(|uri| documents.contains_key(&uri))
                        },
                    )
                    .ok()?
                    .or_else(|| {
                        specifier
                            .starts_with('.')
                            .then(|| resolution::resolve_relative_import(specifier, source_dir))
                            .flatten()
                    })?;
                    let path = path.canonicalize().unwrap_or(path);
                    if resolved.as_ref().is_some_and(|previous| previous != &path) {
                        return None;
                    }
                    resolved = Some(path);
                }
                return resolved;
            }
            Err(_) => return None,
            Ok(None) => {}
        }
        if let tangi_core::resolve::ImportSource::Tangi(path) =
            tangi_core::resolve::classify_import_with(source_dir, specifier, &paths, |candidate| {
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
                tangi_core::resolve::workspace::resolve(source_dir, specifier)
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
        Self::resolve_import_location_inner(
            documents,
            source_uri,
            specifier,
            symbol_name,
            &mut HashSet::new(),
        )
    }

    fn resolve_import_location_inner(
        documents: &HashMap<Url, Document>,
        source_uri: &Url,
        specifier: &str,
        symbol_name: &str,
        visited: &mut HashSet<(Url, String)>,
    ) -> Option<Location> {
        let resolved_path = Self::resolve_editor_import(documents, source_uri, specifier)?;

        let target_uri = Url::from_file_path(&resolved_path).ok()?;
        if !visited.insert((target_uri.clone(), symbol_name.to_owned())) {
            return None;
        }
        if !resolved_path.extension().is_some_and(|ext| ext == "tg") {
            return None;
        }
        let disk;
        let source: &str = if let Some(doc) = documents.get(&target_uri) {
            &doc.content
        } else {
            disk = std::fs::read_to_string(&resolved_path).ok()?;
            &disk
        };
        // Match a declaration token, not an export-looking comment, string
        // or a longer name beginning with the same characters.
        use tangi_core::lexer::{Lexer, token::TokenKind};
        let tokens = Lexer::new(source).tokenize();
        for (index, pair) in tokens.windows(2).enumerate() {
            let modifiers = &tokens[..index];
            let exported = matches!(modifiers.last().map(|t| &t.kind), Some(TokenKind::Export))
                || matches!(modifiers, [.., export, modifier] if export.kind == TokenKind::Export && matches!(modifier.kind, TokenKind::Opaque | TokenKind::Async));
            if exported
                && matches!(
                    pair[0].kind,
                    TokenKind::Const
                        | TokenKind::Let
                        | TokenKind::Type
                        | TokenKind::Struct
                        | TokenKind::Enum
                        | TokenKind::Trait
                        | TokenKind::Fn
                )
                && matches!(&pair[1].kind, TokenKind::Identifier(name) if name == symbol_name)
            {
                let span = pair[1].span;
                return Some(Location {
                    uri: target_uri,
                    range: offset_to_range(source, span.start, span.end),
                });
            }
        }
        let (program, _) = Parser::parse_lossy(source);
        for item in &program.items {
            if let tangi_core::parser::ast::ItemKind::ReExport(export) = &item.kind
                && let Some(specifier) = export.specifiers.iter().find(|specifier| {
                    specifier.alias.as_deref().unwrap_or(&specifier.name) == symbol_name
                })
            {
                return Self::resolve_import_location_inner(
                    documents,
                    &target_uri,
                    &export.source,
                    &specifier.name,
                    visited,
                );
            }
        }
        None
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

/// Serve stdin/stdout, reporting an exit notification without a prior shutdown.
pub async fn run_lsp() -> std::io::Result<()> {
    let stdin = tokio::io::stdin();
    let stdout = tokio::io::stdout();

    let builder = LspService::build(TangiLsp::new);
    let builder = if std::env::var("TANGI_LSP_PROFILE").is_ok_and(|value| value == "1") {
        builder.custom_method("tangi/liveState", TangiLsp::live_state)
    } else {
        builder
    };
    let (service, socket) = builder.finish();
    let shutdown = Arc::clone(&service.inner().shutdown);
    // tower-lsp stops accepting requests on exit, but its transport still
    // waits for stdin EOF. Neovim keeps that pipe open until we exit.
    let exit = Arc::new(tokio::sync::Notify::new());
    let signal = Arc::clone(&exit);
    let service = service.map_request(move |request: tower_lsp::jsonrpc::Request| {
        if request.method() == "exit" && request.id().is_none() {
            signal.notify_one();
        }
        request
    });
    tokio::select! {
        () = Server::new(stdin, stdout, socket).serve(service) => Ok(()),
        () = exit.notified() => shutdown.get().copied()
            .ok_or_else(|| std::io::Error::other("LSP exit before shutdown")),
    }
}
