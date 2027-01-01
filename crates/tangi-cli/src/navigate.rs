//! Mixed-language navigation uses the native resolver and TypeScript symbols,
//! never textual identifier matching or consumer-code execution.
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use tangi_core::build::PackageCompiler;
use tangi_core::parser::{Parser, ast::ItemKind};
use tangi_core::resolve::{TsconfigPaths, classify_source, project_inputs};

const TYPESCRIPT: &str = include_str!("navigate/typescript.cjs");

fn owner(source: &Path) -> PathBuf {
    source
        .ancestors()
        .skip(1)
        .find(|p| p.join("package.json").is_file())
        .or_else(|| {
            source
                .ancestors()
                .skip(1)
                .find(|p| p.join("tsconfig.json").is_file())
        })
        .unwrap_or_else(|| source.parent().unwrap_or(source))
        .to_owned()
}

fn workspace(package: &Path) -> PathBuf {
    package
        .ancestors()
        .find(|p| {
            fs::read(p.join("package.json"))
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                .is_some_and(|v| {
                    let Some(workspaces) = v.get("workspaces") else {
                        return false;
                    };
                    if *p == package {
                        return true;
                    }
                    let patterns = workspaces
                        .as_array()
                        .or_else(|| workspaces.get("packages").and_then(Value::as_array));
                    patterns.is_some_and(|patterns| {
                        patterns.iter().filter_map(Value::as_str).any(|pattern| {
                            globset::Glob::new(pattern).ok().is_some_and(|glob| {
                                package
                                    .strip_prefix(p)
                                    .is_ok_and(|relative| glob.compile_matcher().is_match(relative))
                            })
                        })
                    })
                })
        })
        .unwrap_or(package)
        .to_owned()
}

fn output(package: &Path) -> Result<PathBuf> {
    let manifest = package.join("package.json");
    let value: Value = if manifest.is_file() {
        serde_json::from_slice(&fs::read(&manifest)?)?
    } else {
        json!({})
    };
    crate::project::configured_output(
        package,
        value
            .pointer("/tangi/outDir")
            .and_then(Value::as_str)
            .unwrap_or(".tangi"),
    )
}

fn discover(dir: &Path, files: &mut Vec<PathBuf>, outputs: &mut BTreeSet<PathBuf>) -> Result<()> {
    if dir.join("package.json").is_file() {
        outputs.insert(output(dir)?);
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let kind = entry.file_type()?;
        // Never follow directory symlinks, including workspace dependency links.
        if kind.is_dir() {
            if !name.starts_with('.')
                && !matches!(name.as_ref(), "node_modules" | "target" | "dist" | "build")
                && !outputs.contains(&path)
            {
                discover(&path, files, outputs)?;
            }
        } else if kind.is_file()
            && path
                .extension()
                .is_some_and(|e| matches!(e.to_str(), Some("tg" | "ts" | "tsx" | "mts" | "cts")))
        {
            files.push(path.canonicalize()?);
        }
    }
    Ok(())
}

fn generated_files(dir: &Path, files: &mut Vec<PathBuf>) -> Result<()> {
    let manifest = dir.join(".tangi-manifest.json");
    if !manifest.is_file() {
        return Ok(());
    }
    let value: Value = serde_json::from_slice(&fs::read(manifest)?)?;
    let entries = value["files"]
        .as_object()
        .context("invalid Tangi output manifest")?;
    for (name, entry) in entries {
        let relative = Path::new(name);
        ensure!(
            relative
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_))),
            "invalid generated path"
        );
        let path = dir.join(relative);
        crate::publish::inspect(&path)?;
        let bytes = fs::read(&path)
            .with_context(|| format!("Missing build output {}; run tangi build", path.display()))?;
        // The publication manifest uses this stable FNV-1a content identity.
        let hash = bytes.iter().fold(0xcbf29ce484222325u64, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3)
        });
        ensure!(
            entry["fingerprint"].as_str() == Some(format!("{}:{hash:016x}", bytes.len()).as_str()),
            "Generated output was modified: {}",
            path.display()
        );
        if path
            .extension()
            .is_some_and(|e| matches!(e.to_str(), Some("ts" | "tsx" | "js" | "jsx")))
        {
            files.push(path.canonicalize()?);
        }
    }
    Ok(())
}
fn invoke(input: &Value) -> Result<Value> {
    let mut child = Command::new("node")
        .args(["-e", TYPESCRIPT])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("Navigation requires Node.js and the project-local typescript package")?;
    let sent = child
        .stdin
        .take()
        .context("missing navigation input")?
        .write_all(serde_json::to_string(input)?.as_bytes());
    let result = child.wait_with_output()?;
    ensure!(
        result.status.success(),
        "TypeScript navigation failed: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    sent?;
    serde_json::from_slice(&result.stdout).context("invalid TypeScript navigation response")
}

fn offset(text: &str, row: usize, column: usize) -> Result<usize> {
    ensure!(row > 0, "navigation rows are 1-based");
    let mut lines = text.split_inclusive('\n');
    let mut start = 0;
    for _ in 1..row {
        start += lines.next().context("row outside source")?.len();
    }
    let line = lines.next().context("row outside source")?;
    ensure!(
        column < line.trim_end_matches(['\r', '\n']).len() && line.is_char_boundary(column),
        "column outside source or inside UTF-8 character"
    );
    Ok(start + column)
}

fn location(path: &Path, text: &str, start: usize) -> Value {
    let before = &text[..start];
    let row = before.bytes().filter(|b| *b == b'\n').count() + 1;
    let column = before.rsplit('\n').next().unwrap_or("").len();
    json!({"path":path,"row":row,"column":column,"text":text[start-column..].lines().next().unwrap_or("")})
}

// Item spans come from the native parser, including multiline declarations.
fn declarations(text: &str) -> Result<Vec<(String, usize, usize)>> {
    let program =
        Parser::parse(text).map_err(|e| anyhow::anyhow!("Cannot navigate invalid Tangi: {e:?}"))?;
    let defaults: BTreeSet<_> = program
        .items
        .iter()
        .filter_map(|item| match &item.kind {
            ItemKind::DefaultExport(d) => Some(d.name.clone()),
            _ => None,
        })
        .collect();
    Ok(program.items.into_iter().filter_map(|item| {
        let name = match item.kind {
            ItemKind::Function(d) if d.exported || defaults.contains(&d.name) => d.name,
            ItemKind::Const(d) if d.exported || matches!(&d.binding, tangi_core::parser::ast::ConstBinding::Name(name) if defaults.contains(name)) => match d.binding {
                tangi_core::parser::ast::ConstBinding::Name(name) => name,
                _ => return None,
            },
            ItemKind::TypeDecl(d) if d.exported => d.name,
            ItemKind::TraitDecl(d) if d.exported => d.name,
            _ => return None,
        };
        Some((name, item.span.start, item.span.end))
    }).collect())
}

/// Coordinates are a 1-based row and a 0-based UTF-8 byte column.
/// The editor must refuse requests while any relevant buffer has unsaved edits.
pub fn run(kind: &str, source: &Path, row: usize, column: usize) -> Result<()> {
    let result = navigate(kind, source, row, column)?;
    println!("{}", serde_json::to_string(&result)?);
    Ok(())
}

struct Sources {
    disk: BTreeMap<PathBuf, String>,
    virtuals: BTreeMap<PathBuf, PathBuf>,
    files: Vec<Value>,
    compiled_paths: BTreeMap<PathBuf, PathBuf>,
}

fn compile_sources(paths: &[PathBuf]) -> Result<Sources> {
    let mut disk = BTreeMap::new();
    let mut virtuals = BTreeMap::new();
    let mut files = Vec::new();
    let mut compiled_paths = BTreeMap::new();
    for path in paths {
        let text = fs::read_to_string(path)?;
        if path.extension().is_some_and(|e| e == "tg") {
            let compiled = PackageCompiler::new(owner(path)).compile_file(path, text.clone());
            ensure!(
                !compiled.has_errors(),
                "Fix Tangi diagnostics before navigating {}",
                path.display()
            );
            let extension = if compiled.has_jsx { "tsx" } else { "ts" };
            let virtual_path = path.with_added_extension(extension);
            ensure!(
                !virtual_path.exists(),
                "ambiguous virtual Tangi module: {}",
                virtual_path.display()
            );
            virtuals.insert(virtual_path.clone(), path.clone());
            compiled_paths.insert(path.clone(), virtual_path.clone());
            files.push(json!({"path":virtual_path,"code":compiled.code,"tangi":true}));
        } else {
            files.push(json!({"path":path,"code":text,"tangi":false}));
        }
        disk.insert(path.clone(), text);
    }
    Ok(Sources {
        disk,
        virtuals,
        files,
        compiled_paths,
    })
}

#[derive(Default)]
struct ResolutionInputs(BTreeMap<(PathBuf, String), Value>);

impl ResolutionInputs {
    fn config_text(path: &Path) -> Value {
        let Ok(mut text) = fs::read_to_string(path) else {
            return Value::Null;
        };
        // TypeScript's sys.readFile drops the UTF-8 byte order mark.
        if text.starts_with('\u{feff}') {
            text.remove(0);
        }
        Value::String(text)
    }

    fn record(&mut self, path: PathBuf, kind: &str, value: Value) -> Result<()> {
        let key = (path, kind.to_owned());
        if let Some(previous) = self.0.get(&key) {
            ensure!(
                *previous == value,
                "Project changed during navigation; retry"
            );
        } else {
            self.0.insert(key, value);
        }
        Ok(())
    }

    fn response(&mut self, response: &Value) -> Result<()> {
        for entry in response["inputs"]
            .as_array()
            .context("missing resolution inputs")?
        {
            self.record(
                PathBuf::from(entry["path"].as_str().context("missing input path")?),
                entry["kind"].as_str().context("missing input kind")?,
                entry["value"].clone(),
            )?;
        }
        Ok(())
    }

    fn validate(&self) -> Result<()> {
        for ((path, kind), expected) in &self.0 {
            let actual = match kind.as_str() {
                "file" => json!(path.is_file()),
                "directory" => json!(path.is_dir()),
                "read" => Self::config_text(path),
                _ => bail!("invalid resolution input kind"),
            };
            ensure!(
                actual == *expected,
                "Project changed during navigation; retry"
            );
        }
        Ok(())
    }
}

fn resolution_inputs(paths: &[PathBuf]) -> Result<ResolutionInputs> {
    let mut inputs = ResolutionInputs::default();
    let mut configs = BTreeSet::new();
    let parents = paths
        .iter()
        .map(|path| path.parent().context("source has no parent directory"))
        .collect::<Result<BTreeSet<_>>>()?;
    for parent in parents {
        configs.extend(project_inputs(parent));
        for ancestor in parent.ancestors() {
            configs.insert(ancestor.join("tsconfig.json"));
            configs.insert(ancestor.join("package.json"));
        }
    }
    for path in configs {
        let value = ResolutionInputs::config_text(&path);
        inputs.record(path, "read", value)?;
    }
    Ok(inputs)
}

fn generated_targets(
    artifacts: &[PathBuf],
    built: &BTreeMap<PathBuf, Vec<PathBuf>>,
    compiled: &BTreeMap<PathBuf, PathBuf>,
) -> Result<BTreeMap<PathBuf, PathBuf>> {
    let mut targets = BTreeMap::new();
    for (source, implementations) in built {
        let target = compiled
            .get(source)
            .context("missing compiled build source")?;
        for implementation in implementations {
            ensure!(
                targets
                    .insert(implementation.clone(), target.clone())
                    .is_none(),
                "Ambiguous generated source"
            );
            // Both deployment and TypeScript companion declarations are
            // manifest-verified and have their maps validated independently.
            for declaration in [
                implementation.with_extension("d.ts"),
                implementation.with_extension("d.tg.ts"),
            ] {
                if artifacts.contains(&declaration) {
                    targets.insert(declaration, target.clone());
                }
            }
        }
    }
    Ok(targets)
}

fn resolve_requests(
    input: &Value,
    virtuals: &BTreeMap<PathBuf, PathBuf>,
    compiled_paths: &BTreeMap<PathBuf, PathBuf>,
    inputs: &mut ResolutionInputs,
) -> Result<Value> {
    let response = invoke(input)?;
    inputs.response(&response)?;
    let mut resolutions = Vec::new();
    for request in response["result"]
        .as_array()
        .context("invalid module requests")?
    {
        let file = PathBuf::from(request["file"].as_str().context("missing request file")?);
        let original = virtuals.get(&file).unwrap_or(&file);
        let name = request["name"].as_str().context("missing module request")?;
        if request["native"].as_bool() == Some(true) {
            continue;
        }
        if let Some(target) = request["target"].as_str() {
            ensure!(
                virtuals.contains_key(Path::new(target)),
                "invalid virtual target"
            );
            resolutions.push(json!({"file":file,"name":name,"target":target}));
            continue;
        }
        let parent = original
            .parent()
            .context("module has no parent directory")?;
        let paths = TsconfigPaths::from_project_dir(parent);
        let mut candidates = Vec::new();
        let resolved = classify_source(parent, name, &paths, |path| {
            let exists = path.is_file();
            candidates.push((path.to_owned(), exists));
            exists
        })
        .map_err(|e| anyhow::anyhow!("Ambiguous module {name}: {e}"))?;
        for (path, exists) in candidates {
            inputs.record(path, "file", json!(exists))?;
        }
        if let Some(target) = resolved {
            let target = target.canonicalize()?;
            let target = if target.extension().is_some_and(|e| e == "tg") {
                compiled_paths
                    .get(&target)
                    .with_context(|| {
                        format!(
                            "Tangi target is outside the workspace: {}",
                            target.display()
                        )
                    })?
                    .clone()
            } else {
                target
            };
            resolutions.push(json!({"file":file,"name":name,"target":target}));
        }
    }
    Ok(Value::Array(resolutions))
}

fn matches_source(
    current: &str,
    is_tangi: bool,
    embedded: Option<&str>,
    fingerprint: Option<&str>,
) -> bool {
    let matches = |source: &str| match embedded {
        Some(mapped) => source == mapped,
        None => fingerprint.is_some_and(|value| {
            u64::from_str_radix(value, 16).ok()
                == Some(tangi_core::build::ModuleInterface::fingerprint(
                    source.as_bytes(),
                ))
        }),
    };
    matches(current)
        || (is_tangi
            && Parser::parse(current).is_ok_and(|program| {
                matches(&tangi_core::codegen::production_map_source(
                    &program, current,
                ))
            }))
}

fn validate_build(
    artifacts: &[PathBuf],
    disk: &BTreeMap<PathBuf, String>,
    generated_snapshot: &mut BTreeMap<PathBuf, String>,
) -> Result<BTreeMap<PathBuf, Vec<PathBuf>>> {
    // Validate build identity from source maps, not timestamps. The publication
    // manifest independently detects edits to generated implementations.
    let mut built = BTreeMap::<PathBuf, Vec<PathBuf>>::new();
    for artifact in artifacts {
        let code = fs::read_to_string(artifact)?;
        let mut fingerprints = Value::Null;
        let map = if let Some(map) = crate::emit::inline_map(&code)? {
            Some(map)
        } else {
            let map_path = PathBuf::from(format!("{}.map", artifact.display()));
            if map_path.is_file() {
                let text = fs::read_to_string(&map_path)?;
                let map = oxc_sourcemap::SourceMap::from_json_string(&text)?;
                if map.get_source_content(0).is_none() {
                    fingerprints =
                        serde_json::from_str::<Value>(&text)?["x_tangi_fingerprints"].take();
                }
                generated_snapshot.insert(map_path, text);
                Some(map)
            } else {
                None
            }
        };
        generated_snapshot.insert(artifact.clone(), code);
        let Some(map) = map else {
            continue;
        };
        for (index, name) in map.get_sources().enumerate() {
            let original = artifact
                .parent()
                .context("generated artifact has no parent directory")?
                .join(name.as_ref());
            let Ok(original) = original.canonicalize() else {
                continue;
            };
            let Some(current) = disk.get(&original) else {
                continue;
            };
            let is_tangi = original.extension().is_some_and(|e| e == "tg");
            let matches = matches_source(
                current,
                is_tangi,
                map.get_source_content(index as u32).map(AsRef::as_ref),
                fingerprints[index].as_str(),
            );
            ensure!(
                matches,
                "Stale build for {}; run tangi build",
                original.display()
            );
            let name = artifact.to_string_lossy();
            if is_tangi && !name.ends_with(".d.ts") && !name.ends_with(".d.tg.ts") {
                built.entry(original).or_default().push(artifact.clone());
            }
        }
    }
    Ok(built)
}

fn locate_definitions(
    result: &mut Value,
    virtuals: &BTreeMap<PathBuf, PathBuf>,
    disk: &BTreeMap<PathBuf, String>,
    built: &BTreeMap<PathBuf, Vec<PathBuf>>,
) -> Result<()> {
    for target in result.as_array_mut().context("invalid navigation result")? {
        let virtual_path =
            PathBuf::from(target["path"].as_str().context("missing navigation path")?);
        let original = virtuals
            .get(&virtual_path)
            .context("target is not a Tangi source")?;
        let text = &disk[original];
        let name = target["name"]
            .as_str()
            .context("missing declaration name")?;
        let declarations: Vec<_> = declarations(text)?
            .into_iter()
            .filter(|(n, _, _)| n == name)
            .collect();
        ensure!(
            declarations.len() == 1,
            "Missing or ambiguous Tangi declaration"
        );
        *target = location(original, text, declarations[0].1);
        ensure!(
            built.get(original).is_some_and(|v| v.len() == 1),
            "No unambiguous current build for {}; run tangi build",
            original.display()
        );
    }
    Ok(())
}

fn navigate(kind: &str, source: &Path, row: usize, column: usize) -> Result<Value> {
    ensure!(
        matches!(kind, "definition" | "references" | "generated"),
        "unknown navigation kind: {kind}"
    );
    let source = source
        .canonicalize()
        .context("navigation source does not exist")?;
    let package = owner(&source);
    let root = workspace(&package);
    let mut paths = Vec::new();
    let mut outputs = BTreeSet::from([output(&package)?]);
    discover(&root, &mut paths, &mut outputs)?;
    ensure!(
        paths.contains(&source),
        "source is outside the project source tree"
    );
    let mut resolution_inputs = resolution_inputs(&paths)?;
    let Sources {
        disk,
        virtuals,
        files,
        compiled_paths,
    } = compile_sources(&paths)?;
    let text = disk.get(&source).context("source is outside project")?;
    let cursor = offset(text, row, column)?;
    ensure!(
        kind == "definition" || source.extension().is_some_and(|e| e == "tg"),
        "references and generated require a Tangi declaration"
    );
    let mut artifacts = Vec::new();
    for output in &outputs {
        generated_files(output, &mut artifacts)?;
    }
    let mut generated_snapshot = BTreeMap::new();
    let built = validate_build(&artifacts, &disk, &mut generated_snapshot)?;
    let targets = generated_targets(&artifacts, &built, &compiled_paths)?;
    let mut input = json!({"root":package,"source":source,"row":row,"column":column,"files":files,"generatedFiles":artifacts,"generatedTargets":targets,"kind":"requests"});
    input["resolutions"] =
        resolve_requests(&input, &virtuals, &compiled_paths, &mut resolution_inputs)?;
    input["kind"] = json!(kind);
    if kind != "definition" {
        let matches: Vec<_> = declarations(text)?
            .into_iter()
            .filter(|(_, start, end)| *start <= cursor && cursor < *end)
            .collect();
        ensure!(matches.len() == 1, "Select an exported Tangi declaration");
        let (name, start, _) = &matches[0];
        // Body positions must not silently navigate a different local symbol.
        ensure!(
            text[*start..cursor].bytes().all(|b| b != b'\n'),
            "Select the declaration header, not its body"
        );
        input["name"] = json!(name);
        input["virtual"] = json!(
            compiled_paths
                .get(&source)
                .context("missing compiled Tangi source")?
        );
    }
    if kind == "generated" {
        let targets = built
            .get(&source)
            .context("No current generated implementation; run tangi build")?;
        ensure!(
            targets.len() == 1,
            "Ambiguous generated implementation; clean and rebuild"
        );
        input["generated"] = json!(targets[0]);
    }
    let response = invoke(&input)?;
    resolution_inputs.response(&response)?;
    let mut result = response["result"].clone();
    if kind == "definition" {
        locate_definitions(&mut result, &virtuals, &disk, &built)?;
    } else {
        ensure!(
            built.get(&source).is_some_and(|v| v.len() == 1),
            "No unambiguous current build; run tangi build"
        );
    }
    // Files changed concurrently with this request must never yield stale jumps.
    for (path, text) in disk.iter().chain(generated_snapshot.iter()) {
        ensure!(
            fs::read_to_string(path)? == *text,
            "Project changed during navigation; retry"
        );
    }
    resolution_inputs.validate()?;
    if !result.is_array() {
        bail!("invalid navigation result");
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigation_byte_coordinates_and_native_declarations() {
        let text = "// λ\nexport fn twice(n: number): number { n * 2 }\n";
        assert_eq!(offset(text, 1, 3).unwrap(), 3);
        assert!(offset(text, 1, 4).is_err());
        assert!(offset(text, 0, 0).is_err());
        assert!(offset(text, 9, 0).is_err());
        let declarations = declarations(text).unwrap();
        assert_eq!(declarations[0].0, "twice");
        assert_eq!(
            location(Path::new("test.tg"), text, declarations[0].1)["row"],
            2
        );
    }
}
