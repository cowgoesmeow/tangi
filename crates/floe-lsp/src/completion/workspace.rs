use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use floe_core::parser::{
    Parser,
    ast::{ConstBinding, ItemKind, Program},
};
use floe_core::resolve::workspace;
use tower_lsp::lsp_types::{
    CompletionItem, CompletionItemKind, InsertTextFormat, Position, Range, TextEdit, Url,
};

/// Only offer imports accepted by the compiler and safe in a quoted specifier.
pub(crate) fn relative_import_specifier(source: &Url, target: &Url) -> Option<String> {
    let source = source.to_file_path().ok()?;
    let target = target.to_file_path().ok()?;
    if !floe_core::build::package_compiler::is_test_module(&source)
        && floe_core::build::package_compiler::is_test_module(&target)
    {
        return None;
    }
    let specifier = floe_core::suggestions::relative_import_path(source.parent()?, &target)?;
    (!specifier.contains(['"', '\\', '\n', '\r'])).then_some(specifier)
}

pub(crate) struct AutoImports {
    pub items: Vec<CompletionItem>,
    base: Option<PathBuf>,
    modules: Vec<String>,
}

impl AutoImports {
    pub async fn finish(
        mut self,
        prefix: String,
        linked: std::sync::Arc<tokio::sync::Mutex<floe_core::interop::native::LinkedExports>>,
    ) -> Vec<CompletionItem> {
        if self.modules.is_empty() {
            return self.items;
        }
        // Waiting completions stay cancellable and consume no blocking workers.
        let mut cache = linked.lock_owned().await;
        tokio::task::spawn_blocking(move || {
            if let Some(base) = self.base
                && let Ok(names) = cache.names(&base, &self.modules)
            {
                for (specifier, name, function) in names {
                    if name.starts_with(&prefix) {
                        let kind = if *function {
                            CompletionItemKind::FUNCTION
                        } else {
                            CompletionItemKind::CONSTANT
                        };
                        self.items.push(import_item(name.clone(), kind, specifier));
                    }
                }
            }
            self.items
        })
        .await
        .expect("LSP auto-import worker panicked")
    }
}

pub(crate) fn auto_imports(
    uri: &Url,
    prefix: &str,
    documents: &HashMap<Url, crate::Document>,
) -> AutoImports {
    let Ok(source) = uri.to_file_path() else {
        return AutoImports {
            items: Vec::new(),
            base: None,
            modules: Vec::new(),
        };
    };
    let Some(base) = source.parent() else {
        return AutoImports {
            items: Vec::new(),
            base: None,
            modules: Vec::new(),
        };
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
    AutoImports {
        items,
        base: Some(base.to_owned()),
        modules,
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use tokio::sync::Mutex;

    fn plan(root: &Path) -> AutoImports {
        AutoImports {
            items: Vec::new(),
            base: Some(root.to_owned()),
            modules: vec!["./identity".into()],
        }
    }

    #[tokio::test]
    async fn foreign_completion_revalidates_dependency_and_releases_session() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("identity.ts");
        let cache = Arc::new(Mutex::new(Default::default()));
        let weak = Arc::downgrade(&cache);
        for revision in 0..12 {
            let name = format!("changed{revision}");
            std::fs::write(&path, format!("export const {name}: number = 1;")).unwrap();
            let items = plan(dir.path()).finish(String::new(), cache.clone()).await;
            assert_eq!(
                items
                    .iter()
                    .map(|item| item.label.as_str())
                    .collect::<Vec<_>>(),
                vec![name.as_str()]
            );
        }
        drop(cache);
        assert!(
            weak.upgrade().is_none(),
            "completion retained closed session"
        );
    }

    #[tokio::test]
    async fn cancelled_foreign_completion_does_not_block_runtime_or_retain_session() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("identity.ts"), "export const value = 1;").unwrap();
        let cache = Arc::new(Mutex::new(Default::default()));
        let weak = Arc::downgrade(&cache);
        let locked = cache.lock().await;
        let tasks: Vec<_> = (0..64)
            .map(|_| tokio::spawn(plan(dir.path()).finish(String::new(), cache.clone())))
            .collect();
        tokio::task::yield_now().await;
        for task in tasks {
            task.abort();
            assert!(task.await.unwrap_err().is_cancelled());
        }
        drop(locked);
        drop(cache);
        assert!(
            weak.upgrade().is_none(),
            "cancelled completion retained session"
        );
    }
}
