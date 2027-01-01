use std::collections::HashMap;
use tangi_core::parser::ast::{ItemKind, TypeDef, TypeExprKind};
use tower_lsp::lsp_types::{Location, Url};

use super::{Document, TangiLsp, offset_to_position, offset_to_range};

fn member_location(
    documents: &HashMap<Url, Document>,
    uri: &Url,
    doc: &Document,
    contract: &str,
    member: &str,
) -> Option<Location> {
    if let Some(symbol) = doc.foreign.get(&format!("{contract}.{member}")) {
        return Some(Location::new(
            Url::from_file_path(&symbol.path).ok()?,
            tower_lsp::lsp_types::Range::new(
                tower_lsp::lsp_types::Position::new(symbol.start_pos.0, symbol.start_pos.1),
                tower_lsp::lsp_types::Position::new(symbol.end_pos.0, symbol.end_pos.1),
            ),
        ));
    }
    if let Some(symbol) = doc.index.symbols.iter().find(|symbol| {
        symbol.owner_type.as_deref() == Some(contract)
            && symbol.name == member
            && symbol.import_source.is_none()
    }) {
        return Some(Location::new(
            uri.clone(),
            super::goto_def::symbol_range(&doc.content, symbol),
        ));
    }
    let binding = doc
        .index
        .find_by_name(contract)
        .into_iter()
        .find(|symbol| symbol.import_source.is_some())?;
    let path = TangiLsp::resolve_editor_import(documents, uri, binding.import_source.as_deref()?)?;
    let target_uri = Url::from_file_path(&path).ok()?;
    let disk;
    let source = if let Some(target) = documents.get(&target_uri) {
        target.content.as_ref()
    } else {
        disk = std::fs::read_to_string(path).ok()?;
        &disk
    };
    let program = tangi_core::parser::Parser::new(source)
        .parse_program()
        .ok()?;
    let name = super::goto_def::imported_name(binding, &doc.content);
    for item in &program.items {
        let ItemKind::TypeDecl(declaration) = &item.kind else {
            continue;
        };
        if declaration.name != name {
            continue;
        }
        let field = match &declaration.def {
            TypeDef::Record(_) => declaration
                .def
                .record_fields()
                .find(|field| field.name == member),
            TypeDef::Alias(alias) => match &alias.kind {
                TypeExprKind::Record(fields) => fields.iter().find(|field| field.name == member),
                _ => None,
            },
            _ => None,
        }?;
        return Some(Location::new(
            target_uri,
            offset_to_range(source, field.span.start, field.span.end),
        ));
    }
    None
}

pub(super) fn implementation_definitions(
    documents: &HashMap<Url, Document>,
    uri: &Url,
    doc: &Document,
    offset: usize,
    word: &str,
) -> Vec<Location> {
    let Some(program) = &doc.typed_program else {
        return Vec::new();
    };
    let position = offset_to_position(&doc.content, offset);
    let Some(owner) = doc.index.symbols.iter().find_map(|symbol| {
        if symbol.name != word || symbol.import_source.is_some() {
            return None;
        }
        if symbol.kind == tower_lsp::lsp_types::SymbolKind::PROPERTY
            && !super::is_cursor_on_def_name(&doc.content, offset, symbol)
        {
            return None;
        }
        let owner = symbol.owner_type.as_deref()?;
        let range = super::goto_def::symbol_range(&doc.content, symbol);
        (range.start <= position && position < range.end).then_some(owner)
    }) else {
        return Vec::new();
    };
    let Some(declaration) = program.items.iter().find_map(|item| match &item.kind {
        ItemKind::TypeDecl(declaration) if declaration.name == owner => Some(declaration),
        _ => None,
    }) else {
        return Vec::new();
    };
    let mut locations = Vec::new();
    for contract in declaration
        .attrs
        .satisfies
        .iter()
        .map(String::as_str)
        .chain(
            declaration
                .attrs
                .class
                .as_deref()
                .filter(|base| !base.is_empty()),
        )
    {
        if let Some(location) = member_location(documents, uri, doc, contract, word) {
            if !locations.contains(&location) {
                locations.push(location);
            }
        }
    }
    locations
}

pub(super) fn inherited_definition(
    documents: &HashMap<Url, Document>,
    uri: &Url,
    doc: &Document,
    owner: &str,
    member: &str,
) -> Option<Location> {
    let program = doc.typed_program.as_ref()?;
    let mut current = owner;
    let mut seen = std::collections::HashSet::new();
    while seen.insert(current) {
        let declaration = program.items.iter().find_map(|item| match &item.kind {
            ItemKind::TypeDecl(declaration) if declaration.name == current => Some(declaration),
            _ => None,
        })?;
        let base = declaration
            .attrs
            .class
            .as_deref()
            .filter(|base| !base.is_empty())?;
        if let Some(location) = member_location(documents, uri, doc, base, member) {
            return Some(location);
        }
        current = base;
    }
    None
}
