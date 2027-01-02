//! Emit in memory. The virtual roots sit beside their original sources so that
//! package lookup is independent of the destination and previous builds.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::{Project, number, request};
use crate::diagnostic::Diagnostic;
use crate::lexer::span::Span;

type Problems = Vec<(PathBuf, Diagnostic)>;

struct Validation<'a> {
    problems: Problems,
    previous: &'a mut Option<std::sync::Arc<super::Revision>>,
}

fn validation_shape(files: &serde_json::Map<String, Value>, config: &Value) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    for name in files.keys() {
        name.hash(&mut hash);
    }
    config.hash(&mut hash);
    hash.finish()
}

// Use the ambient contract of the query project, without inheriting build
// settings such as noEmit, declarationDir or a different output module kind.
fn ambient_options(root: &Path, options: &mut Value) -> Result<(), String> {
    crate::resolve::with_compiler_options(root, |project| {
        if let Some(libs) = &project.lib {
            let names: Vec<_> = libs
                .iter()
                .map(|name| {
                    name.strip_prefix("lib.")
                        .and_then(|name| name.strip_suffix(".d.ts"))
                        .unwrap_or(name)
                })
                .collect();
            options["lib"] = json!(names);
        }
        if let Some(roots) = &project.type_roots {
            options["typeRoots"] = json!(roots);
        }
        options["types"] = project
            .types
            .as_ref()
            .map_or_else(|| json!(["*"]), |types| json!(types));
    })
}

fn check(diagnostics: &Value, files: &serde_json::Map<String, Value>) -> Result<(), String> {
    if diagnostics.is_null() {
        return Ok(());
    }
    let list = diagnostics
        .as_array()
        .ok_or("TSRS: malformed diagnostics")?;
    if let Some(d) = list.first() {
        let filename = d["fileName"].as_str().unwrap_or("TSRS");
        let location = d["pos"].as_u64().and_then(|pos| {
            let code = files.get(filename)?.as_str()?;
            diagnostic_location(filename, code, pos as usize).map(|p| p.0)
        });
        return Err(format!(
            "{} TS{}: {}",
            location.as_deref().unwrap_or(filename),
            d["code"],
            d["text"]
        ));
    }
    Ok(())
}

// TSRS's JSON protocol and source maps both use UTF-16 coordinates.
fn diagnostic_location(
    filename: &str,
    code: &str,
    position: usize,
) -> Option<(String, Option<Span>)> {
    let mut remaining = position;
    let mut line = 0;
    let mut column = 0;
    for ch in code.chars() {
        if remaining == 0 {
            break;
        }
        remaining = remaining.checked_sub(ch.len_utf16())?;
        if ch == '\n' {
            line += 1;
            column = 0;
        } else {
            column += ch.len_utf16() as u32;
        }
    }
    if remaining != 0 {
        return None;
    }
    let generated = format!("{filename}:{}:{}", line + 1, column + 1);
    let mapped = (|| {
        let encoded = code
            .trim_end()
            .lines()
            .next_back()?
            .strip_prefix("//# sourceMappingURL=data:application/json;")?
            .split_once("base64,")?
            .1;
        let bytes = base64_simd::STANDARD.decode_to_vec(encoded).ok()?;
        let map =
            oxc_sourcemap::SourceMap::from_json_string(std::str::from_utf8(&bytes).ok()?).ok()?;
        let table = map.generate_lookup_table();
        let token = map.lookup_token(&table, line, column)?;
        let id = token.get_source_id()?;
        let source = map.get_source(id)?;
        let content = map.get_source_contents().nth(id as usize)??;
        let source_line = content.lines().nth(token.get_src_line() as usize)?;
        let mut units = token.get_src_col() as usize;
        let mut byte_column = 1;
        for ch in source_line.chars() {
            if units == 0 {
                break;
            }
            units = units.checked_sub(ch.len_utf16())?;
            byte_column += ch.len_utf8();
        }
        if units != 0 {
            return None;
        }
        let line = token.get_src_line() as usize + 1;
        let start = content
            .split_inclusive('\n')
            .take(line - 1)
            .map(str::len)
            .sum::<usize>()
            + byte_column
            - 1;
        let end = start
            + content
                .get(start..)?
                .chars()
                .next()
                .map_or(0, char::len_utf8);
        Some((
            format!("{source}:{line}:{byte_column} (generated TypeScript: {generated})"),
            Some(Span::new(start, end, line, byte_column)),
        ))
    })();
    Some(mapped.unwrap_or((generated, None)))
}

fn collect_problems(
    result: &Value,
    files: &serde_json::Map<String, Value>,
    problems: &mut Problems,
) -> Result<(), String> {
    if result.is_null() {
        return Ok(());
    }
    for d in result.as_array().ok_or("TSRS: malformed diagnostics")? {
        let filename = d["fileName"].as_str().unwrap_or("TSRS");
        let (location, span) = d["pos"]
            .as_u64()
            .and_then(|pos| {
                diagnostic_location(filename, files.get(filename)?.as_str()?, pos as usize)
            })
            .unwrap_or_else(|| (filename.to_owned(), None));
        let context = if span.is_some() {
            "generated TypeScript"
        } else {
            "TypeScript dependency"
        };
        let diagnostic = Diagnostic::error(
            format!(
                "{context}: {} ({location})",
                d["text"].as_str().unwrap_or("invalid output")
            ),
            span.unwrap_or_else(|| Span::new(0, 0, 1, 1)),
        )
        .with_code(format!("TS{}", d["code"]));
        problems.push((PathBuf::from(filename), diagnostic));
    }
    Ok(())
}

impl Project {
    /// Select environments using original Tangi paths, not generated TS names.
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
            None,
            sources.iter().map(|(path, code)| (path, code.as_str())),
            originals,
            javascript,
            selected,
        )
    }

    /// Emit borrowed sources without requiring a second owned source map.
    pub fn emit_configured_sources<'a>(
        self,
        companion_roots: Option<(&Path, &Path)>,
        sources: impl IntoIterator<Item = (&'a PathBuf, &'a str)>,
        originals: &BTreeMap<PathBuf, PathBuf>,
        javascript: bool,
        selected: Option<&BTreeSet<PathBuf>>,
    ) -> Result<BTreeMap<PathBuf, String>, String> {
        self.process_sources(
            companion_roots,
            sources,
            originals,
            javascript,
            selected,
            None,
        )
    }

    /// Validate the same virtual project as deployment without generating artifacts.
    pub fn validate_sources<'a>(
        slot: &mut Option<Self>,
        root: &Path,
        sources: impl IntoIterator<Item = (&'a PathBuf, &'a str)>,
        originals: &BTreeMap<PathBuf, PathBuf>,
    ) -> Result<Problems, String> {
        let project = Self::acquire(slot, root)?;
        // The emit graph uses disk-backed imports, unlike query overlays.
        // Retire it when a previously consumed host dependency changed.
        if project.source_updates_pending {
            *project = Self::open(root)?;
        }
        let view = Self::in_session(
            project.root.clone(),
            std::sync::Arc::clone(&project.session),
        );
        let mut validation = Validation {
            problems: Vec::new(),
            previous: &mut project.current,
        };
        view.process_sources(None, sources, originals, false, None, Some(&mut validation))?;
        Ok(validation.problems)
    }

    fn process_sources<'a>(
        self,
        companion_roots: Option<(&Path, &Path)>,
        sources: impl IntoIterator<Item = (&'a PathBuf, &'a str)>,
        originals: &BTreeMap<PathBuf, PathBuf>,
        javascript: bool,
        selected: Option<&BTreeSet<PathBuf>>,
        mut validation: Option<&mut Validation<'_>>,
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
                .emit_batch_in(
                    &inputs,
                    javascript,
                    selected,
                    companion_roots,
                    validation.as_deref_mut(),
                )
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
        mut validation: Option<&mut Validation<'_>>,
    ) -> Result<Value, String> {
        let _emit = crate::timings::EMIT.start();
        let config_path = self.root.join(".tangi-emit.json");
        let setup = crate::timings::NATIVE_SETUP.start();
        files.insert(
            config_path.to_str().ok_or("non-UTF8 config path")?.into(),
            Value::String(config.to_string()),
        );
        // Only retain one checked graph. A change to a root, environment,
        // dependency set or compiler option must not inherit stale overlays.
        let shape = validation
            .as_ref()
            .map(|_| validation_shape(&files, config));
        let previous = validation
            .as_mut()
            .and_then(|state| state.previous.take())
            .filter(|old| old.query_fingerprint == shape);
        let opened = if let Some(old) = &previous {
            request(
                &self.session,
                "updateSnapshot",
                &json!({
                    "snapshot": old.id, "changes": { "ensurePrograms": true,
                    "fileSystem": { "kind": "layer", "files": files } }
                }),
            )?
        } else {
            request(
                &self.session,
                "createSnapshot",
                &json!({
                    "openProjects": [config_path], "fileSystem": { "kind": "layer", "files": files }
                }),
            )?
        };
        let revision = super::Revision {
            file: config_path,
            id: number(&opened, "snapshot")?,
            project: match opened["projects"].as_array().and_then(|list| list.first()) {
                Some(project) => number(project, "handle")?,
                None => {
                    previous
                        .as_ref()
                        .ok_or("TSRS did not open the emit project")?
                        .project
                }
            },
            session: std::sync::Arc::clone(&self.session),
            query_fingerprint: shape,
            editor_globals: Default::default(),
        };
        let params = json!({"snapshot":revision.id,"project":revision.project});
        drop(setup);
        if let Some(validation) = validation {
            let _diagnostics = crate::timings::NATIVE_DIAGNOSTICS.start();
            for method in [
                "getSyntacticDiagnostics",
                "getSemanticDiagnostics",
                "getDeclarationDiagnostics",
            ] {
                let result = request(&self.session, method, &params)?;
                collect_problems(&result, &files, &mut validation.problems)?;
            }
            *validation.previous = Some(std::sync::Arc::new(revision));
            return Ok(Value::Null);
        }
        let Some(selected) = selected else {
            // This native operation combines diagnostics and both emitters.
            // Keep it visibly opaque instead of attributing it to JS alone.
            let _full = crate::timings::NATIVE_FULL.start();
            let result = request(&self.session, "emitToString", &params)?;
            check(&result["diagnostics"], &files)?;
            return Ok(result);
        };
        // Selected-file emit forces emission in TSRS. Preserve noEmitOnError
        // before using it, with the complete project overlay still available.
        if config["compilerOptions"]["noEmitOnError"] == true {
            let _diagnostics = crate::timings::NATIVE_DIAGNOSTICS.start();
            for method in ["getSyntacticDiagnostics", "getSemanticDiagnostics"] {
                check(&request(&self.session, method, &params)?, &files)?;
            }
        }
        let selected_files: Vec<_> = selected
            .iter()
            .map(|path| json!(self.root.join(path)))
            .collect();
        let mut params = params;
        params["files"] = json!(selected_files);
        let mut result = {
            let _declarations = crate::timings::NATIVE_DECLARATIONS.start();
            request(&self.session, "getDeclarationEmit", &params)?
        };
        check(&result["diagnostics"], &files)?;
        if javascript {
            let _javascript = crate::timings::NATIVE_JAVASCRIPT.start();
            let mut js = request(&self.session, "getJavaScriptEmit", &params)?;
            check(&js["diagnostics"], &files)?;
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
        self.emit_batch_in(sources, javascript, selected, None, None)
    }

    fn emit_batch_in(
        &self,
        sources: &BTreeMap<PathBuf, impl AsRef<str>>,
        javascript: bool,
        selected: Option<&BTreeSet<PathBuf>>,
        companion_roots: Option<(&Path, &Path)>,
        validation: Option<&mut Validation<'_>>,
    ) -> Result<BTreeMap<PathBuf, String>, String> {
        let setup = crate::timings::NATIVE_SETUP.start();
        let out = self.root.join(".tangi-emit");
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
        for dep in graph
            .dependencies
            .iter()
            .map(PathBuf::as_path)
            .chain(files.keys().map(Path::new))
        {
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
            "jsx":"react-jsx", "moduleDetection":"force", "skipLibCheck":true, "rootDir":base, "outDir":out,
            "declaration":true, "declarationMap":true, "emitDeclarationOnly":!javascript, "sourceMap":javascript,
            "inlineSources":javascript, "noEmitOnError":true, "newLine":"lf"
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
        } else {
            ambient_options(&self.root, &mut config["compilerOptions"])?;
        }
        graph.configure(&mut config);
        // Host adapters can import back through the tree being generated.
        // Resolve those edges against this build even on a clean checkout.
        if let Some((source, output)) = companion_roots {
            config["compilerOptions"]["rootDirs"] =
                json!([self.root.join(source), self.root.join(output)]);
        }
        // Explicit source identities remain legal during validation. Native JS
        // emission must rewrite them before deployment rebases preserved hosts.
        config["compilerOptions"]["rewriteRelativeImportExtensions"] = json!(true);
        files.extend(graph.files);
        let selected = selected.map(|selected| {
            selected
                .iter()
                .filter(|path| sources.contains_key(*path))
                .cloned()
                .collect()
        });
        drop(setup);
        let checking = validation.is_some();
        let result =
            self.emit_virtual(files, &config, selected.as_ref(), javascript, validation)?;
        if checking {
            return Ok(BTreeMap::new());
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use oxc_sourcemap::SourceMapBuilder;

    #[test]
    fn emit_failures_map_utf16_positions_to_original_tangi_in_full_and_selected_emits() {
        let directory = tempfile::tempdir().unwrap();
        let original = "// original 🦀\n\nexport const bad: string = 1\n";
        let generated = "// generated 🦀\nexport const bad: string = 1;\n";
        let mut builder = SourceMapBuilder::default();
        builder.add_token(1, 13, 2, 13, Some(0), None);
        let mut map = builder.into_sourcemap();
        map.set_sources(["source.tg"]);
        map.set_source_contents(vec![Some(original)]);
        let code = format!("{generated}//# sourceMappingURL={}\n", map.to_data_url());
        let sources = BTreeMap::from([(PathBuf::from("source.ts"), code)]);
        let selected = BTreeSet::from([PathBuf::from("source.ts")]);
        let project = Project::open(directory.path()).unwrap();
        for selected in [None, Some(&selected)] {
            let error = project.emit_batch(&sources, true, selected).unwrap_err();
            assert!(error.contains("source.tg:3:14"), "{error}");
            assert!(error.contains("source.ts:2:14"), "{error}");
            assert!(error.contains("TS2322"), "{error}");
        }
        let problems = Project::validate_sources(
            &mut Some(project),
            directory.path(),
            sources.iter().map(|(path, code)| (path, code.as_str())),
            &BTreeMap::new(),
        )
        .unwrap();
        let (_, diagnostic) = problems
            .iter()
            .find(|(_, d)| d.code.as_deref() == Some("TS2322"))
            .expect("same type error during check");
        assert_eq!((diagnostic.span.line, diagnostic.span.column), (3, 14));
        assert_eq!(
            diagnostic.span.start as usize,
            original.find("bad").unwrap()
        );
    }

    #[test]
    fn emit_failures_without_maps_keep_generated_file_coordinates() {
        let directory = tempfile::tempdir().unwrap();
        let sources = BTreeMap::from([(
            PathBuf::from("peer.ts"),
            "// 🦀\nexport const bad: string = 1;\n",
        )]);
        let error = Project::open(directory.path())
            .unwrap()
            .emit_batch(&sources, true, None)
            .unwrap_err();
        assert!(error.contains("peer.ts:2:14 TS2322"), "{error}");
    }
}
