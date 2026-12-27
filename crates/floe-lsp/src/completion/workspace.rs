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

/// Open buffers replace disk exports; unopened project files remain discoverable.
pub(crate) fn local_imports(
    uri: &Url,
    prefix: &str,
    documents: &HashMap<Url, crate::Document>,
    pipe: Option<Option<&str>>,
) -> Vec<CompletionItem> {
    let Ok(source) = uri.to_file_path() else { return Vec::new() };
    let Some(base) = source.parent() else { return Vec::new() };
    let root = crate::find_project_dir(base);
    let mut pending = vec![root.clone()];
    let mut paths = BTreeSet::new();
    while let Some(directory) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(directory) else { continue };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else { continue };
            let path = entry.path();
            if kind.is_dir() {
                if !matches!(entry.file_name().to_str(),
                    Some("node_modules" | "target" | "dist"))
                    && !entry.file_name().to_string_lossy().starts_with('.')
                {
                    pending.push(path);
                }
            } else if kind.is_file() && path.extension().is_some_and(|ext| ext == "fl") {
                paths.insert(path);
            }
        }
    }
    paths.extend(documents.keys().filter_map(|uri| uri.to_file_path().ok())
        .filter(|path| path.starts_with(&root) && path.extension().is_some_and(|ext| ext == "fl")));
    let current = documents.get(uri).map(|doc| Parser::parse_lossy(&doc.content).0);
    let mut items = Vec::new();
    for path in paths {
        let Ok(target) = Url::from_file_path(&path) else { continue };
        if target == *uri || path.file_name().is_some_and(|name| name == "floe.config.fl") {
            continue;
        }
        let canonical_path = path.canonicalize().unwrap_or_else(|_| path.clone());
        let Some(specifier) = relative_import_specifier(uri, &target) else { continue };
        let disk;
        let content = if let Some(doc) = documents.get(&target) {
            &*doc.content
        } else {
            let Ok(content) = std::fs::read_to_string(&path) else { continue };
            disk = content;
            &disk
        };
        let program = Parser::parse_lossy(content).0;
        for (name, kind) in exported_names(&program) {
            if !name.starts_with(prefix) { continue }
            // Aliases already expose this exported binding under a local name.
            if current.as_ref().is_some_and(|program| program.items.iter().any(|item| {
                let ItemKind::Import(import) = &item.kind else { return false };
                import.specifiers.iter().any(|entry| entry.name == name)
                    && crate::FloeLsp::resolve_editor_import(documents, uri, &import.source)
                        .is_some_and(|resolved| {
                            resolved == path || resolved == canonical_path
                        })
            })) {
                continue;
            }
            let mut item = import_item(name.clone(), kind, &specifier);
            if let Some(receiver) = pipe {
                let Some(function) = program.items.iter().find_map(|item| match &item.kind {
                    ItemKind::Function(function) if function.name == name => Some(function),
                    _ => None,
                }) else { continue };
                let Some(first) = function.params.first() else { continue };
                let compatible = receiver.zip(first.type_ann.as_ref()).is_some_and(|(receiver, ty)| {
                    super::is_pipe_compatible(&crate::index::type_expr_to_string(ty), receiver)
                });
                item.sort_text = Some(format!("{}1{name}", if compatible { "0" } else { "1" }));
                let params = function.params.iter().map(|param| {
                    param.type_ann.as_ref().map_or_else(
                        || param.name.clone(),
                        |ty| format!("{}: {}", param.name, crate::index::type_expr_to_string(ty)),
                    )
                }).collect::<Vec<_>>().join(", ");
                item.detail = Some(format!("fn {name}({params}) (auto-import from {specifier})"));
            }
            items.push(item);
        }
    }
    items
}

#[cfg(test)]
mod tests {

    #[test]
    fn local_imports_discover_unopened_modules_and_preserve_choices() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("package.json"), "{}").unwrap();
        std::fs::create_dir(dir.path().join("nested")).unwrap();
        std::fs::write(dir.path().join("first.fl"),
            "export fn shared(value: number): number { value }\nfn hidden(value: number): number { value }").unwrap();
        std::fs::write(dir.path().join("nested/second.fl"),
            "export fn shared(value: string): string { value }").unwrap();
        let uri = Url::from_file_path(dir.path().join("main.fl")).unwrap();
        let items = local_imports(&uri, "shared", &HashMap::new(), None);
        assert_eq!(items.len(), 2, "{items:?}");
        assert_ne!(items[0].detail, items[1].detail);
        let pipes = local_imports(&uri, "", &HashMap::new(), Some(Some("number")));
        assert_eq!(pipes.len(), 2, "{pipes:?}");
        assert_eq!(pipes.iter().filter(|item| item.sort_text.as_ref().unwrap().starts_with('0')).count(), 1);
        assert!(pipes.iter().all(|item| item.label != "hidden"));
        let overlay_uri = Url::from_file_path(dir.path().join("first.fl")).unwrap();
        let (overlay, _) = crate::FloeLsp::analyse_document(
            &mut None, &HashMap::new(), &overlay_uri,
            &Arc::from("export fn changed(value: number): number { value }"), 1, || false,
        ).unwrap();
        let documents = HashMap::from([(overlay_uri, overlay)]);
        let shared = local_imports(&uri, "shared", &documents, None);
        assert_eq!(shared.len(), 1);
        assert!(shared[0].detail.as_ref().unwrap().contains("nested/second"));
        assert_eq!(local_imports(&uri, "changed", &documents, None).len(), 1);
    }

    #[test]
    fn local_imports_do_not_reimport_aliased_bindings() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("package.json"), "{}").unwrap();
        std::fs::write(dir.path().join("source.fl"),
            "export fn shared(value: number): number { value }").unwrap();
        let uri = Url::from_file_path(dir.path().join("main.fl")).unwrap();
        let content = std::sync::Arc::from("import { shared as renamed } from \"./source\"\nconst result = renamed(1)");
        let (doc, _) = crate::FloeLsp::analyse_document(
            &mut None, &HashMap::new(), &uri, &content, 1, || false,
        ).unwrap();
        let docs = HashMap::from([(uri.clone(), doc)]);
        assert!(local_imports(&uri, "shared", &docs, None).is_empty());
        let pipes = crate::FloeLsp::pipe_completions(
            &floe_core::stdlib::StdlibRegistry::new(), &docs, &uri, "renamed", Some("number"),
        );
        let renamed = pipes.iter().find(|item| item.label == "renamed").unwrap();
        assert!(renamed.additional_text_edits.is_none());
    }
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
