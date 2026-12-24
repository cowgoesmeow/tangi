use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::{Hover, HoverContents, HoverParams, MarkupContent, MarkupKind};

use floe_core::checker::Type;

use super::stdlib_hover;
use super::{
    FloeLsp, find_enclosing_call_method_sig, find_expr_type_at_offset, position_to_offset,
    word_at_offset,
};

/// Wrap a markdown string in the LSP `Hover` envelope. Every hover this
/// server returns uses the markdown variant with no range — this is the
/// canonical constructor.
fn markdown_hover(value: impl Into<String>) -> Hover {
    Hover {
        contents: HoverContents::Markup(MarkupContent {
            kind: MarkupKind::Markdown,
            value: value.into(),
        }),
        range: None,
    }
}

/// Walk back from `offset` over identifier characters (`a-zA-Z0-9_`) and
/// return the start index of the identifier. Returns `offset` when the
/// previous byte is not an identifier character.
fn word_start_at_offset(content: &str, offset: usize) -> usize {
    let bytes = content.as_bytes();
    let mut s = offset;
    while s > 0 && (bytes[s - 1].is_ascii_alphanumeric() || bytes[s - 1] == b'_') {
        s -= 1;
    }
    s
}

impl FloeLsp {
    #[allow(clippy::too_many_lines)]
    pub(super) async fn handle_hover(&self, params: HoverParams) -> Result<Option<Hover>> {
        let uri = params.text_document_position_params.text_document.uri;
        let position = params.text_document_position_params.position;

        let docs = self.documents.read().await;
        let Some(doc) = docs.get(&uri) else {
            return Ok(None);
        };

        let offset = position_to_offset(&doc.content, position);
        let word = word_at_offset(&doc.content, offset);
        if super::config::is_config(&uri)
            && let Some(help) = super::config::help(word)
        {
            return Ok(Some(markdown_hover(format!("**`{word}`** — {help}"))));
        }

        if word.is_empty() {
            // Check for pipe operator `|>` at cursor
            let bytes = doc.content.as_bytes();
            let is_pipe = (offset > 0
                && offset < bytes.len()
                && bytes[offset - 1] == b'|'
                && bytes[offset] == b'>')
                || (offset + 1 < bytes.len() && bytes[offset] == b'|' && bytes[offset + 1] == b'>');
            if is_pipe
                && let Some(ref typed_program) = doc.typed_program
                && let Some(pipe_ty) = super::find_pipe_input_type_at_offset(typed_program, offset)
            {
                return Ok(Some(markdown_hover(format!(
                    "```floe\n|> {pipe_ty}\n```\nPipe input type"
                ))));
            }
            return Ok(None);
        }

        // Check if cursor is on an import line — skip stdlib hover for keywords like `from`
        let is_import_line = {
            let line_start = doc.content[..offset].rfind('\n').map_or(0, |p| p + 1);
            doc.content[line_start..]
                .trim_start()
                .starts_with("import ")
        };

        // Compute word start position and whether this is member access (X.word)
        let word_start = word_start_at_offset(&doc.content, offset);
        let is_member_access =
            word_start > 0 && doc.content.as_bytes().get(word_start - 1) == Some(&b'.');

        // Check symbol index — for definitions, imports, and bindings at the cursor.
        let symbols = doc.index.find_by_name(word);
        let best_sym = symbols
            .iter()
            .find(|s| offset >= s.start && offset <= s.end);

        if !is_member_access
            && doc
                .references
                .definition_at_offset(offset)
                .is_none_or(|span| doc.index.covers_import(span.start, span.end))
            && let Some(foreign) = doc.foreign.get(word)
        {
            let inferred_type = foreign
                .literal_type
                .map(|ty| format!("\n\n```floe\n{word}: {ty}\n```"))
                .unwrap_or_default();
            let context = doc
                .environment_label
                .as_ref()
                .map(|label| format!("\n\nEnvironment: {label}"))
                .unwrap_or_default();
            return Ok(Some(markdown_hover(format!(
                "```typescript\n{}\n```{}\n\n{}{context}",
                foreign.signature, inferred_type, foreign.documentation
            ))));
        }
        // Resolve imported bindings against the live target buffer, not its disk snapshot.
        if !is_member_access
            && doc
                .references
                .definition_at_offset(offset)
                .is_none_or(|span| doc.index.covers_import(span.start, span.end))
            && let Some((sym, specifier)) = symbols
                .iter()
                .find_map(|sym| sym.import_source.as_deref().map(|source| (sym, source)))
            && let Some(path) = Self::resolve_editor_import(&docs, &uri, specifier)
            && let Ok(target_uri) = tower_lsp::lsp_types::Url::from_file_path(path)
            && let Some(target) = docs.get(&target_uri)
            && let Some(definition) = target
                .index
                .find_by_name(super::goto_def::imported_name(sym, &doc.content))
                .into_iter()
                .find(|symbol| symbol.import_source.is_none())
        {
            return Ok(Some(markdown_hover(format!(
                "```floe\n{}\n```",
                definition.detail
            ))));
        }

        // If both SymbolIndex and typed AST match, prefer the tighter span.
        // This avoids showing a function definition when the cursor is on a
        // usage of the same name inside the function body.
        let typed_ast = doc
            .typed_program
            .as_ref()
            .and_then(|p| find_expr_type_at_offset(p, offset));
        // An invalid call can have a narrower error span than the
        // parameter it references. Show the binding, not the failed call.
        if matches!(typed_ast, Some((_, Type::Error)))
            && let Some(span) = doc.references.definition_at_offset(offset)
            && let Some(binding) = symbols
                .iter()
                .find(|s| s.import_source.is_none() && s.start <= span.start && s.end >= span.end)
        {
            return Ok(Some(markdown_hover(format!(
                "```floe\n{}\n```",
                binding.detail
            ))));
        }

        if let Some(sym) = best_sym {
            if let Some((ast_width, ref ty)) = typed_ast
                && ast_width < sym.end - sym.start
            {
                return Ok(Some(markdown_hover(format!("```floe\n{word}: {ty}\n```"))));
            }

            return Ok(Some(markdown_hover(format!(
                "```floe\n{}\n```",
                sym.detail
            ))));
        }

        // Check for member access (e.g. z.object, Array.map, user.name)
        if is_member_access {
            let dot_pos = word_start - 1;
            let obj_start = word_start_at_offset(&doc.content, dot_pos);
            let obj_name = &doc.content[obj_start..dot_pos];

            // Check stdlib module method (e.g., Array.map, String.split)
            if let Some(hover_text) = stdlib_hover::hover_stdlib_method(obj_name, word) {
                return Ok(Some(markdown_hover(hover_text)));
            }

            // Check tsrs member probes (npm imports like z.object)
            if let Some(ty) = doc.type_map.get(&format!("__member_{obj_name}_{word}")) {
                return Ok(Some(markdown_hover(format!(
                    "```floe\n(property) {obj_name}.{word}: {ty}\n```"
                ))));
            }

            // The Member's stored type for chain probes is an internal marker
            // (e.g. `Context.req.param`) that renders uselessly — synthesize
            // from the enclosing Call's args and return type instead.
            if let Some(ref typed_program) = doc.typed_program
                && let Some((arg_tys, ret_ty)) =
                    find_enclosing_call_method_sig(typed_program, offset, word)
            {
                let params = arg_tys
                    .iter()
                    .map(Type::to_string)
                    .collect::<Vec<_>>()
                    .join(", ");
                return Ok(Some(markdown_hover(format!(
                    "```floe\n(method) {word}({params}) -> {ret_ty}\n```"
                ))));
            }

            // In a chain, the token before the dot can also name an unrelated
            // local. Prefer the receiver checked at this exact source location.
            let receiver = doc
                .member_at_offset(offset)
                .map(|m| m.receiver_type.to_string());
            if let Some(obj_ty) = receiver.as_ref().or_else(|| doc.type_map.get(obj_name)) {
                // Try to find the specific field type
                if let Some(field_ty) = doc.type_map.get(&format!("__field_{obj_ty}_{word}")) {
                    return Ok(Some(markdown_hover(format!(
                        "```floe\n(property) {word}: {field_ty}\n```"
                    ))));
                }

                // Check typed AST before falling back to generic display
                if let Some((_, ref ty)) = typed_ast {
                    return Ok(Some(markdown_hover(format!(
                        "```floe\n(property) {word}: {ty}\n```"
                    ))));
                }

                // Fall back to showing object type + member
                return Ok(Some(markdown_hover(format!(
                    "```floe\n(property) {obj_name}.{word}\n```\n`{obj_name}: {obj_ty}`"
                ))));
            }

            // Typed AST fallback for member access on call results (e.g. db.insert(...).values)
            // where obj_name can't be extracted from text (preceded by `)` not an identifier)
            if let Some((_, ref ty)) = typed_ast {
                return Ok(Some(markdown_hover(format!(
                    "```floe\n(property) {word}: {ty}\n```"
                ))));
            }
        }

        // Check stdlib module names (Array, String, Option, etc.)
        if !is_import_line && let Some(hover_text) = stdlib_hover::hover_stdlib_module(word) {
            return Ok(Some(markdown_hover(hover_text)));
        }

        // In-file bindings shadow stdlib — without this, hovering on an
        // imported `post` would show `Http.post` via the fallback below.
        if !is_member_access && !is_import_line && !symbols.is_empty() {
            if let Some((_, ref ty)) = typed_ast {
                return Ok(Some(markdown_hover(format!("```floe\n{word}: {ty}\n```"))));
            }
            if let Some(sym) = symbols.first() {
                return Ok(Some(markdown_hover(format!(
                    "```floe\n{}\n```",
                    sym.detail
                ))));
            }
        }

        // Check bare stdlib function names (for pipe context only, not member access)
        if !is_member_access
            && !is_import_line
            && let Some(hover_text) = stdlib_hover::hover_stdlib_function(word)
        {
            return Ok(Some(markdown_hover(hover_text)));
        }

        // Check typed AST — the single source of truth for expression types.
        // Typed AST fallback — for expressions not matched by symbol index or stdlib.
        if let Some((_, ref ty)) = typed_ast {
            return Ok(Some(markdown_hover(format!("```floe\n{word}: {ty}\n```"))));
        }

        // Fallback to builtin hover
        let hover_text = match word {
            "parse" => {
                "```floe\nparse<T>(value: unknown) -> Result<T, Error>\n```\nCompiler built-in: validates a value matches type T at runtime."
            }
            "mock" => {
                "```floe\nmock<T> -> T\n```\nCompiler built-in: generates test data from a type definition. Zero runtime, always in sync with the type."
            }
            "match" => {
                "```floe\nmatch expr { pattern -> body, ... }\n```\nExhaustive pattern matching expression."
            }
            "if" | "else" => {
                "```floe\nif condition { value } else { alternative }\n```\nConditional expression. The condition must be boolean; a final `else` is required. Branch results follow the same compatibility rules as `match`."
            }
            // Note: |> is handled earlier (before empty word check) since it's not a word char
            "todo" => "```floe\ntodo\n```\nPlaceholder for unfinished code. Throws at runtime.",
            "unreachable" => {
                "```floe\nunreachable\n```\nAsserts a code path is impossible. Throws at runtime."
            }
            _ => return Ok(None),
        };

        Ok(Some(markdown_hover(hover_text)))
    }

    pub(super) async fn handle_signature_help(
        &self,
        params: tower_lsp::lsp_types::SignatureHelpParams,
    ) -> Result<Option<tower_lsp::lsp_types::SignatureHelp>> {
        use tower_lsp::lsp_types::{
            Documentation, ParameterInformation, ParameterLabel, SignatureHelp,
            SignatureInformation,
        };
        let uri = params.text_document_position_params.text_document.uri;
        let docs = self.documents.read().await;
        let Some(doc) = docs.get(&uri) else {
            return Ok(None);
        };
        let offset =
            position_to_offset(&doc.content, params.text_document_position_params.position);
        let Some((name, active, callee)) = call_at_offset(&doc.content, offset) else {
            return Ok(None);
        };
        if doc
            .references
            .definition_at_offset(callee)
            .is_some_and(|span| !doc.index.covers_import(span.start, span.end))
        {
            return Ok(None);
        }
        let Some(foreign) = doc.foreign.get(name) else {
            return Ok(None);
        };
        let active = active.min(foreign.parameters.len().saturating_sub(1) as u32);
        Ok(Some(SignatureHelp {
            signatures: vec![SignatureInformation {
                label: foreign.signature.clone(),
                documentation: Some(Documentation::MarkupContent(MarkupContent {
                    kind: MarkupKind::Markdown,
                    value: foreign.documentation.clone(),
                })),
                parameters: Some(
                    foreign
                        .parameters
                        .iter()
                        .cloned()
                        .map(|label| ParameterInformation {
                            label: ParameterLabel::Simple(label),
                            documentation: None,
                        })
                        .collect(),
                ),
                active_parameter: Some(active),
            }],
            active_signature: Some(0),
            active_parameter: Some(active),
        }))
    }
}

/// Use compiler tokens so commas and parentheses in strings/comments never
/// affect the active argument, including in an unfinished call.
fn call_at_offset(source: &str, offset: usize) -> Option<(&str, u32, usize)> {
    use floe_core::lexer::{Lexer, token::TokenKind};
    let tokens = Lexer::new(source.get(..offset)?).tokenize();
    let mut stack: Vec<(usize, u32)> = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        match token.kind {
            TokenKind::LeftParen | TokenKind::LeftBracket | TokenKind::LeftBrace => {
                stack.push((index, 0));
            }
            TokenKind::RightParen | TokenKind::RightBracket | TokenKind::RightBrace => {
                stack.pop();
            }
            TokenKind::Comma => {
                if let Some((_, active)) = stack.last_mut() {
                    *active += 1;
                }
            }
            _ => {}
        }
    }
    for (open, active) in stack.into_iter().rev() {
        if !matches!(tokens[open].kind, TokenKind::LeftParen) {
            continue;
        }
        let mut callee = open.checked_sub(1)?;
        if matches!(tokens[callee].kind, TokenKind::GreaterThan) {
            let mut depth = 1;
            while callee > 0 && depth > 0 {
                callee -= 1;
                match tokens[callee].kind {
                    TokenKind::GreaterThan => depth += 1,
                    TokenKind::LessThan => depth -= 1,
                    _ => {}
                }
            }
            callee = callee.checked_sub(1)?;
        }
        if matches!(tokens[callee].kind, TokenKind::Identifier(_)) {
            let span = tokens[callee].span;
            return Some((&source[span.start..span.end], active, span.start));
        }
    }
    None
}
