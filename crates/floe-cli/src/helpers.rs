use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

pub(super) const NAMES: [&str; 2] = ["floe-helpers.js", "floe-helpers.d.ts"];

pub(super) fn enabled(manifest: Option<&Value>) -> Result<bool> {
    manifest
        .and_then(|m| m.pointer("/floe/emitHelpers"))
        .map(|v| {
            v.as_bool()
                .context("package.json floe.emitHelpers must be a boolean")
        })
        .unwrap_or(Ok(false))
}

pub(super) fn enabled_at(root: &Path) -> Result<bool> {
    let path = root.join("package.json");
    let manifest: Option<Value> = if path.exists() {
        Some(serde_json::from_slice(&fs::read(path)?)?)
    } else {
        None
    };
    enabled(manifest.as_ref())
}

pub(super) fn emit(enabled: bool, files: &mut BTreeMap<PathBuf, String>) -> Result<()> {
    if enabled {
        for (name, code) in NAMES
            .into_iter()
            .zip([include_str!("helpers.js"), include_str!("helpers.d.ts")])
        {
            ensure!(
                !files.contains_key(Path::new(name)),
                "helper output collision: {name}"
            );
            files.insert(name.into(), code.into());
        }
    }
    Ok(())
}

fn mapping(project: &crate::Project) -> Result<Value> {
    let out = project
        .output
        .strip_prefix(&project.root)
        .context("helper output must be inside the package")?;
    let out = out.to_str().context("helper output path must be UTF-8")?;
    ensure!(
        !out.contains(['#', '?', '%']) && (cfg!(windows) || !out.contains('\\')),
        "helper output directory contains URL-sensitive characters; choose a directory without #, ?, %, or backslash before configuring package exports"
    );
    let out = out.replace('\\', "/");
    Ok(
        json!({"types": format!("./{out}/floe-helpers.d.ts"), "import": format!("./{out}/floe-helpers.js")}),
    )
}

pub(super) fn setup(dry_run: bool) -> Result<()> {
    let project = crate::Project::load()?;
    let expected = mapping(&project)?;
    let mut manifest = project
        .manifest
        .context("floe config helpers requires package.json")?;
    let suggestion = format!(
        "Set floe.emitHelpers to true, floe.emit to js, and add exports[\"./helpers\"] = {}",
        serde_json::to_string(&expected)?
    );
    ensure!(
        manifest["type"] == "module",
        "helpers require an ESM package (type: module). {suggestion}"
    );
    let exports = manifest
        .get("exports")
        .and_then(Value::as_object)
        .filter(|v| v.keys().all(|k| k.starts_with('.')));
    let exports = exports.context(format!(
        "will not introduce or replace a legacy exports map. {suggestion}"
    ))?;
    ensure!(
        !exports.contains_key("./helpers") || exports["./helpers"] == expected,
        "occupied ./helpers subpath. {suggestion}"
    );
    if exports.get("./helpers") != Some(&expected) {
        for pattern in exports.keys() {
            if let Some((prefix, suffix)) = pattern.split_once('*') {
                ensure!(
                    !("./helpers".starts_with(prefix) && "./helpers".ends_with(suffix)),
                    "export pattern {pattern} already covers ./helpers (including blocked targets); configure the subpath manually. {suggestion}"
                );
            }
        }
    }
    if let Some(files) = manifest.get("files") {
        let output = project
            .output
            .strip_prefix(&project.root)?
            .to_string_lossy()
            .replace('\\', "/");
        let items = files
            .as_array()
            .context("package.json files must be an array")?;
        ensure!(
            !output.contains(['*', '?', '[', ']', '{', '}', '!', '(', ')']),
            "files rules for glob-sensitive output require manual helper setup. {suggestion}"
        );
        let patterns = items
            .iter()
            .map(|value| {
                value
                    .as_str()
                    .context("package.json files must contain strings")
            })
            .collect::<Result<Vec<_>>>()?;
        // Recognize only npm-compatible forms whose inclusion is unambiguous.
        // General glob engines differ from npm's brace and extglob semantics.
        ensure!(
            NAMES.iter().all(|name| {
                let extension = if name.ends_with(".d.ts") {
                    "d.ts"
                } else {
                    "js"
                };
                let exact = format!("{output}/{name}");
                let shallow = format!("{output}/*.{extension}");
                let recursive = format!("{output}/**/*.{extension}");
                let all = format!("{output}/**/*");
                let subtree = format!("{output}/**");
                patterns.iter().any(|pattern| {
                    let pattern = pattern
                        .strip_prefix("./")
                        .unwrap_or(pattern)
                        .trim_end_matches('/');
                    matches!(pattern, "*" | "**/*")
                        || [
                            output.as_str(),
                            &exact,
                            &shallow,
                            &recursive,
                            &all,
                            &subtree,
                        ]
                        .contains(&pattern)
                })
            }),
            "files rules may exclude helpers; include {output} without exclusions before setup. {suggestion}"
        );
        ensure!(
            !items
                .iter()
                .any(|v| v.as_str().is_some_and(|s| s.starts_with('!'))),
            "files exclusions require manual helper setup. {suggestion}"
        );
    }
    ensure!(
        manifest.get("floe").is_none_or(Value::is_object),
        "legacy floe entry cannot be replaced. {suggestion}"
    );
    if manifest.get("floe").is_none() {
        manifest["floe"] = json!({});
    }
    manifest["floe"]["emitHelpers"] = json!(true);
    manifest["floe"]["emit"] = json!("js");
    manifest["exports"]["./helpers"] = expected;
    let text = format!("{}\n", serde_json::to_string_pretty(&manifest)?);
    if dry_run {
        println!("Would write package.json:\n{text}");
    } else {
        let path = project.root.join("package.json");
        crate::publish::inspect(&path)?;
        let staged = tempfile::NamedTempFile::new_in(&project.root)?;
        fs::set_permissions(staged.path(), fs::metadata(&path)?.permissions())?;
        fs::write(staged.path(), text)?;
        staged.persist(path).map_err(|error| error.error)?;
        println!("Configured helpers; run floe build");
    }
    Ok(())
}

pub(super) fn doctor(project: &crate::Project) -> Result<()> {
    let Some(manifest) = project.manifest.as_ref() else {
        return Ok(());
    };
    let active = enabled(Some(manifest))?;
    let actual = manifest.pointer("/exports/.~1helpers");
    if active && project.emit != crate::Emit::Js {
        println!("Warning: emitHelpers needs floe.emit js; TS output does not emit helpers.");
    }
    if active && manifest.get("exports").is_some() && actual != Some(&mapping(project)?) {
        println!(
            "Warning: missing or stale ./helpers export; run floe config helpers or set ./helpers to {}",
            mapping(project)?
        );
    } else if !active && actual.is_some_and(|v| v.to_string().contains("floe-helpers")) {
        println!(
            "Warning: stale ./helpers export after disabling emitHelpers; remove the mapping."
        );
    }
    Ok(())
}
