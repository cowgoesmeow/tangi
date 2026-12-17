use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use floe_core::parser::{
    Parser,
    ast::{ConstBinding, ItemKind, Program},
};
use floe_core::resolve::workspace;
use tower_lsp::lsp_types::{
    CompletionItem, CompletionItemKind, InsertTextFormat, Position, Range, TextEdit, Url,
};

pub(crate) fn auto_imports(
    uri: &Url,
    prefix: &str,
    documents: &HashMap<Url, crate::Document>,
    linked: &std::sync::Mutex<floe_core::interop::native::LinkedExports>,
) -> Vec<CompletionItem> {
    let Ok(source) = uri.to_file_path() else {
        return Vec::new();
    };
    let Some(base) = source.parent() else {
        return Vec::new();
    };
    let dependencies = dependencies(&source);
    let mut items = Vec::new();
    let mut modules = Vec::new();
    for dependency in dependencies {
        for (specifier, path) in workspace::linked_entries(base, &dependency) {
            if matches!(
                path.extension().and_then(|ext| ext.to_str()),
                Some("ts" | "tsx")
            ) {
                modules.push(specifier);
                continue;
            }
            let overlay = Url::from_file_path(&path)
                .ok()
                .and_then(|uri| documents.get(&uri))
                .and_then(|doc| doc.typed_program.as_ref());
            let names = overlay.map_or_else(|| disk_names(&path), exported_names);
            for (name, kind) in names {
                if name.starts_with(prefix) {
                    items.push(import_item(name, kind, &specifier));
                }
            }
        }
    }
    if !modules.is_empty()
        && let Ok(mut cache) = linked.lock()
        && let Ok(names) = cache.names(base, &modules)
    {
        for (specifier, name, function) in names {
            if name.starts_with(prefix) {
                let kind = if *function {
                    CompletionItemKind::FUNCTION
                } else {
                    CompletionItemKind::CONSTANT
                };
                items.push(import_item(name.clone(), kind, specifier));
            }
        }
    }
    items
}

pub(super) fn dependencies(source: &Path) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let Some(mut manifest) = workspace::manifest(source)
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
    else {
        return names;
    };
    for section in [
        "dependencies",
        "devDependencies",
        "peerDependencies",
        "optionalDependencies",
    ] {
        if let Some(entries) = manifest.get_mut(section)
            && let serde_json::Value::Object(entries) = entries.take()
        {
            names.extend(entries.into_iter().map(|(name, _)| name));
        }
    }
    names
}

fn disk_names(path: &Path) -> Vec<(String, CompletionItemKind)> {
    let Ok(source) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    exported_names(&Parser::parse_lossy(&source).0)
}

pub(crate) fn exported_names<T>(program: &Program<T>) -> Vec<(String, CompletionItemKind)> {
    let mut names = Vec::new();
    for item in &program.items {
        match &item.kind {
            ItemKind::Function(function) if function.exported => {
                names.push((function.name.clone(), CompletionItemKind::FUNCTION))
            }
            ItemKind::TypeDecl(decl) if decl.exported => {
                names.push((decl.name.clone(), CompletionItemKind::INTERFACE))
            }
            ItemKind::Const(decl) if decl.exported => {
                let mut add =
                    |name: &str| names.push((name.to_owned(), CompletionItemKind::CONSTANT));
                match &decl.binding {
                    ConstBinding::Name(name) => add(name),
                    ConstBinding::Tuple(fields) => fields.iter().for_each(|field| add(field)),
                    ConstBinding::Object(fields) => {
                        fields.iter().for_each(|field| add(field.bound_name()))
                    }
                }
            }
            ItemKind::ReExport(decl) => names.extend(decl.specifiers.iter().map(|specifier| {
                (
                    specifier.alias.as_ref().unwrap_or(&specifier.name).clone(),
                    CompletionItemKind::REFERENCE,
                )
            })),
            _ => {}
        }
    }
    names
}

pub(crate) fn import_item(
    name: String,
    kind: CompletionItemKind,
    specifier: &str,
) -> CompletionItem {
    CompletionItem {
        label: name.clone(),
        kind: Some(kind),
        detail: Some(format!("auto-import from {specifier}")),
        insert_text_format: Some(InsertTextFormat::PLAIN_TEXT),
        additional_text_edits: Some(vec![TextEdit {
            range: Range::new(Position::new(0, 0), Position::new(0, 0)),
            new_text: format!("import {{ {name} }} from \"{specifier}\"\n"),
        }]),
        insert_text: Some(name),
        ..Default::default()
    }
}
