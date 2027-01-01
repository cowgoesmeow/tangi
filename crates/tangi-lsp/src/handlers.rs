use tower_lsp::LanguageServer;
use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::{
    CodeActionKind, CodeActionParams, CodeActionProviderCapability, CodeActionResponse,
    CompletionOptions, CompletionParams, CompletionResponse, DidChangeTextDocumentParams,
    DidCloseTextDocumentParams, DidOpenTextDocumentParams, DocumentFormattingParams,
    DocumentSymbolParams, DocumentSymbolResponse, GotoDefinitionParams, GotoDefinitionResponse,
    Hover, HoverParams, HoverProviderCapability, InitializeParams, InitializeResult,
    InitializedParams, Location, MessageType, OneOf, PrepareRenameResponse, ReferenceParams,
    RenameOptions, RenameParams, ServerCapabilities, ServerInfo, SignatureHelp,
    SignatureHelpOptions, SignatureHelpParams, SymbolInformation, TextDocumentPositionParams,
    TextDocumentSyncCapability, TextDocumentSyncKind, TextEdit, WorkDoneProgressOptions,
    WorkspaceEdit,
};

use super::rename::{for_each_symbol_site, resolve_def_span};
use super::{TangiLsp, offset_to_range, position_to_offset, word_at_offset};

#[tower_lsp::async_trait]
impl LanguageServer for TangiLsp {
    async fn initialize(&self, params: InitializeParams) -> Result<InitializeResult> {
        self.initialize_refactors(&params);
        let _ = self
            .code_action_support
            .set(super::code_actions::ClientSupport {
                document_changes: params
                    .capabilities
                    .workspace
                    .as_ref()
                    .and_then(|workspace| workspace.workspace_edit.as_ref())
                    .and_then(|edit| edit.document_changes)
                    == Some(true),
                disabled: params
                    .capabilities
                    .text_document
                    .as_ref()
                    .and_then(|document| document.code_action.as_ref())
                    .and_then(|action| action.disabled_support)
                    == Some(true),
            });
        let watch = params
            .capabilities
            .workspace
            .and_then(|workspace| workspace.did_change_watched_files);
        let mut watch_roots = Vec::new();
        for uri in params
            .workspace_folders
            .iter()
            .flatten()
            .map(|folder| &folder.uri)
            .chain(params.root_uri.iter())
            .filter(|_| watch.as_ref().and_then(|w| w.relative_pattern_support) == Some(true))
        {
            let Ok(path) = uri.to_file_path() else {
                continue;
            };
            // A package can be the editor root while its linked sources live in
            // siblings. Register at the Bun workspace root in that case.
            if let Some(root) = path
                .ancestors()
                .find(|dir| {
                    std::fs::read(dir.join("package.json"))
                        .ok()
                        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
                        .is_some_and(|manifest| manifest.get("workspaces").is_some())
                })
                .and_then(|root| tower_lsp::lsp_types::Url::from_file_path(root).ok())
                && !watch_roots.contains(&root)
            {
                watch_roots.push(root);
            }
        }
        {
            let mut projects = self.projects.lock().await;
            projects.watch_roots = watch_roots;
            projects.can_register = watch.and_then(|w| w.dynamic_registration) == Some(true);
        }
        Ok(InitializeResult {
            capabilities: ServerCapabilities {
                text_document_sync: Some(TextDocumentSyncCapability::Kind(
                    TextDocumentSyncKind::FULL,
                )),
                hover_provider: Some(HoverProviderCapability::Simple(true)),
                inlay_hint_provider: Some(OneOf::Left(true)),
                signature_help_provider: Some(SignatureHelpOptions {
                    trigger_characters: Some(vec!["(".into(), ",".into()]),
                    ..Default::default()
                }),
                completion_provider: Some(CompletionOptions {
                    trigger_characters: Some(vec![
                        ".".to_string(),
                        "|".to_string(),
                        ">".to_string(),
                        "\"".to_string(),
                        "/".to_string(),
                        "<".to_string(),
                        " ".to_string(),
                    ]),
                    resolve_provider: Some(false),
                    ..Default::default()
                }),
                definition_provider: Some(OneOf::Left(true)),
                references_provider: Some(OneOf::Left(true)),
                document_symbol_provider: Some(OneOf::Left(true)),
                code_action_provider: Some(CodeActionProviderCapability::Simple(true)),
                document_formatting_provider: Some(OneOf::Left(true)),
                rename_provider: Some(OneOf::Right(RenameOptions {
                    prepare_provider: Some(true),
                    work_done_progress_options: WorkDoneProgressOptions::default(),
                })),
                workspace: Some(super::refactor::workspace_capabilities()),
                ..Default::default()
            },
            server_info: Some(ServerInfo {
                name: "tangi-lsp".to_string(),
                version: Some(env!("CARGO_PKG_VERSION").to_string()),
            }),
        })
    }

    async fn initialized(&self, _: InitializedParams) {
        if self.projects.lock().await.can_register {
            let mut watchers = vec![
                serde_json::json!({"globPattern":"**/*.{tg,ts,tsx,mts,cts,json,jsonc}"}),
                serde_json::json!({"globPattern":"**/bun.{lock,lockb}"}),
            ];
            for root in &self.projects.lock().await.watch_roots {
                watchers.push(serde_json::json!({
                    "globPattern": {"baseUri":root, "pattern":"**/*.{tg,ts,tsx,mts,cts,json,jsonc,lock,lockb}"}
                }));
            }
            let registration = tower_lsp::lsp_types::Registration {
                id: "tangi-project-inputs".into(),
                method: "workspace/didChangeWatchedFiles".into(),
                register_options: Some(serde_json::json!({"watchers":watchers})),
            };
            let watching = self
                .client
                .register_capability(vec![registration])
                .await
                .is_ok();
            self.projects.lock().await.watching = watching;
            if !watching {
                self.client
                    .log_message(
                        MessageType::WARNING,
                        "File watching unavailable; dependencies will refresh on the next edit.",
                    )
                    .await;
            }
        }
        let version = env!("CARGO_PKG_VERSION");
        let exe_path = std::env::current_exe()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| "unknown".to_string());

        self.client
            .log_message(
                MessageType::INFO,
                format!("Tangi LSP initialized (v{version}, {exe_path})"),
            )
            .await;
    }

    async fn shutdown(&self) -> Result<()> {
        self.shutdown.get_or_init(|| ());
        let mut projects = self.projects.lock().await;
        let mut inputs = self.inputs.lock().await;
        self.snapshot_epoch
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        for input in inputs.open.values() {
            input.cancelled.send_replace(true);
        }
        for (_, ready) in inputs.pending.drain() {
            ready.notify_waiters();
        }
        inputs.open.clear();
        inputs.overlays = Default::default();
        inputs.dependency_rechecks.clear();
        self.documents.write().await.clear();
        self.reverse_deps.write().await.clear();
        projects.roots.clear();
        Ok(())
    }

    async fn did_open(&self, params: DidOpenTextDocumentParams) {
        let doc = params.text_document;
        self.edit_document(doc.uri, doc.text, doc.version, true)
            .await;
    }

    async fn did_change(&self, params: DidChangeTextDocumentParams) {
        let uri = params.text_document.uri;
        if let Some(change) = params.content_changes.into_iter().next_back() {
            self.edit_document(uri, change.text, params.text_document.version, false)
                .await;
        }
    }

    async fn did_close(&self, params: DidCloseTextDocumentParams) {
        let uri = params.text_document.uri;
        self.forget_document(&uri).await;
    }

    async fn did_change_watched_files(
        &self,
        params: tower_lsp::lsp_types::DidChangeWatchedFilesParams,
    ) {
        let projects = self.projects.lock().await.clone();
        let affected = self.watched_documents(&projects, params.changes).await;
        // Editors commonly report a dependency write immediately before a
        // foreground edit. Keep the pending barrier, but let that edit own the
        // refreshed analysis instead of starting a native program we will cancel.
        let candidates: Vec<_> = {
            let inputs = self.inputs.lock().await;
            affected
                .into_iter()
                .filter_map(|uri| {
                    inputs
                        .open
                        .get(&uri)
                        .map(|input| (uri, input.cancelled.subscribe()))
                })
                .collect()
        };
        if !candidates.is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        self.recheck(
            candidates
                .into_iter()
                .filter(|(_, cancelled)| !*cancelled.borrow())
                .map(|(uri, _)| uri),
        )
        .await;
    }

    // ── Hover ───────────────────────────────────────────────────

    async fn hover(&self, params: HoverParams) -> Result<Option<Hover>> {
        self.await_document(&params.text_document_position_params.text_document.uri)
            .await;
        self.handle_hover(params).await
    }

    async fn inlay_hint(
        &self,
        params: tower_lsp::lsp_types::InlayHintParams,
    ) -> Result<Option<Vec<tower_lsp::lsp_types::InlayHint>>> {
        self.await_document(&params.text_document.uri).await;
        let docs = self.documents.read().await;
        let Some(doc) = docs.get(&params.text_document.uri) else {
            return Ok(None);
        };
        Ok(doc
            .typed_program
            .as_ref()
            .map(|program| super::inlay::hints(&doc.content, program, params.range)))
    }

    async fn signature_help(&self, params: SignatureHelpParams) -> Result<Option<SignatureHelp>> {
        self.await_document(&params.text_document_position_params.text_document.uri)
            .await;
        self.handle_signature_help(params).await
    }

    // ── Completion ──────────────────────────────────────────────

    async fn completion(&self, params: CompletionParams) -> Result<Option<CompletionResponse>> {
        self.await_document(&params.text_document_position.text_document.uri)
            .await;
        self.handle_completion(params).await
    }

    // ── Go to Definition ────────────────────────────────────────

    async fn goto_definition(
        &self,
        params: GotoDefinitionParams,
    ) -> Result<Option<GotoDefinitionResponse>> {
        self.await_document(&params.text_document_position_params.text_document.uri)
            .await;
        self.handle_goto_definition(params).await
    }

    // ── Find References ─────────────────────────────────────────

    async fn references(&self, params: ReferenceParams) -> Result<Option<Vec<Location>>> {
        let uri = params.text_document_position.text_document.uri;
        self.await_document(&uri).await;
        let position = params.text_document_position.position;
        let include_decl = params.context.include_declaration;

        // Local bindings cannot acquire references in another module. Avoid
        // discovering the workspace for the common local-variable request.
        let open_docs = self.documents.read().await;
        let Some(doc) = open_docs.get(&uri) else {
            return Ok(None);
        };

        let offset = position_to_offset(&doc.content, position);
        let word = word_at_offset(&doc.content, offset);
        if word.is_empty() {
            return Ok(None);
        }

        let Some(def_span) = resolve_def_span(doc, offset, word) else {
            return Ok(None);
        };
        let method = super::rename::resolve_method(doc, offset, word).cloned();

        let local = method.is_none()
            && !doc.index.symbols.iter().any(|symbol| {
                symbol.start == def_span.start
                    && symbol.end == def_span.end
                    && (symbol.owner_type.is_some()
                        || symbol.detail.lines().any(|line| {
                            line.starts_with("export ") || line.starts_with("internal ")
                        })
                        || symbol.import_source.is_some())
            });
        let open_docs = if local {
            Some(open_docs)
        } else {
            drop(open_docs);
            None
        };
        let snapshot;
        let docs = if local {
            &**open_docs.as_ref().expect("local documents retained")
        } else {
            snapshot = self.reference_snapshot().await?;
            &snapshot.docs
        };
        // Discovery may await a worker while the initiating buffer changes.
        // Never apply a span resolved from the earlier published document.
        let Some(doc) = docs.get(&uri) else {
            return Ok(None);
        };
        let offset = position_to_offset(&doc.content, position);
        let word = word_at_offset(&doc.content, offset);
        let Some(def_span) = resolve_def_span(doc, offset, word) else {
            return Ok(None);
        };
        let method = super::rename::resolve_method(doc, offset, word).cloned();
        let mut locations = Vec::new();
        for_each_symbol_site(
            docs,
            &uri,
            def_span,
            method.as_ref(),
            include_decl,
            false,
            |site_uri, source, start, end| {
                locations.push(Location {
                    uri: site_uri.clone(),
                    range: offset_to_range(source, start, end),
                });
            },
        );

        if locations.is_empty() {
            Ok(None)
        } else {
            Ok(Some(locations))
        }
    }

    // ── Rename ──────────────────────────────────────────────────

    async fn prepare_rename(
        &self,
        params: TextDocumentPositionParams,
    ) -> Result<Option<PrepareRenameResponse>> {
        self.await_document(&params.text_document.uri).await;
        self.handle_prepare_rename(params).await
    }

    async fn rename(&self, params: RenameParams) -> Result<Option<WorkspaceEdit>> {
        self.await_document(&params.text_document_position.text_document.uri)
            .await;
        self.handle_rename(params).await
    }

    async fn will_rename_files(
        &self,
        params: tower_lsp::lsp_types::RenameFilesParams,
    ) -> Result<Option<WorkspaceEdit>> {
        self.rename_files(params).await
    }

    // ── Document Symbols ────────────────────────────────────────

    async fn document_symbol(
        &self,
        params: DocumentSymbolParams,
    ) -> Result<Option<DocumentSymbolResponse>> {
        let uri = params.text_document.uri;
        self.await_document(&uri).await;

        let docs = self.documents.read().await;
        let Some(doc) = docs.get(&uri) else {
            return Ok(None);
        };

        #[allow(deprecated)]
        let symbols: Vec<SymbolInformation> = doc
            .index
            .symbols
            .iter()
            .filter(|s| s.import_source.is_none()) // Skip imports in outline
            .map(|s| {
                let range = offset_to_range(&doc.content, s.start, s.end);
                SymbolInformation {
                    name: s.name.clone(),
                    kind: s.kind,
                    tags: None,
                    deprecated: None,
                    location: Location {
                        uri: uri.clone(),
                        range,
                    },
                    container_name: None,
                }
            })
            .collect();

        Ok(Some(DocumentSymbolResponse::Flat(symbols)))
    }

    // ── Code Actions ─────────────────────────────────────────

    async fn code_action(&self, params: CodeActionParams) -> Result<Option<CodeActionResponse>> {
        self.await_document(&params.text_document.uri).await;
        if params.context.only.as_ref().is_some_and(|kinds| {
            kinds.iter().any(|kind| {
                kind.as_str()
                    .starts_with(CodeActionKind::SOURCE_ORGANIZE_IMPORTS.as_str())
            })
        }) {
            return self.organize_imports(&params).await;
        }
        let builds = super::build_actions::actions(&params);
        let mut actions = self.handle_code_action(params).await?.unwrap_or_default();
        actions.extend(builds);
        Ok(Some(actions))
    }

    // ── Formatting ───────────────────────────────────────────────

    async fn formatting(&self, params: DocumentFormattingParams) -> Result<Option<Vec<TextEdit>>> {
        let uri = params.text_document.uri;
        self.await_document(&uri).await;
        let Some(source) = self
            .documents
            .read()
            .await
            .get(&uri)
            .map(|doc| doc.content.clone())
        else {
            return Ok(None);
        };
        let worker_source = source.clone();
        let Some(mut formatted) = tokio::task::spawn_blocking(move || {
            tangi_core::formatter::format(&worker_source).filter(|formatted| {
                same_tokens(&worker_source, formatted)
                    && tangi_core::formatter::format(formatted).as_ref() == Some(formatted)
            })
        })
        .await
        .map_err(|_| tower_lsp::jsonrpc::Error::internal_error())?
        else {
            return Ok(None);
        };
        if formatted == source.as_ref() {
            return Ok(None);
        }
        if source.contains("\r\n") {
            formatted = formatted.replace('\n', "\r\n");
        }
        if formatted == source.as_ref() {
            return Ok(None);
        }
        let inputs = self.inputs.lock().await;
        if inputs
            .open
            .get(&uri)
            .is_none_or(|input| !std::sync::Arc::ptr_eq(&input.source, &source))
        {
            return Err(tower_lsp::jsonrpc::Error::invalid_params(
                "Formatting input changed; retry",
            ));
        }
        Ok(Some(vec![TextEdit::new(
            tower_lsp::lsp_types::Range::new(Default::default(), end_position(&source)),
            formatted,
        )]))
    }
}

/// Editor edits must preserve every token, including comments. Only whitespace
/// and optional trailing list commas may change without manual review.
fn same_tokens(before: &str, after: &str) -> bool {
    use tangi_core::lexer::{Lexer, token::TokenKind};
    fn tokens(source: &str) -> impl Iterator<Item = &str> {
        let mut iter = Lexer::new(source)
            .tokenize_with_trivia()
            .into_iter()
            .filter(|t| t.kind != TokenKind::Whitespace)
            .peekable();
        std::iter::from_fn(move || {
            loop {
                let t = iter.next()?;
                if t.kind == TokenKind::Comma
                    && iter.peek().is_some_and(|next| {
                        matches!(
                            next.kind,
                            TokenKind::RightBrace
                                | TokenKind::RightBracket
                                | TokenKind::RightParen
                                | TokenKind::GreaterThan
                        )
                    })
                {
                    continue;
                }
                let text = &source[t.span.start..t.span.end];
                // The lexer includes the CR of CRLF in a line comment.
                return Some(if t.kind == TokenKind::Comment {
                    text.trim_end_matches('\r')
                } else {
                    text
                });
            }
        })
    }
    tokens(before).eq(tokens(after))
}

/// Position pointing at the end of `content`, covering any trailing newline.
///
/// `str::lines()` discards the empty segment after a final `\n`, so ranges
/// built from it stop one newline short and leave stray trailing blank lines
/// behind. This counts `\n`s directly and measures the tail in UTF-16 code
/// units, as required by the LSP spec.
pub(crate) fn end_position(content: &str) -> tower_lsp::lsp_types::Position {
    let line = content.bytes().filter(|&b| b == b'\n').count() as u32;
    let last_line_start = content.rfind('\n').map_or(0, |i| i + 1);
    let character = content[last_line_start..].encode_utf16().count() as u32;
    tower_lsp::lsp_types::Position::new(line, character)
}

#[cfg(test)]
mod navigation_tests {
    use super::*;
    use tower_lsp::lsp_types::Url;

    #[tokio::test]
    async fn references_find_closed_importers_despite_unrelated_syntax_errors() {
        let directory = tempfile::tempdir().unwrap();
        let definition = directory.path().join("definition.tg");
        let importer = directory.path().join("consumer.tg");
        let source = "export fn identity(value: number): number { value }\n";
        std::fs::write(&definition, source).unwrap();
        std::fs::write(
            &importer,
            "import { identity as local } from \"./definition\"\nconst result = local(1)\n",
        )
        .unwrap();
        std::fs::write(directory.path().join("broken.tg"), "const broken = (1 +)").unwrap();
        let uri = Url::from_file_path(&definition).unwrap();
        let mut client = None;
        let (_service, _socket) = tower_lsp::LspService::new(|value| {
            client = Some(value.clone());
            TangiLsp::new(value)
        });
        let server = TangiLsp::new(client.unwrap());
        server
            .refactor_roots
            .set(vec![directory.path().to_path_buf()])
            .unwrap();
        let sources =
            std::collections::HashMap::from([(uri.clone(), std::sync::Arc::<str>::from(source))]);
        let (document, _) =
            TangiLsp::analyse_document(&mut None, &sources, &uri, &sources[&uri], 1, || false)
                .unwrap();
        server.documents.write().await.insert(uri.clone(), document);
        let references = server
            .references(
                serde_json::from_value(serde_json::json!({
                    "textDocument": {"uri": uri}, "position": {"line": 0, "character": 12},
                    "context": {"includeDeclaration": false}
                }))
                .unwrap(),
            )
            .await
            .unwrap()
            .unwrap();
        let consumer = Url::from_file_path(importer).unwrap();
        assert!(
            references
                .iter()
                .any(|site| site.uri == consumer && site.range.start.line == 1)
        );
        assert!(!references.iter().any(|site| site.uri == uri));
        assert!(
            server.refactor_snapshot().await.is_err(),
            "write refactors must still reject broken syntax"
        );
    }
}
