use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

use tangi_core::checker::Type;
use tangi_core::parser::ast::{ExprKind, ItemKind, TypedExpr};
use tangi_core::suggestions::{self, relative_import_path};
use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::{
    CodeAction, CodeActionKind, CodeActionOrCommand, CodeActionParams, CodeActionResponse,
    Diagnostic, DocumentChanges, NumberOrString, OneOf, OptionalVersionedTextDocumentIdentifier,
    TextDocumentEdit, TextEdit, Url, WorkspaceEdit,
};

use super::{Document, TangiLsp, offset_to_range, position_to_offset};

#[derive(Clone, Copy, Default)]
pub(super) struct ClientSupport {
    pub document_changes: bool,
    pub disabled: bool,
}

impl ClientSupport {
    fn adapt(self, actions: &mut Vec<CodeActionOrCommand>) {
        actions.retain_mut(|candidate| {
            let CodeActionOrCommand::CodeAction(candidate) = candidate else {
                return true;
            };
            if candidate.disabled.is_some() && !self.disabled {
                return false;
            }
            if !self.document_changes
                && let Some(edit) = &mut candidate.edit
                && let Some(DocumentChanges::Edits(changes)) = edit.document_changes.take()
            {
                edit.changes = Some(
                    changes
                        .into_iter()
                        .map(|change| {
                            (
                                change.text_document.uri,
                                change
                                    .edits
                                    .into_iter()
                                    .filter_map(|edit| match edit {
                                        OneOf::Left(edit) => Some(edit),
                                        OneOf::Right(_) => None,
                                    })
                                    .collect(),
                            )
                        })
                        .collect(),
                );
            }
            true
        });
    }
}

fn string_pattern(value: &str) -> String {
    let mut pattern = String::with_capacity(value.len() + 2);
    pattern.push('"');
    for ch in value.chars() {
        match ch {
            '"' | '\\' | '\n' | '\r' | '\t' => pattern.extend(ch.escape_debug()),
            // Tangi supports Unicode escapes, not JSON's \b and \f.
            ch if ch.is_control() => pattern.extend(ch.escape_unicode()),
            _ => pattern.push(ch),
        }
    }
    pattern.push('"');
    pattern
}

fn diagnostic_key(diagnostic: &Diagnostic) -> u64 {
    let mut hash = DefaultHasher::new();
    let start = diagnostic.range.start;
    let end = diagnostic.range.end;
    (start.line, start.character, end.line, end.character).hash(&mut hash);
    diagnostic.code.hash(&mut hash);
    diagnostic.message.hash(&mut hash);
    hash.finish()
}

pub(super) fn diagnostic_keys(diagnostics: &[Diagnostic]) -> Box<[u64]> {
    let mut keys: Box<[_]> = diagnostics.iter().map(diagnostic_key).collect();
    keys.sort_unstable();
    keys
}

fn visible_export_path(uri: &Url, target: &Url, other: &Document, name: &str) -> Option<String> {
    if target == uri || !other.value_exports.iter().any(|export| export == name) {
        return None;
    }
    let from = uri.to_file_path().ok()?;
    let to = target.to_file_path().ok()?;
    let same_package = tangi_core::resolve::workspace::same_package(&from, &to);
    let program = other.typed_program.as_ref()?;
    if !super::completion::workspace::exported_names(program, same_package)
        .iter()
        .any(|(export, _)| export == name)
    {
        return None;
    }
    relative_import_path(from.parent()?, &to)
}

fn applicable_diagnostic(
    doc: &Document,
    params: &CodeActionParams,
    diagnostic: &Diagnostic,
) -> bool {
    diagnostic.range.end >= params.range.start
        && diagnostic.range.start <= params.range.end
        && doc
            .action_diagnostics
            .binary_search(&diagnostic_key(diagnostic))
            .is_ok()
}

impl TangiLsp {
    #[allow(clippy::too_many_lines)]
    pub(super) async fn handle_code_action(
        &self,
        params: CodeActionParams,
    ) -> Result<Option<CodeActionResponse>> {
        let requested = |kind: &CodeActionKind| {
            params.context.only.as_ref().is_none_or(|kinds| {
                kinds
                    .iter()
                    .any(|parent| kind.as_str().starts_with(parent.as_str()))
            })
        };
        let quickfix = requested(&CodeActionKind::QUICKFIX);
        let annotation = requested(&CodeActionKind::REFACTOR_REWRITE);
        if !quickfix && !annotation {
            return Ok(None);
        }
        let docs = self.documents.read().await;
        let uri = &params.text_document.uri;
        let Some(doc) = docs.get(uri) else {
            return Ok(None);
        };
        // A request carrying old diagnostics must not produce unrelated edits
        // against a newer buffer, even if a refactor would otherwise be available.
        if params
            .context
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.source.as_deref() == Some("tangi"))
            .any(|diagnostic| {
                doc.action_diagnostics
                    .binary_search(&diagnostic_key(diagnostic))
                    .is_err()
            })
        {
            return Ok(None);
        }
        let mut actions = Vec::new();
        let mut relevant = std::collections::HashSet::from([uri.clone()]);
        if annotation && let Some(program) = &doc.typed_program {
            annotation_actions(uri, doc, program, params.range, &mut actions);
        }
        for diagnostic in &params.context.diagnostics {
            if !quickfix {
                break;
            }
            if !applicable_diagnostic(doc, &params, diagnostic) {
                continue;
            }
            let start = position_to_offset(&doc.content, diagnostic.range.start);
            let end = position_to_offset(&doc.content, diagnostic.range.end);
            let span = tangi_core::lexer::span::Span::new(start, end, 1, 1);
            let message = suggestions::diagnostic_message(&diagnostic.message);
            if let Some(action) = shared_action(uri, doc, diagnostic, span) {
                actions.push(action);
            }
            declaration_action(uri, doc, diagnostic, start, end, &mut actions);
            for (name_end, qualified) in variant_qualifications(&doc.content, start, end, message) {
                actions.push(action(
                    uri,
                    doc,
                    diagnostic,
                    &format!("Use `{qualified}`"),
                    start,
                    name_end,
                    qualified,
                ));
            }
            let Some(program) = &doc.typed_program else {
                continue;
            };
            if message.starts_with("unused import `") {
                for item in &program.items {
                    let ItemKind::Import(import) = &item.kind else {
                        continue;
                    };
                    let Some(spec) = import.specifiers.iter().find(|spec| {
                        spec.span.start == start
                            && spec.span.end == end
                            && message.starts_with(&format!(
                                "unused import `{}`",
                                spec.alias.as_ref().unwrap_or(&spec.name)
                            ))
                    }) else {
                        continue;
                    };
                    if !doc.references.find_references(spec.span).is_empty() {
                        continue;
                    }
                    let mut spans: Vec<_> = import
                        .specifiers
                        .iter()
                        .map(|s| s.span)
                        .chain(import.for_specifiers.iter().map(|s| s.span))
                        .collect();
                    spans.sort_by_key(|s| s.start);
                    let index = spans.iter().position(|s| *s == spec.span).unwrap();
                    let removal = if spans.len() == 1 && import.default_import.is_none() {
                        (!contains_comment(&doc.content[item.span.start..item.span.end]))
                            .then_some((item.span.start, item.span.end))
                    } else if let Some(next) = spans.get(index + 1) {
                        clean_separator(&doc.content, spec.span.end, next.start)
                            .then_some((spec.span.start, next.start))
                    } else if index > 0 {
                        clean_separator(&doc.content, spans[index - 1].end, spec.span.start)
                            .then_some((spans[index - 1].end, spec.span.end))
                    } else {
                        None
                    };
                    if let Some((a, b)) = removal {
                        if contains_comment(&doc.content[a..b]) {
                            continue;
                        }
                        actions.push(action(
                            uri,
                            doc,
                            diagnostic,
                            "Remove unused import",
                            a,
                            b,
                            String::new(),
                        ));
                    }
                }
            } else if message.contains("is not defined") {
                let Some(name) = doc.content.get(start..end) else {
                    continue;
                };
                if message.lines().next() != Some(format!("`{name}` is not defined").as_str())
                    || doc.references.definition_at_offset(start).is_some()
                {
                    continue;
                }
                method_call_actions(uri, doc, program, diagnostic, start, name, &mut actions);
                for (target, other) in &*docs {
                    let Some(path) = visible_export_path(uri, target, other, name) else {
                        continue;
                    };
                    if let Some(suggestion) = suggestions::suggest(
                        &doc.content,
                        span,
                        message.lines().next().unwrap_or_default(),
                        &[path],
                    ) && let Some(edit) = suggestion.edit
                    {
                        relevant.insert(target.clone());
                        actions.push(action(
                            uri,
                            doc,
                            diagnostic,
                            &suggestion.title,
                            edit.start,
                            edit.end,
                            edit.replacement,
                        ));
                    }
                }
            } else if message.starts_with("non-exhaustive match") {
                match_actions(&docs, uri, doc, diagnostic, &mut actions);
            } else if message.contains("expected") && message.contains("found") {
                for item in &program.items {
                    let Some((annotation, ty)) = correction_target(item, start, end, message)
                    else {
                        continue;
                    };
                    let Some(replacement) = annotation_type(ty, 0) else {
                        continue;
                    };
                    let current = doc.content[annotation.start..annotation.end].trim_end();
                    if current == replacement || contains_comment(current) {
                        continue;
                    }
                    actions.push(action(
                        uri,
                        doc,
                        diagnostic,
                        &format!("Change type to `{replacement}`"),
                        annotation.start,
                        annotation.start + current.len(),
                        replacement,
                    ));
                }
            }
        }
        if actions.is_empty() {
            return Ok(None);
        }
        let source = doc.content.clone();

        let version = doc.version;
        let overlays = docs
            .iter()
            .map(|(uri, doc)| (uri.clone(), doc.content.clone()))
            .collect();
        include_action_dependencies(&docs, &mut relevant);
        let uri = uri.clone();
        let dependency_snapshots: HashMap<_, _> = docs
            .iter()
            .filter(|(uri, _)| relevant.contains(*uri))
            .map(|(uri, doc)| (uri.clone(), (doc.version, doc.content.clone())))
            .collect();
        drop(docs);
        let check_uri = uri.clone();
        let mut actions = tokio::task::spawn_blocking(move || {
            validated_actions(actions, &source, version, &overlays, &check_uri)
        })
        .await
        .map_err(|_| tower_lsp::jsonrpc::Error::internal_error())?;
        self.code_action_support
            .get()
            .copied()
            .unwrap_or_default()
            .adapt(&mut actions);
        if !self
            .action_inputs_current(&relevant, &dependency_snapshots)
            .await
        {
            return Ok(None);
        }
        Ok((!actions.is_empty()).then_some(actions))
    }

    async fn action_inputs_current(
        &self,
        relevant: &std::collections::HashSet<Url>,
        dependency_snapshots: &HashMap<Url, (i32, std::sync::Arc<str>)>,
    ) -> bool {
        // Match accepted inputs as well as published analyses. Hold the input
        // gate through the document check so a pending edit cannot slip between.
        let inputs = self.inputs.lock().await;
        if relevant.iter().any(|uri| {
            inputs.pending.contains_key(uri)
                || match (dependency_snapshots.get(uri), inputs.open.get(uri)) {
                    (Some((version, content)), Some(input)) => {
                        input.version != *version || !std::sync::Arc::ptr_eq(&input.source, content)
                    }
                    (None, None) => false,
                    _ => true,
                }
        }) {
            return false;
        }
        let current = self.documents.read().await;
        !relevant.iter().any(
            |uri| match (dependency_snapshots.get(uri), current.get(uri)) {
                (Some((version, content)), Some(doc)) => {
                    doc.version != *version || !std::sync::Arc::ptr_eq(&doc.content, content)
                }
                (None, None) => false,
                _ => true,
            },
        )
    }
}

fn include_action_dependencies(
    docs: &HashMap<Url, Document>,
    relevant: &mut std::collections::HashSet<Url>,
) {
    // Imports introduced by an action are dependencies too. Include their
    // closure, but do not let an unrelated project's analysis block edits.
    let mut queue: Vec<_> = relevant.iter().cloned().collect();
    while let Some(dependency) = queue.pop() {
        if let Some(document) = docs.get(&dependency) {
            for path in &document.dep_paths {
                if let Ok(dependency) = Url::from_file_path(path)
                    && relevant.insert(dependency.clone())
                {
                    queue.push(dependency);
                }
            }
        }
    }
}

fn declaration_action(
    uri: &Url,
    doc: &Document,
    diagnostic: &Diagnostic,
    start: usize,
    end: usize,
    actions: &mut Vec<CodeActionOrCommand>,
) {
    use tangi_core::lexer::{Lexer, token::TokenKind};
    let tokens = Lexer::new(&doc.content).tokenize();
    for (index, token) in tokens.iter().enumerate() {
        let is_impl = token.kind == TokenKind::For;
        let is_type = token.kind == TokenKind::Type;
        if !is_impl && !is_type {
            continue;
        }
        let Some(brace) = tokens[index + 1..].iter().find(|next| {
            matches!(
                next.kind,
                TokenKind::LeftBrace | TokenKind::Eof | TokenKind::Semicolon
            )
        }) else {
            continue;
        };
        let declaration_end = tokens[index + 1..]
            .iter()
            .find(|next| next.kind == TokenKind::RightBrace)
            .map_or(brace.span.end, |next| next.span.end);
        if brace.kind != TokenKind::LeftBrace || start > declaration_end || end < token.span.start {
            continue;
        }
        let header = &doc.content[token.span.start..brace.span.start];
        if contains_comment(header) {
            continue;
        }
        if is_impl && !header.contains(':') && diagnostic.message.contains("impl") {
            actions.push(action(
                uri,
                doc,
                diagnostic,
                "Replace inherent `for` with `impl`",
                token.span.start,
                token.span.end,
                "impl".into(),
            ));
        } else if is_type
            && diagnostic.message.contains("struct")
            && let Some(equal) = header.rfind('=')
        {
            let name = header["type".len()..equal].trim();
            actions.push(action(
                uri,
                doc,
                diagnostic,
                "Replace nominal declaration with `struct`",
                token.span.start,
                brace.span.start,
                format!("struct {name} "),
            ));
        }
    }
}

fn method_call_actions(
    uri: &Url,
    doc: &Document,
    program: &tangi_core::parser::ast::TypedProgram,
    diagnostic: &Diagnostic,
    start: usize,
    name: &str,
    actions: &mut Vec<CodeActionOrCommand>,
) {
    use tangi_core::parser::ast::Arg;
    let syntax = tangi_core::parser::Parser::parse_lossy(&doc.content).0;
    tangi_core::walk::walk_program(&syntax, &mut |expr| {
        let ExprKind::Call { callee, args, .. } = &expr.kind else {
            return;
        };
        if callee.span.start != start
            || !matches!(&callee.kind, ExprKind::Identifier(ident) if ident == name)
        {
            return;
        }
        let Some(Arg::Positional(receiver)) = args.first() else {
            return;
        };
        let mut receiver_type = None;
        tangi_core::walk::walk_program(program, &mut |typed| {
            if typed.span == receiver.span
                && !matches!(typed.ty.as_ref(), Type::Unknown | Type::Error)
            {
                receiver_type = Some(super::completion::type_base_name(&typed.ty).to_owned());
            }
        });
        let owner = receiver_type.as_deref().or_else(|| match &receiver.kind {
            ExprKind::Identifier(name) => doc
                .type_map
                .get(name)
                .map(|ty| super::completion::base_type_name(ty)),
            _ => None,
        });
        let Some(owner) = owner else { return };
        let mut candidates = doc.index.symbols.iter().filter(|symbol| {
            symbol.name == name
                && symbol.has_receiver
                && symbol.owner_type.as_deref() == Some(owner)
        });
        if candidates.next().is_none() || candidates.next().is_some() {
            return;
        }
        let Some(receiver_text) = doc.content.get(receiver.span.start..receiver.span.end) else {
            return;
        };
        let Some(call_text) = doc.content.get(callee.span.end..expr.span.end) else {
            return;
        };
        if contains_comment(call_text) {
            return;
        }
        let tail = if let Some(next) = args.get(1) {
            let next = match next {
                Arg::Positional(value) => value.span.start,
                Arg::Named { .. } => return,
            };
            doc.content
                .get(next..expr.span.end.saturating_sub(1))
                .unwrap_or("")
        } else {
            ""
        };
        let receiver_text = if matches!(
            receiver.kind,
            ExprKind::Identifier(_) | ExprKind::Member { .. } | ExprKind::Call { .. }
        ) {
            receiver_text.to_owned()
        } else {
            format!("({receiver_text})")
        };
        actions.push(action(
            uri,
            doc,
            diagnostic,
            &format!("Use `{receiver_text}.{name}(…)`"),
            expr.span.start,
            expr.span.end,
            format!("{receiver_text}.{name}({tail})"),
        ));
    });
}

// Only emit surface types whose spelling and inference semantics are known.
// In particular, do not freeze polymorphic variables or expose foreign/internal names.
fn annotation_type(ty: &Type, depth: usize) -> Option<String> {
    if depth > 16 {
        return None;
    }
    Some(match ty {
        Type::Number => "number".into(),
        Type::String => "string".into(),
        Type::Bool => "boolean".into(),
        Type::NumberLiteral(_) | Type::StringLiteral(_) | Type::BoolLiteral(_) => ty.to_string(),
        Type::Unit => "()".into(),
        Type::Array(inner) => format!("Array<{}>", annotation_type(inner, depth + 1)?),
        Type::Promise(inner) => format!("Promise<{}>", annotation_type(inner, depth + 1)?),
        Type::Map { key, value } => format!(
            "Map<{}, {}>",
            annotation_type(key, depth + 1)?,
            annotation_type(value, depth + 1)?
        ),
        Type::Set { element } => format!("Set<{}>", annotation_type(element, depth + 1)?),
        Type::Tuple(items) => format!(
            "({})",
            items
                .iter()
                .map(|ty| annotation_type(ty, depth + 1))
                .collect::<Option<Vec<_>>>()?
                .join(", ")
        ),
        _ => return None,
    })
}

fn annotation_actions(
    uri: &Url,
    doc: &Document,
    program: &tangi_core::parser::ast::TypedProgram,
    range: tower_lsp::lsp_types::Range,
    actions: &mut Vec<CodeActionOrCommand>,
) {
    use tangi_core::lexer::{Lexer, token::TokenKind};
    use tangi_core::parser::ast::ConstBinding;
    let start = position_to_offset(&doc.content, range.start);
    let end = position_to_offset(&doc.content, range.end);
    for item in &program.items {
        let ItemKind::Const(decl) = &item.kind else {
            continue;
        };
        let ConstBinding::Name(name) = &decl.binding else {
            continue;
        };
        let item_end =
            item.span.start + doc.content[item.span.start..item.span.end].trim_end().len();
        let outside = if start == end {
            start < item.span.start || start >= item_end
        } else {
            start >= item_end || end <= item.span.start
        };
        if decl.type_ann.is_some() || outside {
            continue;
        }
        let Some(ty) = annotation_type(&decl.value.ty, 0) else {
            continue;
        };
        let Some(prefix) = doc.content.get(item.span.start..decl.value.span.start) else {
            continue;
        };
        let mut lexer = Lexer::new(prefix);
        let mut binding_end = None;
        loop {
            let token = lexer.next_token();
            if token.kind == TokenKind::Eof {
                break;
            }
            if prefix.get(token.span.start..token.span.end) == Some(name.as_str()) {
                binding_end = Some(item.span.start + token.span.end);
                break;
            }
        }
        let Some(offset) = binding_end else { continue };
        let CodeActionOrCommand::CodeAction(mut candidate) = action(
            uri,
            doc,
            &Diagnostic::default(),
            "Add inferred type annotation",
            offset,
            offset,
            format!(": {ty}"),
        ) else {
            continue;
        };
        candidate.kind = Some(CodeActionKind::REFACTOR_REWRITE);
        candidate.diagnostics = None;
        actions.push(CodeActionOrCommand::CodeAction(candidate));
    }
}

fn shared_action(
    uri: &Url,
    doc: &Document,
    diagnostic: &Diagnostic,
    span: tangi_core::lexer::span::Span,
) -> Option<CodeActionOrCommand> {
    let suggestion = suggestions::suggest(&doc.content, span, &diagnostic.message, &[])?;
    if let Some(edit) = suggestion.edit {
        return Some(action(
            uri,
            doc,
            diagnostic,
            &suggestion.title,
            edit.start,
            edit.end,
            edit.replacement,
        ));
    }
    Some(CodeActionOrCommand::CodeAction(CodeAction {
        title: suggestion.title,
        kind: Some(CodeActionKind::QUICKFIX),
        diagnostics: Some(vec![diagnostic.clone()]),
        disabled: suggestion
            .reason
            .map(|reason| tower_lsp::lsp_types::CodeActionDisabled { reason }),
        ..Default::default()
    }))
}

fn action_edits(candidate: &CodeAction, source: &str) -> Option<Vec<suggestions::Edit>> {
    let DocumentChanges::Edits(changes) = candidate.edit.as_ref()?.document_changes.as_ref()?
    else {
        return None;
    };
    let [change] = changes.as_slice() else {
        return None;
    };
    change
        .edits
        .iter()
        .map(|edit| {
            let OneOf::Left(edit) = edit else { return None };
            let start = position_to_offset(source, edit.range.start);
            let end = position_to_offset(source, edit.range.end);
            Some(suggestions::Edit {
                start,
                end,
                expected: source.get(start..end)?.into(),
                replacement: edit.new_text.clone(),
            })
        })
        .collect()
}

fn validated_actions(
    mut actions: Vec<CodeActionOrCommand>,
    source: &std::sync::Arc<str>,
    version: i32,
    overlays: &HashMap<Url, std::sync::Arc<str>>,
    uri: &Url,
) -> Vec<CodeActionOrCommand> {
    let mut compiler = None;
    let Some((checked_doc, baseline)) =
        TangiLsp::analyse_document(&mut compiler, overlays, uri, source, version, || false)
    else {
        return Vec::new();
    };
    actions.retain_mut(|candidate| {
        let CodeActionOrCommand::CodeAction(candidate) = candidate else {
            return false;
        };
        let annotation = candidate.kind == Some(CodeActionKind::REFACTOR_REWRITE)
            && candidate.diagnostics.is_none();
        let public_return = candidate.diagnostics.as_ref().is_some_and(|targets| {
            targets
                .iter()
                .any(|target| target.code == Some(NumberOrString::String("W012".into())))
        });
        if !annotation
            && !candidate.diagnostics.as_ref().is_some_and(|targets| {
                !targets.is_empty()
                    && targets.iter().all(|target| {
                        baseline.iter().any(|current| {
                            current.range == target.range
                                && current.code == target.code
                                && current.message == target.message
                                && current.severity == target.severity
                        })
                    })
            })
        {
            return false;
        }
        if candidate.disabled.is_some() {
            return true;
        }
        let Some(edits) = action_edits(candidate, source) else {
            return false;
        };
        // Rechecking alone can accept a specialization of an empty collection.
        // Validate only the annotation the checker actually inferred.
        if public_return && !candidate.diagnostics.iter().flatten().any(|target| {
            let start = position_to_offset(source, target.range.start);
            let end = position_to_offset(source, target.range.end);
            let span = tangi_core::lexer::span::Span::new(start, end, 1, 1);
            suggestions::suggest(source, span, &target.message, &[])
                .and_then(|suggestion| suggestion.edit)
                .is_some_and(|expected| edits.as_slice() == [expected])
        }) {
            candidate.edit = None;
            candidate.disabled = Some(tower_lsp::lsp_types::CodeActionDisabled {
                reason: "The proposed edit differs from the inferred annotation and potentially changes checked expression types or public overloads.".into(),
            });
            return true;
        }
        if annotation
            && checked_doc.typed_program.as_ref().is_none_or(|program| {
                !program.items.iter().any(|item| {
                    edits
                        .iter()
                        .all(|edit| item.span.start <= edit.start && edit.end <= item.span.end)
                        && !baseline.iter().any(|diagnostic| {
                            diagnostic.severity
                                == Some(tower_lsp::lsp_types::DiagnosticSeverity::ERROR)
                                && position_to_offset(source, diagnostic.range.start)
                                    < item.span.end
                                && position_to_offset(source, diagnostic.range.end)
                                    > item.span.start
                        })
                })
            })
        {
            return false;
        }
        let Some(proposed) = suggestions::apply(source, &edits) else {
            return false;
        };
        TangiLsp::analyse_document(
            &mut compiler,
            overlays,
            uri,
            &std::sync::Arc::from(proposed.as_str()),
            version,
            || false,
        )
        .is_some_and(|(proposed_doc, diagnostics)| {
            if public_return {
                let mut unchanged = checked_doc
                    .typed_program
                    .as_ref()
                    .zip(proposed_doc.typed_program.as_ref())
                    .is_some_and(|(before, after)| {
                        tangi_core::checker::return_fix_semantics(before)
                            == tangi_core::checker::return_fix_semantics(after)
                    });
                if unchanged {
                    let mut combined = overlays.clone();
                    combined.insert(uri.clone(), std::sync::Arc::from(proposed.as_str()));
                    for (other, content) in overlays {
                        if other == uri {
                            continue;
                        }
                        let before = TangiLsp::analyse_document(
                            &mut compiler,
                            overlays,
                            other,
                            content,
                            0,
                            || false,
                        );
                        let after = TangiLsp::analyse_document(
                            &mut compiler,
                            &combined,
                            other,
                            content,
                            0,
                            || false,
                        );
                        unchanged = before.zip(after).is_some_and(
                            |((before, previous), (after, current))| {
                                before
                                    .typed_program
                                    .as_ref()
                                    .zip(after.typed_program.as_ref())
                                    .is_some_and(|(before, after)| {
                                        tangi_core::checker::return_fix_semantics(before)
                                            == tangi_core::checker::return_fix_semantics(after)
                                    })
                                    && current.iter().all(|diagnostic| {
                                        diagnostic.severity
                                            != Some(tower_lsp::lsp_types::DiagnosticSeverity::ERROR)
                                            || previous.contains(diagnostic)
                                    })
                            },
                        );
                        if !unchanged {
                            break;
                        }
                    }
                }
                if !unchanged {
                    candidate.edit = None;
                    candidate.disabled = Some(tower_lsp::lsp_types::CodeActionDisabled {
                        reason:
                            "The annotation changes checked expression types or public overloads."
                                .into(),
                    });
                    return true;
                }
            }
            diagnostics_improve(
                candidate,
                source,
                &proposed,
                &edits,
                &baseline,
                &diagnostics,
            )
        })
    });
    actions.sort_by(|left, right| {
        fn key(candidate: &CodeActionOrCommand) -> (bool, &str) {
            match candidate {
                CodeActionOrCommand::CodeAction(action) => {
                    (action.disabled.is_some(), action.title.as_str())
                }
                CodeActionOrCommand::Command(command) => (false, command.title.as_str()),
            }
        }
        key(left).cmp(&key(right))
    });
    actions
}

fn diagnostics_improve(
    candidate: &CodeAction,
    source: &str,
    proposed: &str,
    edits: &[suggestions::Edit],
    baseline: &[Diagnostic],
    after: &[Diagnostic],
) -> bool {
    let retained = |old: &Diagnostic, new: &Diagnostic| {
        old.code == new.code
            && old.message == new.message
            && old.severity == new.severity
            && shifted_range(old, source, proposed, edits) == Some(new.range)
    };
    !candidate
        .diagnostics
        .iter()
        .flatten()
        .any(|target| after.iter().any(|diagnostic| retained(target, diagnostic)))
        && baseline
            .iter()
            .filter(|old| {
                let span = tangi_core::lexer::span::Span::new(
                    position_to_offset(source, old.range.start),
                    position_to_offset(source, old.range.end),
                    1,
                    1,
                );
                suggestions::has_spelling_choice(&old.message)
                    && suggestions::undefined_name(source, span, &old.message).is_some()
                    && !candidate
                        .diagnostics
                        .iter()
                        .flatten()
                        .any(|target| target.range == old.range)
            })
            .all(|old| after.iter().any(|diagnostic| retained(old, diagnostic)))
        && after
            .iter()
            .filter(|diagnostic| {
                diagnostic.severity == Some(tower_lsp::lsp_types::DiagnosticSeverity::ERROR)
            })
            .all(|diagnostic| baseline.iter().any(|old| retained(old, diagnostic)))
}

fn shifted_range(
    diagnostic: &Diagnostic,
    source: &str,
    proposed: &str,
    edits: &[suggestions::Edit],
) -> Option<tower_lsp::lsp_types::Range> {
    let start = position_to_offset(source, diagnostic.range.start);
    let end = position_to_offset(source, diagnostic.range.end);
    if edits
        .iter()
        .any(|edit| edit.start < end && edit.end > start)
    {
        return None;
    }
    let shift = |offset: usize| {
        let (added, removed) = edits.iter().filter(|edit| edit.end <= offset).fold(
            (0, 0),
            |(added, removed), edit| {
                (
                    added + edit.replacement.len(),
                    removed + edit.end - edit.start,
                )
            },
        );
        offset.checked_add(added)?.checked_sub(removed)
    };
    Some(offset_to_range(proposed, shift(start)?, shift(end)?))
}

fn clean_separator(source: &str, start: usize, end: usize) -> bool {
    source
        .get(start..end)
        .is_some_and(|s| s.chars().all(|c| c.is_whitespace() || c == ','))
}

#[allow(clippy::too_many_arguments)]
fn action(
    uri: &Url,
    doc: &Document,
    diagnostic: &Diagnostic,
    title: &str,
    start: usize,
    end: usize,
    new_text: String,
) -> CodeActionOrCommand {
    CodeActionOrCommand::CodeAction(CodeAction {
        title: title.into(),
        kind: Some(CodeActionKind::QUICKFIX),
        diagnostics: Some(vec![diagnostic.clone()]),
        edit: Some(WorkspaceEdit {
            document_changes: Some(DocumentChanges::Edits(vec![TextDocumentEdit {
                text_document: OptionalVersionedTextDocumentIdentifier {
                    uri: uri.clone(),
                    version: Some(doc.version),
                },
                edits: vec![OneOf::Left(TextEdit {
                    range: offset_to_range(&doc.content, start, end),
                    new_text,
                })],
            }])),
            ..Default::default()
        }),
        ..Default::default()
    })
}

// Keep references lazy: expanding shared declaration graphs here can grow
// exponentially before the exhaustiveness check gets to apply its budget.
fn qualify_match_type(ty: &Type, module: &str, names: &std::collections::HashSet<&str>) -> Type {
    tangi_core::checker::map_type_children(ty, &mut |ty| match ty {
        Type::Named(name) if names.contains(name.as_str()) => {
            Some(Type::Named(format!("{module}::{name}")))
        }
        Type::Applied { name, args } if names.contains(name.as_str()) => Some(Type::Applied {
            name: format!("{module}::{name}"),
            args: args
                .iter()
                .map(|arg| qualify_match_type(arg, module, names))
                .collect(),
        }),
        _ => None,
    })
}

// Resolve nominal match subjects through their actual module, not an
// unrelated same-spelled type in another open document.
pub(super) fn match_type(
    docs: &HashMap<Url, Document>,
    uri: &Url,
    ty: &Type,
    seen: &mut std::collections::HashSet<(Url, String)>,
) -> Type {
    use tangi_core::parser::ast::TypeDef;
    let (name, args) = match ty {
        Type::Named(name) => (name, &[][..]),
        Type::Applied { name, args } => (name, args.as_ref()),
        _ => return ty.clone(),
    };
    if let Some((module, local)) = name.rsplit_once("::")
        && let Ok(target) = Url::from_file_path(module)
    {
        let local = if args.is_empty() {
            Type::Named(local.to_owned())
        } else {
            Type::Applied {
                name: local.to_owned(),
                args: args.into(),
            }
        };
        return match_type(docs, &target, &local, seen);
    }
    if !seen.insert((uri.clone(), name.clone())) {
        return ty.clone();
    }
    let Some(doc) = docs.get(uri) else {
        return ty.clone();
    };
    if let Some(program) = &doc.typed_program {
        let module = uri.to_file_path().ok();
        for item in &program.items {
            if let ItemKind::TypeDecl(decl) = &item.kind
                && decl.name == *name
            {
                let names = program
                    .items
                    .iter()
                    .filter_map(|item| match &item.kind {
                        ItemKind::TypeDecl(decl) => Some(decl.name.as_str()),
                        _ => None,
                    })
                    .chain(
                        doc.index
                            .symbols
                            .iter()
                            .filter(|symbol| symbol.import_source.is_some())
                            .map(|symbol| symbol.name.as_str()),
                    )
                    .filter(|name| !decl.type_params.iter().any(|param| param.as_str() == *name))
                    .collect();
                let resolve = |expr: &tangi_core::parser::ast::TypedTypeExpr| {
                    let ty = tangi_core::checker::simple_resolve_type_expr(expr);
                    let ty = module.as_ref().and_then(|path| path.to_str()).map_or_else(
                        || ty.clone(),
                        |module| qualify_match_type(&ty, module, &names),
                    );
                    if args.is_empty() {
                        ty
                    } else {
                        tangi_core::checker::substitute_params(&ty, &decl.type_params, args)
                    }
                };
                return match &decl.def {
                    TypeDef::Union(variants) => Type::Union {
                        name: name.clone(),
                        variants: variants
                            .iter()
                            .map(|variant| {
                                (
                                    variant.name.clone(),
                                    variant
                                        .fields
                                        .iter()
                                        .map(|field| resolve(&field.type_ann))
                                        .collect(),
                                )
                            })
                            .collect(),
                    },
                    TypeDef::StringLiteralUnion(values) => Type::TsUnion(
                        values
                            .iter()
                            .map(|value| Type::StringLiteral(value.clone()))
                            .collect(),
                    ),
                    TypeDef::Alias(alias) => match_type(docs, uri, &resolve(alias), seen),
                    TypeDef::Record(_) => ty.clone(),
                };
            }
        }
    }
    imported_match_type(docs, uri, doc, name, ty, seen)
}

fn imported_match_type(
    docs: &HashMap<Url, Document>,
    uri: &Url,
    doc: &Document,
    name: &str,
    ty: &Type,
    seen: &mut std::collections::HashSet<(Url, String)>,
) -> Type {
    for symbol in &doc.index.symbols {
        if symbol.name != name {
            continue;
        }
        let Some(source) = &symbol.import_source else {
            continue;
        };
        let Some(path) = TangiLsp::resolve_editor_import(docs, uri, source) else {
            continue;
        };
        let Ok(target) = Url::from_file_path(path) else {
            continue;
        };
        let name = super::goto_def::imported_name(symbol, &doc.content).to_owned();
        let imported = match ty {
            Type::Applied { args, .. } => Type::Applied {
                name,
                args: args.clone(),
            },
            _ => Type::Named(name),
        };
        return match_type(docs, &target, &imported, seen);
    }
    ty.clone()
}

pub(super) fn named_variant_fields(
    docs: &HashMap<Url, Document>,
    uri: &Url,
    owner: &str,
    variant: &str,
    seen: &mut std::collections::HashSet<Url>,
) -> Option<Vec<String>> {
    use tangi_core::parser::ast::TypeDef;
    if let Some((module, local)) = owner.rsplit_once("::")
        && let Ok(target) = Url::from_file_path(module)
    {
        return named_variant_fields(docs, &target, local, variant, seen);
    }
    if !seen.insert(uri.clone()) {
        return None;
    }
    let doc = docs.get(uri)?;
    for item in &doc.typed_program.as_ref()?.items {
        if let ItemKind::TypeDecl(decl) = &item.kind
            && decl.name == owner
            && let TypeDef::Union(variants) = &decl.def
        {
            let fields = &variants
                .iter()
                .find(|candidate| candidate.name == variant)?
                .fields;
            if fields.is_empty() {
                return None;
            }
            return fields.iter().map(|field| field.name.clone()).collect();
        }
    }
    for symbol in &doc.index.symbols {
        let Some(source) = &symbol.import_source else {
            continue;
        };
        if symbol.name != owner && super::goto_def::imported_name(symbol, &doc.content) != owner {
            continue;
        }
        let path = TangiLsp::resolve_editor_import(docs, uri, source)?;
        let target = Url::from_file_path(path).ok()?;
        return named_variant_fields(
            docs,
            &target,
            super::goto_def::imported_name(symbol, &doc.content),
            variant,
            seen,
        );
    }
    None
}

#[allow(clippy::too_many_lines)]
fn match_actions(
    docs: &HashMap<Url, Document>,
    uri: &Url,
    doc: &Document,
    diagnostic: &Diagnostic,
    actions: &mut Vec<CodeActionOrCommand>,
) {
    let Some(program) = &doc.typed_program else {
        return;
    };
    let start = position_to_offset(&doc.content, diagnostic.range.start);
    let end = position_to_offset(&doc.content, diagnostic.range.end);
    tangi_core::walk::walk_program(program, &mut |expr: &TypedExpr| {
        let ExprKind::Match { subject, arms } = &expr.kind else {
            return;
        };
        if expr.span.start != start || expr.span.end != end {
            return;
        }
        let subject_type = match_type(
            docs,
            uri,
            &subject.ty,
            &mut std::collections::HashSet::new(),
        );
        let resolve_named =
            |ty: &Type| match_type(docs, uri, ty, &mut std::collections::HashSet::new());
        let field_names = |owner: &str, variant: &str| {
            named_variant_fields(
                docs,
                uri,
                owner,
                variant,
                &mut std::collections::HashSet::new(),
            )
        };
        let missing = tangi_core::exhaustiveness::check_match_exhaustiveness(
            &subject_type,
            arms,
            expr.span,
            &resolve_named,
            &field_names,
        );
        if missing.is_empty() {
            return;
        }
        use tangi_core::parser::ast::{LiteralPattern, PatternKind};
        let mut patterns = Vec::new();
        if let Type::Union {
            name: owner,
            variants,
        } = &subject_type
        {
            let missing_variants = tangi_core::exhaustiveness::missing_variants(
                &subject_type,
                arms,
                &resolve_named,
                &field_names,
            );
            for (name, fields) in variants {
                if !missing_variants.contains(name) {
                    continue;
                }
                let pattern = if let Some(names) = field_names(owner, name) {
                    format!(
                        "{name} {{ {} }}",
                        names
                            .iter()
                            .map(|field| format!("{field}: _"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                } else if fields.is_empty() {
                    name.to_owned()
                } else {
                    format!("{name}({})", vec!["_"; fields.len()].join(", "))
                };
                patterns.push(pattern);
            }
        }
        if let Type::TsUnion(values) = &subject_type
            && values
                .iter()
                .all(|value| matches!(value, Type::StringLiteral(_)))
        {
            for value in values {
                let Type::StringLiteral(value) = value else {
                    continue;
                };
                if !arms.iter().any(|arm| arm.guard.is_none()
                    && matches!(&arm.pattern.kind, PatternKind::Literal(LiteralPattern::String(covered)) if covered == value))
                {
                    patterns.push(string_pattern(value));
                }
            }
        }
        if matches!(&subject_type, Type::Bool) {
            for value in [true, false] {
                let covered = arms.iter().any(|arm| {
                    arm.guard.is_none()
                        && matches!(
                            arm.pattern.kind,
                            tangi_core::parser::ast::PatternKind::Literal(
                                tangi_core::parser::ast::LiteralPattern::Bool(b)
                            ) if b == value
                        )
                });
                if !covered {
                    patterns.push(value.to_string());
                }
            }
        }
        if patterns.is_empty() {
            patterns.push("_".into());
        }
        patterns.sort();
        patterns.dedup();
        let Some(close) = doc
            .content
            .get(start..end)
            .and_then(|s| s.strip_suffix('}'))
        else {
            return;
        };
        let (relative_insertion, prefix) = match_insertion(close);
        let insertion = start + relative_insertion;
        let branches = patterns
            .iter()
            .map(|pattern| format!("    {pattern} -> todo,\n"))
            .collect::<String>();
        actions.push(action(
            uri,
            doc,
            diagnostic,
            "Generate missing match branches",
            insertion,
            insertion,
            format!("{prefix}\n{branches}"),
        ));
    });
}

fn correction_target<'a>(
    item: &'a tangi_core::parser::ast::TypedItem,
    start: usize,
    end: usize,
    message: &str,
) -> Option<(tangi_core::lexer::span::Span, &'a Type)> {
    let (annotation, value) = match &item.kind {
        ItemKind::Const(decl) if start == decl.value.span.start && end == decl.value.span.end => {
            (decl.type_ann.as_ref(), &decl.value)
        }
        ItemKind::Function(decl)
            if !decl.async_fn
                && start >= decl.body.span.start
                && end <= decl.body.span.end
                && message
                    .starts_with(&format!("function `{}`: expected return type", decl.name)) =>
        {
            (decl.return_type.as_ref(), decl.body.as_ref())
        }
        _ => return None,
    };
    Some((annotation?.span, &value.ty))
}

// Relative module paths are shared with `tangi check --fix`.

fn contains_comment(source: &str) -> bool {
    use tangi_core::lexer::token::TokenKind;
    let mut lexer = tangi_core::lexer::Lexer::new(source);
    loop {
        match lexer.next_token_with_trivia().kind {
            TokenKind::Comment | TokenKind::BlockComment => return true,
            TokenKind::Eof => return false,
            _ => {}
        }
    }
}

fn match_insertion(source: &str) -> (usize, &'static str) {
    use tangi_core::lexer::token::TokenKind;
    let mut lexer = tangi_core::lexer::Lexer::new(source);
    let mut end = 0;
    let mut separator = "";
    loop {
        let token = lexer.next_token();
        if token.kind == TokenKind::Eof {
            return (end, separator);
        }
        end = token.span.end;
        separator = if matches!(token.kind, TokenKind::LeftBrace | TokenKind::Comma) {
            ""
        } else {
            ","
        };
    }
}

#[cfg(test)]
#[path = "public_return_tests.rs"]
mod public_return_tests;
#[cfg(test)]
mod tests {
    #[test]
    fn inferred_annotations_are_checked_and_do_not_freeze_polymorphism() {
        let uri = Url::from_file_path(std::env::temp_dir().join("tangi-annotation.tg")).unwrap();
        for (text, expected) in [
            ("const answer = 42\n", Some("const answer: 42 = 42\n")),
            (
                "const flags = [true, false]\n",
                Some("const flags: Array<boolean> = [true, false]\n"),
            ),
            ("const identity = (x) => x\n", None),
            ("const broken = absent()\n", None),
        ] {
            let source: std::sync::Arc<str> = text.into();
            let overlays = HashMap::from([(uri.clone(), source.clone())]);
            let (doc, diagnostics) =
                TangiLsp::analyse_document(&mut None, &overlays, &uri, &source, 7, || false)
                    .unwrap();
            if text.contains("identity") {
                // A standalone closure has no TypeScript contextual input.
                // The fix must not silence implicit-any by guessing a type.
                assert!(
                    diagnostics
                        .iter()
                        .any(|d| d.code == Some(NumberOrString::String("TS7006".into())))
                );
            } else if !text.contains("absent") {
                assert!(
                    diagnostics.iter().all(
                        |d| d.severity != Some(tower_lsp::lsp_types::DiagnosticSeverity::ERROR)
                    ),
                    "{diagnostics:?}"
                );
            }
            let mut candidates = Vec::new();
            if let Some(program) = &doc.typed_program {
                annotation_actions(&uri, &doc, program, Default::default(), &mut candidates);
            }
            let checked = validated_actions(candidates, &source, 7, &overlays, &uri);
            if let Some(expected) = expected {
                let [CodeActionOrCommand::CodeAction(action)] = checked.as_slice() else {
                    panic!("expected one checked annotation for {text}");
                };
                let edits = action_edits(action, &source).unwrap();
                assert_eq!(
                    suggestions::apply(&source, &edits).as_deref(),
                    Some(expected)
                );
            } else {
                assert!(checked.is_empty(), "unsafe annotation for {text}");
            }
        }
    }

    #[test]
    fn collection_annotation_correction_removes_the_target_error() {
        let uri = Url::from_file_path(std::env::temp_dir().join("tangi-array-fix.tg")).unwrap();
        let source: std::sync::Arc<str> = "const flags: number = [true, false]\n".into();
        let overlays = HashMap::from([(uri.clone(), source.clone())]);
        let (doc, diagnostics) =
            TangiLsp::analyse_document(&mut None, &overlays, &uri, &source, 2, || false).unwrap();
        let diagnostic = diagnostics
            .iter()
            .find(|d| d.message.contains("binding annotation"))
            .unwrap();
        let start = position_to_offset(&source, diagnostic.range.start);
        let end = position_to_offset(&source, diagnostic.range.end);
        let program = doc.typed_program.as_ref().unwrap();
        let (span, ty) = correction_target(
            &program.items[0],
            start,
            end,
            suggestions::diagnostic_message(&diagnostic.message),
        )
        .unwrap();
        let replacement = annotation_type(ty, 0).unwrap();
        assert_eq!(replacement, "Array<boolean>");
        let candidate = action(
            &uri,
            &doc,
            diagnostic,
            "Change type to `Array<boolean>`",
            span.start,
            span.start + source[span.start..span.end].trim_end().len(),
            replacement,
        );
        assert_eq!(
            validated_actions(vec![candidate], &source, 2, &overlays, &uri).len(),
            1
        );
    }
    use super::*;
    use std::path::Path;

    #[test]
    fn relative_imports_use_module_separators_and_hidden_names() {
        let root = std::env::temp_dir();
        let base = root.join("app");
        assert_eq!(
            relative_import_path(&base, &base.join(".hidden.tg")).as_deref(),
            Some("./.hidden.tg")
        );
        assert_eq!(
            relative_import_path(&base, &base.join("nested/helper.tg")).as_deref(),
            Some("./nested/helper.tg")
        );
        assert_eq!(
            relative_import_path(&base, &root.join("lib/helper.tg")).as_deref(),
            Some("../lib/helper.tg")
        );
        assert_eq!(relative_import_path(Path::new("relative"), &base), None);
    }

    #[cfg(windows)]
    #[test]
    fn windows_imports_reject_other_drives_and_unc_shares() {
        assert_eq!(
            relative_import_path(Path::new(r"C:\app"), Path::new(r"C:\lib\helper.tg")).as_deref(),
            Some("../lib/helper.tg")
        );
        assert_eq!(
            relative_import_path(Path::new(r"C:\app"), Path::new(r"D:\lib\helper.tg")),
            None
        );
        assert_eq!(
            relative_import_path(
                Path::new(r"\\server\one\app"),
                Path::new(r"\\server\two\helper.tg")
            ),
            None
        );
    }

    #[test]
    fn detects_import_comments_without_confusing_string_contents() {
        assert!(contains_comment(
            "import { /* retained */ unused } from \"./helper.tg\""
        ));
        assert!(contains_comment(
            "import { unused // retained\n } from \"./helper.tg\""
        ));
        assert!(!contains_comment(
            "import { unused } from \"https://example.test/helper\""
        ));
    }

    #[test]
    fn shared_generic_match_graph_keeps_module_qualified_references_lazy() {
        let uri = Url::from_file_path(std::env::temp_dir().join("tangi-lazy-match.tg")).unwrap();
        let mut source = String::new();
        for level in 0..8 {
            let next = level + 1;
            source.push_str(&format!(
                "enum Level{level}<T> {{ Branch{level}(Level{next}<T>, Level{next}<T>), Empty{level}, }}\n"
            ));
        }
        source.push_str("enum Level8<T> { Leaf(T), Empty8, }\n");
        let source = std::sync::Arc::from(source);
        let (doc, _) =
            TangiLsp::analyse_document(&mut None, &HashMap::new(), &uri, &source, 1, || false)
                .unwrap();
        let docs = HashMap::from([(uri.clone(), doc)]);
        let ty = Type::Applied {
            name: "Level0".into(),
            args: vec![Type::Bool].into(),
        };
        let resolved = match_type(&docs, &uri, &ty, &mut std::collections::HashSet::new());
        let Type::Union { variants, .. } = resolved else {
            panic!("expected the outer union");
        };
        let expected = Type::Applied {
            name: format!("{}::Level1", uri.to_file_path().unwrap().display()),
            args: vec![Type::Bool].into(),
        };
        assert_eq!(variants[0].1, vec![expected.clone(), expected.clone()]);
        // The coverage callback can request the next level without eagerly
        // materializing both copies of the rest of the declaration graph.
        let nested = match_type(
            &docs,
            &uri,
            &expected,
            &mut std::collections::HashSet::new(),
        );
        assert!(matches!(nested, Type::Union { variants, .. }
            if matches!(&variants[0].1[0], Type::Applied { name, .. } if name.ends_with("::Level2"))));
    }
}

fn variant_qualifications(
    source: &str,
    start: usize,
    end: usize,
    message: &str,
) -> Vec<(usize, String)> {
    let conflict = message.starts_with("variant `")
        && message.contains(" belongs to `")
        && message.contains(", but expected `");
    if !conflict && (!message.starts_with("variant `") || !message.contains(" is ambiguous")) {
        return Vec::new();
    }
    let names: Vec<_> = message
        .lines()
        .next()
        .unwrap_or_default()
        .split('`')
        .skip(1)
        .step_by(2)
        .collect();
    let Some((name, owners)) = names.split_first() else {
        return Vec::new();
    };
    let qualified;
    let (source_name, owners) = if conflict {
        if names.len() != 3 {
            return Vec::new();
        }
        qualified = format!("{}.{name}", names[1]);
        (qualified.as_str(), &names[2..])
    } else {
        (*name, owners)
    };
    let Some(text) = source.get(start..end) else {
        return Vec::new();
    };
    let raw = text.strip_prefix("r#").unwrap_or(text);
    let Some(rest) = raw.strip_prefix(source_name) else {
        return Vec::new();
    };
    // Constructor spans include arguments; replace only the identifier. Reject
    // partial words and stale diagnostics before proposing any edit.
    if !rest.is_empty() && !rest.trim_start().starts_with('(') {
        return Vec::new();
    }
    let name_end = start + text.len() - rest.len();
    owners
        .iter()
        .filter(|owner| {
            !owner.is_empty()
                && owner.split('.').all(|part| {
                    !part.is_empty()
                        && part.chars().enumerate().all(|(index, ch)| {
                            ch == '_'
                                || ch.is_ascii_alphabetic()
                                || (index > 0 && ch.is_ascii_digit())
                        })
                })
        })
        .map(|owner| (name_end, format!("{owner}.{name}")))
        .collect()
}

#[cfg(test)]
mod name_resolution_fixes {
    use super::variant_qualifications;

    #[test]
    fn qualification_preserves_constructor_arguments_and_raw_spans() {
        let message = "variant `Shared` is ambiguous — defined in both `First` and `Second`";
        assert_eq!(
            variant_qualifications("r#Shared(value: 3)", 0, 18, message),
            vec![(8, "First.Shared".into()), (8, "Second.Shared".into())],
        );
        assert!(variant_qualifications("SharedOther", 0, 11, message).is_empty());
        assert!(variant_qualifications("Shared", 1, 6, message).is_empty());
        assert_eq!(
            variant_qualifications(
                "First.Shared",
                0,
                12,
                "variant `Shared` belongs to `First`, but expected `Second`",
            ),
            vec![(12, "Second.Shared".into())],
        );
    }
}
