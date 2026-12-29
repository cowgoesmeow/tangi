//! Resolve development exports only for actual linked packages. Installed
//! tarballs and Bun's registry store must keep their published ABI.
use std::path::{Component, Path, PathBuf};

use serde_json::Value;

use crate::interop::package_exports::{select_subpath_entry, split_specifier};

pub fn manifest(source: &Path) -> Option<PathBuf> {
    source
        .parent()?
        .ancestors()
        .map(|dir| dir.join("package.json"))
        .find(|file| file.is_file())
}

/// A JS workspace root is not the package when a nested manifest exists.
/// Canonicalization keeps symlinked workspace imports on the same boundary.
pub fn same_package(a: &Path, b: &Path) -> bool {
    package_boundary(a) == package_boundary(b)
}

pub(super) fn package_boundary(source: &Path) -> PathBuf {
    let file = source.canonicalize().unwrap_or_else(|_| source.to_owned());
    if let Some(manifest) = manifest(&file) {
        return manifest;
    }
    let directory = file.parent().unwrap_or(&file);
    for ancestor in directory.ancestors() {
        for config in ["tangi.jsonc", "tangi.config.tg", "tsconfig.json"] {
            let path = ancestor.join(config);
            if path.is_file() {
                return path;
            }
        }
    }
    directory.to_owned()
}

/// The nearest installed package shadows hoisted copies, even if its exports
/// deny this subpath. Never search a second root after finding a package.
pub fn resolve(base_dir: &Path, specifier: &str) -> Result<Option<PathBuf>, String> {
    resolve_configured(base_dir, specifier, &[])
}

/// Configured targets use only their effective runtime export conditions.
pub fn resolve_configured(
    base_dir: &Path,
    specifier: &str,
    conditions: &[String],
) -> Result<Option<PathBuf>, String> {
    if specifier.starts_with(['.', '/', '#'])
        || specifier.contains([':', '\\'])
        || specifier
            .split('/')
            .any(|part| matches!(part, "" | "." | ".." | "node_modules"))
    {
        return Ok(None);
    }
    let (name, subpath) = split_specifier(specifier);
    if !crate::interop::package_exports::is_valid_package_name(name)
        || crate::interop::packages::is_node_builtin(specifier)
    {
        return Ok(None);
    }
    let Some((root, package)) = linked_package(base_dir, name)? else {
        return Ok(None);
    };
    entry_for(&root, &package, &subpath, conditions).map_err(|err| {
        format!(
            "{}: {specifier}: {err}",
            root.join("package.json").display()
        )
    })
}

/// Resolve an opaque runtime export without the native host's extra conditions.
/// Unlike development lookup, this supports installed packages and never guesses
/// source files behind a published JavaScript entry.
pub fn resolve_runtime(
    base_dir: &Path,
    specifier: &str,
    conditions: &[String],
) -> Result<Option<PathBuf>, String> {
    if specifier.starts_with(['.', '/', '#'])
        || specifier.contains([':', '\\'])
        || specifier
            .split('/')
            .any(|part| matches!(part, "" | "." | ".." | "node_modules"))
    {
        return Ok(None);
    }
    let (name, subpath) = split_specifier(specifier);
    if !crate::interop::package_exports::is_valid_package_name(name)
        || crate::interop::packages::is_node_builtin(specifier)
    {
        return Ok(None);
    }
    let Some(root) = base_dir
        .ancestors()
        .map(|dir| dir.join("node_modules").join(name))
        .find(|path| path.is_dir())
    else {
        return Ok(None);
    };
    let manifest = crate::interop::package_exports::read_manifest(&root)
        .ok_or_else(|| format!("{}: unreadable package manifest", root.display()))?;
    let Some(exports) = manifest.get("exports") else {
        return Ok(None);
    };
    let (entry, capture) = select_subpath_entry(exports, &subpath)
        .ok_or_else(|| format!("{specifier}: package does not export {subpath}"))?;
    let target = configured_condition(entry, conditions)
        .ok_or_else(|| format!("{specifier}: no runtime export matches the checked conditions"))?;
    let target = capture.map_or_else(
        || target.to_owned(),
        |capture| target.replace('*', &capture),
    );
    let target = target
        .strip_prefix("./")
        .ok_or("expected package-relative runtime export")?;
    if target.contains('\\')
        || Path::new(target)
            .components()
            .any(|part| !matches!(part, Component::Normal(_)) || part.as_os_str() == "node_modules")
    {
        return Err(format!("{specifier}: runtime export escapes the package"));
    }
    let path = root.join(target);
    // Validate real paths, but return the installed path so the graph can move.
    let canonical_root = root
        .canonicalize()
        .map_err(|e| format!("{}: {e}", root.display()))?;
    checked_file(&canonical_root, &path)?
        .ok_or_else(|| format!("{specifier}: missing runtime export {target}"))?;
    Ok(Some(path))
}

/// Offer concrete public entry points only; wildcards do not identify a file.
pub fn linked_entries(base_dir: &Path, name: &str) -> Vec<(String, PathBuf)> {
    if !crate::interop::package_exports::is_valid_package_name(name)
        || crate::interop::packages::is_node_builtin(name)
    {
        return Vec::new();
    }
    let Ok(Some((root, package))) = linked_package(base_dir, name) else {
        return Vec::new();
    };
    let mut entries = Vec::new();
    if let Ok(Some(path)) = entry(&root, &package, ".") {
        entries.push((name.to_owned(), path));
    }
    if let Some(keys) = package.get("exports").and_then(Value::as_object) {
        for key in keys.keys() {
            if let Some(subpath) = key.strip_prefix("./")
                && !subpath.contains(['*', ':', '\\', '"', '\n', '\r'])
                && !subpath
                    .split('/')
                    .any(|p| matches!(p, "" | "." | ".." | "node_modules"))
                && let Ok(Some(path)) = entry(&root, &package, key)
            {
                entries.push((format!("{name}/{subpath}"), path));
            }
        }
    }
    entries
}

fn linked_package(base_dir: &Path, name: &str) -> Result<Option<(PathBuf, Value)>, String> {
    let Some(link) = base_dir
        .ancestors()
        .map(|dir| dir.join("node_modules").join(name))
        .find(|path| path.is_symlink() || path.is_dir())
    else {
        return Ok(None);
    };
    if !link.is_symlink() {
        return Ok(None);
    }
    let root = link
        .canonicalize()
        .map_err(|error| format!("{}: {error}", link.display()))?;
    if root
        .components()
        .any(|part| part.as_os_str() == "node_modules")
    {
        return Ok(None);
    }
    let file = root.join("package.json");
    let read = std::fs::read(&file).map_err(|error| format!("{}: {error}", file.display()))?;
    let package: Value =
        serde_json::from_slice(&read).map_err(|error| format!("{}: {error}", file.display()))?;
    Ok(Some((root, package)))
}

fn condition(entry: &Value) -> Option<&str> {
    match entry {
        Value::String(path) => Some(path),
        Value::Object(map) => ["tangi", "source", "import", "default", "types"]
            .iter()
            .find_map(|key| map.get(*key).and_then(condition)),
        Value::Array(options) => options.iter().find_map(condition),
        _ => None,
    }
}

fn entry(root: &Path, package: &Value, subpath: &str) -> Result<Option<PathBuf>, String> {
    entry_for(root, package, subpath, &[])
}

fn configured_condition<'a>(entry: &'a Value, conditions: &[String]) -> Option<&'a str> {
    match entry {
        Value::String(path) => Some(path),
        Value::Object(map) => map.iter().find_map(|(key, value)| {
            (key == "default" || conditions.iter().any(|condition| condition == key))
                .then(|| configured_condition(value, conditions))
                .flatten()
        }),
        Value::Array(options) => options
            .iter()
            .find_map(|value| configured_condition(value, conditions)),
        _ => None,
    }
}

fn entry_for(
    root: &Path,
    package: &Value,
    subpath: &str,
    conditions: &[String],
) -> Result<Option<PathBuf>, String> {
    let target = if let Some(exports) = package.get("exports") {
        let (entry, capture) = select_subpath_entry(exports, subpath)
            .ok_or_else(|| format!("package does not export {subpath}"))?;
        let target = if conditions.is_empty() {
            condition(entry)
        } else {
            configured_condition(entry, conditions)
        }
        .ok_or_else(|| format!("no matching export for {subpath}"))?;
        let target = target
            .strip_prefix("./")
            .ok_or("expected package-relative export")?;
        capture.map_or_else(|| target.to_string(), |part| target.replace('*', &part))
    } else if subpath == "." {
        ["tangi", "source", "module", "main", "types"]
            .iter()
            .find_map(|field| package.get(*field)?.as_str())
            .unwrap_or("index")
            .trim_start_matches("./")
            .to_string()
    } else {
        subpath.trim_start_matches("./").to_string()
    };
    let path = Path::new(&target);
    if target.contains('\\')
        || path
            .components()
            .any(|c| !matches!(c, Component::Normal(_)) || c.as_os_str() == "node_modules")
    {
        return Err(format!("export escapes the package: {target}"));
    }
    if matches!(
        path.extension().and_then(|ext| ext.to_str()),
        Some("tg" | "ts" | "tsx")
    ) && !target.ends_with(".d.ts")
    {
        return checked_file(root, &root.join(path))?
            .map(Some)
            .ok_or_else(|| format!("missing exported source {target}"));
    }
    // Existing packages often publish only dist/src/foo.js or dist/foo.js.
    // Do not guess when more than one implementation could back an export.
    let stem = target
        .strip_suffix(".d.ts")
        .or_else(|| target.strip_suffix(".js"))
        .or_else(|| target.strip_suffix(".mjs"))
        .unwrap_or(&target);
    let relative = stem.strip_prefix("dist/").unwrap_or(stem);
    let mut found: Option<PathBuf> = None;
    for dir in [root.to_path_buf(), root.join("src")] {
        for suffix in [".tg", ".ts", ".tsx", "/index.tg", "/index.ts", "/index.tsx"] {
            let Some(file) = checked_file(root, &dir.join(format!("{relative}{suffix}")))? else {
                continue;
            };
            if let Some(previous) = &found
                && &file != previous
            {
                return Err(format!(
                    "ambiguous workspace sources {} and {}; specify a tangi export",
                    previous.display(),
                    file.display()
                ));
            }
            found = Some(file);
        }
    }
    Ok(found)
}

fn checked_file(root: &Path, path: &Path) -> Result<Option<PathBuf>, String> {
    if !path.is_file() {
        return Ok(None);
    }
    let canonical = path
        .canonicalize()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if !canonical.starts_with(root) {
        return Err(format!("export escapes the package: {}", path.display()));
    }
    Ok(Some(canonical))
}

#[cfg(test)]
mod tests {
    use super::entry;
    use serde_json::json;
    use std::fs;

    #[test]
    fn exact_and_wildcard_exports_do_not_expose_private_sources() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        for file in ["view.tsx", "view.tg", "private.ts"] {
            fs::write(root.join(file), "").unwrap();
        }
        let pkg = json!({"exports":{"./ui/*":{"import":{"tangi":"./*.tg", "default":"./*.js"}},"./ui/view":{"source":"./view.tsx"},"./denied":null,"./escape":"./../outside.ts"}});
        assert_eq!(
            entry(&root, &pkg, "./ui/view").unwrap(),
            Some(root.join("view.tsx"))
        );
        for key in ["./private", "./denied", "./escape", "./ui/missing"] {
            assert!(entry(&root, &pkg, key).is_err());
        }
        fs::write(root.join("button.tg"), "").unwrap();
        assert_eq!(
            entry(&root, &pkg, "./ui/button").unwrap(),
            Some(root.join("button.tg"))
        );
    }

    #[test]
    fn conventional_dist_targets_require_one_source() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        fs::create_dir(root.join("src")).unwrap();
        let pkg = json!({"exports":"./dist/index.js"});
        fs::write(root.join("src/index.tg"), "").unwrap();
        assert_eq!(
            entry(&root, &pkg, ".").unwrap(),
            Some(root.join("src/index.tg"))
        );
        fs::write(root.join("index.ts"), "").unwrap();
        let error = entry(&root, &pkg, ".").unwrap_err();
        assert!(
            error.contains("ambiguous")
                && error.contains("src/index.tg")
                && error.contains("index.ts")
        );
    }
}
