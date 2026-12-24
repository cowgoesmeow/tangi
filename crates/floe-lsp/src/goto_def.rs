use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::{GotoDefinitionParams, GotoDefinitionResponse, Location, Url};

use super::{
    Document, FloeLsp, is_cursor_on_def_name, offset_to_range, position_to_offset, word_at_offset,
};

/// Search this document's symbol index. Imports resolve to their own module,
/// never to an unrelated open document with a coincidentally matching name.
fn find_def_in_doc(
    documents: &std::collections::HashMap<Url, Document>,
    doc: &Document,
    doc_uri: &Url,
    word: &str,
    cursor_offset: Option<usize>,
) -> Option<Location> {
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
    for sym in doc.index.find_by_name(word) {
        if let Some(source_spec) = &sym.import_source {
            if cursor_offset.is_some()
                && let Some(location) = FloeLsp::resolve_import_location(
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
            range: offset_to_range(&doc.content, sym.start, sym.end),
        });
    }
    None
}

/// Import spans begin with the exported name, before any local `as` alias.
pub(super) fn imported_name<'a>(sym: &'a super::index::Symbol, source: &'a str) -> &'a str {
    source
        .get(sym.start..sym.end)
        .and_then(|text| {
            text.split_whitespace()
                .find(|word| !matches!(*word, "trusted" | "for"))
        })
        .filter(|name| name.bytes().all(super::is_word_char))
        .unwrap_or(&sym.name)
}

impl FloeLsp {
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

        if super::config::is_config(&uri)
            && word_at_offset(&doc.content, offset) == "defineConfig"
            && let Some(binding) = doc
                .index
                .find_by_name("defineConfig")
                .into_iter()
                .find(|symbol| symbol.import_source.as_deref() == Some("floe/config"))
        {
            return Ok(Some(GotoDefinitionResponse::Scalar(Location::new(
                uri,
                offset_to_range(&doc.content, binding.start, binding.end),
            ))));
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

        if let Some(member) = doc.member_at_offset(offset) {
            let owner = member.receiver_type.to_string();
            let owner = owner.split('<').next().unwrap_or(&owner);
            if let Some(field) = doc.index.symbols.iter().find(|symbol| {
                symbol.kind == tower_lsp::lsp_types::SymbolKind::PROPERTY
                    && symbol.owner_type.as_deref() == Some(owner)
                    && symbol.name == word
            }) {
                return Ok(Some(GotoDefinitionResponse::Scalar(Location::new(
                    uri.clone(),
                    offset_to_range(&doc.content, field.start, field.end),
                ))));
            }
            if let Some((path, fields)) = doc.imported_fields.get(owner)
                && let Some(span) = fields.get(word)
                && let Ok(target_uri) = Url::from_file_path(path)
            {
                let source = docs
                    .get(&target_uri)
                    .map(|target| std::borrow::Cow::Borrowed(target.content.as_ref()))
                    .or_else(|| {
                        std::fs::read_to_string(path)
                            .ok()
                            .map(std::borrow::Cow::Owned)
                    });
                // Spread flattening can carry a field from a different source
                // declaration. Never jump to an unrelated range in that case.
                if let Some(source) = source
                    && source
                        .get(span.start..span.end)
                        .and_then(|field| field.split_once(':'))
                        .is_some_and(|(name, _)| name.trim() == word)
                {
                    return Ok(Some(GotoDefinitionResponse::Scalar(Location::new(
                        target_uri,
                        offset_to_range(&source, span.start, span.end),
                    ))));
                }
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
                    symbol.kind == tower_lsp::lsp_types::SymbolKind::PROPERTY
                        && symbol.owner_type.as_deref()
                            == Some(imported_name(binding, &doc.content))
                        && symbol.name == word
                })
            {
                return Ok(Some(GotoDefinitionResponse::Scalar(Location::new(
                    target_uri.clone(),
                    offset_to_range(&target.content, field.start, field.end),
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
