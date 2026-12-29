use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tangi_core::parser::{Parser, ast::ItemKind};
use tower_lsp::jsonrpc::{Error, Result};
use tower_lsp::lsp_types::{
    CodeAction, CodeActionKind, CodeActionOrCommand, CodeActionParams, CodeActionResponse,
    DocumentChanges, OneOf, OptionalVersionedTextDocumentIdentifier, RenameFilesParams,
    TextDocumentEdit, TextEdit, Url, WorkspaceEdit,
};

use super::{Document, TangiLsp, offset_to_range};

pub(super) struct Snapshot {
    pub docs: HashMap<Url, Document>,
    open: HashMap<Url, (Arc<str>, i32)>,
    project_epochs: Vec<(Arc<super::Project>, u64, u64)>,
}

struct CancelSnapshot(Arc<std::sync::atomic::AtomicBool>);

impl Drop for CancelSnapshot {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

fn snapshot_changed() -> Error {
    Error::invalid_params("Sources changed during workspace discovery; retry")
}

fn project_epochs_changed(epochs: &[(Arc<super::Project>, u64, u64)]) -> bool {
    epochs.iter().any(|(project, analysis, completion)| {
        project.epoch() != *analysis
            || project
                .completion_epoch
                .load(std::sync::atomic::Ordering::Relaxed)
                != *completion
    })
}

fn collect_sources(
    root: &Path,
    sources: &mut HashMap<Url, Arc<str>>,
    cancelled: &impl Fn() -> bool,
) -> std::io::Result<()> {
    for entry in std::fs::read_dir(root)? {
        if cancelled() {
            return Err(std::io::Error::other("workspace discovery cancelled"));
        }
        let entry = entry?;
        let kind = entry.file_type()?;
        let path = entry.path();
        if kind.is_dir() {
            if !matches!(
                entry.file_name().to_str(),
                Some("node_modules" | "target" | ".git" | ".jj" | "dist" | "build")
            ) {
                collect_sources(&path, sources, cancelled)?;
            }
        } else if kind.is_file() && path.extension().is_some_and(|ext| ext == "tg") {
            let uri = Url::from_file_path(&path)
                .map_err(|()| std::io::Error::other("invalid source path"))?;
            if let std::collections::hash_map::Entry::Vacant(entry) = sources.entry(uri) {
                entry.insert(Arc::from(std::fs::read_to_string(path)?));
            }
        }
    }
    Ok(())
}

impl TangiLsp {
    pub(super) async fn refactor_snapshot(&self) -> Result<Snapshot> {
        self.workspace_snapshot(true).await
    }

    pub(super) async fn reference_snapshot(&self) -> Result<Snapshot> {
        self.workspace_snapshot(false).await
    }

    fn discovery_roots(&self, inputs: &super::Inputs) -> Vec<PathBuf> {
        // A loose unsaved buffer does not establish a filesystem project.
        let mut roots: Vec<_> = inputs
            .open
            .iter()
            .filter(|(uri, input)| {
                uri.to_file_path().is_ok_and(|path| path.is_file())
                    || [
                        "package.json",
                        "tangi.jsonc",
                        "tangi.config.tg",
                        "tsconfig.json",
                    ]
                    .iter()
                    .any(|name| input.root.join(name).is_file())
            })
            .map(|(_, input)| input.root.clone())
            .collect();
        roots.extend(self.refactor_roots.get().into_iter().flatten().cloned());
        roots.sort();
        roots.dedup();
        roots
    }

    async fn workspace_snapshot(&self, require_clean_syntax: bool) -> Result<Snapshot> {
        let epoch = self
            .snapshot_epoch
            .load(std::sync::atomic::Ordering::Relaxed);
        // Initial watcher notifications can arrive during discovery. Rescan
        // once on project invalidation, never after overlay positions change.
        match self.scan_workspace(require_clean_syntax, epoch).await {
            Err(error)
                if error == snapshot_changed()
                    && self
                        .snapshot_epoch
                        .load(std::sync::atomic::Ordering::Relaxed)
                        == epoch =>
            {
                self.scan_workspace(require_clean_syntax, epoch).await
            }
            result => result,
        }
    }

    async fn scan_workspace(&self, require_clean_syntax: bool, epoch: u64) -> Result<Snapshot> {
        let permit = self
            .snapshot_worker
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| snapshot_changed())?;
        if self
            .snapshot_epoch
            .load(std::sync::atomic::Ordering::Relaxed)
            != epoch
        {
            return Err(snapshot_changed());
        }
        let cancellation = CancelSnapshot(Arc::default());
        let cancelled = cancellation.0.clone();
        let revision = self.snapshot_epoch.clone();
        let inputs = self.inputs.lock().await;
        let open: HashMap<_, _> = inputs
            .open
            .iter()
            .map(|(uri, input)| (uri.clone(), (input.source.clone(), input.version)))
            .collect();
        let mut project_epochs = HashMap::new();
        for input in inputs.open.values() {
            project_epochs
                .entry(Arc::as_ptr(&input.project) as usize)
                .or_insert_with(|| {
                    (
                        input.project.clone(),
                        input.project.epoch(),
                        input
                            .project
                            .completion_epoch
                            .load(std::sync::atomic::Ordering::Relaxed),
                    )
                });
        }
        let project_epochs: Vec<_> = project_epochs.into_values().collect();
        let roots = self.discovery_roots(&inputs);
        drop(inputs);
        let snapshot = tokio::task::spawn_blocking(move || {
            // The permit belongs to the worker, not its awaiting request. Dropping
            // a cancelled request cannot admit another worker before this exits.
            let _permit = permit;
            let cancelled = || {
                cancelled.load(std::sync::atomic::Ordering::Relaxed)
                    || revision.load(std::sync::atomic::Ordering::Relaxed) != epoch
                    || project_epochs_changed(&project_epochs)
            };
            let mut sources: HashMap<_, _> = open
                .iter()
                .map(|(uri, (source, _))| (uri.clone(), source.clone()))
                .collect();
            for root in roots {
                // Linked Bun packages can live outside the open package.
                let root = root
                    .ancestors()
                    .find(|ancestor| {
                        std::fs::read(ancestor.join("package.json"))
                            .ok()
                            .and_then(|bytes| {
                                serde_json::from_slice::<serde_json::Value>(&bytes).ok()
                            })
                            .is_some_and(|manifest| manifest.get("workspaces").is_some())
                    })
                    .unwrap_or(&root);
                if root.is_dir() {
                    collect_sources(root, &mut sources, &cancelled).map_err(|error| {
                        if cancelled() {
                            snapshot_changed()
                        } else {
                            Error::invalid_params(format!("Cannot read refactor sources: {error}"))
                        }
                    })?;
                }
            }
            let mut cache = None;
            let mut docs = HashMap::new();
            for (uri, source) in &sources {
                if cancelled() {
                    return Err(snapshot_changed());
                }
                if require_clean_syntax && !Parser::parse_lossy(source).1.is_empty() {
                    return Err(Error::invalid_params(
                        "Fix syntax errors before workspace refactoring",
                    ));
                }
                let version = open.get(uri).map_or(0, |(_, version)| *version);
                if let Some((doc, _)) =
                    Self::analyse_document(&mut cache, &sources, uri, source, version, cancelled)
                {
                    docs.insert(uri.clone(), doc);
                }
            }
            if cancelled() {
                return Err(snapshot_changed());
            }
            // Watched-file delivery can lag a request. Validate closed inputs
            // against bytes, not timestamps, before returning locations.
            for (uri, source) in &sources {
                if !open.contains_key(uri)
                    && uri
                        .to_file_path()
                        .ok()
                        .and_then(|path| std::fs::read_to_string(path).ok())
                        .as_deref()
                        != Some(source.as_ref())
                {
                    return Err(snapshot_changed());
                }
            }
            Ok(Snapshot {
                docs,
                open,
                project_epochs,
            })
        })
        .await
        .map_err(|_| Error::internal_error())??;
        let _inputs = self.inputs.lock().await;
        if self
            .snapshot_epoch
            .load(std::sync::atomic::Ordering::Relaxed)
            != epoch
            || project_epochs_changed(&snapshot.project_epochs)
        {
            return Err(snapshot_changed());
        }
        Ok(snapshot)
    }

    pub(super) async fn refactor_edit(
        &self,
        snapshot: Snapshot,
        changes: HashMap<Url, Vec<TextEdit>>,
    ) -> Result<Option<WorkspaceEdit>> {
        if changes.is_empty() {
            return Ok(None);
        }
        let open = tokio::task::spawn_blocking(move || {
            for (uri, doc) in snapshot.docs {
                if !snapshot.open.contains_key(&uri)
                    && uri
                        .to_file_path()
                        .ok()
                        .and_then(|path| std::fs::read_to_string(path).ok())
                        .as_deref()
                        != Some(doc.content.as_ref())
                {
                    return Err(Error::invalid_params(
                        "Sources changed during refactoring; retry",
                    ));
                }
            }
            Ok(snapshot.open)
        })
        .await
        .map_err(|_| Error::internal_error())??;
        let inputs = self.inputs.lock().await;
        if inputs.open.len() != open.len()
            || open.iter().any(|(uri, (source, version))| {
                inputs
                    .open
                    .get(uri)
                    .is_none_or(|input| input.version != *version || input.source != *source)
            })
        {
            return Err(Error::invalid_params(
                "Sources changed during refactoring; retry",
            ));
        }
        if self
            .code_action_support
            .get()
            .is_some_and(|support| support.document_changes)
        {
            return Ok(Some(WorkspaceEdit {
                document_changes: Some(DocumentChanges::Edits(
                    changes
                        .into_iter()
                        .map(|(uri, edits)| TextDocumentEdit {
                            text_document: OptionalVersionedTextDocumentIdentifier {
                                version: open.get(&uri).map(|(_, version)| *version),
                                uri,
                            },
                            edits: edits.into_iter().map(OneOf::Left).collect(),
                        })
                        .collect(),
                )),
                ..Default::default()
            }));
        }
        Ok(Some(WorkspaceEdit {
            changes: Some(changes),
            ..Default::default()
        }))
    }

    pub(super) async fn organize_imports(
        &self,
        params: &CodeActionParams,
    ) -> Result<Option<CodeActionResponse>> {
        let docs = self.documents.read().await;
        let uri = &params.text_document.uri;
        let Some(doc) = docs.get(uri) else {
            return Ok(None);
        };
        let (program, errors) = Parser::parse_lossy(&doc.content);
        if !errors.is_empty() {
            return Ok(None);
        }
        let mut edits = Vec::new();
        let mut group = Vec::new();
        for item in &program.items {
            if matches!(&item.kind, ItemKind::Import(import)
                if import.default_import.is_some()
                    || !import.specifiers.is_empty()
                    || !import.for_specifiers.is_empty())
            {
                if group
                    .last()
                    .is_some_and(|previous: &&tangi_core::parser::ast::Item| {
                        !doc.content[previous.span.end..item.span.start]
                            .chars()
                            .all(char::is_whitespace)
                    })
                {
                    sort_import_group(&doc.content, &group, &mut edits);
                    group.clear();
                }
                group.push(item);
            } else {
                sort_import_group(&doc.content, &group, &mut edits);
                group.clear();
            }
        }
        sort_import_group(&doc.content, &group, &mut edits);
        if edits.is_empty() {
            return Ok(None);
        }
        let edit = if self
            .code_action_support
            .get()
            .is_some_and(|support| support.document_changes)
        {
            WorkspaceEdit {
                document_changes: Some(DocumentChanges::Edits(vec![TextDocumentEdit {
                    text_document: OptionalVersionedTextDocumentIdentifier {
                        uri: uri.clone(),
                        version: Some(doc.version),
                    },
                    edits: edits.into_iter().map(OneOf::Left).collect(),
                }])),
                ..Default::default()
            }
        } else {
            WorkspaceEdit {
                changes: Some(HashMap::from([(uri.clone(), edits)])),
                ..Default::default()
            }
        };
        Ok(Some(vec![CodeActionOrCommand::CodeAction(CodeAction {
            title: "Organize imports".into(),
            kind: Some(CodeActionKind::SOURCE_ORGANIZE_IMPORTS),
            edit: Some(edit),
            ..Default::default()
        })]))
    }

    pub(super) async fn rename_files(
        &self,
        params: RenameFilesParams,
    ) -> Result<Option<WorkspaceEdit>> {
        let moves: Vec<(PathBuf, PathBuf)> = params
            .files
            .iter()
            .map(|file| {
                let old = Url::parse(&file.old_uri)
                    .ok()
                    .and_then(|uri| uri.to_file_path().ok());
                let new = Url::parse(&file.new_uri)
                    .ok()
                    .and_then(|uri| uri.to_file_path().ok());
                old.zip(new)
                    .ok_or_else(|| Error::invalid_params("File moves require file URIs"))
            })
            .collect::<Result<_>>()?;
        let moved = |path: &Path| {
            moves
                .iter()
                .find_map(|(old, new)| replace_path_prefix(path, old, new))
                .unwrap_or_else(|| path.to_owned())
        };
        let snapshot = self.refactor_snapshot().await?;
        let mut changes = HashMap::new();
        for (uri, doc) in &snapshot.docs {
            let Ok(path) = uri.to_file_path() else {
                continue;
            };
            let new_path = moved(&path);
            let Some(parent) = new_path.parent() else {
                continue;
            };
            let Some(program) = &doc.typed_program else {
                continue;
            };
            for item in &program.items {
                let source = match &item.kind {
                    ItemKind::Import(import) => &import.source,
                    ItemKind::ReExport(export) => &export.source,
                    _ => continue,
                };
                if !source.starts_with('.') {
                    continue;
                }
                let Some(target) = Self::resolve_editor_import(&snapshot.docs, uri, source) else {
                    validate_runtime_move(&path, parent, source, source, &moves, &snapshot.docs)?;
                    continue;
                };
                let new_target = moved(&target);
                let spelling = moved_import_spelling(
                    parent,
                    source,
                    &target,
                    &new_target,
                    &moves,
                    &snapshot.docs,
                )?;
                validate_runtime_move(&path, parent, source, &spelling, &moves, &snapshot.docs)?;
                if &spelling == source {
                    continue;
                }
                let text = &doc.content[item.span.start..item.span.end];
                let mut lexer = tangi_core::lexer::Lexer::new(text);
                loop {
                    let token = lexer.next_token();
                    if token.kind == tangi_core::lexer::token::TokenKind::Eof {
                        break;
                    }
                    if matches!(token.kind, tangi_core::lexer::token::TokenKind::String(_)) {
                        changes
                            .entry(uri.clone())
                            .or_insert_with(Vec::new)
                            .push(TextEdit::new(
                                offset_to_range(
                                    &doc.content,
                                    item.span.start + token.span.start,
                                    item.span.start + token.span.end,
                                ),
                                serde_json::to_string(&spelling)
                                    .map_err(|_| Error::internal_error())?,
                            ));
                        break;
                    }
                }
            }
        }
        self.refactor_edit(snapshot, changes).await
    }
}

fn validate_runtime_move(
    path: &Path,
    parent: &Path,
    source: &str,
    spelling: &str,
    moves: &[(PathBuf, PathBuf)],
    docs: &HashMap<Url, Document>,
) -> Result<()> {
    let exists = |path: &Path| {
        path.is_file() || Url::from_file_path(path).is_ok_and(|uri| docs.contains_key(&uri))
    };
    // Editor declaration resolution is not deployment resolution:
    // a new Tangi sibling can shadow an explicit JavaScript import.
    if let Some(runtime) = deployment_import(
        path.parent().ok_or_else(Error::internal_error)?,
        source,
        exists,
    ) {
        let expected = moves
            .iter()
            .find_map(|(old, new)| replace_path_prefix(&runtime, old, new))
            .unwrap_or(runtime);
        let actual = deployment_import(parent, spelling, |candidate| {
            let old = moves
                .iter()
                .find_map(|(old, new)| replace_path_prefix(candidate, new, old))
                .unwrap_or_else(|| candidate.to_owned());
            if old == candidate && moves.iter().any(|(old, _)| candidate.starts_with(old)) {
                return false;
            }
            exists(&old)
        });
        if actual.as_deref() != Some(expected.as_path()) {
            return Err(Error::invalid_params(
                "File move cannot preserve runtime module identity",
            ));
        }
    }
    Ok(())
}

// Match deployment's source-first lookup, including its ambiguity rejection.
fn deployment_import(
    parent: &Path,
    source: &str,
    mut exists: impl FnMut(&Path) -> bool,
) -> Option<PathBuf> {
    if [".tg", ".ts", ".tsx", ".mjs", ".cjs"]
        .iter()
        .any(|suffix| source.ends_with(suffix))
    {
        let path = normalized_path(&parent.join(source));
        return exists(&path).then_some(path);
    }
    let stem = source.strip_suffix(".js").unwrap_or(source);
    for extensions in [&["tg", "ts", "tsx"][..], &["js", "mjs", "cjs"][..]] {
        let mut found = None;
        for suffix in ["", "/index"] {
            for extension in extensions {
                let path = normalized_path(&parent.join(format!("{stem}{suffix}.{extension}")));
                if exists(&path) {
                    if found.is_some() {
                        return None;
                    }
                    found = Some(path);
                }
            }
        }
        if found.is_some() {
            return found;
        }
    }
    None
}

fn moved_import_spelling(
    parent: &Path,
    source: &str,
    target: &Path,
    destination: &Path,
    moves: &[(PathBuf, PathBuf)],
    docs: &HashMap<Url, Document>,
) -> Result<String> {
    // Validate every relative specifier: a moved directory can shadow a
    // stationary foreign target with a newly introduced Tangi index module.
    let resolve = |specifier: &str| {
        super::resolution::resolve_relative_import_with(specifier, parent, |candidate| {
            let candidate = normalized_path(candidate);
            let old = moves
                .iter()
                .find_map(|(old, new)| replace_path_prefix(&candidate, new, old))
                .unwrap_or_else(|| candidate.clone());
            if old == candidate && moves.iter().any(|(old, _)| candidate.starts_with(old)) {
                return false;
            }
            old.is_file() || Url::from_file_path(old).is_ok_and(|uri| docs.contains_key(&uri))
        })
        .as_deref()
        .map(normalized_path)
    };
    if resolve(source).as_deref() == Some(destination) {
        return Ok(source.to_owned());
    }
    let mut target_spelling = destination.to_owned();
    let runtime_extension = Path::new(source)
        .extension()
        .filter(|extension| matches!(extension.to_str(), Some("js" | "jsx" | "mjs" | "cjs")));
    if let Some(extension) = runtime_extension
        && destination.extension().is_some_and(|extension| {
            matches!(extension.to_str(), Some("ts" | "tsx" | "mts" | "cts"))
        })
    {
        target_spelling.set_extension("");
        if destination.file_name().is_some_and(|name| {
            let name = name.to_string_lossy();
            [".d.ts", ".d.mts", ".d.cts"]
                .iter()
                .any(|suffix| name.ends_with(suffix))
        }) {
            target_spelling.set_extension("");
        }
        target_spelling = target_spelling.with_added_extension(extension);
    } else {
        let suffix = [".d.ts", ".tg", ".ts", ".tsx"]
            .into_iter()
            .find(|suffix| target.to_string_lossy().ends_with(suffix));
        if let Some(suffix) = suffix
            && !source.ends_with(suffix)
        {
            target_spelling.set_extension("");
            if suffix == ".d.ts" {
                target_spelling.set_extension("");
            }
        }
    }
    let spelling = tangi_core::suggestions::relative_import_path(parent, &target_spelling)
        .ok_or_else(Error::internal_error)?;
    let resolved = resolve(&spelling);
    if resolved.as_deref() == Some(destination) {
        Ok(spelling)
    } else {
        tangi_core::suggestions::relative_import_path(parent, destination)
            .ok_or_else(Error::internal_error)
    }
}

fn replace_path_prefix(path: &Path, from: &Path, to: &Path) -> Option<PathBuf> {
    let tail = path.strip_prefix(from).ok()?;
    // Joining an empty tail appends a directory separator to an exact file.
    Some(if tail.as_os_str().is_empty() {
        to.to_owned()
    } else {
        to.join(tail)
    })
}

fn normalized_path(path: &Path) -> PathBuf {
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                result.pop();
            }
            component => result.push(component),
        }
    }
    result
}

fn sort_import_group(
    source: &str,
    group: &[&tangi_core::parser::ast::Item],
    edits: &mut Vec<TextEdit>,
) {
    if group.len() < 2 {
        return;
    }
    let mut sorted = group.to_vec();
    sorted.sort_by_key(|item| match &item.kind {
        ItemKind::Import(import) => import.source.as_str(),
        _ => "",
    });
    for (before, after) in group.iter().zip(sorted) {
        let original = &source[before.span.start..before.span.end];
        let replacement = &source[after.span.start..after.span.end];
        if original != replacement {
            edits.push(TextEdit::new(
                offset_to_range(source, before.span.start, before.span.end),
                replacement.to_owned(),
            ));
        }
    }
}

pub(super) fn workspace_capabilities() -> tower_lsp::lsp_types::WorkspaceServerCapabilities {
    use tower_lsp::lsp_types::{
        FileOperationFilter, FileOperationPattern, FileOperationRegistrationOptions,
        WorkspaceFileOperationsServerCapabilities, WorkspaceServerCapabilities,
    };
    WorkspaceServerCapabilities {
        file_operations: Some(WorkspaceFileOperationsServerCapabilities {
            will_rename: Some(FileOperationRegistrationOptions {
                filters: vec![FileOperationFilter {
                    scheme: Some("file".into()),
                    pattern: FileOperationPattern {
                        glob: "**/*".into(),
                        matches: None,
                        options: None,
                    },
                }],
            }),
            ..Default::default()
        }),
        ..Default::default()
    }
}

impl TangiLsp {
    pub(super) fn initialize_refactors(&self, params: &tower_lsp::lsp_types::InitializeParams) {
        let _ = self.refactor_roots.set(
            params
                .workspace_folders
                .iter()
                .flatten()
                .filter_map(|folder| folder.uri.to_file_path().ok())
                .collect(),
        );
    }
}

#[cfg(test)]
mod cancellation_tests {
    use super::*;

    #[test]
    fn cancelled_discovery_does_not_read_source_files() {
        let directory = tempfile::tempdir().unwrap();
        // Invalid UTF-8 would fail a source read with InvalidData. A cancelled
        // scan must stop before touching that file.
        std::fs::write(directory.path().join("unread.tg"), [0xff]).unwrap();
        let mut sources = HashMap::new();
        let error = collect_sources(directory.path(), &mut sources, &|| true).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::Other);
        assert!(sources.is_empty());
    }
}
