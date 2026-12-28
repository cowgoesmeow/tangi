//! Emit in memory. The virtual roots sit beside their original sources so that
//! package lookup is independent of the destination and previous builds.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::{Project, number, request};

fn check(diagnostics: &Value) -> Result<(), String> {
    if diagnostics.is_null() {
        return Ok(());
    }
    let list = diagnostics
        .as_array()
        .ok_or("TSRS: malformed diagnostics")?;
    if let Some(d) = list.first() {
        return Err(format!(
            "{} TS{}: {}",
            d["fileName"].as_str().unwrap_or("TSRS"),
            d["code"],
            d["text"]
        ));
    }
    Ok(())
}

impl Project {
    /// Select environments using original Floe paths, not generated TS names.
    /// Shared inputs are emitted independently and must produce identical artifacts.
    pub fn emit_configured(
        self,
        sources: &BTreeMap<PathBuf, String>,
        originals: &BTreeMap<PathBuf, PathBuf>,
        javascript: bool,
    ) -> Result<BTreeMap<PathBuf, String>, String> {
        self.emit_configured_selected(sources, originals, javascript, None)
    }

    /// Keep every virtual source visible while emitting only affected modules.
    pub fn emit_configured_selected(
        self,
        sources: &BTreeMap<PathBuf, String>,
        originals: &BTreeMap<PathBuf, PathBuf>,
        javascript: bool,
        selected: Option<&BTreeSet<PathBuf>>,
    ) -> Result<BTreeMap<PathBuf, String>, String> {
        self.emit_configured_sources(
            sources.iter().map(|(path, code)| (path, code.as_str())),
            originals,
            javascript,
            selected,
        )
    }

    /// Emit borrowed sources without requiring a second owned source map.
    pub fn emit_configured_sources<'a>(
        self,
        sources: impl IntoIterator<Item = (&'a PathBuf, &'a str)>,
        originals: &BTreeMap<PathBuf, PathBuf>,
        javascript: bool,
        selected: Option<&BTreeSet<PathBuf>>,
    ) -> Result<BTreeMap<PathBuf, String>, String> {
        let setup = crate::timings::NATIVE_SETUP.start();
        let mut groups = BTreeMap::<
            (PathBuf, String),
            (
                Option<crate::environment::Environment>,
                BTreeMap<PathBuf, &str>,
            ),
        >::new();
        let mut configs = BTreeMap::new();
        for (path, code) in sources {
            let original = self.root.join(originals.get(path).unwrap_or(path));
            let dir = original.parent().ok_or("input has no parent directory")?;
            let config = match configs.entry(dir.to_owned()) {
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(crate::environment::Config::load(dir)?)
                }
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            };
            if let Some(config) = config {
                for environment in config.select(&original)? {
                    let group = groups
                        .entry((config.root.clone(), environment.name.clone()))
                        .or_insert_with(|| (Some(environment.clone()), BTreeMap::new()));
                    group.1.insert(path.clone(), code);
                }
            } else {
                groups
                    .entry((self.root.clone(), String::new()))
                    .or_insert_with(|| (None, BTreeMap::new()))
                    .1
                    .insert(path.clone(), code);
            }
        }
        let mut outputs = BTreeMap::<PathBuf, String>::new();
        let mut owners = BTreeMap::<PathBuf, String>::new();
        drop(setup);
        for ((_, name), (environment, inputs)) in groups {
            if selected.is_some_and(|selected| inputs.keys().all(|path| !selected.contains(path))) {
                continue;
            }
            let project = match environment {
                Some(environment) => self.for_environment(&environment)?,
                None => Self::in_session(self.root.clone(), std::sync::Arc::clone(&self.session)),
            };
            let emitted = project
                .emit_batch(&inputs, javascript, selected)
                .map_err(|error| {
                    if name.is_empty() {
                        error
                    } else {
                        format!("environment '{name}': {error}")
                    }
                })?;
            for (path, text) in emitted {
                if let Some(previous) = outputs.get(&path) {
                    if previous != &text {
                        return Err(format!(
                            "incompatible shared output {} between environments '{}' and '{}'",
                            path.display(),
                            owners[&path],
                            name
                        ));
                    }
                } else {
                    owners.insert(path.clone(), name.clone());
                    outputs.insert(path, text);
                }
            }
        }
        Ok(outputs)
    }

    fn emit_virtual(
        &self,
        mut files: serde_json::Map<String, Value>,
        config: &Value,
        selected: Option<&BTreeSet<PathBuf>>,
        javascript: bool,
    ) -> Result<Value, String> {
        let _emit = crate::timings::EMIT.start();
        let config_path = self.root.join(".floe-emit.json");
        let setup = crate::timings::NATIVE_SETUP.start();
        files.insert(
            config_path.to_str().ok_or("non-UTF8 config path")?.into(),
            Value::String(config.to_string()),
        );
        let opened = request(
            &self.session,
            "createSnapshot",
            &json!({"openProjects":[config_path],
            "fileSystem":{"kind":"layer","files":files}}),
        )?;
        let revision = super::Revision {
            file: config_path,
            id: number(&opened, "snapshot")?,
            project: number(&opened["projects"][0], "handle")?,
            session: std::sync::Arc::clone(&self.session),
        };
        let params = json!({"snapshot":revision.id,"project":revision.project});
        drop(setup);
        let Some(selected) = selected else {
            // This native operation combines diagnostics and both emitters.
            // Keep it visibly opaque instead of attributing it to JS alone.
            let _full = crate::timings::NATIVE_FULL.start();
            return request(&self.session, "emitToString", &params);
        };
        // Selected-file emit forces emission in TSRS. Preserve noEmitOnError
        // before using it, with the complete project overlay still available.
        if config["compilerOptions"]["noEmitOnError"] == true {
            let _diagnostics = crate::timings::NATIVE_DIAGNOSTICS.start();
            for method in ["getSyntacticDiagnostics", "getSemanticDiagnostics"] {
                check(&request(&self.session, method, &params)?)?;
            }
        }
        let files: Vec<_> = selected
            .iter()
            .map(|path| json!(self.root.join(path)))
            .collect();
        let mut params = params;
        params["files"] = json!(files);
        let mut result = {
            let _declarations = crate::timings::NATIVE_DECLARATIONS.start();
            request(&self.session, "getDeclarationEmit", &params)?
        };
        check(&result["diagnostics"])?;
        if javascript {
            let _javascript = crate::timings::NATIVE_JAVASCRIPT.start();
            let mut js = request(&self.session, "getJavaScriptEmit", &params)?;
            check(&js["diagnostics"])?;
            let outputs = js["outputFiles"]
                .as_array_mut()
                .ok_or("TSRS: missing output files")?;
            result["outputFiles"]
                .as_array_mut()
                .ok_or("TSRS: missing output files")?
                .append(outputs);
        }
        Ok(result)
    }

    /// Emit one project using its current runtime options.
    pub fn emit(
        self,
        sources: &BTreeMap<PathBuf, String>,
        javascript: bool,
    ) -> Result<BTreeMap<PathBuf, String>, String> {
        self.emit_batch(sources, javascript, None)
    }

    pub fn emit_batch(
        &self,
        sources: &BTreeMap<PathBuf, impl AsRef<str>>,
        javascript: bool,
        selected: Option<&BTreeSet<PathBuf>>,
    ) -> Result<BTreeMap<PathBuf, String>, String> {
        let setup = crate::timings::NATIVE_SETUP.start();
        let out = self.root.join(".floe-emit");
        let mut files = serde_json::Map::new();
        for (path, code) in sources {
            let full = self.root.join(path);
            files.insert(
                full.to_str().ok_or("non-UTF8 file name")?.into(),
                json!(code.as_ref()),
            );
        }
        let graph = super::source_graph::SourceGraph::deployment_configured(
            &self.root,
            sources,
            self.environment.as_ref(),
        )?;
        // TSRS must see the peer sources under rootDir, but the consumer owns
        // only its own output subtree. No producer files are published here.
        let mut base = self.root.as_path();
        for dep in &graph.dependencies {
            while !dep.starts_with(base) {
                base = base
                    .parent()
                    .ok_or("workspace sources must share a filesystem root")?;
            }
        }
        let package = self.root.strip_prefix(base).map_err(|e| e.to_string())?;
        let owned = out.join(package);
        let mut config = json!({"files":files.keys().collect::<Vec<_>>(), "include":[], "compilerOptions":{
            "target":"es2022", "module":"esnext", "moduleResolution":"bundler", "strict":true,
            "jsx":"react-jsx", "skipLibCheck":true, "rootDir":base, "outDir":out,
            "declaration":true, "emitDeclarationOnly":!javascript, "sourceMap":javascript,
            "inlineSources":javascript, "noEmitOnError":javascript || self.environment.is_some(), "newLine":"lf"
        }});
        if let Some(environment) = &self.environment {
            environment.apply_options(&mut config["compilerOptions"]);
            let roots: Vec<PathBuf> = self
                .root
                .ancestors()
                .flat_map(|dir| [dir.join("node_modules/@types"), dir.join("node_modules")])
                .collect();
            config["compilerOptions"]["typeRoots"] = json!(roots);
            let inputs = config["files"]
                .as_array_mut()
                .ok_or("TSRS: missing input files")?;
            for declaration in &environment.types {
                if Path::new(declaration).is_absolute() {
                    inputs.push(json!(declaration));
                }
            }
        }
        if !graph.paths.is_empty() {
            config["compilerOptions"]["paths"] = json!(graph.paths);
        }
        files.extend(graph.files);
        let selected = selected.map(|selected| {
            selected
                .iter()
                .filter(|path| sources.contains_key(*path))
                .cloned()
                .collect()
        });
        drop(setup);
        let result = self.emit_virtual(files, &config, selected.as_ref(), javascript)?;
        check(&result["diagnostics"])?;
        if result["emitSkipped"] != false {
            return Err("TSRS skipped emit".into());
        }
        collect_outputs(result, &out, &owned, package)
    }
}

fn collect_outputs(
    mut result: Value,
    out: &Path,
    owned: &Path,
    package: &Path,
) -> Result<BTreeMap<PathBuf, String>, String> {
    let mut outputs = BTreeMap::new();
    for file in result["outputFiles"]
        .as_array_mut()
        .ok_or("TSRS: missing output files")?
    {
        let name = Path::new(
            file["fileName"]
                .as_str()
                .ok_or("TSRS: missing output name")?,
        );
        if !name.starts_with(out) {
            return Err(format!("output outside build root: {}", name.display()));
        }
        let Ok(relative) = name.strip_prefix(owned) else {
            continue;
        };
        let relative = relative.to_owned();
        let Value::String(mut text) = file["text"].take() else {
            return Err("TSRS: missing output text".into());
        };
        // Removing the workspace prefix from the emitted path also moves
        // its map closer to the source. Keep all other map fields intact.
        if owned != out && relative.extension().is_some_and(|ext| ext == "map") {
            let mut map: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            let prefix = "../".repeat(package.components().count());
            for source in map["sources"]
                .as_array_mut()
                .ok_or("TSRS: missing map sources")?
            {
                let Value::String(path) = source else {
                    return Err("TSRS: invalid map source".into());
                };
                if path.starts_with(&prefix) {
                    path.drain(..prefix.len());
                }
            }
            text = map.to_string();
        }
        if outputs.insert(relative, text).is_some() {
            return Err("TSRS: conflicting outputs".into());
        }
    }
    Ok(outputs)
}
