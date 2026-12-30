use std::collections::{HashMap, HashSet};

use tower_lsp::jsonrpc::{Error, Result};
use tower_lsp::lsp_types::{
    PrepareRenameResponse, RenameParams, TextDocumentPositionParams, TextEdit, Url, WorkspaceEdit,
};

use tangi_core::lexer::span::Span;
use tangi_core::parser::ast::ItemKind;

use super::{
    Document, TangiLsp, offset_to_range, position_to_offset, word_at_offset, word_range_at_offset,
};

impl TangiLsp {
    pub(super) async fn handle_prepare_rename(
        &self,
        params: TextDocumentPositionParams,
    ) -> Result<Option<PrepareRenameResponse>> {
        let snapshot = self.refactor_snapshot().await?;
        let docs = &snapshot.docs;
        let Some(doc) = docs.get(&params.text_document.uri) else {
            return Ok(None);
        };

        let offset = position_to_offset(&doc.content, params.position);
        let word = word_at_offset(&doc.content, offset);
        if word.is_empty() {
            return Ok(None);
        }
        if !is_safe_rename_origin(docs, &params.text_document.uri, doc, offset, word) {
            return Ok(None);
        }

        let Some((name_start, name_end)) = renameable_word_range(doc, offset, word) else {
            return Ok(None);
        };

        Ok(Some(PrepareRenameResponse::Range(offset_to_range(
            &doc.content,
            name_start,
            name_end,
        ))))
    }

    pub(super) async fn handle_rename(
        &self,
        params: RenameParams,
    ) -> Result<Option<WorkspaceEdit>> {
        if !is_valid_identifier(&params.new_name) {
            return Err(Error::invalid_params(format!(
                "`{}` is not a valid identifier",
                params.new_name
            )));
        }

        let uri = params.text_document_position.text_document.uri;
        let position = params.text_document_position.position;

        let snapshot = self.refactor_snapshot().await?;
        let docs = &snapshot.docs;
        let Some(doc) = docs.get(&uri) else {
            return Ok(None);
        };

        let offset = position_to_offset(&doc.content, position);
        let word = word_at_offset(&doc.content, offset);
        if word.is_empty() || word == params.new_name {
            return Ok(None);
        }

        let Some(def_span) = resolve_def_span(doc, offset, word) else {
            return Ok(None);
        };
        if !is_safe_rename_origin(docs, &uri, doc, offset, word) {
            return Ok(None);
        }
        // Never reinterpret an unresolved imported name as its local alias.
        let mut origin = (&uri, def_span);
        if resolve_method(doc, offset, word).is_none()
            && let Some(sym) = import_at(doc, def_span)
            && sym.name != word
        {
            let Some(target) = import_target(docs, &uri, sym) else {
                return Ok(None);
            };
            origin = target;
        }

        let mut shorthand_sites = HashMap::new();
        let mut changes: HashMap<Url, Vec<TextEdit>> = HashMap::new();
        for_each_symbol_site(
            docs,
            origin.0,
            origin.1,
            resolve_method(doc, offset, word),
            true,
            true,
            |site_uri, source, start, end| {
                let shorthand = shorthand_sites
                    .entry(site_uri.clone())
                    .or_insert_with(|| object_shorthand_sites(&docs[site_uri]))
                    .contains(&(start, end));
                let edit_end = if shorthand {
                    let tail = &source[end..];
                    let trimmed = tail.trim_start();
                    if trimmed.starts_with(':') {
                        end + tail.len() - trimmed.len() + 1
                    } else {
                        end
                    }
                } else {
                    end
                };
                changes.entry(site_uri.clone()).or_default().push(TextEdit {
                    range: offset_to_range(source, start, edit_end),
                    new_text: if shorthand {
                        format!("{}: {}", &source[start..end], params.new_name)
                    } else {
                        params.new_name.clone()
                    },
                });
            },
        );
        // The tracker records binding identities, not lexical scope extents.
        // Without proof that an existing spelling is outside every affected
        // scope, refuse the operation instead of silently capturing it.
        let collision = Self::rename_collision(
            docs,
            doc,
            resolve_method(doc, offset, word),
            &changes,
            &params.new_name,
        );
        if collision {
            return Err(Error::invalid_params(format!(
                "`{}` already occurs in an affected document",
                params.new_name
            )));
        }

        for edits in changes.values_mut() {
            edits.sort_by_key(|edit| (edit.range.start, edit.range.end));
            edits.dedup();
        }
        if changes.is_empty() {
            return Ok(None);
        }

        self.refactor_edit(snapshot, changes).await
    }
    fn rename_collision(
        docs: &HashMap<Url, Document>,
        doc: &Document,
        method: Option<&super::index::Symbol>,
        changes: &HashMap<Url, Vec<TextEdit>>,
        new_name: &str,
    ) -> bool {
        if let Some(method) = method {
            doc.index
                .symbols
                .iter()
                .any(|symbol| symbol.owner_type == method.owner_type && symbol.name == new_name)
                || changes.iter().any(|(uri, edits)| {
                    let document = &docs[uri];
                    edits.iter().any(|edit| {
                        let offset = position_to_offset(&document.content, edit.range.start);
                        super::completion::is_pipe_context(&document.content, offset)
                            && document
                                .index
                                .completions_at(offset)
                                .iter()
                                .any(|symbol| symbol.name == new_name)
                    })
                })
        } else {
            changes.keys().any(|uri| {
                let doc = &docs[uri];
                contains_name(doc, new_name)
                    && changes[uri].iter().any(|edit| {
                        let start = position_to_offset(&doc.content, edit.range.start);
                        let end = position_to_offset(&doc.content, edit.range.end);
                        doc.content.get(start..end) != Some(new_name)
                    })
            })
        }
    }
}

/// The typed tree retains the value's source span for shorthand fields.
/// Use syntax to distinguish `{ key }` from `{ key: key }`, then let the
/// reference tracker decide which binding (including shadows) is renamed.
fn object_shorthand_sites(doc: &Document) -> HashSet<(usize, usize)> {
    doc.typed_program
        .as_ref()
        .map_or_else(HashSet::new, |program| {
            shorthand_sites(&doc.content, program)
        })
}

fn collect_after_colon(tokens: &[tangi_core::lexer::token::Token], offsets: &mut HashSet<usize>) {
    use tangi_core::lexer::token::{TemplatePart, TokenKind};
    offsets.extend(
        tokens
            .windows(2)
            .filter(|pair| pair[0].kind == TokenKind::Colon)
            .map(|pair| pair[1].span.start),
    );
    for token in tokens {
        if let TokenKind::TemplateLiteral(parts) = &token.kind {
            for part in parts {
                if let TemplatePart::Interpolation(tokens) = part {
                    collect_after_colon(tokens, offsets);
                }
            }
        }
    }
}

fn shorthand_sites(
    source: &str,
    program: &tangi_core::parser::ast::TypedProgram,
) -> HashSet<(usize, usize)> {
    use tangi_core::lexer::Lexer;
    use tangi_core::parser::ast::{
        Arg, ExprKind, Pattern, PatternKind, TypedExpr, VariantPatternFields,
    };

    let mut sites = HashSet::new();
    let tokens = Lexer::new(source).tokenize();
    let mut after_colon = HashSet::new();
    collect_after_colon(&tokens, &mut after_colon);
    fn pattern_sites(
        pattern: &Pattern,
        source: &str,
        after_colon: &HashSet<usize>,
        sites: &mut HashSet<(usize, usize)>,
    ) {
        match &pattern.kind {
            PatternKind::Record { fields }
            | PatternKind::Variant {
                fields: VariantPatternFields::Named(fields),
                ..
            } => {
                for (key, value) in fields {
                    if source.get(value.span.start..value.span.end) == Some(key.as_str())
                        && !after_colon.contains(&value.span.start)
                    {
                        sites.insert((value.span.start, value.span.end));
                    }
                    pattern_sites(value, source, after_colon, sites);
                }
            }
            PatternKind::Tuple(fields)
            | PatternKind::Array {
                elements: fields, ..
            }
            | PatternKind::Variant {
                fields: VariantPatternFields::Positional(fields),
                ..
            } => {
                for value in fields {
                    pattern_sites(value, source, after_colon, sites);
                }
            }
            _ => {}
        }
    }
    tangi_core::walk::walk_program(program, &mut |expr: &TypedExpr| {
        let mut field = |key: &str, start: usize, end: usize| {
            if source.get(start..end) == Some(key) && !after_colon.contains(&start) {
                sites.insert((start, end));
            }
        };
        match &expr.kind {
            ExprKind::Object(fields) => {
                for (key, value) in fields {
                    field(key, value.span.start, value.span.end);
                }
            }
            ExprKind::Construct { args, .. } | ExprKind::Call { args, .. } => {
                for arg in args {
                    if let Arg::Named { label, value } = arg {
                        let text = source.get(value.span.start..value.span.end).unwrap_or("");
                        if text
                            .trim_end()
                            .strip_suffix(':')
                            .is_some_and(|text| text.trim_end() == label)
                        {
                            field(label, value.span.start, value.span.start + label.len());
                        } else {
                            field(label, value.span.start, value.span.end);
                        }
                    }
                }
            }
            ExprKind::Match { arms, .. } => {
                for arm in arms {
                    pattern_sites(&arm.pattern, source, &after_colon, &mut sites);
                }
            }
            _ => {}
        }
    });
    sites
}

fn reference_spelling(source: &str) -> &str {
    let source = source.trim_end();
    source.strip_suffix(':').unwrap_or(source).trim_end()
}

/// Resolve tracker uses or the exact declaration name token.
pub(super) fn resolve_method<'a>(
    doc: &'a Document,
    offset: usize,
    word: &str,
) -> Option<&'a super::index::Symbol> {
    if let Some(method) = doc.method_at_offset(offset) {
        return Some(method);
    }
    doc.index.symbols.iter().find(|symbol| {
        symbol.kind == tower_lsp::lsp_types::SymbolKind::FUNCTION
            && symbol.owner_type.is_some()
            && symbol.import_source.is_none()
            && name_range_in_def(
                &doc.content,
                Span::new(symbol.start, symbol.end, 0, 0),
                word,
            )
            .is_some_and(|(start, end)| start <= offset && offset <= end)
            && symbol.name == word
    })
}

pub(super) fn resolve_def_span(doc: &Document, offset: usize, word: &str) -> Option<Span> {
    if resolve_method(doc, offset, word).is_some() {
        let (start, end) = word_range_at_offset(&doc.content, offset)?;
        return Some(Span::new(start, end, 0, 0));
    }
    if let Some(span) = doc.references.definition_at_offset(offset)
        && doc.references.find_references(span).iter().any(|site| {
            (site.start..=site.end).contains(&offset)
                && reference_spelling(&doc.content[site.start..site.end]) == word
        })
    {
        return Some(span);
    }
    for sym in &doc.index.symbols {
        if sym.import_source.is_some()
            && (sym.start..=sym.end).contains(&offset)
            && super::goto_def::imported_name(sym, &doc.content) == word
            && let Some((start, end)) =
                name_range_in_def(&doc.content, Span::new(sym.start, sym.end, 0, 0), word)
            && offset >= start
            && offset <= end
            && let Some(span) = doc.references.definitions().find_map(|(_, span)| {
                (span.start == sym.start && span.end == sym.end).then_some(span)
            })
        {
            return Some(span);
        }
    }
    doc.references.definitions().find_map(|(name, span)| {
        if name != word || !(span.start..=span.end).contains(&offset) {
            return None;
        }
        let (start, end) = name_range_in_def(&doc.content, span, name)?;
        (start..=end).contains(&offset).then_some(span)
    })
}

fn name_range_in_def(source: &str, def_span: Span, name: &str) -> Option<(usize, usize)> {
    let text = source.get(def_span.start..def_span.end.min(source.len()))?;
    let tokens = tangi_core::lexer::Lexer::new(text).tokenize();
    if let Some(pair) = tokens.windows(2).find(|pair| {
        pair[0].kind == tangi_core::lexer::token::TokenKind::Fn
            && text.get(pair[1].span.start..pair[1].span.end) == Some(name)
    }) {
        return Some((
            def_span.start + pair[1].span.start,
            def_span.start + pair[1].span.end,
        ));
    }
    let token = tokens
        .iter()
        .find(|token| text.get(token.span.start..token.span.end) == Some(name))?;
    Some((
        def_span.start + token.span.start,
        def_span.start + token.span.end,
    ))
}

fn import_at(doc: &Document, span: Span) -> Option<&super::index::Symbol> {
    doc.index.symbols.iter().find(|s| {
        s.owner_type.is_none()
            && s.import_source.is_some()
            && s.start == span.start
            && s.end == span.end
    })
}

fn import_target<'a>(
    docs: &'a HashMap<Url, Document>,
    uri: &Url,
    sym: &super::index::Symbol,
) -> Option<(&'a Url, Span)> {
    // Foreign modules have no Tangi binding tracker. Never fall back to
    // editing the exported spelling in an import of a TS/JS declaration.
    let name = super::goto_def::imported_name(sym, &docs[uri].content);
    let path = TangiLsp::resolve_editor_import(docs, uri, sym.import_source.as_ref()?)?;
    if path.extension().and_then(|ext| ext.to_str()) != Some("tg") {
        return None;
    }
    let target = Url::from_file_path(path).ok()?;
    export_target(docs, &target, name, &mut HashSet::new())
}

fn export_target<'a>(
    docs: &'a HashMap<Url, Document>,
    uri: &Url,
    name: &str,
    visited: &mut HashSet<(Url, String)>,
) -> Option<(&'a Url, Span)> {
    let key = (uri.clone(), name.to_owned());
    if !visited.insert(key.clone()) {
        return None;
    }
    let (uri, doc) = docs.get_key_value(uri)?;
    let mut candidates: Vec<_> = doc
        .references
        .definitions()
        .filter_map(|(binding, span)| {
            (binding == name && is_export(doc, span)).then_some((uri, span))
        })
        .collect();
    for item in &doc.typed_program.as_ref()?.items {
        let ItemKind::ReExport(export) = &item.kind else {
            continue;
        };
        for specifier in &export.specifiers {
            if specifier.alias.as_deref().unwrap_or(&specifier.name) != name {
                continue;
            }
            let path = TangiLsp::resolve_editor_import(docs, uri, &export.source)?;
            let target = Url::from_file_path(path).ok()?;
            candidates.push(export_target(docs, &target, &specifier.name, visited)?);
        }
    }
    visited.remove(&key);
    if candidates.len() == 1 {
        candidates.pop()
    } else {
        None
    }
}

type ExportSurface = (Url, String);
type ReExportSite = (Url, usize, usize);

fn reexport_surfaces(
    docs: &HashMap<Url, Document>,
    target: (&Url, Span),
    name: &str,
    preserve_aliases: bool,
) -> Option<(Vec<ExportSurface>, Vec<ReExportSite>)> {
    let mut surfaces = vec![(target.0.clone(), name.to_owned())];
    let mut seen: HashSet<_> = surfaces.iter().cloned().collect();
    let mut sites = Vec::new();
    let mut index = 0;
    while index < surfaces.len() {
        let (source_uri, name) = surfaces[index].clone();
        index += 1;
        for (uri, doc) in docs {
            for item in &doc.typed_program.as_ref()?.items {
                let ItemKind::ReExport(export) = &item.kind else {
                    continue;
                };
                for specifier in &export.specifiers {
                    if specifier.name != name {
                        continue;
                    }
                    let path = TangiLsp::resolve_editor_import(docs, uri, &export.source)?;
                    if Url::from_file_path(path).ok()? != source_uri {
                        continue;
                    }
                    let exposed = specifier.alias.as_deref().unwrap_or(&specifier.name);
                    if export_target(docs, uri, exposed, &mut HashSet::new())? != target {
                        return None;
                    }
                    let (start, end) = name_range_in_def(&doc.content, specifier.span, &name)?;
                    sites.push((uri.clone(), start, end));
                    if (!preserve_aliases || specifier.alias.is_none())
                        && seen.insert((uri.clone(), exposed.to_owned()))
                    {
                        surfaces.push((uri.clone(), exposed.to_owned()));
                    }
                }
            }
        }
    }
    Some((surfaces, sites))
}

fn is_export(doc: &Document, span: Span) -> bool {
    doc.index.symbols.iter().any(|sym| {
        sym.start == span.start
            && sym.end == span.end
            && sym.import_source.is_none()
            && (sym.detail.starts_with("export ") || sym.detail.starts_with("internal "))
    })
}

/// Gather only bindings with the same resolved file and tracker definition.
pub(super) fn for_each_symbol_site<F>(
    docs: &HashMap<Url, Document>,
    origin_uri: &Url,
    origin_span: Span,
    method: Option<&super::index::Symbol>,
    include_decl: bool,
    preserve_aliases: bool,
    mut visit: F,
) where
    F: FnMut(&Url, &str, usize, usize),
{
    if let Some(method) = method {
        for_each_method_site(docs, origin_uri, method, include_decl, &mut visit);
        return;
    }
    let origin = &docs[origin_uri];
    let target = import_at(origin, origin_span)
        .filter(|sym| {
            !preserve_aliases || super::goto_def::imported_name(sym, &origin.content) == sym.name
        })
        .and_then(|sym| import_target(docs, origin_uri, sym))
        .unwrap_or((origin_uri, origin_span));
    let target_doc = &docs[target.0];
    let Some((name, _)) = target_doc
        .references
        .definitions()
        .find(|(_, s)| *s == target.1)
    else {
        return;
    };
    let (surfaces, export_sites) = if is_export(target_doc, target.1) {
        let Some(surfaces) = reexport_surfaces(docs, target, name, preserve_aliases) else {
            return;
        };
        surfaces
    } else {
        (Vec::new(), Vec::new())
    };
    let mut binding = |uri: &Url, doc: &Document, span: Span, label: &str, uses: bool| {
        if include_decl && let Some((start, end)) = name_range_in_def(&doc.content, span, label) {
            visit(uri, &doc.content, start, end);
        }
        if uses {
            for site in doc.references.find_references(span) {
                if reference_spelling(&doc.content[site.start..site.end]) == label {
                    visit(uri, &doc.content, site.start, site.start + label.len());
                }
            }
        }
    };
    binding(target.0, target_doc, target.1, name, true);
    if !is_export(target_doc, target.1) {
        return;
    }

    // Only imports of this particular export can extend the search. Local
    // definitions (including shadowed parameters) never need path resolution.
    for (uri, doc) in docs {
        for sym in &doc.index.symbols {
            let Some(source) = &sym.import_source else {
                continue;
            };
            let imported = super::goto_def::imported_name(sym, &doc.content);
            if !surfaces.iter().any(|(_, name)| name == imported) {
                continue;
            }
            let Some(path) = TangiLsp::resolve_editor_import(docs, uri, source) else {
                continue;
            };
            let Ok(source_uri) = Url::from_file_path(path) else {
                continue;
            };
            if !surfaces
                .iter()
                .any(|(uri, name)| uri == &source_uri && name == imported)
            {
                continue;
            }
            let Some((_, span)) = doc
                .references
                .definitions()
                .find(|(_, s)| s.start == sym.start && s.end == sym.end)
            else {
                continue;
            };
            if preserve_aliases && sym.name != imported {
                binding(uri, doc, span, imported, false);
            } else {
                binding(uri, doc, span, &sym.name, true);
            }
        }
    }
    for (uri, start, end) in export_sites {
        visit(&uri, &docs[&uri].content, start, end);
    }
}

fn method_identity(
    docs: &HashMap<Url, Document>,
    uri: &Url,
    method: &super::index::Symbol,
) -> Option<(Url, usize, String)> {
    let target = match &method.import_source {
        Some(source) => {
            Url::from_file_path(TangiLsp::method_source_path(docs, uri, source)?).ok()?
        }
        None => uri.clone(),
    };
    // A re-export can change the visible owner, never the defining impl's span.
    Some((target, method.start, method.name.clone()))
}

fn for_each_method_site(
    docs: &HashMap<Url, Document>,
    uri: &Url,
    method: &super::index::Symbol,
    include_decl: bool,
    visit: &mut impl FnMut(&Url, &str, usize, usize),
) {
    let Some(identity) = method_identity(docs, uri, method) else {
        return;
    };
    for (site_uri, doc) in docs {
        if include_decl && site_uri == &identity.0 {
            for declaration in &doc.index.symbols {
                if declaration.kind == tower_lsp::lsp_types::SymbolKind::FUNCTION
                    && declaration.import_source.is_none()
                    && declaration.start == identity.1
                    && declaration.name == identity.2
                    && let Some((start, end)) = name_range_in_def(
                        &doc.content,
                        Span::new(declaration.start, declaration.end, 0, 0),
                        &identity.2,
                    )
                {
                    visit(site_uri, &doc.content, start, end);
                }
            }
        }
        // Tokenization excludes strings/comments; typed receiver resolution
        // distinguishes same-spelled methods, fields and lexical functions.
        fn tokens(entries: &[tangi_core::lexer::token::Token], visit: &mut impl FnMut(Span)) {
            use tangi_core::lexer::token::{TemplatePart, TokenKind};
            for token in entries {
                visit(token.span);
                if let TokenKind::TemplateLiteral(parts) = &token.kind {
                    for part in parts {
                        if let TemplatePart::Interpolation(nested) = part {
                            tokens(nested, visit);
                        }
                    }
                }
            }
        }
        tokens(
            &tangi_core::lexer::Lexer::new(&doc.content).tokenize(),
            &mut |span| {
                if doc.content.get(span.start..span.end) == Some(identity.2.as_str())
                    && let Some(candidate) = doc.method_at_offset(span.start)
                    && method_identity(docs, site_uri, candidate).as_ref() == Some(&identity)
                {
                    visit(site_uri, &doc.content, span.start, span.end);
                }
            },
        );
    }
}

fn renameable_word_range(doc: &Document, offset: usize, word: &str) -> Option<(usize, usize)> {
    let def_span = resolve_def_span(doc, offset, word)?;
    if let Some(name_range) = name_range_in_def(&doc.content, def_span, word)
        && offset >= name_range.0
        && offset <= name_range.1
    {
        return Some(name_range);
    }
    word_range_at_offset(&doc.content, offset)
}

fn is_safe_rename_origin(
    docs: &HashMap<Url, Document>,
    uri: &Url,
    doc: &Document,
    offset: usize,
    word: &str,
) -> bool {
    let Some(span) = resolve_def_span(doc, offset, word) else {
        return false;
    };
    if doc.references.is_implicit(span) {
        return false;
    }
    let Some(sym) = import_at(doc, span) else {
        return true;
    };
    let imported = super::goto_def::imported_name(sym, &doc.content);
    // Only an explicit local alias can be renamed independently of a
    // foreign or unresolved export.
    (sym.name != imported && word == sym.name)
        || import_target(docs, uri, sym).is_some_and(|(target, span)| {
            docs[target]
                .references
                .definitions()
                .any(|(name, definition)| name == imported && definition == span)
        })
}

fn contains_name(doc: &Document, name: &str) -> bool {
    if doc
        .references
        .definitions()
        .any(|(binding, _)| binding == name)
    {
        return true;
    }
    let mut lexer = tangi_core::lexer::Lexer::new(&doc.content);
    loop {
        let token = lexer.next_token();
        if token.kind == tangi_core::lexer::token::TokenKind::Eof {
            return false;
        }
        if token_contains_name(&token.kind, name) {
            return true;
        }
    }
}

fn token_contains_name(kind: &tangi_core::lexer::token::TokenKind, name: &str) -> bool {
    use tangi_core::lexer::token::{TemplatePart, TokenKind, lookup_keyword};

    match kind {
        TokenKind::Identifier(identifier) => identifier == name,
        TokenKind::TemplateLiteral(parts) => parts.iter().any(|part| match part {
            TemplatePart::Interpolation(tokens) => tokens
                .iter()
                .any(|token| token_contains_name(&token.kind, name)),
            TemplatePart::Raw(_) => false,
        }),
        _ => kind.can_bind() && lookup_keyword(name).as_ref() == Some(kind),
    }
}

fn is_valid_identifier(s: &str) -> bool {
    // `_` is a discard pattern, not a binding. Renaming a real binding
    // to it would silently disconnect its references.
    if s == "_" {
        return false;
    }
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && tangi_core::lexer::Lexer::new(s)
            .next_token()
            .kind
            .can_bind()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sp(start: usize, end: usize) -> Span {
        Span::new(start, end, 1, start + 1)
    }

    #[test]
    fn constructor_and_nested_pattern_shorthand_preserves_labels() {
        let source = concat!(
            "struct Quote { bags: number }\n",
            "enum Shipment { Packed { bags: number }, Empty, }\n",
            "const bags = 2\n",
            "const quote = Quote { bags }\n",
            "const explicit = Quote { bags: bags }\n",
            "const colon = Quote { bags: }\n",
            "export fn count(x: Shipment) { match x { Packed { bags } -> bags, Empty -> 0 } }\n",
        );
        let program = tangi_core::parser::Parser::new(source)
            .parse_program()
            .unwrap();
        let analysed = tangi_core::analyse::analyse_parsed(
            program,
            tangi_core::analyse::ModuleInputs::default(),
        );
        let sites = shorthand_sites(source, &analysed.program);
        for label in ["Quote { ", "Packed { "] {
            let offset = source.find(&format!("{label}bags }}")).unwrap() + label.len();
            assert!(sites.contains(&(offset, offset + 4)), "{offset}: {sites:?}");
        }
        let colon = source.find("bags: }").unwrap();
        assert!(sites.contains(&(colon, colon + 4)));
        let explicit = source.find("bags: bags").unwrap() + 6;
        assert!(!sites.contains(&(explicit, explicit + 4)));
    }

    #[test]
    fn name_range_in_def_finds_first_occurrence() {
        let src = "fn foo() = foo()";
        let def = sp(0, src.len());
        assert_eq!(name_range_in_def(src, def, "foo"), Some((3, 6)));
    }

    #[test]
    fn valid_identifier_accepts_normal_names() {
        assert!(is_valid_identifier("foo"));
        assert!(is_valid_identifier("_foo"));
        assert!(is_valid_identifier("foo_bar2"));
    }

    #[test]
    fn valid_identifier_rejects_bad_input() {
        assert!(!is_valid_identifier(""));
        assert!(!is_valid_identifier("_"));
        assert!(!is_valid_identifier("2foo"));
        assert!(!is_valid_identifier("foo bar"));
        assert!(!is_valid_identifier("foo-bar"));
    }
}
