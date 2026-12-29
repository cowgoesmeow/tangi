use std::collections::HashSet;
use std::path::{Path, PathBuf};

use tangi_core::environment::Config;
use tangi_core::parser::ast::{ItemKind, TypedProgram};
use tower_lsp::lsp_types::{FileChangeType, FileEvent, Url};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Config,
    Tangi,
    Foreign,
    Metadata,
}

impl Kind {
    pub fn is_source(self) -> bool {
        matches!(self, Self::Tangi | Self::Foreign)
    }
}

pub(super) struct Source {
    pub uri: Url,
    pub path: PathBuf,
    pub changed: bool,
    pub kind: Kind,
}

impl Source {
    pub fn new(event: FileEvent) -> Option<Self> {
        if event.uri.path().contains("/.tangi/") || event.uri.path().contains("/.tangi-") {
            return None;
        }
        let path = event.uri.to_file_path().ok()?;
        let path = path.canonicalize().unwrap_or(path);
        let kind = if tangi_core::environment::is_config_file(&path) {
            Kind::Config
        } else {
            match path.extension().and_then(|extension| extension.to_str()) {
                Some("tg") => Kind::Tangi,
                Some("ts" | "tsx" | "mts" | "cts") => Kind::Foreign,
                _ => Kind::Metadata,
            }
        };
        Some(Self {
            uri: event.uri,
            changed: event.typ == FileChangeType::CHANGED,
            kind,
            path,
        })
    }
}

/// Selection and explicit type inputs are independent of whether resolution of
/// the changed source currently succeeds.
pub(super) fn configured_scope(
    config: Option<&Config>,
    uri: &Url,
    path: &Path,
    changed: bool,
) -> (bool, bool) {
    let Some((config, document_path)) = config.zip(uri.to_file_path().ok()) else {
        return (false, !changed);
    };
    let selected = config.select(&document_path);
    let explicit = selected.as_ref().is_ok_and(|selected| {
        selected.iter().any(|environment| {
            environment
                .types
                .iter()
                .any(|entry| Path::new(entry) == path)
        })
    });
    let structural = !changed
        && match (config.select(path), selected) {
            (Ok(changed), Ok(selected)) => changed
                .iter()
                .any(|target| selected.iter().any(|other| target.name == other.name)),
            _ => true,
        };
    (explicit, structural)
}

/// Keep package ownership even when its manifest or public entry is missing.
/// Successful-resolution edges alone cannot observe deletion followed by repair.
pub(super) fn linked_package_roots(uri: &Url, program: &TypedProgram) -> HashSet<PathBuf> {
    let Some(source) = uri.to_file_path().ok() else {
        return HashSet::new();
    };
    let Some(base) = source.parent() else {
        return HashSet::new();
    };
    program
        .items
        .iter()
        .filter_map(|item| {
            let specifier = match &item.kind {
                ItemKind::Import(import) => &import.source,
                ItemKind::ReExport(export) => &export.source,
                _ => return None,
            };
            if specifier.starts_with(['.', '/', '#']) || specifier.contains([':', '\\']) {
                return None;
            }
            let (name, _) = tangi_core::interop::package_exports::split_specifier(specifier);
            let link = base
                .ancestors()
                .map(|directory| directory.join("node_modules").join(name))
                .find(|path| path.is_symlink() || path.is_dir())?;
            if !link.is_symlink() {
                return None;
            }
            let root = link.canonicalize().ok().or_else(|| {
                let target = std::fs::read_link(&link).ok()?;
                let target = if target.is_absolute() {
                    target
                } else {
                    link.parent()?.join(target)
                };
                Some(
                    target
                        .parent()?
                        .canonicalize()
                        .ok()?
                        .join(target.file_name()?),
                )
            })?;
            (!root
                .components()
                .any(|part| part.as_os_str() == "node_modules"))
            .then_some(root)
        })
        .collect()
}
