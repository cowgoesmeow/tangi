//! Resolve a command once, before file discovery or watch registration.
use std::fs;
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, ensure};
use clap::ValueEnum;
use serde_json::Value;

use tangi_core::resolve::{find_tsconfig_from, strip_jsonc_comments};

use crate::{Emit, current_working_dir};

pub(super) struct Project {
    pub root: PathBuf,
    pub source: PathBuf,
    pub output: PathBuf,
    pub emit: Emit,
    pub dependencies: crate::emit::Dependencies,
    pub manifest: Option<Value>,
    pub tsconfig: Option<PathBuf>,
    pub config: Option<Value>,
    pub implicit: bool,
    /// Project-relative directory omitted from published paths, not compiler inputs.
    pub prefix: PathBuf,
}

impl Project {
    pub fn load() -> Result<Self> {
        Self::resolve(None, None, None)
    }

    pub fn build(
        path: Option<PathBuf>,
        out_dir: Option<PathBuf>,
        emit: Option<Emit>,
        root_dir: Option<PathBuf>,
        dependencies: Option<crate::emit::Dependencies>,
    ) -> Result<Self> {
        Self::build_in(
            current_working_dir()?,
            path,
            out_dir,
            emit,
            root_dir,
            dependencies,
        )
    }

    pub fn build_in(
        cwd: PathBuf,
        path: Option<PathBuf>,
        out_dir: Option<PathBuf>,
        emit: Option<Emit>,
        root_dir: Option<PathBuf>,
        dependencies: Option<crate::emit::Dependencies>,
    ) -> Result<Self> {
        let mut project = Self::resolve_in(cwd, path, out_dir, emit, dependencies)?;
        let root_dir = match (
            root_dir,
            project
                .manifest
                .as_ref()
                .and_then(|m| m.pointer("/tangi/rootDir")),
        ) {
            (None, Some(value)) => {
                let path = relative(
                    &project.root,
                    value.as_str().context("tangi.rootDir must be a string")?,
                    "tangi.rootDir",
                )?;
                check_boundary(&project.root, &path, "tangi.rootDir")?;
                Some(path)
            }
            (override_dir, _) => override_dir,
        };
        if root_dir.is_none() && project.emit == Emit::Ts {
            return Ok(project);
        }
        let source = project
            .source
            .canonicalize()
            .with_context(|| format!(
                "cannot resolve source {}\nhelp: check the input path or tangi.source in {}; paths are relative to {}",
                project.source.display(),
                project.root.join("package.json").display(),
                project.root.display()
            ))?;
        let base = match root_dir {
            Some(dir) => project
                .root
                .join(&dir)
                .canonicalize()
                .with_context(|| format!(
                    "invalid --root-dir {}\nhelp: select an existing directory containing {} (relative to {})",
                    dir.display(), source.display(), project.root.display()
                ))?,
            None if source.is_file() => {
                source.parent().context("missing source parent")?.to_owned()
            }
            None => source.clone(),
        };
        ensure!(
            base.is_dir(),
            "--root-dir must be a directory: {}",
            base.display()
        );
        ensure!(
            source.starts_with(&base),
            "{} is outside --root-dir {}\nhelp: choose a root directory containing every selected source file",
            source.display(),
            base.display()
        );
        project.prefix = crate::source_relative_to_cwd(&base, &project.root)?.to_owned();
        Ok(project)
    }

    pub fn resolve(
        path: Option<PathBuf>,
        out_dir: Option<PathBuf>,
        emit: Option<Emit>,
    ) -> Result<Self> {
        Self::resolve_with_dependencies(path, out_dir, emit, None)
    }

    fn resolve_with_dependencies(
        path: Option<PathBuf>,
        out_dir: Option<PathBuf>,
        emit: Option<Emit>,
        dependencies: Option<crate::emit::Dependencies>,
    ) -> Result<Self> {
        Self::resolve_in(current_working_dir()?, path, out_dir, emit, dependencies)
    }

    fn resolve_in(
        cwd: PathBuf,
        path: Option<PathBuf>,
        out_dir: Option<PathBuf>,
        emit: Option<Emit>,
        dependencies: Option<crate::emit::Dependencies>,
    ) -> Result<Self> {
        let implicit = path.is_none();
        // Explicit inputs resolve against the invocation directory, even across packages.
        let root = if implicit {
            cwd.ancestors()
                .find(|dir| dir.join("package.json").is_file())
                .or_else(|| {
                    cwd.ancestors()
                        .find(|dir| dir.join("tsconfig.json").is_file())
                })
                .map(Path::to_owned)
                .unwrap_or(cwd)
        } else {
            cwd
        };
        let package = root.join("package.json");
        let manifest = package
            .try_exists()?
            .then(|| read_object(&package, false))
            .transpose()?;
        crate::helpers::enabled(manifest.as_ref())?;
        // A string-valued `tangi` is a linked package entry point, not settings.
        let settings = manifest
            .as_ref()
            .and_then(|v| v.get("tangi"))
            .filter(|v| !v.is_string());
        ensure!(
            settings.is_none_or(Value::is_object),
            "{}: expected a tangi settings object or entry point string",
            package.display()
        );
        let setting = |key: &str| -> Result<Option<&str>> {
            settings
                .and_then(|v| v.get(key))
                .map(|value| {
                    value
                        .as_str()
                        .filter(|s| !s.trim().is_empty())
                        .with_context(|| {
                            format!(
                                "{}: tangi.{key} must be a non-empty string",
                                package.display()
                            )
                        })
                })
                .transpose()
        };
        let tsconfig = find_tsconfig_from(&root);
        let config = tsconfig
            .as_ref()
            .filter(|_| implicit)
            .map(|file| read_object(file, true))
            .transpose()?;
        // A shared workspace config controls types, never a package's source tree.
        let local = config
            .as_ref()
            .filter(|_| tsconfig.as_deref().and_then(Path::parent) == Some(&root));
        let source = if let Some(path) = path {
            path
        } else {
            let mut source = if let Some(source) = setting("source")? {
                relative(&root, source, "tangi.source")?
            } else if let Some(dir) = local.and_then(|v| v.pointer("/compilerOptions/rootDir")) {
                relative(
                    &root,
                    dir.as_str()
                        .context("tsconfig.json rootDir must be a string")?,
                    "tsconfig.json rootDir",
                )?
            } else if root.join("src").is_dir() {
                root.join("src")
            } else {
                root.clone()
            };
            if let Some(exports) = manifest.as_ref().and_then(|m| m.get("exports")) {
                include_export_sources(&root, exports, &mut source)?;
            }
            check_boundary(&root, &source, "source")?;
            source
        };
        let output = if let Some(dir) = out_dir {
            root.join(dir)
        } else {
            configured_output(&root, setting("outDir")?.unwrap_or(".tangi"))?
        };
        let emit = match emit {
            Some(emit) => emit,
            None => Emit::from_str(setting("emit")?.unwrap_or("ts"), false).map_err(|_| {
                anyhow::anyhow!("{}: tangi.emit must be ts, js or dts", package.display())
            })?,
        };
        let dependencies = match dependencies {
            Some(dependencies) => dependencies,
            None => crate::emit::Dependencies::from_str(
                setting("dependencies")?.unwrap_or("preserve"),
                false,
            )
            .map_err(|_| {
                anyhow::anyhow!(
                    "{}: tangi.dependencies must be preserve or emit",
                    package.display()
                )
            })?,
        };
        Ok(Self {
            root,
            source,
            output,
            emit,
            dependencies,
            prefix: PathBuf::new(),
            manifest,
            tsconfig,
            config,
            implicit,
        })
    }
}

fn include_export_sources(root: &Path, exports: &Value, source: &mut PathBuf) -> Result<()> {
    match exports {
        Value::String(value) if value.ends_with(".tg") => {
            let entry = relative(root, value, "package exports")?;
            check_boundary(root, &entry, "package exports")?;
            while !entry.starts_with(&*source) {
                ensure!(source.pop(), "package export is outside the package");
            }
        }
        Value::Object(entries) => {
            for entry in entries.values() {
                include_export_sources(root, entry, source)?;
            }
        }
        Value::Array(entries) => {
            for entry in entries {
                include_export_sources(root, entry, source)?;
            }
        }
        _ => {}
    }
    Ok(())
}

pub(super) fn configured_output(root: &Path, value: &str) -> Result<PathBuf> {
    let output = relative(root, value, "tangi.outDir")?;
    ensure!(output != root, "tangi.outDir cannot be the package root");
    check_boundary(root, &output, "output")?;
    Ok(output)
}

pub(super) fn check_boundary(root: &Path, path: &Path, kind: &str) -> Result<()> {
    for dir in path.ancestors().take_while(|dir| *dir != root) {
        ensure!(
            !dir.is_symlink() && !dir.join("package.json").is_file(),
            "{kind} {} crosses a package boundary or symlink at {}",
            path.display(),
            dir.display()
        );
    }
    Ok(())
}

fn relative(root: &Path, value: &str, name: &str) -> Result<PathBuf> {
    let path = Path::new(value);
    ensure!(
        !value.is_empty()
            && path
                .components()
                .all(|c| matches!(c, Component::Normal(_) | Component::CurDir)),
        "{name} must be a package-relative path without '..': {value}"
    );
    Ok(root.join(path))
}

fn read_object(path: &Path, jsonc: bool) -> Result<Value> {
    let text = fs::read_to_string(path).with_context(|| path.display().to_string())?;
    let text = if jsonc {
        strip_jsonc_comments(&text)
    } else {
        text
    };
    let value: Value =
        serde_json::from_str(&text).with_context(|| format!("invalid {}", path.display()))?;
    ensure!(
        value.is_object(),
        "{} must contain an object",
        path.display()
    );
    Ok(value)
}
