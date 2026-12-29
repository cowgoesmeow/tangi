use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use tangi_core::parser::{
    Parser,
    ast::{ConstBinding, ItemKind, Program},
};
use tangi_core::resolve::workspace;
use tower_lsp::lsp_types::{
    CompletionItem, CompletionItemKind, InsertTextFormat, Position, Range, TextEdit, Url,
};

/// Only offer imports accepted by the compiler and safe in a quoted specifier.
pub(crate) fn relative_import_specifier(source: &Url, target: &Url) -> Option<String> {
    let source = source.to_file_path().ok()?;
    let target = target.to_file_path().ok()?;
    if !tangi_core::build::package_compiler::is_test_module(&source)
        && tangi_core::build::package_compiler::is_test_module(&target)
    {
        return None;
    }
    let specifier = tangi_core::suggestions::relative_import_path(source.parent()?, &target)?;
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
        linked: std::sync::Arc<tokio::sync::Mutex<tangi_core::interop::native::LinkedExports>>,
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
            let names = overlay.map_or_else(
                || disk_names(&path),
                |program| exported_names(program, false),
            );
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
    exported_names(&Parser::parse_lossy(&source).0, false)
}

pub(crate) fn exported_names<T>(
    program: &Program<T>,
    include_internal: bool,
) -> Vec<(String, CompletionItemKind)> {
    let mut names = Vec::new();
    for item in &program.items {
        match &item.kind {
            ItemKind::Function(function)
                if function.exported && (include_internal || !function.internal) =>
            {
                names.push((function.name.clone(), CompletionItemKind::FUNCTION))
            }
            ItemKind::TypeDecl(decl) if decl.exported && (include_internal || !decl.internal) => {
                names.push((decl.name.clone(), CompletionItemKind::INTERFACE))
            }
            ItemKind::Const(decl) if decl.exported && (include_internal || !decl.internal) => {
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

#[derive(Clone)]
struct LocalExport {
    name: String,
    kind: CompletionItemKind,
    first_parameter: Option<String>,
    signature: Option<String>,
    internal: bool,
}

fn local_exports<T>(program: &Program<T>) -> Vec<LocalExport> {
    exported_names(program, true)
        .into_iter()
        .map(|(name, kind)| {
            let function = program.items.iter().find_map(|item| match &item.kind {
                ItemKind::Function(function) if function.name == name => Some(function),
                _ => None,
            });
            let first_parameter = function.and_then(|f| f.params.first()).map(|p| {
                p.type_ann
                    .as_ref()
                    .map_or_else(|| "unknown".into(), crate::index::type_expr_to_string)
            });
            let signature = function.map(|function| {
                let params = function
                    .params
                    .iter()
                    .map(|param| {
                        param.type_ann.as_ref().map_or_else(
                            || param.name.clone(),
                            |ty| {
                                format!("{}: {}", param.name, crate::index::type_expr_to_string(ty))
                            },
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("fn {name}({params})")
            });
            let internal = program.items.iter().any(|item| match &item.kind {
                ItemKind::Function(decl) => decl.internal && decl.name == name,
                ItemKind::TypeDecl(decl) => decl.internal && decl.name == name,
                ItemKind::Const(decl) if decl.internal => match &decl.binding {
                    ConstBinding::Name(binding) => binding == &name,
                    ConstBinding::Tuple(fields) => fields.contains(&name),
                    ConstBinding::Object(fields) => {
                        fields.iter().any(|field| field.bound_name() == name)
                    }
                },
                _ => false,
            });
            LocalExport {
                name,
                kind,
                first_parameter,
                signature,
                internal,
            }
        })
        .collect()
}

type DirectorySnapshot = (std::time::SystemTime, Vec<PathBuf>, Vec<PathBuf>);
type ExportSnapshot = ((std::time::SystemTime, u64), Vec<LocalExport>);

#[derive(Default)]
pub(crate) struct LocalExports {
    directories: HashMap<PathBuf, DirectorySnapshot>,
    files: HashMap<PathBuf, ExportSnapshot>,
    #[cfg(test)]
    directory_reads: usize,
    #[cfg(test)]
    parses: usize,
}

fn project_marker(path: &Path) -> bool {
    [
        "package.json",
        "tangi.config.tg",
        "tangi.jsonc",
        "tsconfig.json",
    ]
    .iter()
    .any(|name| path.join(name).is_file())
}

fn local_project_root(base: &Path) -> Option<PathBuf> {
    base.ancestors()
        .find(|directory| project_marker(directory))
        .map(Path::to_path_buf)
}

fn project_contains(root: &Path, path: &Path) -> bool {
    if !path.starts_with(root) {
        return false;
    }
    let Some(mut directory) = path.parent() else {
        return false;
    };
    while directory != root {
        if project_marker(directory) {
            return false;
        }
        let Some(parent) = directory.parent() else {
            return false;
        };
        directory = parent;
    }
    true
}

/// One eligibility policy for discovery, pending barriers and freshness checks.
pub(crate) struct ProviderScope<'a> {
    root: Option<PathBuf>,
    owner: Option<&'a std::sync::Arc<crate::Project>>,
}

impl<'a> ProviderScope<'a> {
    pub(crate) fn new(uri: &Url, owner: Option<&'a std::sync::Arc<crate::Project>>) -> Self {
        Self {
            root: uri
                .to_file_path()
                .ok()
                .as_deref()
                .and_then(Path::parent)
                .and_then(local_project_root),
            owner,
        }
    }

    pub(crate) fn contains(
        &self,
        uri: &Url,
        owner: Option<&std::sync::Arc<crate::Project>>,
    ) -> bool {
        let Ok(path) = uri.to_file_path() else {
            return false;
        };
        if !path.extension().is_some_and(|ext| ext == "tg") {
            return false;
        }
        match &self.root {
            None => path
                .parent()
                .is_some_and(|parent| local_project_root(parent).is_none()),
            Some(root) => {
                project_contains(root, &path)
                    && match (self.owner, owner) {
                        (Some(current), Some(other)) => std::sync::Arc::ptr_eq(current, other),
                        _ => true,
                    }
            }
        }
    }
}

impl LocalExports {
    fn discover(&mut self, root: &Path) -> BTreeSet<PathBuf> {
        let mut pending = vec![root.to_owned()];
        let mut visited = BTreeSet::new();
        let mut paths = BTreeSet::new();
        while let Some(directory) = pending.pop() {
            if directory != root && project_marker(&directory) {
                continue;
            }
            let Ok(modified) = std::fs::metadata(&directory).and_then(|m| m.modified()) else {
                continue;
            };
            visited.insert(directory.clone());
            if self
                .directories
                .get(&directory)
                .is_none_or(|entry| entry.0 != modified)
            {
                let Ok(entries) = std::fs::read_dir(&directory) else {
                    continue;
                };
                #[cfg(test)]
                {
                    self.directory_reads += 1;
                }
                let mut directories = Vec::new();
                let mut files = Vec::new();
                for entry in entries.flatten() {
                    let Ok(kind) = entry.file_type() else {
                        continue;
                    };
                    let path = entry.path();
                    if kind.is_dir() {
                        if !matches!(
                            entry.file_name().to_str(),
                            Some("node_modules" | "target" | "dist")
                        ) && !entry.file_name().to_string_lossy().starts_with('.')
                        {
                            directories.push(path);
                        }
                    } else if kind.is_file() && path.extension().is_some_and(|ext| ext == "tg") {
                        files.push(path);
                    }
                }
                self.directories
                    .insert(directory.clone(), (modified, directories, files));
            }
            if let Some((_, directories, files)) = self.directories.get(&directory) {
                pending.extend(directories.iter().cloned());
                paths.extend(files.iter().cloned());
            }
        }
        self.directories.retain(|path, _| visited.contains(path));
        self.files.retain(|path, _| paths.contains(path));
        paths
    }

    fn exports(&mut self, path: &Path) -> &[LocalExport] {
        let stamp = std::fs::metadata(path)
            .ok()
            .and_then(|metadata| Some((metadata.modified().ok()?, metadata.len())));
        let Some(stamp) = stamp else {
            self.files.remove(path);
            return &[];
        };
        if self.files.get(path).is_none_or(|entry| entry.0 != stamp) {
            let Ok(content) = std::fs::read_to_string(path) else {
                self.files.remove(path);
                return &[];
            };
            #[cfg(test)]
            {
                self.parses += 1;
            }
            self.files.insert(
                path.to_owned(),
                (stamp, local_exports(&Parser::parse_lossy(&content).0)),
            );
        }
        &self.files.get(path).expect("exports inserted").1
    }
}

pub(crate) struct LocalImports {
    uri: Url,
    root: Option<PathBuf>,
    prefix: String,
    pipe: Option<Option<String>>,
    overlays: HashMap<PathBuf, Vec<LocalExport>>,
    imported: HashMap<PathBuf, BTreeSet<String>>,
    cache: std::sync::Arc<std::sync::Mutex<LocalExports>>,
}

/// Capture only export descriptors while the document lock is held. Discovery
/// and parsing run later on a blocking worker, with a project-owned cache.
pub(crate) fn local_imports(
    uri: &Url,
    prefix: &str,
    documents: &HashMap<Url, crate::Document>,
    pipe: Option<Option<&str>>,
) -> LocalImports {
    let scope = ProviderScope::new(uri, documents.get(uri).and_then(|doc| doc.owner.as_ref()));
    let mut overlays = HashMap::new();
    for (other_uri, doc) in documents {
        let Ok(path) = other_uri.to_file_path() else {
            continue;
        };
        if !scope.contains(other_uri, doc.owner.as_ref()) {
            continue;
        }
        let exports = doc.typed_program.as_ref().map_or_else(
            || local_exports(&Parser::parse_lossy(&doc.content).0),
            local_exports,
        );
        overlays.insert(path, exports);
    }
    let mut imported: HashMap<PathBuf, BTreeSet<String>> = HashMap::new();
    if let Some(program) = documents
        .get(uri)
        .and_then(|doc| doc.typed_program.as_ref())
    {
        for item in &program.items {
            let ItemKind::Import(import) = &item.kind else {
                continue;
            };
            if let Some(path) =
                crate::TangiLsp::resolve_editor_import(documents, uri, &import.source)
            {
                imported
                    .entry(path)
                    .or_default()
                    .extend(import.specifiers.iter().map(|s| s.name.clone()));
            }
        }
    }
    let cache = documents
        .get(uri)
        .and_then(|doc| doc.owner.as_ref())
        .map_or_else(Default::default, |project| project.local_exports.clone());
    LocalImports {
        uri: uri.clone(),
        root: scope.root,
        prefix: prefix.into(),
        pipe: pipe.map(|receiver| receiver.map(str::to_owned)),
        overlays,
        imported,
        cache,
    }
}

impl LocalImports {
    pub(crate) fn finish(self) -> Vec<CompletionItem> {
        let mut cache = self.cache.lock().expect("local export cache poisoned");
        let mut paths = self
            .root
            .as_ref()
            .map_or_else(BTreeSet::new, |root| cache.discover(root));
        paths.extend(self.overlays.keys().cloned());
        let mut items = Vec::new();
        for path in paths {
            let Ok(target) = Url::from_file_path(&path) else {
                continue;
            };
            if target == self.uri
                || path
                    .file_name()
                    .is_some_and(|name| name == "tangi.config.tg")
            {
                continue;
            }
            let Some(specifier) = relative_import_specifier(&self.uri, &target) else {
                continue;
            };
            let exports = self
                .overlays
                .get(&path)
                .map_or_else(|| cache.exports(&path), Vec::as_slice);
            if !exports
                .iter()
                .any(|export| export.name.starts_with(&self.prefix))
            {
                continue;
            }
            let imported = if self.imported.is_empty() {
                None
            } else {
                self.imported.get(&path).or_else(|| {
                    path.canonicalize()
                        .ok()
                        .and_then(|path| self.imported.get(&path))
                })
            };
            for export in exports {
                let name = &export.name;
                if !name.starts_with(&self.prefix)
                    || imported.is_some_and(|names| names.contains(name))
                    || (export.internal
                        && !self
                            .uri
                            .to_file_path()
                            .ok()
                            .is_some_and(|source| workspace::same_package(&source, &path)))
                {
                    continue;
                }
                let mut item = import_item(name.clone(), export.kind, &specifier);
                if let Some(receiver) = &self.pipe {
                    let Some(first) = &export.first_parameter else {
                        continue;
                    };
                    let compatible = receiver
                        .as_ref()
                        .is_some_and(|receiver| super::is_pipe_compatible(first, receiver));
                    item.sort_text = Some(format!("{}1{name}", if compatible { "0" } else { "1" }));
                    item.detail = Some(format!(
                        "{} (auto-import from {specifier})",
                        export.signature.as_deref().expect("function export")
                    ));
                }
                items.push(item);
            }
        }
        items
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn project_catalog_reuses_entries_and_revalidates_changes_and_deletions() {
        let project = tempfile::tempdir().unwrap();
        std::fs::write(project.path().join("package.json"), "{}").unwrap();
        let path = project.path().join("other.tg");
        std::fs::write(&path, "export const original = 1").unwrap();
        let uri = Url::from_file_path(project.path().join("main.tg")).unwrap();
        let (mut doc, _) = crate::TangiLsp::analyse_document(
            &mut None,
            &HashMap::new(),
            &uri,
            &Arc::from("const current = 1"),
            1,
            || false,
        )
        .unwrap();
        let owner = Arc::new(crate::Project::default());
        doc.owner = Some(owner.clone());
        let mut documents = HashMap::from([(uri.clone(), doc)]);
        let first = local_imports(&uri, "", &documents, None).finish();
        assert!(first.iter().any(|item| item.label == "original"));
        let work = {
            let cache = owner.local_exports.lock().unwrap();
            (cache.directory_reads, cache.parses)
        };
        let second = local_imports(&uri, "", &documents, None).finish();
        assert!(second.iter().any(|item| item.label == "original"));
        {
            let cache = owner.local_exports.lock().unwrap();
            assert_eq!((cache.directory_reads, cache.parses), work);
        }
        std::fs::write(&path, "export const changedName = 22").unwrap();
        let changed = local_imports(&uri, "", &documents, None).finish();
        assert!(!changed.iter().any(|item| item.label == "original"));
        assert!(changed.iter().any(|item| item.label == "changedName"));
        let target = Url::from_file_path(&path).unwrap();
        let (mut overlay, _) = crate::TangiLsp::analyse_document(
            &mut None,
            &HashMap::new(),
            &target,
            &Arc::from("export const unsaved = 3"),
            1,
            || false,
        )
        .unwrap();
        overlay.owner = Some(owner.clone());
        documents.insert(target.clone(), overlay);
        let open = local_imports(&uri, "", &documents, None).finish();
        assert!(open.iter().any(|item| item.label == "unsaved"));
        assert!(!open.iter().any(|item| item.label == "changedName"));
        documents.remove(&target);
        std::fs::remove_file(&path).unwrap();
        let deleted = local_imports(&uri, "", &documents, None).finish();
        assert!(
            !deleted
                .iter()
                .any(|item| matches!(item.label.as_str(), "original" | "changedName" | "unsaved"))
        );
    }

    #[test]
    fn loose_buffers_and_nested_projects_do_not_contribute_disk_exports() {
        let loose = tempfile::tempdir().unwrap();
        std::fs::write(
            loose.path().join("unrelated.tg"),
            "export const unrelated = 1",
        )
        .unwrap();
        let uri = Url::from_file_path(loose.path().join("main.tg")).unwrap();
        let plan = local_imports(&uri, "", &HashMap::new(), None);
        let cache = plan.cache.clone();
        assert!(plan.finish().is_empty());
        assert_eq!(cache.lock().unwrap().directory_reads, 0);

        std::fs::write(loose.path().join("package.json"), "{}").unwrap();
        let nested = loose.path().join("nested");
        std::fs::create_dir(&nested).unwrap();
        std::fs::write(nested.join("package.json"), "{}").unwrap();
        std::fs::write(nested.join("foreign.tg"), "export const nestedExport = 1").unwrap();
        let target = Url::from_file_path(nested.join("foreign.tg")).unwrap();
        let (overlay, _) = crate::TangiLsp::analyse_document(
            &mut None,
            &HashMap::new(),
            &target,
            &Arc::from("export const nestedUnsaved = 1"),
            1,
            || false,
        )
        .unwrap();
        let documents = HashMap::from([(target, overlay)]);
        let items = local_imports(&uri, "", &documents, None).finish();
        assert!(items.iter().any(|item| item.label == "unrelated"));
        assert!(
            !items
                .iter()
                .any(|item| item.label == "nestedExport" || item.label == "nestedUnsaved")
        );
    }

    #[test]
    fn local_imports_discover_unopened_modules_and_preserve_choices() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("package.json"), "{}").unwrap();
        std::fs::create_dir(dir.path().join("nested")).unwrap();
        std::fs::write(dir.path().join("first.tg"),
            "export fn shared(value: number): number { value }\nfn hidden(value: number): number { value }").unwrap();
        std::fs::write(
            dir.path().join("nested/second.tg"),
            "export fn shared(value: string): string { value }",
        )
        .unwrap();
        let uri = Url::from_file_path(dir.path().join("main.tg")).unwrap();
        let items = local_imports(&uri, "shared", &HashMap::new(), None).finish();
        assert_eq!(items.len(), 2, "{items:?}");
        assert_ne!(items[0].detail, items[1].detail);
        let pipes = local_imports(&uri, "", &HashMap::new(), Some(Some("number"))).finish();
        assert_eq!(pipes.len(), 2, "{pipes:?}");
        assert_eq!(
            pipes
                .iter()
                .filter(|item| item.sort_text.as_ref().unwrap().starts_with('0'))
                .count(),
            1
        );
        assert!(pipes.iter().all(|item| item.label != "hidden"));
        let overlay_uri = Url::from_file_path(dir.path().join("first.tg")).unwrap();
        let (overlay, _) = crate::TangiLsp::analyse_document(
            &mut None,
            &HashMap::new(),
            &overlay_uri,
            &Arc::from("export fn changed(value: number): number { value }"),
            1,
            || false,
        )
        .unwrap();
        let documents = HashMap::from([(overlay_uri, overlay)]);
        let shared = local_imports(&uri, "shared", &documents, None).finish();
        assert_eq!(shared.len(), 1);
        assert!(shared[0].detail.as_ref().unwrap().contains("nested/second"));
        assert_eq!(
            local_imports(&uri, "changed", &documents, None)
                .finish()
                .len(),
            1
        );
    }

    #[test]
    fn local_imports_do_not_reimport_aliased_bindings() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("package.json"), "{}").unwrap();
        std::fs::write(
            dir.path().join("source.tg"),
            "export fn shared(value: number): number { value }",
        )
        .unwrap();
        let uri = Url::from_file_path(dir.path().join("main.tg")).unwrap();
        let content = std::sync::Arc::from(
            "import { shared as renamed } from \"./source\"\nconst result = renamed(1)",
        );
        let (doc, _) = crate::TangiLsp::analyse_document(
            &mut None,
            &HashMap::new(),
            &uri,
            &content,
            1,
            || false,
        )
        .unwrap();
        let docs = HashMap::from([(uri.clone(), doc)]);
        assert!(
            local_imports(&uri, "shared", &docs, None)
                .finish()
                .is_empty()
        );
        let pipes = crate::TangiLsp::pipe_completions(
            &tangi_core::stdlib::StdlibRegistry::new(),
            &docs,
            &uri,
            "renamed",
            Some("number"),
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
