use super::completion::workspace;

use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::{
    CompletionItem, CompletionItemKind, CompletionParams, CompletionResponse, InsertTextFormat,
};

use tower_lsp::lsp_types::SymbolKind;

use tangi_core::stdlib::StdlibRegistry;

const EVENT_HANDLERS: &[&str] = &[
    "onClick",
    "onChange",
    "onKeyDown",
    "onSubmit",
    "onFocus",
    "onBlur",
    "onMouseEnter",
    "onMouseLeave",
    "onInput",
    "onKeyUp",
    "onKeyPress",
];

use super::completion::{
    dot_access_completions, identifier_before_dot, is_in_comment, is_in_string_literal,
    is_pipe_context, paths,
};
use super::index::{SymbolIndex, VariantShapeHint, symbol_kind_to_completion};
use super::stdlib_hover;
use super::{BUILTINS, KEYWORDS, TangiLsp, position_to_offset, word_prefix_at_offset};

fn builtin_member(receiver: &str, prefix: &str) -> Option<CompletionItem> {
    let (label, kind, detail) = match receiver {
        "Promise" => (
            "await",
            CompletionItemKind::KEYWORD,
            "Await a promise; append ? to propagate a Result or Option",
        ),
        "number" => (
            "toString",
            CompletionItemKind::METHOD,
            "toString(radix?: number): string",
        ),
        _ => return None,
    };
    label.starts_with(prefix).then(|| CompletionItem {
        label: label.into(),
        kind: Some(kind),
        detail: Some(detail.into()),
        ..Default::default()
    })
}

fn add_lifted_methods(
    registry: &StdlibRegistry,
    receiver: Option<&tangi_core::checker::Type>,
    prefix: &str,
    items: &mut Vec<CompletionItem>,
) {
    let Some(receiver) = receiver else { return };
    // Reuse checker dispatch, including Promise adoption, rather
    // than suggesting module functions that cannot be dot-called.
    for function in registry.all_functions() {
        if !function.name.starts_with(prefix)
            || tangi_core::checker::lifted_method_receiver(receiver, function.name)
                != Some(function.module)
            || items.iter().any(|item| item.label == function.name)
        {
            continue;
        }
        let parameters = function
            .params
            .iter()
            .skip(1)
            .map(stdlib_hover::format_type)
            .collect::<Vec<_>>()
            .join(", ");
        let mut returned = stdlib_hover::format_type(&function.return_type);
        if matches!(receiver, tangi_core::checker::Type::Promise(_)) {
            returned = format!("Promise<{returned}>");
        }
        items.push(CompletionItem {
            label: function.name.to_owned(),
            kind: Some(CompletionItemKind::METHOD),
            detail: Some(format!(
                "(impl {}) ({parameters}) -> {returned}",
                function.module
            )),
            insert_text: Some(function.name.to_owned()),
            insert_text_format: Some(InsertTextFormat::PLAIN_TEXT),
            ..Default::default()
        });
    }
}

fn suppress_trigger(trigger: Option<&str>, source: &str, offset: usize) -> bool {
    matches!(trigger, Some("/" | "\""))
        || (trigger == Some(" ")
            && !is_in_jsx_tag(source, offset)
            && !is_pipe_context(source, offset))
}

fn named_argument_completions(
    doc: &super::Document,
    offset: usize,
    prefix: &str,
) -> Vec<CompletionItem> {
    let Some((name, _, callee)) = super::hover::call_at_offset(&doc.content, offset) else {
        return Vec::new();
    };
    use tangi_core::lexer::{Lexer, token::TokenKind};
    let tokens = Lexer::new(&doc.content[callee..offset]).tokenize();
    let mut depth = 0usize;
    let mut angles = 0usize;
    let mut current_named = false;
    let mut used = std::collections::HashSet::new();
    for (index, token) in tokens.iter().enumerate() {
        match &token.kind {
            TokenKind::LessThan if depth == 0 => angles += 1,
            TokenKind::GreaterThan if depth == 0 => angles = angles.saturating_sub(1),
            TokenKind::LeftParen | TokenKind::LeftBracket | TokenKind::LeftBrace if angles == 0 => {
                depth += 1
            }
            TokenKind::RightParen | TokenKind::RightBracket | TokenKind::RightBrace
                if angles == 0 =>
            {
                depth = depth.saturating_sub(1)
            }
            TokenKind::Comma if depth == 1 => current_named = false,
            TokenKind::Identifier(label)
                if depth == 1
                    && matches!(
                        tokens.get(index + 1).map(|token| &token.kind),
                        Some(TokenKind::Colon)
                    ) =>
            {
                used.insert(label.as_str());
                current_named = true;
            }
            _ => {}
        }
    }
    if current_named {
        return Vec::new();
    }
    let signatures = if let Some(call) = doc.overload_at_offset(callee) {
        call.candidates
            .iter()
            .filter(|candidate| candidate.rejection.is_none())
            .map(|candidate| candidate.signature.as_str())
            .collect::<Vec<_>>()
    } else if let Some(method) = doc.method_at_offset(callee).or_else(|| {
        doc.index.symbols.iter().find(|symbol| {
            symbol.name == "constructor" && symbol.owner_type.as_deref() == Some(name)
        })
    }) {
        method.detail.lines().collect()
    } else {
        doc.index
            .find_by_name(name)
            .into_iter()
            .filter(|symbol| symbol.kind == SymbolKind::FUNCTION)
            .flat_map(|symbol| symbol.detail.lines())
            .collect()
    };
    let mut seen = std::collections::HashSet::new();
    signatures
        .into_iter()
        .filter_map(super::hover::signature_parameters)
        .flatten()
        .filter_map(|parameter| {
            let (label, _) = parameter.split_once(':')?;
            let label = label.trim().strip_prefix("self.").unwrap_or(label.trim());
            if label == "self"
                || !label.starts_with(prefix)
                || used.contains(label)
                || !label.bytes().all(super::is_word_char)
                || !seen.insert(label.to_owned())
            {
                return None;
            }
            Some(CompletionItem {
                label: format!("{label}:"),
                kind: Some(CompletionItemKind::FIELD),
                insert_text: Some(format!("{label}: $0")),
                insert_text_format: Some(InsertTextFormat::SNIPPET),
                detail: Some(parameter),
                ..Default::default()
            })
        })
        .collect()
}

fn local_context_completions(
    doc: &super::Document,
    offset: usize,
    prefix: &str,
) -> Option<Vec<CompletionItem>> {
    if let Some(variants) = match_context(&doc.content, offset, |start, end| {
        subject_variants(doc, start, end)
    }) {
        let items: Vec<_> = variants
            .into_iter()
            .filter(|(name, _)| prefix.is_empty() || name.starts_with(prefix))
            .map(|(name, shape)| CompletionItem {
                label: name.clone(),
                kind: Some(CompletionItemKind::ENUM_MEMBER),
                detail: Some("match variant".to_string()),
                insert_text: Some(match_arm_snippet(&name, shape.as_ref())),
                insert_text_format: Some(InsertTextFormat::SNIPPET),
                ..Default::default()
            })
            .collect();
        if !items.is_empty() {
            return Some(items);
        }
    }
    if is_in_jsx_tag(&doc.content, offset) {
        return Some(
            typed_jsx_attributes(&doc.content, offset, prefix, &doc.index)
                .unwrap_or_else(|| jsx_attribute_completions(prefix)),
        );
    }
    lambda_event_completions(&doc.content, offset, prefix).filter(|items| !items.is_empty())
}

impl TangiLsp {
    pub(super) async fn handle_completion(
        &self,
        params: CompletionParams,
    ) -> Result<Option<CompletionResponse>> {
        self.completion_response(params, false).await
    }

    async fn complete_with_providers(
        &self,
        params: CompletionParams,
    ) -> Result<Option<CompletionResponse>> {
        let uri = &params.text_document_position.text_document.uri;
        self.await_completion_providers(uri).await;
        let Some(revision) = self.completion_revision(uri).await else {
            return Err(tower_lsp::jsonrpc::Error::invalid_params(
                "Completion inputs changed; retry",
            ));
        };
        let uri = uri.clone();
        let result = self.completion_response(params, true).await?;
        if self.completion_revision(&uri).await.as_ref() != Some(&revision) {
            return Err(tower_lsp::jsonrpc::Error::invalid_params(
                "Completion inputs changed; retry",
            ));
        }
        Ok(result)
    }

    #[allow(clippy::too_many_lines)]
    async fn completion_response(
        &self,
        params: CompletionParams,
        providers_ready: bool,
    ) -> Result<Option<CompletionResponse>> {
        let uri = params.text_document_position.text_document.uri.clone();
        let position = params.text_document_position.position;

        let docs = self.documents.read().await;
        let Some(doc) = docs.get(&uri) else {
            return Ok(None);
        };

        let offset = position_to_offset(&doc.content, position);
        let prefix = word_prefix_at_offset(&doc.content, offset);

        if super::config::is_config(&uri)
            && let Some(items) = super::config::completions(&doc.content, offset, &prefix)
        {
            return Ok(Some(CompletionResponse::Array(items)));
        }

        // ── Context suppression: no completions in comments or non-import strings ──
        if is_in_comment(&doc.content, offset) {
            return Ok(Some(CompletionResponse::Array(Vec::new())));
        }

        // ── Import path completions ─────────────────────────────
        if let Some(items) = paths::completions(&uri, &doc.content, offset) {
            return Ok(Some(CompletionResponse::Array(items)));
        }

        // Suppress completions inside non-import string literals
        if is_in_string_literal(&doc.content, offset) {
            return Ok(Some(CompletionResponse::Array(Vec::new())));
        }

        if let Some(items) = super::attributes::patch_completions(doc, offset, &prefix) {
            return Ok(Some(CompletionResponse::Array(items)));
        }

        if let Some(items) = super::attributes::completions(&doc.content, offset, &prefix) {
            return Ok(Some(CompletionResponse::Array(items)));
        }

        if let Some(items) = super::completion::records::completions(
            &doc.content,
            offset,
            &prefix,
            &doc.type_map,
            &doc.index,
            |name| doc.foreign.get(name).map(|s| &s.ts_type),
        ) {
            return Ok(Some(CompletionResponse::Array(items)));
        }

        // Avoid opening a global menu on every ordinary space or division.
        let trigger = params
            .context
            .as_ref()
            .and_then(|c| c.trigger_character.as_deref());
        if suppress_trigger(trigger, &doc.content, offset) {
            return Ok(None);
        }

        let registry = StdlibRegistry::new();
        let receiver = identifier_before_dot(&doc.content, offset);
        let member = doc.member_at_offset(offset);
        // TypeScript ambient globals (e.g. ArrayConstructor) can supply a typed
        // receiver even for Tangi modules. Keep real bindings and chained fields.
        let module = receiver.filter(|name| {
            registry.is_module(name)
                && member.is_none_or(|m| {
                    m.receiver_span.len() == name.len()
                        && doc.references.definition_at(m.receiver_span).is_none()
                })
        });

        if let Some(module_name) = module {
            let functions = registry.module_functions(module_name);
            if !functions.is_empty() {
                let items: Vec<CompletionItem> = functions
                    .into_iter()
                    .filter(|f| prefix.is_empty() || f.name.starts_with(&*prefix))
                    .map(|f| {
                        let ret = stdlib_hover::format_type(&f.return_type);
                        let detail = format!(
                            "{}.{}({}) -> {}",
                            f.module,
                            f.name,
                            stdlib_hover::format_params(f),
                            ret
                        );
                        CompletionItem {
                            label: f.name.to_string(),
                            kind: Some(CompletionItemKind::FUNCTION),
                            detail: Some(detail),
                            insert_text: Some(f.name.to_string()),
                            insert_text_format: Some(InsertTextFormat::PLAIN_TEXT),
                            ..Default::default()
                        }
                    })
                    .collect();
                return Ok(Some(CompletionResponse::Array(items)));
            }
        }

        // ── Dot-access field completions ────────────────────────
        let members = if let Some(member) = member {
            let key = tangi_core::interop::native::expression_symbol_key(
                member.receiver_span.start,
                member.receiver_span.end,
            );
            let receiver_type = if doc.foreign.contains_key(&key) {
                key
            } else {
                member.receiver_type.to_string()
            };
            Some(super::completion::type_field_completions(
                &receiver_type,
                &prefix,
                &doc.type_map,
                &doc.index,
                |name| doc.foreign.get(name).map(|s| &s.ts_type),
            ))
        } else {
            receiver.map(|obj_name| {
                dot_access_completions(obj_name, &prefix, &doc.type_map, &doc.index, |name| {
                    doc.foreign.get(name).map(|s| &s.ts_type)
                })
            })
        };
        if let Some(mut items) = members {
            let callable = member
                .is_some_and(|member| member.receiver_type.native_member_type("call").is_some())
                || receiver.is_some_and(|name| {
                    doc.index
                        .symbols
                        .iter()
                        .any(|symbol| symbol.name == name && symbol.kind == SymbolKind::FUNCTION)
                });
            if callable {
                for item in super::completion::type_field_completions(
                    "CallableFunction",
                    &prefix,
                    &doc.type_map,
                    &doc.index,
                    |name| doc.foreign.get(name).map(|symbol| &symbol.ts_type),
                ) {
                    if !items.iter().any(|existing| existing.label == item.label) {
                        items.push(item);
                    }
                }
            }
            let receiver_type = receiver
                .filter(|name| {
                    doc.index
                        .symbols
                        .iter()
                        .any(|symbol| symbol.owner_type.as_deref() == Some(*name))
                })
                .map(str::to_owned)
                .or_else(|| {
                    member.map(|member| {
                        super::completion::type_base_name(&member.receiver_type).to_owned()
                    })
                })
                .or_else(|| {
                    receiver.and_then(|name| {
                        doc.type_map
                            .get(name)
                            .map(|ty| super::completion::base_type_name(ty).to_owned())
                            .or_else(|| {
                                doc.index
                                    .symbols
                                    .iter()
                                    .any(|symbol| {
                                        symbol.kind == SymbolKind::TYPE_PARAMETER
                                            && symbol.name == name
                                    })
                                    .then(|| name.to_owned())
                            })
                    })
                });
            if let Some(receiver_type) = receiver_type {
                add_lifted_methods(
                    &registry,
                    member.map(|m| m.receiver_type.as_ref()),
                    &prefix,
                    &mut items,
                );
                if let Some(member) = member {
                    for name in ["then", "catch", "finally"] {
                        if !name.starts_with(&prefix) || items.iter().any(|item| item.label == name)
                        {
                            continue;
                        }
                        if let Some(signature) = member.receiver_type.native_member_type(name) {
                            items.push(CompletionItem {
                                label: name.to_owned(),
                                kind: Some(CompletionItemKind::METHOD),
                                detail: Some(signature.to_string()),
                                insert_text: Some(name.to_owned()),
                                insert_text_format: Some(InsertTextFormat::PLAIN_TEXT),
                                ..Default::default()
                            });
                        }
                    }
                }
                items.extend(builtin_member(&receiver_type, &prefix));
                for symbol in &doc.index.symbols {
                    if !matches!(
                        symbol.kind,
                        SymbolKind::FUNCTION | SymbolKind::TYPE_PARAMETER
                    ) || symbol.owner_type.as_deref() != Some(receiver_type.as_str())
                        || !symbol.name.starts_with(prefix.as_str())
                        || (receiver != symbol.owner_type.as_deref() && !symbol.has_receiver)
                        || items.iter().any(|item| item.label == symbol.name)
                    {
                        continue;
                    }
                    items.push(CompletionItem {
                        label: symbol.name.clone(),
                        kind: Some(if symbol.kind == SymbolKind::TYPE_PARAMETER {
                            CompletionItemKind::CLASS
                        } else {
                            CompletionItemKind::METHOD
                        }),
                        detail: Some(symbol.detail.clone()),
                        ..Default::default()
                    });
                }
            }
            if items.is_empty() {
                items = lambda_event_completions(&doc.content, offset, &prefix).unwrap_or_default();
            }
            // Always return here — never fall through to global completions in dot context.
            // If we can't resolve fields, returning empty is better than dumping every symbol.
            return Ok(Some(CompletionResponse::Array(items)));
        }

        let pipe = is_pipe_context(&doc.content, offset);
        if !pipe && let Some(items) = local_context_completions(doc, offset, &prefix) {
            return Ok(Some(CompletionResponse::Array(items)));
        }
        if !providers_ready {
            drop(docs);
            return Box::pin(self.complete_with_providers(params)).await;
        }

        // ── Pipe-aware completions ──────────────────────────────
        if pipe {
            let piped_type = super::completion::pipe_receiver_type(doc, offset);
            let mut items =
                Self::pipe_completions(&registry, &docs, &uri, &prefix, piped_type.as_deref());
            let bindings = doc.index.completions_at(offset);
            items.retain(|item| {
                !bindings.iter().any(|binding| {
                    binding.name == item.label
                        && doc.index.symbols.iter().any(|method| {
                            method.owner_type.is_some()
                                && method.name == item.label
                                && item.detail.as_deref() == Some(method.detail.as_str())
                        })
                })
            });
            let imports =
                workspace::local_imports(&uri, &prefix, &docs, Some(piped_type.as_deref()));
            let visible: std::collections::HashSet<_> = doc
                .index
                .completions_at(offset)
                .into_iter()
                .map(|symbol| symbol.name.clone())
                .chain(doc.environment_globals.iter().cloned())
                .collect();
            drop(docs);
            items.extend(
                tokio::task::spawn_blocking(move || imports.finish())
                    .await
                    .expect("local pipe import worker panicked")
                    .into_iter()
                    .filter(|item| !visible.contains(&item.label)),
            );
            // Clients filter the initial list locally as the user types `Arr`.
            if prefix.is_empty() || prefix.starts_with(char::is_uppercase) {
                let mut seen = items
                    .iter()
                    .filter(|item| item.label.starts_with(char::is_uppercase))
                    .map(|item| item.label.clone())
                    .collect();
                add_modules(&registry, &prefix, &mut seen, &mut items);
            }
            return Ok(Some(CompletionResponse::Array(items)));
        }

        // ── Normal completions ──────────────────────────────────
        let mut items = named_argument_completions(doc, offset, &prefix);

        // Symbols from the current document
        for sym in doc.index.completions_at(offset) {
            if !prefix.is_empty() && !sym.name.starts_with(&prefix) {
                continue;
            }
            items.push(CompletionItem {
                label: sym.name.clone(),
                kind: Some(symbol_kind_to_completion(sym.kind)),
                detail: Some(sym.detail.clone()),
                insert_text: Some(sym.name.clone()),
                insert_text_format: Some(InsertTextFormat::PLAIN_TEXT),
                ..Default::default()
            });
        }

        let mut seen: std::collections::HashSet<String> =
            items.iter().map(|item| item.label.clone()).collect();
        for name in doc.environment_globals.iter() {
            if name.starts_with(&*prefix) && seen.insert(name.clone()) {
                items.push(CompletionItem {
                    label: name.clone(),
                    detail: Some("Runtime declaration".into()),
                    ..Default::default()
                });
            }
        }
        let auto_imports = workspace::auto_imports(&uri, &prefix, &docs);
        let linked_exports = doc
            .owner
            .as_ref()
            .map(|project| project.linked_exports.clone())
            .unwrap_or_default();
        let relative_imports = workspace::local_imports(&uri, &prefix, &docs, None);

        // TypeScript graph collection and checker acquisition can be slow.
        // Keep neither the document read lock nor any typed AST in that worker.
        drop(docs);
        let relative_imports = tokio::task::spawn_blocking(move || relative_imports.finish())
            .await
            .expect("local import worker panicked");
        for item in auto_imports.finish(prefix.clone(), linked_exports).await {
            if !seen.contains(&item.label) {
                items.push(item);
            }
        }
        for item in relative_imports {
            if !seen.contains(&item.label) {
                items.push(item);
            }
        }

        add_modules(&registry, &prefix, &mut seen, &mut items);

        // Keywords
        for (kw, snippet) in KEYWORDS {
            if !prefix.is_empty() && !kw.starts_with(&prefix) {
                continue;
            }
            items.push(CompletionItem {
                label: kw.to_string(),
                kind: Some(CompletionItemKind::KEYWORD),
                insert_text: Some(snippet.to_string()),
                insert_text_format: Some(InsertTextFormat::SNIPPET),
                ..Default::default()
            });
        }

        // Builtins
        for (name, snippet, detail) in BUILTINS {
            if !prefix.is_empty() && !name.starts_with(&prefix) {
                continue;
            }
            items.push(CompletionItem {
                label: name.to_string(),
                kind: Some(CompletionItemKind::CONSTANT),
                detail: Some(detail.to_string()),
                insert_text: Some(snippet.to_string()),
                insert_text_format: Some(InsertTextFormat::SNIPPET),
                ..Default::default()
            });
        }

        Ok(Some(CompletionResponse::Array(items)))
    }
}

// ── Completion heuristic helpers ─────────────────────────────────

fn add_modules(
    registry: &StdlibRegistry,
    prefix: &str,
    seen: &mut std::collections::HashSet<String>,
    items: &mut Vec<CompletionItem>,
) {
    for module in registry
        .all_functions()
        .iter()
        .map(|function| function.module)
    {
        if module.starts_with(prefix) && !seen.contains(module) {
            seen.insert(module.to_owned());
            items.push(CompletionItem {
                label: module.to_string(),
                kind: Some(CompletionItemKind::MODULE),
                ..Default::default()
            });
        }
    }
}

/// Detect if cursor is inside a `match expr { ... }` block. Returns each
/// variant name alongside its shape hint — callers use the hint to build
/// the correct insert-snippet (`Variant`, `Variant(..)`, `Variant { .. }`).
#[cfg(test)]
pub(super) fn detect_match_context(
    source: &str,
    offset: usize,
    index: &SymbolIndex,
) -> Option<Vec<(String, Option<VariantShapeHint>)>> {
    match_context(source, offset, |start, end| {
        find_variants_for_expr(&source[start..end], index)
    })
}

fn match_context(
    source: &str,
    offset: usize,
    mut variants_for_subject: impl FnMut(usize, usize) -> Vec<(String, Option<VariantShapeHint>)>,
) -> Option<Vec<(String, Option<VariantShapeHint>)>> {
    let before = &source[..offset];

    // Find the innermost unclosed `match ... {` before the cursor
    // Scan backwards for `{` that belongs to a match expression
    let mut brace_depth: i32 = 0;
    let mut search_pos = before.len();

    while search_pos > 0 {
        search_pos -= 1;
        let ch = before.as_bytes()[search_pos];
        match ch {
            b'}' => brace_depth += 1,
            b'{' => {
                if brace_depth == 0 {
                    // This is an unmatched open brace — check if preceded by `match <expr>`
                    let before_brace = before[..search_pos].trim_end();
                    // Extract the expression between `match` and `{`
                    if let Some(match_pos) = before_brace.rfind("match ") {
                        let raw = &before_brace[match_pos + 6..];
                        let start = match_pos + 6 + raw.len() - raw.trim_start().len();
                        let variants = variants_for_subject(start, before_brace.len());
                        if !variants.is_empty() {
                            return Some(variants);
                        }
                    }
                    // Not a match block, stop searching
                    return None;
                }
                brace_depth -= 1;
            }
            _ => {}
        }
    }

    None
}

/// Build the match-arm insert snippet for a variant, keyed off its declared
/// shape. Unknown shape falls back to bare `Name -> $0,`.
pub(super) fn match_arm_snippet(name: &str, shape: Option<&VariantShapeHint>) -> String {
    match shape {
        Some(VariantShapeHint::Unit) | None => format!("{name} -> $0,"),
        Some(VariantShapeHint::Positional(arity)) => {
            let placeholders = (1..=*arity)
                .map(|i| format!("${i}"))
                .collect::<Vec<_>>()
                .join(", ");
            format!("{name}({placeholders}) -> $0,")
        }
        Some(VariantShapeHint::Named(fields)) => {
            let entries = fields
                .iter()
                .enumerate()
                .map(|(i, f)| format!("{f}: ${}", i + 1))
                .collect::<Vec<_>>()
                .join(", ");
            format!("{name} {{ {entries} }} -> $0,")
        }
    }
}

/// Given a match expression text, try to find variant names for it.
/// Looks up the expression as a type name in the symbol index.
fn find_variants_for_expr(
    expr: &str,
    index: &SymbolIndex,
) -> Vec<(String, Option<VariantShapeHint>)> {
    // The expr could be a variable name; look for a type with the same name
    // or look for a type whose variants are in the index
    let expr = expr.trim();

    // Strategy: check if expr matches a type name directly
    let type_syms = index.find_by_name(expr);
    for sym in &type_syms {
        if sym.kind == SymbolKind::TYPE_PARAMETER {
            // Found a type — collect its variants from the index
            let type_prefix = format!("{expr}.");
            let variants: Vec<_> = index
                .symbols
                .iter()
                .filter(|s| s.kind == SymbolKind::ENUM_MEMBER && s.detail.starts_with(&type_prefix))
                .map(|s| (s.name.clone(), s.variant_shape.clone()))
                .collect();
            if !variants.is_empty() {
                return variants;
            }
        }
    }

    Vec::new()
}

fn subject_variants(
    doc: &super::Document,
    start: usize,
    end: usize,
) -> Vec<(String, Option<VariantShapeHint>)> {
    use tangi_core::{checker::Type, parser::ast::TypedExpr};
    let mut subject_type = None;
    if let Some(program) = &doc.typed_program {
        tangi_core::walk::walk_program(program, &mut |expr: &TypedExpr| {
            if expr.span.start == start && expr.span.end == end {
                subject_type = Some(expr.ty.clone());
            }
        });
    }
    let fallback;
    let ty = if let Some(ty) = &subject_type {
        ty.as_ref()
    } else if let Some(name) = doc.type_map.get(&doc.content[start..end]) {
        // The checker may recover the binding while dropping an unfinished match.
        fallback = match name.split('<').next().unwrap_or(name) {
            "Option" => Type::option_of(Type::Unknown),
            "Result" => Type::result_of(Type::Unknown, Type::Unknown),
            name => Type::Named(name.to_owned()),
        };
        &fallback
    } else {
        return Vec::new();
    };
    let (Type::Named(owner) | Type::Applied { name: owner, .. } | Type::Union { name: owner, .. }) =
        ty
    else {
        return Vec::new();
    };
    if let Some(variants) = declared_variant_shapes(doc, owner) {
        return variants;
    }
    let Type::Union { variants, .. } = ty else {
        return Vec::new();
    };
    variants
        .iter()
        .map(|(variant, fields)| {
            let shape = if fields.is_empty() {
                VariantShapeHint::Unit
            } else {
                VariantShapeHint::Positional(fields.len())
            };
            (variant.clone(), Some(shape))
        })
        .collect()
}

fn declared_variant_shapes(
    doc: &super::Document,
    owner: &str,
) -> Option<Vec<(String, Option<VariantShapeHint>)>> {
    use tangi_core::parser::ast::{ItemKind, TypeDef};
    fn shapes<T>(
        def: &TypeDef<T>,
    ) -> std::result::Result<Vec<(String, Option<VariantShapeHint>)>, String> {
        match def {
            TypeDef::Union(variants) => Ok(variants
                .iter()
                .map(|variant| {
                    let shape = if variant.fields.is_empty() {
                        VariantShapeHint::Unit
                    } else if let Some(names) = variant
                        .fields
                        .iter()
                        .map(|field| field.name.clone())
                        .collect::<Option<Vec<_>>>()
                    {
                        VariantShapeHint::Named(names)
                    } else {
                        VariantShapeHint::Positional(variant.fields.len())
                    };
                    (variant.name.clone(), Some(shape))
                })
                .collect()),
            TypeDef::Alias(alias) => match &alias.kind {
                tangi_core::parser::ast::TypeExprKind::Named { name, .. } => Err(name.clone()),
                _ => Ok(Vec::new()),
            },
            _ => Ok(Vec::new()),
        }
    }
    let mut name = owner.to_owned();
    let mut seen = std::collections::HashSet::new();
    while seen.insert(name.clone()) {
        let indexed = find_variants_for_expr(&name, &doc.index);
        if !indexed.is_empty() {
            return Some(indexed);
        }
        let local = doc.typed_program.as_ref().and_then(|program| {
            program.items.iter().find_map(|item| match &item.kind {
                ItemKind::TypeDecl(decl) if decl.name == name => Some(shapes(&decl.def)),
                _ => None,
            })
        });
        let result = local.or_else(|| {
            doc.imported_match_decls
                .get(&name)
                .map(|decl| shapes(&decl.def))
        })?;
        match result {
            Ok(variants) => return Some(variants),
            Err(alias) => name = alias,
        }
    }
    None
}

/// Detect if cursor is inside a JSX opening tag (e.g., `<button on|`).
pub(super) fn is_in_jsx_tag(source: &str, offset: usize) -> bool {
    let before = &source[..offset];
    let Some(start) = before.rfind('<') else {
        return false;
    };
    let tag = &before[start + 1..];
    let Some(first) = tag.chars().next() else {
        return false;
    };
    if !first.is_alphabetic() {
        return false;
    }
    let name_end = tag.find(|c: char| !c.is_alphanumeric() && c != '_' && c != '.');
    let Some(name_end) = name_end else {
        return false;
    };
    if !tag[name_end..].starts_with(char::is_whitespace) {
        return false;
    }
    let mut braces = 0usize;
    let mut quote = None;
    let mut escaped = false;
    for ch in tag[name_end..].chars() {
        if escaped {
            escaped = false;
            continue;
        }
        if let Some(delimiter) = quote {
            if ch == '\\' {
                escaped = true;
            } else if ch == delimiter {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' | '`' => quote = Some(ch),
            '{' => braces += 1,
            '}' => braces = braces.saturating_sub(1),
            '>' if braces == 0 => return false,
            _ => {}
        }
    }
    braces == 0 && quote.is_none()
}

/// Generate JSX attribute completion items.
pub(super) fn jsx_attribute_completions(prefix: &str) -> Vec<CompletionItem> {
    let common_attrs = [
        "className",
        "id",
        "style",
        "key",
        "ref",
        "disabled",
        "type",
        "value",
        "placeholder",
        "href",
        "src",
        "alt",
        "title",
        "name",
        "role",
        "tabIndex",
        "autoFocus",
        "checked",
        "readOnly",
        "required",
        "hidden",
    ];

    let mut items = Vec::new();

    for attr in EVENT_HANDLERS.iter().chain(common_attrs.iter()) {
        if !prefix.is_empty() && !attr.starts_with(prefix) {
            continue;
        }
        let is_event = attr.starts_with("on");
        items.push(CompletionItem {
            label: attr.to_string(),
            kind: Some(CompletionItemKind::PROPERTY),
            detail: Some(if is_event {
                "event handler".to_string()
            } else {
                "JSX attribute".to_string()
            }),
            insert_text: Some(format!("{attr}={{$1}}")),
            insert_text_format: Some(InsertTextFormat::SNIPPET),
            ..Default::default()
        });
    }

    items
}

fn typed_jsx_attributes(
    source: &str,
    offset: usize,
    prefix: &str,
    index: &SymbolIndex,
) -> Option<Vec<CompletionItem>> {
    let tag = source[..offset].rsplit_once('<')?.1;
    let name = tag.split_whitespace().next()?;
    if !name.starts_with(char::is_uppercase) || tag.len() == name.len() {
        return None;
    }
    let symbol = index.symbols.iter().find(|symbol| symbol.name == name)?;
    let props = symbol.first_param_type.as_deref()?;
    let fields = match props {
        tangi_core::checker::Type::Record(fields) => fields
            .iter()
            .map(|(name, ty)| (name.clone(), ty.to_string()))
            .collect::<Vec<_>>(),
        tangi_core::checker::Type::Named(owner) => index
            .symbols
            .iter()
            .filter(|symbol| {
                symbol.kind == SymbolKind::PROPERTY
                    && symbol.owner_type.as_deref() == Some(owner.as_str())
            })
            .map(|symbol| (symbol.name.clone(), symbol.detail.clone()))
            .collect(),
        _ => return None,
    };
    Some(
        fields
            .iter()
            .filter(|(name, _)| {
                name.starts_with(prefix)
                    && !tag.split_whitespace().skip(1).any(|attribute| {
                        attribute
                            .split_once('=')
                            .is_some_and(|(present, _)| present == name)
                    })
            })
            .map(|(name, ty)| CompletionItem {
                label: name.clone(),
                kind: Some(CompletionItemKind::PROPERTY),
                detail: Some(format!("{name}: {ty}")),
                insert_text: Some(format!("{name}={{$1}}")),
                insert_text_format: Some(InsertTextFormat::SNIPPET),
                ..Default::default()
            })
            .collect(),
    )
}

/// Detect if cursor is inside a lambda body used as an event handler callback,
/// and provide event-type completions (e.g., `e.target`, `e.preventDefault()`).
pub(super) fn lambda_event_completions(
    source: &str,
    offset: usize,
    prefix: &str,
) -> Option<Vec<CompletionItem>> {
    let before = &source[..offset];

    // Check if we're typing after a `.` on an expression chain
    let dot_pos = before.rfind('.')?;
    let before_dot = before[..dot_pos].trim_end();

    // Extract the full dotted expression chain backwards (e.g., "e.target" or "e")
    // Find where the expression chain starts (first non-word, non-dot character)
    let chain_start = before_dot
        .rfind(|c: char| !c.is_alphanumeric() && c != '_' && c != '.')
        .map(|i| i + 1)
        .unwrap_or(0);
    let chain = &before_dot[chain_start..];

    if chain.is_empty() {
        return None;
    }

    // Split the chain by dots to get root param and path
    let parts: Vec<&str> = chain.split('.').collect();
    let param_name = parts[0];

    if param_name.is_empty() {
        return None;
    }

    // Check if this param is a lambda parameter by scanning backwards for `(param) =>`
    let pre_chain = &before[..chain_start];
    let arrow_pattern = format!("({param_name}) =>");
    if !pre_chain.contains(&arrow_pattern) {
        return None;
    }

    // Now check if this lambda is used as an event handler callback
    // Find the `={(` pattern before the lambda
    let lambda_start = before.rfind(&format!("({param_name}) =>"))?;
    let before_lambda = before[..lambda_start].trim_end();
    let before_eq = before_lambda.strip_suffix('{')?;
    let before_eq = before_eq.trim_end().strip_suffix('=')?;
    let attr_name_end = before_eq.trim_end();

    // Extract the attribute name
    let attr_start = attr_name_end
        .rfind(|c: char| !c.is_alphanumeric() && c != '_')
        .map(|i| i + 1)
        .unwrap_or(0);
    let attr_name = &attr_name_end[attr_start..];

    if !EVENT_HANDLERS.contains(&attr_name) {
        return None;
    }

    // Determine completion level from the dot chain
    // parts[0] = param_name, parts[1..] = property path so far
    // dot_count = number of dots including the trailing one we're completing after
    let dot_count = parts.len(); // e.g., ["e"] = 1 dot (e.), ["e", "target"] = 2 dots (e.target.)

    let mut items = Vec::new();

    if dot_count == 1 {
        // First level: e.target, e.preventDefault(), etc.
        let event_props = [
            ("target", "EventTarget", false),
            ("currentTarget", "EventTarget", false),
            ("type", "string", false),
            ("preventDefault()", "void", true),
            ("stopPropagation()", "void", true),
            ("key", "string", false),
            ("bubbles", "boolean", false),
            ("defaultPrevented", "boolean", false),
            ("timeStamp", "number", false),
        ];

        for (name, ty, is_method) in &event_props {
            if !prefix.is_empty() && !name.starts_with(prefix) {
                continue;
            }
            items.push(CompletionItem {
                label: name.to_string(),
                kind: Some(if *is_method {
                    CompletionItemKind::METHOD
                } else {
                    CompletionItemKind::PROPERTY
                }),
                detail: Some(ty.to_string()),
                insert_text: Some(name.to_string()),
                insert_text_format: Some(InsertTextFormat::PLAIN_TEXT),
                ..Default::default()
            });
        }
    } else if dot_count == 2 && parts.get(1) == Some(&"target") {
        // Second level: e.target.value, e.target.checked, etc.
        let target_props = [
            ("value", "string"),
            ("checked", "boolean"),
            ("name", "string"),
            ("id", "string"),
            ("tagName", "string"),
            ("className", "string"),
            ("textContent", "string"),
            ("innerHTML", "string"),
            ("disabled", "boolean"),
        ];

        for (name, ty) in &target_props {
            if !prefix.is_empty() && !name.starts_with(prefix) {
                continue;
            }
            items.push(CompletionItem {
                label: name.to_string(),
                kind: Some(CompletionItemKind::PROPERTY),
                detail: Some(ty.to_string()),
                insert_text: Some(name.to_string()),
                insert_text_format: Some(InsertTextFormat::PLAIN_TEXT),
                ..Default::default()
            });
        }
    }

    if items.is_empty() { None } else { Some(items) }
}

#[cfg(test)]
mod match_subject_tests {

    #[test]
    fn unopened_import_retains_named_variant_shapes_through_alias() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("quote.tg"),
            concat!(
                "export enum Quote<T> { Empty, Packed { bags: T }, }\n",
                "export type Shipment = Quote<number>\n",
            ),
        )
        .unwrap();
        let uri = tower_lsp::lsp_types::Url::from_file_path(dir.path().join("main.tg")).unwrap();
        let source: std::sync::Arc<str> = concat!(
            "import { Shipment, Empty } from \"./quote\"\n",
            "const value: Shipment = Empty\n",
            "const result = match value {\n    ",
        )
        .into();
        let (doc, _) =
            TangiLsp::analyse_document(&mut None, &Default::default(), &uri, &source, 1, || false)
                .unwrap();
        let start = source.rfind("value").unwrap();
        let variants = subject_variants(&doc, start, start + "value".len());
        assert_eq!(
            variants
                .into_iter()
                .map(|(name, shape)| { match_arm_snippet(&name, shape.as_ref()) })
                .collect::<Vec<_>>(),
            ["Empty -> $0,", "Packed { bags: $1 } -> $0,",]
        );
    }
    use super::*;

    #[test]
    fn unknown_subject_never_suggests_unrelated_variants() {
        let source = "enum Color { Red, Blue, }";
        let program = tangi_core::parser::Parser::new(source)
            .parse_program()
            .unwrap();
        let analysed = tangi_core::analyse::analyse_parsed(
            program,
            tangi_core::analyse::ModuleInputs::default(),
        );
        let index = SymbolIndex::build(
            &analysed.program,
            &analysed.name_types,
            &analysed.name_type_map,
        );
        assert!(detect_match_context("match missing { ", 16, &index).is_none());
    }
}

#[cfg(test)]
mod lexical_completion_tests {
    use super::*;

    async fn lookup(source: &str, offset: usize) -> Vec<CompletionItem> {
        lookup_uri(
            source,
            offset,
            tower_lsp::lsp_types::Url::parse("untitled:lexical-completion").unwrap(),
        )
        .await
    }

    async fn lookup_uri(
        source: &str,
        offset: usize,
        uri: tower_lsp::lsp_types::Url,
    ) -> Vec<CompletionItem> {
        lookup_uri_overlays(source, offset, uri, &[]).await
    }

    async fn lookup_uri_overlays(
        source: &str,
        offset: usize,
        uri: tower_lsp::lsp_types::Url,
        overlays: &[(tower_lsp::lsp_types::Url, &str)],
    ) -> Vec<CompletionItem> {
        let mut client = None;
        let (_service, _socket) = tower_lsp::LspService::new(|value| {
            client = Some(value.clone());
            TangiLsp::new(value)
        });
        let server = TangiLsp::new(client.unwrap());
        let (doc, _) = TangiLsp::analyse_document(
            &mut None,
            &std::collections::HashMap::new(),
            &uri,
            &std::sync::Arc::from(source),
            1,
            || false,
        )
        .unwrap();
        server.documents.write().await.insert(uri.clone(), doc);
        for (uri, source) in overlays {
            let (doc, _) = TangiLsp::analyse_document(
                &mut None,
                &std::collections::HashMap::new(),
                uri,
                &std::sync::Arc::from(*source),
                1,
                || false,
            )
            .unwrap();
            server.documents.write().await.insert(uri.clone(), doc);
        }
        let response = server
            .handle_completion(CompletionParams {
                text_document_position: tower_lsp::lsp_types::TextDocumentPositionParams::new(
                    tower_lsp::lsp_types::TextDocumentIdentifier::new(uri),
                    crate::offset_to_position(source, offset),
                ),
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
                context: None,
            })
            .await
            .unwrap()
            .unwrap();
        let CompletionResponse::Array(items) = response else {
            panic!("expected completion array")
        };
        items
    }

    #[tokio::test]
    async fn local_import_lookup_uses_nearest_app_package_and_unsaved_overlay() {
        let workspace = tempfile::tempdir().unwrap();
        std::fs::write(workspace.path().join("package.json"), "{}").unwrap();
        std::fs::create_dir(workspace.path().join("node_modules")).unwrap();
        let app = workspace.path().join("packages/app");
        std::fs::create_dir_all(&app).unwrap();
        std::fs::write(app.join("package.json"), "{}").unwrap();
        let sibling = app.join("sibling.tg");
        std::fs::write(&sibling, "export const siblingExport = 1").unwrap();
        let uri = tower_lsp::lsp_types::Url::from_file_path(app.join("main.tg")).unwrap();
        let source = "const visible = 1\n";
        let items = lookup_uri(source, source.len(), uri.clone()).await;
        assert!(items.iter().any(|item| item.label == "siblingExport"));
        let target = tower_lsp::lsp_types::Url::from_file_path(sibling).unwrap();
        let items = lookup_uri_overlays(
            source,
            source.len(),
            uri,
            &[(target, "export const unsavedSibling = 2")],
        )
        .await;
        assert!(items.iter().any(|item| item.label == "unsavedSibling"));
        assert!(!items.iter().any(|item| item.label == "siblingExport"));
    }

    #[tokio::test]
    async fn pipe_import_lookup_avoids_bound_names_but_preserves_unbound_choices() {
        let project = tempfile::tempdir().unwrap();
        std::fs::write(project.path().join("package.json"), "{}").unwrap();
        for module in ["a", "b"] {
            std::fs::write(
                project.path().join(format!("{module}.tg")),
                "export fn transform(value: number): number { value }",
            )
            .unwrap();
        }
        let uri =
            tower_lsp::lsp_types::Url::from_file_path(project.path().join("main.tg")).unwrap();
        let source = "import { transform } from \"./a\"\nconst xs = 1\nconst result = xs |> trans";
        let items = lookup_uri(source, source.len(), uri.clone()).await;
        let transforms: Vec<_> = items
            .iter()
            .filter(|item| item.label == "transform")
            .collect();
        assert_eq!(transforms.len(), 1, "{transforms:?}");
        assert!(transforms[0].additional_text_edits.is_none());
        let shadowed = "fn use(xs: number, transform: string): number { xs |> trans }";
        let cursor = shadowed.find("|> trans").unwrap() + "|> trans".len();
        let items = lookup_uri(shadowed, cursor, uri.clone()).await;
        assert!(
            !items
                .iter()
                .any(|item| item.label == "transform" && item.additional_text_edits.is_some()),
            "{items:?}"
        );
        let source = "const xs = 1\nconst result = xs |> trans";
        let items = lookup_uri(source, source.len(), uri).await;
        let transforms: Vec<_> = items
            .iter()
            .filter(|item| item.label == "transform")
            .collect();
        assert_eq!(transforms.len(), 2, "{transforms:?}");
        assert_ne!(
            transforms[0].additional_text_edits,
            transforms[1].additional_text_edits
        );
    }

    #[tokio::test]
    async fn normal_lookup_hides_for_method_parameters_outside_method() {
        let source = "struct Counter { count: number }\nimpl Counter {\nfn add(self, qty: number): number { self.count + qty }\n}\nfn compareBy(value: number): number {\nvalue\n}\n";
        let items = lookup(source, source.rfind("\nvalue\n").unwrap() + 1).await;
        assert!(items.iter().any(|item| item.label == "value"));
        assert!(
            !items
                .iter()
                .any(|item| item.label == "qty" || item.label == "self")
        );
        let method = lookup(source, source.find("self.count").unwrap()).await;
        assert!(method.iter().any(|item| item.label == "qty"));
        assert!(method.iter().any(|item| item.label == "self"));
    }

    #[tokio::test]
    async fn pipe_lookup_uses_the_lexical_receiver_not_last_parameter_name() {
        let source = "fn first(xs: Option<number>): Option<number> { xs |> map(fn(x) { x }) }\nfn second(xs: Array<number>): Array<number> { xs |> map(fn(x) { x }) }\n";
        for (start, module) in [(0, "Option"), (source.find("fn second").unwrap(), "Array")] {
            let cursor = start + source[start..].find("|> ma").unwrap() + "|> ma".len();
            let items = lookup(source, cursor).await;
            let map = items.iter().find(|item| item.label == "map").unwrap();
            assert!(
                map.detail
                    .as_ref()
                    .unwrap()
                    .starts_with(&format!("(impl {module})")),
                "{module}: {map:?}"
            );
            assert!(map.sort_text.as_ref().unwrap().starts_with('0'));
        }
    }

    #[tokio::test]
    async fn unopened_incompatible_map_does_not_hide_stdlib_pipe() {
        let project = tempfile::tempdir().unwrap();
        std::fs::write(project.path().join("package.json"), "{}").unwrap();
        std::fs::write(
            project.path().join("other.tg"),
            "export fn map(value: string): string { value }",
        )
        .unwrap();
        let uri =
            tower_lsp::lsp_types::Url::from_file_path(project.path().join("main.tg")).unwrap();
        let source = "fn first(xs: Array<number>): Array<number> { xs |> map(fn(x) { x }) }";
        let cursor = source.find("|> ma").unwrap() + "|> ma".len();
        let items = lookup_uri(source, cursor, uri).await;
        let maps: Vec<_> = items.iter().filter(|item| item.label == "map").collect();
        let stdlib = maps
            .iter()
            .find(|item| item.additional_text_edits.is_none())
            .unwrap();
        assert!(
            stdlib.detail.as_ref().unwrap().starts_with("(impl Array)"),
            "{maps:?}"
        );
        assert!(stdlib.sort_text.as_ref().unwrap().starts_with('0'));
        let imported = maps
            .iter()
            .find(|item| item.additional_text_edits.is_some())
            .unwrap();
        assert!(imported.sort_text.as_ref().unwrap().starts_with('1'));
    }

    #[tokio::test]
    async fn loose_buffer_lookup_does_not_discover_unopened_neighbors() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(
            directory.path().join("unrelated.tg"),
            "export const unrelatedNeighbor = 1",
        )
        .unwrap();
        let uri =
            tower_lsp::lsp_types::Url::from_file_path(directory.path().join("main.tg")).unwrap();
        let source = "const visible = 1\n";
        let items = lookup_uri(source, source.len(), uri).await;
        assert!(items.iter().any(|item| item.label == "visible"));
        assert!(!items.iter().any(|item| item.label == "unrelatedNeighbor"));
    }

    #[tokio::test]
    async fn normal_lookup_at_parameter_reference_start_keeps_visible_parameter() {
        let source = "fn first(hidden: number) { hidden }\nfn second(visible: number) { visible }";
        let items = lookup(source, source.rfind("visible").unwrap()).await;
        assert!(
            items.iter().any(|item| item.label == "visible"),
            "{items:?}"
        );
        assert!(!items.iter().any(|item| item.label == "hidden"));
    }

    #[tokio::test]
    async fn normal_lookup_after_closing_brace_excludes_function_parameters() {
        let source = "fn first(hidden: number) { hidden }";
        let items = lookup(source, source.len()).await;
        assert!(items.iter().any(|item| item.label == "first"));
        assert!(!items.iter().any(|item| item.label == "hidden"));
    }

    #[tokio::test]
    async fn normal_lookup_on_blank_line_after_local_keeps_local() {
        let source = "fn outer(): number {\n    const local = 42\n    \n}";
        let offset = source.rfind("\n    \n").unwrap() + "\n    ".len();
        let items = lookup(source, offset).await;
        assert!(items.iter().any(|item| item.label == "local"), "{items:?}");
    }

    #[tokio::test]
    async fn pipe_lookup_resolves_literals_calls_members_and_unwraps() {
        for (setup, expression, receiver) in [
            ("", "\"hello\"", "string"),
            ("", "42", "number"),
            ("", "true", "boolean"),
            ("", "[1, 2]", "Array<number>"),
            ("const users = [1, 2]\n", "users", "Array<number>"),
            (
                "fn getUsers(): Array<number> { [1] }\n",
                "getUsers()",
                "Array<number>",
            ),
            ("const a = { b: { c: [1] } }\n", "a.b.c", "Array<number>"),
        ] {
            let source = format!(
                "fn accept(value: {receiver}): {receiver} {{ value }}\n{setup}const output = {expression} |> accept"
            );
            let items = lookup(&source, source.len()).await;
            let accept = items.iter().find(|item| item.label == "accept").unwrap();
            assert!(
                accept.sort_text.as_ref().unwrap().starts_with('0'),
                "{expression}: {accept:?}"
            );
        }
        for (wrapper, constructor) in [("Option<number>", "Some"), ("Result<number, string>", "Ok")]
        {
            let source = format!(
                "fn accept(value: number): number {{ value }}\nfn use(input: {wrapper}): {wrapper} {{ {constructor}(input? |> accept) }}"
            );
            let cursor = source.find("|> accept").unwrap() + "|> accept".len();
            let items = lookup(&source, cursor).await;
            let accept = items.iter().find(|item| item.label == "accept").unwrap();
            assert!(
                accept.sort_text.as_ref().unwrap().starts_with('0'),
                "{wrapper}: {accept:?}"
            );
        }
    }

    #[test]
    fn normal_completions_respect_bindings_and_shadowing() {
        let source = "const value = 1\nfn first(parameter: string): string {\nconst value = \"local\"\nvalue\n}\nfn second(other: number): number { other }\n";
        let uri =
            tower_lsp::lsp_types::Url::from_file_path("/tmp/tangi-scope-completion.tg").unwrap();
        let (doc, _) = TangiLsp::analyse_document(
            &mut None,
            &std::collections::HashMap::new(),
            &uri,
            &std::sync::Arc::from(source),
            1,
            || false,
        )
        .unwrap();
        let offset = source.find("\nvalue\n").unwrap() + 2;
        let symbols = doc.index.completions_at(offset);
        assert!(symbols.iter().any(|s| s.name == "parameter"));
        assert!(!symbols.iter().any(|s| s.name == "other"));
        let values: Vec<_> = symbols.iter().filter(|s| s.name == "value").collect();
        assert_eq!(values.len(), 1);
        assert!(values[0].start > source.find("fn first").unwrap());
        let outside = doc.index.completions_at(source.len());
        assert!(!outside.iter().any(|s| s.name == "parameter"));
        assert_eq!(outside.iter().find(|s| s.name == "value").unwrap().start, 0);
    }

    #[test]
    fn match_bindings_do_not_escape_their_arm() {
        let source = "fn choose(input: Option<number>): number {\nmatch input {\nSome(bound) -> { const local = bound\nlocal },\nNone -> 0,\n}\n}\n";
        let uri =
            tower_lsp::lsp_types::Url::from_file_path("/tmp/tangi-match-completion.tg").unwrap();
        let (doc, _) = TangiLsp::analyse_document(
            &mut None,
            &std::collections::HashMap::new(),
            &uri,
            &std::sync::Arc::from(source),
            1,
            || false,
        )
        .unwrap();
        let inside = source.find("\nlocal }").unwrap() + 2;
        let names = doc.index.completions_at(inside);
        assert!(names.iter().any(|s| s.name == "bound"));
        assert!(names.iter().any(|s| s.name == "local"));
        let before = source.find("const local").unwrap();
        assert!(
            !doc.index
                .completions_at(before)
                .iter()
                .any(|s| s.name == "local")
        );
        let other_arm = source.find("None ->").unwrap() + 8;
        let names = doc.index.completions_at(other_arm);
        assert!(!names.iter().any(|s| s.name == "bound" || s.name == "local"));
    }

    #[tokio::test]
    async fn postfix_await_completes_only_on_promises() {
        for (expr, expected) in [("load()", true), ("42", false)] {
            let source = format!("async fn load(): number {{ 42 }}\nfn run() {{ {expr}.aw }}");
            let cursor = source.rfind(".aw").unwrap() + 3;
            let items = lookup(&source, cursor).await;
            assert_eq!(items.iter().any(|item| item.label == "await"), expected);
        }
    }

    #[tokio::test]
    async fn contextual_receiver_methods_include_result_option_and_promised_chains() {
        for (setup, expression, module) in [
            (
                "fn input(): Option<number> { Some(1) }",
                "input()",
                "Option",
            ),
            (
                "fn input(): Result<number, string> { Ok(1) }",
                "input()",
                "Result",
            ),
            (
                "async fn input(): Option<number> { Some(1) }",
                "(input() |> Promise.await)",
                "Option",
            ),
            (
                "async fn input(): Result<number, string> { Ok(1) }",
                "(input() |> Promise.await)",
                "Result",
            ),
            (
                "async fn input(): Option<number> { Some(1) }",
                "input()",
                "Option",
            ),
            (
                "async fn input(): Result<number, string> { Ok(1) }",
                "input()",
                "Result",
            ),
            (
                "async fn load(x: number): number { x }\nconst input: Option<number> = Some(1)",
                "input.map(load)",
                "Option",
            ),
            (
                "async fn load(x: number): number { x }\nconst input: Result<number, string> = Ok(1)",
                "input.map(load)",
                "Result",
            ),
        ] {
            let source = format!("{setup}\nconst result = {expression}.map((x) => x)");
            let cursor = source.rfind(".ma").unwrap() + ".ma".len();
            let items = lookup(&source, cursor).await;
            let item = items
                .iter()
                .find(|item| item.label == "map")
                .unwrap_or_else(|| panic!("{expression}: {items:?}"));
            assert!(
                item.detail
                    .as_deref()
                    .unwrap()
                    .starts_with(&format!("(impl {module})")),
                "{expression}: {item:?}"
            );
            let all_source = format!("{setup}\nconst result = {expression}.");
            let all = lookup(&all_source, all_source.len()).await;
            assert!(
                !all.iter().any(|item| matches!(
                    item.label.as_str(),
                    "unwrapOr" | "isSome" | "isOk" | "fromNullable"
                )),
                "{expression}: {all:?}"
            );
        }
    }

    #[tokio::test]
    async fn dot_method_details_omit_receiver_and_preserve_promise_return() {
        for (setup, expression, expected) in [
            (
                "fn input(): Option<number> { Some(1) }",
                "input()",
                "(impl Option) ((T) -> U) -> Option<U>",
            ),
            (
                "fn input(): Result<number, string> { Ok(1) }",
                "input()",
                "(impl Result) ((T) -> V) -> Result<V, U>",
            ),
            (
                "async fn input(): Option<number> { Some(1) }",
                "input()",
                "(impl Option) ((T) -> U) -> Promise<Option<U>>",
            ),
            (
                "async fn input(): Result<number, string> { Ok(1) }",
                "input()",
                "(impl Result) ((T) -> V) -> Promise<Result<V, U>>",
            ),
            (
                "async fn load(x: number): number { x }\nconst input: Result<number, string> = Ok(1)",
                "input.map(load)",
                "(impl Result) ((T) -> V) -> Promise<Result<V, U>>",
            ),
        ] {
            let source = format!("{setup}\nconst result = {expression}.map((x) => x)");
            let cursor = source.rfind(".ma").unwrap() + ".ma".len();
            let items = lookup(&source, cursor).await;
            let item = items
                .iter()
                .find(|item| item.label == "map")
                .expect("dot map");
            assert_eq!(
                item.detail.as_deref(),
                Some(expected),
                "{expression}: {item:?}"
            );
        }
    }

    #[tokio::test]
    async fn contextual_generic_methods_pipes_and_match_arm_bindings() {
        let source = "struct Box<T> { value: T }\n\
            impl Box {\nfn read<T>(self): T { self.value }\n}\n\
            fn inspect(boxed: Box<number>): number { boxed.read() }";
        let cursor = source.rfind(".re").unwrap() + ".re".len();
        let items = lookup(source, cursor).await;
        assert!(items.iter().any(|item| item.label == "read"), "{items:?}");
        let source = "fn choose(input: Option<Array<number>>): Array<number> {\n\
            match input {\nSome(values) -> values |> map((x) => x),\nNone -> [],\n}\n}";
        let cursor = source.find("|> ma").unwrap() + "|> ma".len();
        let items = lookup(source, cursor).await;
        let map = items
            .iter()
            .find(|item| item.label == "map")
            .expect("match arm pipe map");
        assert!(
            map.detail.as_deref().unwrap().starts_with("(impl Array)"),
            "{map:?}"
        );
    }
}
