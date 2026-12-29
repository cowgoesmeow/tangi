use std::collections::BTreeMap;
use std::path::Path;

use tower_lsp::lsp_types::{
    CompletionItem, CompletionItemKind, CompletionTextEdit, Range, TextEdit, Url,
};

use super::workspace;
use crate::offset_to_position;

fn import_prefix(source: &str, offset: usize) -> Option<&str> {
    let (head, typed) = source[..offset].rsplit_once('"')?;
    if typed.contains(['\n', '\r']) {
        return None;
    }
    let head = head.trim_end();
    let declaration = head.strip_suffix("from").unwrap_or(head).trim_end();
    let (preceding, tail) = declaration.rsplit_once("import")?;
    if !tail.is_empty() && (!head.ends_with("from") || tail.contains([';', '"'])) {
        return None;
    }
    preceding
        .rsplit('\n')
        .next()?
        .trim()
        .is_empty()
        .then_some(typed)
}

pub(crate) fn completions(uri: &Url, source: &str, offset: usize) -> Option<Vec<CompletionItem>> {
    let typed = import_prefix(source, offset)?;
    let file = uri.to_file_path().ok()?;
    let directory = file.parent()?;
    let mut candidates = BTreeMap::new();
    if typed.is_empty() || typed.starts_with('.') {
        let (base, prefix) = typed.rsplit_once('/').unwrap_or((".", ""));
        scan(&directory.join(base), prefix, base, true, &mut candidates);
    }
    if !typed.starts_with('.') {
        for name in workspace::dependencies(&file) {
            if name.starts_with(typed) {
                candidates.insert(name, CompletionItemKind::MODULE);
            }
        }
        // Only descend into an npm scope, never an arbitrary package subpath.
        let (scope, prefix) = typed.split_once('/').unwrap_or(("", typed));
        if !typed.contains('/') || (scope.starts_with('@') && !prefix.contains('/')) {
            for ancestor in directory.ancestors() {
                scan(
                    &ancestor.join("node_modules").join(scope),
                    prefix,
                    scope,
                    false,
                    &mut candidates,
                );
            }
        }
    }
    let range = Range::new(
        offset_to_position(source, offset - typed.len()),
        offset_to_position(source, offset),
    );
    Some(
        candidates
            .into_iter()
            .map(|(path, kind)| {
                let label = if path.starts_with('.') {
                    path.trim_end_matches('/')
                        .rsplit('/')
                        .next()
                        .unwrap_or(&path)
                        .to_owned()
                } else {
                    path.clone()
                };
                CompletionItem {
                    label,
                    kind: Some(kind),
                    text_edit: Some(CompletionTextEdit::Edit(TextEdit::new(range, path))),
                    ..Default::default()
                }
            })
            .collect(),
    )
}

fn scan(
    directory: &Path,
    prefix: &str,
    base: &str,
    local: bool,
    items: &mut BTreeMap<String, CompletionItemKind>,
) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if name.starts_with('.') || !name.starts_with(prefix) || name == "tangi.config.tg" {
            continue;
        }
        let path = entry.path();
        let (name, kind) = if path.is_dir() {
            if local || name.starts_with('@') {
                (name, CompletionItemKind::FOLDER)
            } else {
                (name, CompletionItemKind::MODULE)
            }
        } else if local
            && !name.ends_with(".d.ts")
            && matches!(
                path.extension().and_then(|ext| ext.to_str()),
                Some("tg" | "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs")
            )
        {
            let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
                continue;
            };
            (stem, CompletionItemKind::FILE)
        } else {
            continue;
        };
        let mut specifier = if base.is_empty() {
            name.to_owned()
        } else {
            format!("{base}/{name}")
        };
        if kind == CompletionItemKind::FOLDER {
            specifier.push('/');
        }
        items.insert(specifier, kind);
    }
}
