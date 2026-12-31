use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::{Hover, HoverContents, HoverParams, MarkupContent, MarkupKind};

use tangi_core::checker::Type;

use super::stdlib_hover;
use super::{
    TangiLsp, find_enclosing_call_method_sig, find_expr_type_at_offset, position_to_offset,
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

impl TangiLsp {
    #[allow(clippy::too_many_lines)]
    pub(super) async fn handle_hover(&self, params: HoverParams) -> Result<Option<Hover>> {
        let uri = params.text_document_position_params.text_document.uri;
        let position = params.text_document_position_params.position;

        let docs = self.documents.read().await;
        let Some(doc) = docs.get(&uri) else {
            return Ok(None);
        };

        let offset = position_to_offset(&doc.content, position);
        if let Some(program) = &doc.typed_program
            && let Some(hover) = super::inlay::hover(&doc.content, program, offset)
        {
            return Ok(Some(hover));
        }
        let word = word_at_offset(&doc.content, offset);
        if super::config::is_config(&uri)
            && let Some(help) = super::config::help(word)
        {
            return Ok(Some(markdown_hover(format!("**`{word}`** — {help}"))));
        }

        if let Some(help) = super::attributes::help(&doc.content, offset, word) {
            return Ok(Some(markdown_hover(format!("**`#[{word}]`** — {help}"))));
        }

        if let Some(symbol) = doc.associated_type_at_offset(offset) {
            return Ok(Some(markdown_hover(format!(
                "```tangi\n{}\n```",
                symbol.detail
            ))));
        }

        if let Some(definition) = doc.references.definition_at_offset(offset)
            && let Some(field) = doc.index.symbols.iter().find(|symbol| {
                symbol.kind == tower_lsp::lsp_types::SymbolKind::PROPERTY
                    && symbol.start == definition.start
                    && symbol.end == definition.end
            })
        {
            return Ok(Some(markdown_hover(format!(
                "```tangi\n{}\n```",
                field.detail
            ))));
        }

        if word.is_empty() {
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

        if let Some(method) = doc.method_at_offset(offset) {
            if let Some((_, ty @ Type::Function { .. })) = doc
                .typed_program
                .as_ref()
                .and_then(|program| find_expr_type_at_offset(program, offset))
                && !ty.to_string().contains("?T")
            {
                return Ok(Some(markdown_hover(format!(
                    "```tangi\n{}\n\n{word}: {ty}\n```",
                    method.detail
                ))));
            }
            return Ok(Some(markdown_hover(format!(
                "```tangi\n{}\n```",
                method.detail
            ))));
        }
        // Check symbol index — for definitions, imports, and bindings at the cursor.
        let symbols: Vec<_> = doc
            .index
            .find_by_name(word)
            .into_iter()
            .filter(|symbol| {
                symbol.owner_type.is_none()
                    || (symbol.import_source.is_none()
                        && super::is_cursor_on_def_name(&doc.content, offset, symbol))
            })
            .collect();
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
                .map(|ty| format!("\n\n```tangi\n{word}: {ty}\n```"))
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
                "```tangi\n{}\n```",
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
                "```tangi\n{}\n```",
                binding.detail
            ))));
        }

        if !is_member_access
            && let Some(declaration) = doc.index.completions_at(offset).into_iter().find(|symbol| {
                symbol.name == word
                    && symbol.kind == tower_lsp::lsp_types::SymbolKind::TYPE_PARAMETER
                    && symbol.import_source.is_none()
            })
        {
            return Ok(Some(markdown_hover(format!(
                "```tangi\n{}\n```",
                declaration.detail
            ))));
        }

        if let Some(sym) = best_sym {
            if let Some((ast_width, ref ty)) = typed_ast
                && ast_width < sym.end - sym.start
            {
                return Ok(Some(markdown_hover(format!("```tangi\n{word}: {ty}\n```"))));
            }

            return Ok(Some(markdown_hover(format!(
                "```tangi\n{}\n```",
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
                    "```tangi\n(property) {obj_name}.{word}: {ty}\n```"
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
                    "```tangi\n(method) {word}({params}) -> {ret_ty}\n```"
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
                        "```tangi\n(property) {word}: {field_ty}\n```"
                    ))));
                }

                // Check typed AST before falling back to generic display
                if let Some((_, ref ty)) = typed_ast {
                    return Ok(Some(markdown_hover(format!(
                        "```tangi\n(property) {word}: {ty}\n```"
                    ))));
                }

                // Fall back to showing object type + member
                return Ok(Some(markdown_hover(format!(
                    "```tangi\n(property) {obj_name}.{word}\n```\n`{obj_name}: {obj_ty}`"
                ))));
            }

            // Typed AST fallback for member access on call results (e.g. db.insert(...).values)
            // where obj_name can't be extracted from text (preceded by `)` not an identifier)
            if let Some((_, ref ty)) = typed_ast {
                return Ok(Some(markdown_hover(format!(
                    "```tangi\n(property) {word}: {ty}\n```"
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
                return Ok(Some(markdown_hover(format!("```tangi\n{word}: {ty}\n```"))));
            }
            if let Some(sym) = symbols.first() {
                return Ok(Some(markdown_hover(format!(
                    "```tangi\n{}\n```",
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
            return Ok(Some(markdown_hover(format!("```tangi\n{word}: {ty}\n```"))));
        }

        // Fallback to builtin hover
        let hover_text = match word {
            "parse" => {
                "```tangi\nparse<T>(value: unknown) -> Result<T, Error>\n```\nCompiler built-in: validates a value matches type T at runtime."
            }
            "mock" => {
                "```tangi\nmock<T> -> T\n```\nCompiler built-in: generates test data from a type definition. Zero runtime, always in sync with the type."
            }
            "match" => {
                "```tangi\nmatch expr { pattern -> body, ... }\n```\nExhaustive pattern matching expression."
            }
            "if" | "else" => {
                "```tangi\nif condition { value } else { alternative }\n```\nConditional expression. The condition must be boolean; a final `else` is required. Branch results follow the same compatibility rules as `match`."
            }
            // Note: |> is handled earlier (before empty word check) since it's not a word char
            "todo" => "```tangi\ntodo\n```\nPlaceholder for unfinished code. Throws at runtime.",
            "unreachable" => {
                "```tangi\nunreachable\n```\nAsserts a code path is impossible. Throws at runtime."
            }
            _ => return Ok(None),
        };

        Ok(Some(markdown_hover(hover_text)))
    }

    pub(super) async fn handle_signature_help(
        &self,
        params: tower_lsp::lsp_types::SignatureHelpParams,
    ) -> Result<Option<tower_lsp::lsp_types::SignatureHelp>> {
        use tower_lsp::lsp_types::Documentation;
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
        let binding = doc.references.definition_at_offset(callee);
        let symbol = binding.and_then(|span| {
            doc.index
                .symbols
                .iter()
                .find(|symbol| symbol.start == span.start && symbol.end == span.end)
        });
        let member = doc.content[..callee]
            .trim_end()
            .strip_suffix('.')
            .map(|prefix| word_at_offset(prefix.trim_end(), prefix.trim_end().len()));
        let local = binding.is_some_and(|span| !doc.index.covers_import(span.start, span.end));
        let piped = doc.content[..callee].trim_end().ends_with("|>")
            || member.is_some_and(|_| {
                let prefix = doc.content[..callee].trim_end().trim_end_matches('.');
                let start = word_start_at_offset(prefix, prefix.len());
                prefix[..start].trim_end().ends_with("|>")
            });
        let method = doc.method_at_offset(callee);
        let implicit_self = method
            .is_some_and(|symbol| symbol.has_receiver && member != symbol.owner_type.as_deref());
        let signature = if let Some(method) = method {
            Some(method.detail.clone())
        } else if local {
            symbol
                .and_then(|symbol| {
                    if symbol.kind == tower_lsp::lsp_types::SymbolKind::TYPE_PARAMETER {
                        doc.type_map.get(name).cloned()
                    } else {
                        Some(symbol.detail.clone())
                    }
                })
                .or_else(|| doc.type_map.get(name).cloned())
        } else if let Some(foreign) = doc.foreign.get(name) {
            let docs = Documentation::MarkupContent(MarkupContent {
                kind: MarkupKind::Markdown,
                value: foreign.documentation.clone(),
            });
            return Ok(Some(signature_help(
                foreign.signature.clone(),
                foreign.parameters.iter().cloned(),
                active + u32::from(piped),
                Some(docs),
            )));
        } else if binding.is_some() {
            symbol
                .and_then(|symbol| imported_tangi_signature(&docs, &uri, doc, symbol))
                .or_else(|| {
                    doc.type_map.get(name).map(|signature| {
                        signature
                            .replace("&gt;", ">")
                            .replace("&lt;", "<")
                            .replace("&amp;", "&")
                    })
                })
        } else {
            let receiver = (piped && member.is_none())
                .then(|| super::completion::pipe_receiver_type(doc, offset))
                .flatten();
            stdlib_signature(name, member, receiver.as_deref())
        };
        let Some(signature) = signature else {
            return Ok(None);
        };
        let Some(parameters) = signature_parameters(&signature) else {
            return Ok(None);
        };
        Ok(Some(signature_help(
            signature,
            parameters.into_iter(),
            active + u32::from(piped || implicit_self),
            None,
        )))
    }
}

fn signature_help(
    signature: String,
    parameters: impl ExactSizeIterator<Item = String>,
    active: u32,
    documentation: Option<tower_lsp::lsp_types::Documentation>,
) -> tower_lsp::lsp_types::SignatureHelp {
    use tower_lsp::lsp_types::{
        ParameterInformation, ParameterLabel, SignatureHelp, SignatureInformation,
    };
    let active = active.min(parameters.len().saturating_sub(1) as u32);
    SignatureHelp {
        signatures: vec![SignatureInformation {
            label: signature,
            documentation,
            parameters: Some(
                parameters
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
    }
}

/// Use compiler tokens so commas and parentheses in strings/comments never
/// affect the active argument, including in an unfinished call.
fn call_at_offset(source: &str, offset: usize) -> Option<(&str, u32, usize)> {
    use tangi_core::lexer::{Lexer, token::TokenKind};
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

fn imported_tangi_signature(
    docs: &std::collections::HashMap<tower_lsp::lsp_types::Url, super::Document>,
    uri: &tower_lsp::lsp_types::Url,
    document: &super::Document,
    symbol: &super::index::Symbol,
) -> Option<String> {
    let path = TangiLsp::resolve_editor_import(docs, uri, symbol.import_source.as_deref()?)?;
    let target = tower_lsp::lsp_types::Url::from_file_path(path).ok()?;
    let name = super::goto_def::imported_name(symbol, &document.content);
    exported_tangi_signature(docs, &target, name, &mut std::collections::HashSet::new())
}

fn exported_tangi_signature(
    docs: &std::collections::HashMap<tower_lsp::lsp_types::Url, super::Document>,
    uri: &tower_lsp::lsp_types::Url,
    name: &str,
    visited: &mut std::collections::HashSet<(tower_lsp::lsp_types::Url, String)>,
) -> Option<String> {
    use tangi_core::parser::{Parser, ast::ItemKind};
    if !visited.insert((uri.clone(), name.to_owned())) {
        return None;
    }
    let path = uri.to_file_path().ok()?;
    if path.extension().and_then(|extension| extension.to_str()) != Some("tg") {
        return None;
    }
    let source = if let Some(document) = docs.get(uri) {
        document.content.clone()
    } else {
        std::sync::Arc::<str>::from(std::fs::read_to_string(path).ok()?)
    };
    let (program, _) = Parser::parse_lossy(&source);
    for item in &program.items {
        match &item.kind {
            ItemKind::Function(function) if function.exported && function.name == name => {
                return source
                    .get(item.span.start..function.body.span.start)
                    .map(|declaration| declaration.trim().to_owned());
            }
            ItemKind::ReExport(export) => {
                for specifier in &export.specifiers {
                    if specifier.alias.as_deref().unwrap_or(&specifier.name) == name {
                        let path = TangiLsp::resolve_editor_import(docs, uri, &export.source)?;
                        let target = tower_lsp::lsp_types::Url::from_file_path(path).ok()?;
                        return exported_tangi_signature(docs, &target, &specifier.name, visited);
                    }
                }
            }
            _ => {}
        }
    }
    None
}

fn stdlib_signature(name: &str, module: Option<&str>, receiver: Option<&str>) -> Option<String> {
    let registry = tangi_core::stdlib::StdlibRegistry::new();
    let function = if let Some(module) = module {
        registry.lookup(module, name)?
    } else {
        let candidates = registry.lookup_by_name(name);
        if let Some(receiver) = receiver {
            candidates.into_iter().find(|function| {
                function.params.first().is_some_and(|parameter| {
                    super::completion::is_pipe_compatible(
                        &stdlib_hover::format_type(parameter),
                        receiver,
                    )
                })
            })?
        } else {
            *candidates.first()?
        }
    };
    Some(function.to_string())
}

fn signature_parameters(signature: &str) -> Option<Vec<String>> {
    let start = signature.find('(')? + 1;
    let mut depth = 0usize;
    let mut parameter = start;
    let mut parameters = Vec::new();
    let mut quote = None;
    let mut escaped = false;
    for (relative, ch) in signature[start..].char_indices() {
        let offset = start + relative;
        if let Some(delimiter) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == delimiter {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' | '`' => quote = Some(ch),
            ')' if depth == 0 => {
                let last = signature[parameter..offset].trim();
                if !last.is_empty() {
                    parameters.push(last.to_owned());
                }
                return Some(parameters);
            }
            '>' if signature.as_bytes().get(offset.wrapping_sub(1)) == Some(&b'-') => {}
            '(' | '[' | '{' | '<' => depth += 1,
            ')' | ']' | '}' | '>' if depth > 0 => depth -= 1,
            ',' if depth == 0 => {
                parameters.push(signature[parameter..offset].trim().to_owned());
                parameter = offset + 1;
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod signature_tests {
    use super::*;

    #[tokio::test]
    async fn signatures_cover_local_imported_stdlib_and_pipes() {
        use tower_lsp::lsp_types::Url;
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(
            directory.path().join("dependency.tg"),
            "export fn imported(value: number, extra: number): number { value + extra }\n",
        )
        .unwrap();
        std::fs::write(
            directory.path().join("barrel.tg"),
            "export { imported as forwarded } from \"./dependency\"\n",
        )
        .unwrap();
        let uri = Url::from_file_path(directory.path().join("main.tg")).unwrap();
        let source = std::sync::Arc::<str>::from(concat!(
            "import { imported } from \"./dependency\"\n",
            "import { forwarded as aliased } from \"./barrel\"\n",
            "fn local(value: number, extra: number): number { value + extra }\n",
            "const a = local(1, 2)\n",
            "const b = imported(1, 2)\n",
            "const c = Array.map([1], fn(x) { x + 1 })\n",
            "const d = [1] |> Array.map(fn(x) { x + 1 })\n",
            "fn option(xs: Option<number>) { xs |> map(fn(x) { x }) }\n",
            "fn array(xs: Array<number>) { xs |> map(fn(x) { x }) }\n",
            "fn delimit(value: string, separator: string = \",\"): string { value }\n",
            "const e = delimit(\"hello\", \",\")\n",
            "const f = aliased(1, 2)\n",
            "const tapped = [1, 2, 3] |> tap(Console.log)\n",
        ));
        let sources = std::collections::HashMap::from([(uri.clone(), source.clone())]);
        let (document, _) =
            TangiLsp::analyse_document(&mut None, &sources, &uri, &source, 1, || false).unwrap();
        let mut client = None;
        let (_service, _socket) = tower_lsp::LspService::new(|value| {
            client = Some(value.clone());
            TangiLsp::new(value)
        });
        let server = TangiLsp::new(client.unwrap());
        server.documents.write().await.insert(uri.clone(), document);
        for (marker, active) in [
            ("local(1, ", 1),
            ("imported(1, ", 1),
            ("aliased(1, ", 1),
            ("Array.map(", 0),
            ("|> Array.map(", 1),
            ("tap(", 1),
        ] {
            let offset = source.find(marker).unwrap() + marker.len();
            let help = server
                .handle_signature_help(
                    serde_json::from_value(serde_json::json!({
                        "textDocument": {"uri": uri},
                        "position": super::super::offset_to_position(&source, offset),
                    }))
                    .unwrap(),
                )
                .await
                .unwrap()
                .expect(marker);
            assert_eq!(help.active_parameter, Some(active), "{marker}: {help:?}");
            assert!(
                help.signatures[0].parameters.as_ref().unwrap().len() >= 2,
                "{marker}: {help:?}"
            );
            if marker == "tap(" {
                assert!(help.signatures[0].label.contains(".tap("), "{help:?}");
            }
            if marker == "imported(1, " || marker == "aliased(1, " {
                assert!(
                    help.signatures[0]
                        .label
                        .contains("imported(value: number, extra: number): number"),
                    "{help:?}"
                );
                assert!(!help.signatures[0].label.contains("&gt;"), "{help:?}");
                let parameters = help.signatures[0].parameters.as_ref().unwrap();
                assert_eq!(
                    parameters[0].label,
                    tower_lsp::lsp_types::ParameterLabel::Simple("value: number".into())
                );
                assert_eq!(
                    parameters[1].label,
                    tower_lsp::lsp_types::ParameterLabel::Simple("extra: number".into())
                );
            }
        }
        for (offset, module) in [
            (source.find("xs |> map(").unwrap(), "Option.map("),
            (source.rfind("xs |> map(").unwrap(), "Array.map("),
        ] {
            let help = server.handle_signature_help(serde_json::from_value(serde_json::json!({
                "textDocument": {"uri": uri},
                "position": super::super::offset_to_position(&source, offset + "xs |> map(".len()),
            })).unwrap()).await.unwrap().unwrap();
            assert!(help.signatures[0].label.starts_with(module), "{help:?}");
            assert_eq!(help.active_parameter, Some(1));
        }
        let offset = source.find("delimit(\"hello\", ").unwrap() + "delimit(\"hello\", ".len();
        let help = server
            .handle_signature_help(
                serde_json::from_value(serde_json::json!({
                    "textDocument": {"uri": uri},
                    "position": super::super::offset_to_position(&source, offset),
                }))
                .unwrap(),
            )
            .await
            .unwrap()
            .unwrap();
        let parameters = help.signatures[0].parameters.as_ref().unwrap();
        assert_eq!(parameters.len(), 2, "{parameters:?}");
        assert_eq!(
            parameters[1].label,
            tower_lsp::lsp_types::ParameterLabel::Simple("separator: string = \",\"".into())
        );
        assert_eq!(help.active_parameter, Some(1));
    }

    #[test]
    fn tracks_nested_arguments_and_generic_parameter_types() {
        let source = "consume(\"comma, (\", nested(1, 2), ";
        let (name, active, _) = call_at_offset(source, source.len()).unwrap();
        assert_eq!((name, active), ("consume", 2));
        assert_eq!(signature_parameters("fn consume(value: Array<Result<number, string>>, callback: (number, string) -> boolean) -> number").unwrap(),
            ["value: Array<Result<number, string>>", "callback: (number, string) -> boolean"]);
        assert_eq!(signature_parameters(r#"fn split(value: string, separator: string = "\",)<>", tail: number = 1) -> string"#).unwrap(),
            ["value: string", r#"separator: string = "\",)<>""#, "tail: number = 1"]);
    }
}
