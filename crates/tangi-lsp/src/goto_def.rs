use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::{GotoDefinitionParams, GotoDefinitionResponse, Location, Url};

use super::{
    Document, TangiLsp, is_cursor_on_def_name, offset_to_range, position_to_offset, word_at_offset,
};

/// Search this document's symbol index. Imports resolve to their own module,
/// never to an unrelated open document with a coincidentally matching name.
pub(super) fn symbol_range(
    source: &str,
    symbol: &super::index::Symbol,
) -> tower_lsp::lsp_types::Range {
    if symbol.kind == tower_lsp::lsp_types::SymbolKind::FUNCTION && symbol.owner_type.is_some() {
        use tangi_core::lexer::{Lexer, token::TokenKind};
        let tokens = Lexer::new(&source[symbol.start..symbol.end]).tokenize();
        if let Some(pair) = tokens.windows(2).find(|pair| {
            pair[0].kind == TokenKind::Fn
                && matches!(&pair[1].kind, TokenKind::Identifier(name) if name == &symbol.name)
        }) {
            return offset_to_range(
                source,
                symbol.start + pair[1].span.start,
                symbol.start + pair[1].span.end,
            );
        }
    }
    offset_to_range(source, symbol.start, symbol.end)
}

pub(super) fn overload_origin(
    docs: &std::collections::HashMap<Url, Document>,
    uri: &Url,
    doc: &Document,
    callee: usize,
) -> Url {
    let word = word_at_offset(&doc.content, callee);
    let binding = doc.references.definition_at_offset(callee);
    if let Some(method) = doc.method_at_offset(callee)
        && let Some(source) = &method.import_source
        && let Some(path) = TangiLsp::method_source_path(docs, uri, source)
        && let Ok(target) = Url::from_file_path(path)
    {
        return target;
    }
    if let Some(symbol) = doc.index.find_by_name(word).into_iter().find(|symbol| {
        symbol.import_source.is_some()
            && binding.is_some_and(|span| symbol.start == span.start && symbol.end == span.end)
    }) && let Some(source) = &symbol.import_source
        && let Some(location) = TangiLsp::resolve_import_location(
            docs,
            uri,
            source,
            imported_name(symbol, &doc.content),
        )
    {
        return location.uri;
    }
    uri.clone()
}

fn overload_range(
    docs: &std::collections::HashMap<Url, Document>,
    doc: &Document,
    uri: &Url,
    target: &Url,
    span: tangi_core::lexer::span::Span,
) -> Option<tower_lsp::lsp_types::Range> {
    if target == uri {
        return Some(offset_to_range(&doc.content, span.start, span.end));
    }
    if let Some(target) = docs.get(target) {
        return Some(offset_to_range(&target.content, span.start, span.end));
    }
    target
        .to_file_path()
        .ok()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .map(|source| offset_to_range(&source, span.start, span.end))
}

pub(super) fn overload_references(
    docs: &std::collections::HashMap<Url, Document>,
    uri: &Url,
    doc: &Document,
    offset: usize,
    include_declaration: bool,
) -> Option<Vec<Location>> {
    let (target, declarations) = if let Some(call) = doc.overload_at_offset(offset) {
        (
            overload_origin(docs, uri, doc, call.callee_span.start),
            call.candidates
                .iter()
                .filter(|candidate| candidate.selected)
                .map(|candidate| candidate.declaration_span)
                .collect::<Vec<_>>(),
        )
    } else if let Some(signature) = doc.overload_declaration_at(offset)
        && word_at_offset(&doc.content, offset) == signature.name
    {
        (uri.clone(), vec![signature.body.span])
    } else {
        return None;
    };
    if declarations.is_empty() {
        return None;
    }
    let mut locations = Vec::new();
    for (site_uri, site_doc) in docs {
        let Some(program) = &site_doc.typed_program else {
            continue;
        };
        for call in program.resolution.overload_calls.values() {
            if call.candidates.iter().any(|candidate| {
                candidate.selected && declarations.contains(&candidate.declaration_span)
            }) && overload_origin(docs, site_uri, site_doc, call.callee_span.start) == target
            {
                locations.push(Location::new(
                    site_uri.clone(),
                    offset_to_range(
                        &site_doc.content,
                        call.callee_span.start,
                        call.callee_span.end,
                    ),
                ));
            }
        }
    }
    if include_declaration {
        for declaration in declarations {
            if let Some(range) = overload_range(docs, doc, uri, &target, declaration) {
                locations.push(Location::new(target.clone(), range));
            }
        }
    }
    locations.sort_by(|left, right| {
        left.uri
            .as_str()
            .cmp(right.uri.as_str())
            .then(left.range.start.line.cmp(&right.range.start.line))
            .then(left.range.start.character.cmp(&right.range.start.character))
    });
    locations.dedup();
    Some(locations)
}

fn config_definition(uri: &Url, doc: &Document, offset: usize) -> Option<Location> {
    if !super::config::is_config(uri) || word_at_offset(&doc.content, offset) != "defineConfig" {
        return None;
    }
    let binding = doc
        .index
        .find_by_name("defineConfig")
        .into_iter()
        .find(|symbol| symbol.import_source.as_deref() == Some("tangi/config"))?;
    Some(Location::new(
        uri.clone(),
        offset_to_range(&doc.content, binding.start, binding.end),
    ))
}

/// Structural aliases lose their name in the resolved receiver type. Retain
/// the visible binding's annotation when navigating its declared fields.
fn annotated_receiver_owner<'a>(
    doc: &'a Document,
    member: &tangi_core::analyse::MemberAccess,
) -> Option<&'a str> {
    let mut span = member.receiver_span;
    let mut fields = Vec::new();
    // Structural aliases are expanded by the checker. Follow only the
    // actual member chain back to its binding, not a same-named local.
    while let Some(parent) = doc.member_at_offset(span.end)
        && parent.span == span
    {
        fields.push(word_at_offset(&doc.content, span.end));
        span = parent.receiver_span;
    }
    let receiver = doc.content.get(span.start..span.end)?.trim();
    let binding = if receiver == "_" {
        // The typed tree has already lowered the pipe. Require a tracked
        // binding at the input, rather than looking up a bare name by text.
        let pipe = doc.content.get(..span.start)?.rfind("|>")?;
        let left = doc.content[..pipe].trim_end();
        let position = left.char_indices().next_back()?.0;
        let definition = doc.references.definition_at_offset(position)?;
        let name = word_at_offset(left, position);
        doc.index.symbols.iter().find(|symbol| {
            symbol.name == name && symbol.start <= definition.start && definition.end <= symbol.end
        })?
    } else {
        doc.index
            .completions_at(span.start)
            .into_iter()
            .find(|symbol| symbol.name == receiver)?
    };
    let (_, annotation) = binding.detail.split_once(": ")?;
    let mut owner = super::completion::base_type_name(annotation);
    for field in fields.into_iter().rev() {
        let property = doc.index.symbols.iter().find(|symbol| {
            symbol.kind == tower_lsp::lsp_types::SymbolKind::PROPERTY
                && symbol.owner_type.as_deref() == Some(owner)
                && symbol.name == field
        })?;
        owner = super::completion::base_type_name(property.detail.split_once(": ")?.1);
    }
    Some(owner)
}

fn find_def_in_doc(
    documents: &std::collections::HashMap<Url, Document>,
    doc: &Document,
    doc_uri: &Url,
    word: &str,
    cursor_offset: Option<usize>,
) -> Option<Location> {
    // Explicit Tangi bindings take precedence over same-named ambient symbols.
    for sym in doc.index.find_by_name(word) {
        if sym.owner_type.is_some() {
            continue;
        }
        if let Some(source_spec) = &sym.import_source {
            if cursor_offset.is_some()
                && let Some(location) = TangiLsp::resolve_import_location(
                    documents,
                    doc_uri,
                    source_spec,
                    imported_name(sym, &doc.content),
                )
            {
                return Some(location);
            }
            continue;
        }

        if let Some(offset) = cursor_offset
            && is_cursor_on_def_name(&doc.content, offset, sym)
        {
            continue;
        }

        return Some(Location {
            uri: doc_uri.clone(),
            range: symbol_range(&doc.content, sym),
        });
    }
    if let Some(target) = doc.foreign.get(word) {
        let (line, character) = target.start_pos;
        let (end_line, end_character) = target.end_pos;
        return Some(Location::new(
            Url::from_file_path(&target.path).ok()?,
            tower_lsp::lsp_types::Range::new(
                tower_lsp::lsp_types::Position::new(line, character),
                tower_lsp::lsp_types::Position::new(end_line, end_character),
            ),
        ));
    }
    None
}

/// Import spans begin with the exported name, before any local `as` alias.
pub(super) fn imported_name<'a>(sym: &'a super::index::Symbol, source: &'a str) -> &'a str {
    source
        .get(sym.start..sym.end)
        .and_then(|text| text.split_whitespace().find(|word| *word != "for"))
        .filter(|name| name.bytes().all(super::is_word_char))
        .unwrap_or(&sym.name)
}

impl TangiLsp {
    pub(super) fn method_source_path(
        docs: &std::collections::HashMap<Url, Document>,
        uri: &Url,
        source: &str,
    ) -> Option<std::path::PathBuf> {
        let origin = std::path::Path::new(source);
        if origin.is_absolute() {
            return Some(origin.to_owned());
        }
        Self::resolve_editor_import(docs, uri, source)
    }

    fn imported_method_location(
        docs: &std::collections::HashMap<Url, Document>,
        uri: &Url,
        specifier: &str,
        block_start: usize,
        word: &str,
    ) -> Option<Location> {
        let path = Self::method_source_path(docs, uri, specifier)?;
        let target_uri = Url::from_file_path(&path).ok()?;
        let disk;
        let source = if let Some(doc) = docs.get(&target_uri) {
            doc.content.as_ref()
        } else {
            disk = std::fs::read_to_string(path).ok()?;
            &disk
        };
        let program = tangi_core::parser::Parser::new(source)
            .parse_program()
            .ok()?;
        for item in &program.items {
            let tangi_core::parser::ast::ItemKind::ForBlock(block) = &item.kind else {
                continue;
            };
            if block.trait_name.is_some() || block.span.start != block_start {
                continue;
            }
            use tangi_core::lexer::{Lexer, token::TokenKind};
            let tokens = Lexer::new(&source[item.span.start..item.span.end]).tokenize();
            if let Some(pair) = tokens.windows(2).find(|pair| {
                pair[0].kind == TokenKind::Fn
                    && matches!(&pair[1].kind, TokenKind::Identifier(name) if name == word)
            }) {
                return Some(Location::new(
                    target_uri,
                    offset_to_range(
                        source,
                        item.span.start + pair[1].span.start,
                        item.span.start + pair[1].span.end,
                    ),
                ));
            }
        }
        None
    }
}

impl TangiLsp {
    fn imported_field_location(
        docs: &std::collections::HashMap<Url, Document>,
        doc: &Document,
        owner: &str,
        word: &str,
    ) -> Option<Location> {
        let (path, fields) = doc.imported_fields.get(owner)?;
        let span = fields.get(word)?;
        let target_uri = Url::from_file_path(path).ok()?;
        let source = match docs.get(&target_uri) {
            Some(target) => std::borrow::Cow::Borrowed(target.content.as_ref()),
            None => std::borrow::Cow::Owned(std::fs::read_to_string(path).ok()?),
        };
        // A flattened spread can carry a field from a different declaration.
        let (name, _) = source.get(span.start..span.end)?.split_once(':')?;
        (name.trim() == word)
            .then(|| Location::new(target_uri, offset_to_range(&source, span.start, span.end)))
    }

    fn method_definition(
        docs: &std::collections::HashMap<Url, Document>,
        uri: &Url,
        doc: &Document,
        method: &super::index::Symbol,
        word: &str,
    ) -> Option<Location> {
        if method.detail.ends_with("[generated]") {
            if let Some(source) = &method.import_source {
                let path = Self::method_source_path(docs, uri, source)?;
                let target_uri = Url::from_file_path(&path).ok()?;
                let disk;
                let content = if let Some(target) = docs.get(&target_uri) {
                    target.content.as_ref()
                } else {
                    disk = std::fs::read_to_string(path).ok()?;
                    &disk
                };
                return Some(Location::new(
                    target_uri,
                    offset_to_range(content, method.start, method.end),
                ));
            }
        }
        if let Some(source) = &method.import_source {
            return Self::imported_method_location(docs, uri, source, method.start, word);
        }
        Some(Location::new(
            uri.clone(),
            symbol_range(&doc.content, method),
        ))
    }

    pub(super) async fn handle_goto_definition(
        &self,
        params: GotoDefinitionParams,
    ) -> Result<Option<GotoDefinitionResponse>> {
        let uri = params.text_document_position_params.text_document.uri;
        let position = params.text_document_position_params.position;

        let docs = self.documents.read().await;
        let Some(doc) = docs.get(&uri) else {
            return Ok(None);
        };

        let offset = position_to_offset(&doc.content, position);

        if let Some(location) = config_definition(&uri, doc, offset) {
            return Ok(Some(GotoDefinitionResponse::Scalar(location)));
        }

        // Check if cursor is on an import path string — go-to-def opens the target file
        if let Some(import_path) = import_path_at_offset(&doc.content, offset)
            && let Some(location) = Self::resolve_import_path_location(&docs, &uri, &import_path)
        {
            return Ok(Some(GotoDefinitionResponse::Scalar(location)));
        }

        let word = word_at_offset(&doc.content, offset);

        if word.is_empty() {
            return Ok(None);
        }
        if let Some(call) = doc.overload_at_offset(offset) {
            let target = overload_origin(&docs, &uri, doc, call.callee_span.start);
            let mut locations = call
                .candidates
                .iter()
                .filter(|candidate| candidate.selected)
                .filter_map(|candidate| {
                    overload_range(&docs, doc, &uri, &target, candidate.declaration_span)
                        .map(|range| Location::new(target.clone(), range))
                })
                .collect::<Vec<_>>();
            if !locations.is_empty() {
                if let Some(location) = find_def_in_doc(&docs, doc, &uri, word, Some(offset)) {
                    if !locations.contains(&location) {
                        locations.push(location);
                    }
                }
                return Ok(Some(GotoDefinitionResponse::Array(locations)));
            }
        }
        let requirements =
            super::contract_navigation::implementation_definitions(&docs, &uri, doc, offset, word);
        if !requirements.is_empty() {
            return Ok(Some(if requirements.len() == 1 {
                GotoDefinitionResponse::Scalar(
                    requirements.into_iter().next().expect("one requirement"),
                )
            } else {
                GotoDefinitionResponse::Array(requirements)
            }));
        }
        if let Some(symbol) = doc.associated_type_at_offset(offset) {
            return Ok(Self::method_definition(&docs, &uri, doc, symbol, word)
                .map(GotoDefinitionResponse::Scalar));
        }

        if let Some(method) = doc.method_at_offset(offset) {
            return Ok(Self::method_definition(&docs, &uri, doc, method, word)
                .map(GotoDefinitionResponse::Scalar));
        }

        if let Some(member) = doc.member_at_offset(offset) {
            if let Some(def_span) = doc.references.definition_at_offset(offset)
                && !doc.index.covers_import(def_span.start, def_span.end)
            {
                return Ok(Some(GotoDefinitionResponse::Scalar(Location::new(
                    uri.clone(),
                    offset_to_range(&doc.content, def_span.start, def_span.end),
                ))));
            }
            let owner = annotated_receiver_owner(doc, member)
                .unwrap_or_else(|| super::completion::type_base_name(&member.receiver_type));
            if let Some(field) = doc.index.symbols.iter().find(|symbol| {
                matches!(
                    symbol.kind,
                    tower_lsp::lsp_types::SymbolKind::PROPERTY
                        | tower_lsp::lsp_types::SymbolKind::FUNCTION
                ) && symbol.owner_type.as_deref() == Some(owner)
                    && symbol.name == word
            }) {
                if let Some(source) = &field.import_source {
                    return Ok(Self::resolve_import_location(&docs, &uri, source, word)
                        .map(GotoDefinitionResponse::Scalar));
                }
                return Ok(Some(GotoDefinitionResponse::Scalar(Location::new(
                    uri.clone(),
                    symbol_range(&doc.content, field),
                ))));
            }
            if let Some(location) = Self::imported_field_location(&docs, doc, owner, word) {
                return Ok(Some(GotoDefinitionResponse::Scalar(location)));
            }
            if let Some(location) =
                super::contract_navigation::inherited_definition(&docs, &uri, doc, owner, word)
            {
                return Ok(Some(GotoDefinitionResponse::Scalar(location)));
            }
            if let Some((binding, specifier)) =
                doc.index
                    .find_by_name(owner)
                    .into_iter()
                    .find_map(|symbol| {
                        symbol
                            .import_source
                            .as_deref()
                            .map(|source| (symbol, source))
                    })
                && let Some(path) = Self::resolve_editor_import(&docs, &uri, specifier)
                && let Ok(target_uri) = Url::from_file_path(path)
                && let Some(target) = docs.get(&target_uri)
                && let Some(field) = target.index.symbols.iter().find(|symbol| {
                    matches!(
                        symbol.kind,
                        tower_lsp::lsp_types::SymbolKind::PROPERTY
                            | tower_lsp::lsp_types::SymbolKind::FUNCTION
                    ) && symbol.owner_type.as_deref() == Some(imported_name(binding, &doc.content))
                        && symbol.name == word
                })
            {
                return Ok(Some(GotoDefinitionResponse::Scalar(Location::new(
                    target_uri.clone(),
                    symbol_range(&target.content, field),
                ))));
            }
            // A field is not an unrelated value with the same spelling.
            return Ok(None);
        }
        // Imports resolve through to the source file via the index path below;
        // a tracker hit on an import would land on the local rebinding.
        if let Some(def_span) = doc.references.definition_at_offset(offset)
            && !doc.index.covers_import(def_span.start, def_span.end)
        {
            return Ok(Some(GotoDefinitionResponse::Scalar(Location {
                uri: uri.clone(),
                range: offset_to_range(&doc.content, def_span.start, def_span.end),
            })));
        }

        if let Some(location) = find_def_in_doc(&docs, doc, &uri, word, Some(offset)) {
            return Ok(Some(GotoDefinitionResponse::Scalar(location)));
        }

        Ok(None)
    }
}

/// If the cursor offset is inside a string literal on an import line,
/// return the import path string (without quotes).
///
/// Matches lines like:
///   import { Foo } from "../types"
///   import { Bar } from "./bar"
pub(super) fn import_path_at_offset(source: &str, offset: usize) -> Option<String> {
    // Find the line containing the offset
    let before = &source[..offset];
    let line_start = before.rfind('\n').map(|i| i + 1).unwrap_or(0);
    let line_end = source[offset..]
        .find('\n')
        .map(|i| offset + i)
        .unwrap_or(source.len());
    let line = &source[line_start..line_end];

    // Must be an import line
    let trimmed = line.trim();
    if !trimmed.starts_with("import") {
        return None;
    }

    // Find the string literal — after "from" if present, otherwise after "import"
    let search_after = if let Some(from_pos) = line.find("from") {
        from_pos + 4
    } else {
        // Bare import: `import "../todo"` — search after "import"
        line.find("import").unwrap_or(0) + 6
    };
    let after_keyword = &line[search_after..];

    let (quote_char, pos) = match after_keyword.find('"') {
        Some(pos) => ('"', pos),
        None => ('\'', after_keyword.find('\'')?),
    };
    let quote_start = search_after + pos;

    // Find closing quote
    let after_open = &line[quote_start + 1..];
    let quote_end = after_open.find(quote_char)?;
    let string_content = &after_open[..quote_end];

    // Check that the cursor offset is within the string (including quotes)
    let abs_string_start = line_start + quote_start;
    let abs_string_end = line_start + quote_start + 1 + quote_end + 1; // inclusive of closing quote

    if offset >= abs_string_start && offset <= abs_string_end {
        Some(string_content.to_string())
    } else {
        None
    }
}
