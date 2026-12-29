use std::{fs, path::Path};

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

use crate::session::Client;

fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        ensure!(
            !entry.file_type()?.is_symlink(),
            "fixture must not contain symlinks"
        );
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &to.join(entry.file_name()))?;
        } else {
            fs::copy(entry.path(), to.join(entry.file_name()))?;
        }
    }
    Ok(())
}

fn number(value: &Value, key: &str) -> Result<u64> {
    value[key]
        .as_u64()
        .with_context(|| format!("missing {key}: {value}"))
}

struct Snapshot {
    id: u64,
    probe: u64,
    production: u64,
}

impl Snapshot {
    fn response(value: &Value, root: &Path, previous: Option<&Self>) -> Result<Self> {
        let mut probe = previous.map(|p| p.probe);
        let mut production = previous.map(|p| p.production);
        for project in value["projects"].as_array().context("missing projects")? {
            if project["configFileName"] == json!(root.join(".tangi/tsconfig.json")) {
                probe = Some(number(project, "handle")?);
            }
            if project["configFileName"] == json!(root.join("tsconfig.json")) {
                production = Some(number(project, "handle")?);
            }
        }
        Ok(Self {
            id: number(value, "snapshot")?,
            probe: probe.context("missing probe project")?,
            production: production.context("missing production project")?,
        })
    }

    fn diagnostics(&self, client: &mut Client) -> Result<Vec<Value>> {
        let value = client.call(
            "getSemanticDiagnostics",
            json!({"snapshot":self.id,"project":self.probe}),
        )?;
        if value.is_null() {
            return Ok(Vec::new());
        }
        Ok(value
            .as_array()
            .context("diagnostics must be an array")?
            .clone())
    }

    fn expect(&self, client: &mut Client, name: Option<&str>, source: &str) -> Result<()> {
        let diagnostics = self.diagnostics(client)?;
        if let Some(name) = name {
            ensure!(
                diagnostics.len() == 1,
                "expected one error for {name}: {diagnostics:?}"
            );
            let d = &diagnostics[0];
            ensure!(d["code"] == 2322, "unexpected diagnostic: {d}");
            let pos = number(d, "pos")? as usize;
            let end = number(d, "end")? as usize;
            let start = utf16_byte(source, pos)?;
            let end = utf16_byte(source, end)?;
            ensure!(
                &source[start..end] == name,
                "diagnostic did not identify {name}: {d}"
            );
        } else {
            ensure!(
                diagnostics.is_empty(),
                "stale or unexpected diagnostics: {diagnostics:?}"
            );
        }
        Ok(())
    }

    fn update(&mut self, client: &mut Client, root: &Path, changes: Value) -> Result<()> {
        let value = client.call(
            "updateSnapshot",
            json!({"snapshot":self.id,"changes":changes}),
        )?;
        let next = Self::response(&value, root, Some(self))?;
        ensure!(next.id != self.id, "update reused snapshot identity");
        client.release(self.id)?;
        let error = client
            .call(
                "getSourceFileNames",
                json!({"snapshot":self.id,"project":self.probe}),
            )
            .expect_err("released snapshot remained queryable");
        ensure!(
            error
                .to_string()
                .contains(&format!("snapshot {} not found", self.id)),
            "{error}"
        );
        *self = next;
        Ok(())
    }
}

fn utf16_byte(source: &str, position: usize) -> Result<usize> {
    let mut offset = 0;
    for (byte, ch) in source.char_indices() {
        if offset == position {
            return Ok(byte);
        }
        offset += ch.len_utf16();
        ensure!(
            offset <= position,
            "UTF-16 position splits a surrogate pair"
        );
    }
    ensure!(offset == position, "UTF-16 position exceeds source");
    Ok(source.len())
}

fn source(types: [&str; 4], broken: bool) -> String {
    format!(
        "import {{ local }} from '../src/local';\nimport {{ alias }} from '@model';\nimport {{ dependency }} from 'e2-package';\nimport {{ generated }} from './generated';\nconst café = '🦀'; export const localCheck: {} = local;\nexport const aliasCheck: {} = alias;\nexport const packageCheck: {} = dependency;\nexport const generatedCheck: {} = generated;\n{}",
        types[0],
        types[1],
        types[2],
        types[3],
        if broken {
            "export const unicodeCheck: number = café;\n"
        } else {
            ""
        }
    )
}

fn overlay(root: &Path, source: &str) -> Value {
    json!({"fileSystem":{"kind":"layer","files":{
        root.join(".tangi/probe.ts").to_string_lossy().as_ref():source
    }},"ensurePrograms":true})
}

/// E2 correctness only: all real edits happen in a disposable copy; overlays never touch disk.
pub fn run(client: &mut Client, root: &Path) -> Result<Value> {
    let temporary = tempfile::tempdir()?;
    let project = temporary.path().join("workspace");
    copy_tree(root, &project)?;
    copy_tree(
        &root.join("package"),
        &project.join("node_modules/e2-package"),
    )?;
    let virtual_root = project.join(".tangi");
    let mut types = ["string"; 4];
    let mut text = source(types, false);
    let created = client.call("createSnapshot", json!({
        "openProjects":[project.join("tsconfig.json"),virtual_root.join("tsconfig.json")],
        "fileSystem":{"kind":"layer","files":{
            virtual_root.join("tsconfig.json").to_string_lossy().as_ref():"{\"extends\":\"../tsconfig.json\",\"compilerOptions\":{\"noEmit\":true},\"files\":[\"probe.ts\"]}",
            virtual_root.join("probe.ts").to_string_lossy().as_ref():text,
            virtual_root.join("generated.d.ts").to_string_lossy().as_ref():"export declare const generated: string;\n"
        }}
    }))?;
    let mut snapshot = Snapshot::response(&created, &project, None)?;
    let result = (|| -> Result<Value> {
        snapshot.expect(client, None, &text)?;
        let clean_snapshot = snapshot.id;
        let broken = source(types, true);
        let value = client.call(
            "updateSnapshot",
            json!({"snapshot":snapshot.id,"changes":overlay(&project,&broken)}),
        )?;
        let next = Snapshot::response(&value, &project, Some(&snapshot))?;
        snapshot.expect(client, None, &text)?;
        snapshot = next;
        client.release(clean_snapshot)?;
        snapshot.expect(client, Some("unicodeCheck"), &broken)?;
        let d = &snapshot.diagnostics(client)?[0];
        let start = utf16_byte(&broken, number(d, "pos")? as usize)?;
        let end = utf16_byte(&broken, number(d, "end")? as usize)?;
        // A compiler-generated segment maps to the identifier in the original Tangi buffer.
        let tangi = "// café 🦀\nconst unicodeCheck: Int = café\n";
        let tangi_start = tangi.find("unicodeCheck").context("missing Tangi segment")?;
        let generated_start = broken
            .find("unicodeCheck")
            .context("missing generated segment")?;
        ensure!(
            start == generated_start,
            "unexpected diagnostic segment start"
        );
        let mapped = tangi_start..tangi_start + (end - start);
        ensure!(
            &tangi[mapped.clone()] == "unicodeCheck",
            "incorrect Tangi byte span"
        );
        let mapping = json!({"utf16":[d["pos"],d["end"]],"generatedBytes":[start,end],"tangiBytes":[mapped.start,mapped.end]});
        snapshot.update(client, &project, overlay(&project, &text))?;
        snapshot.expect(client, None, &text)?;
        let mut edits = Vec::new();
        for (index, label, name) in [
            (0, "real declaration", "localCheck"),
            (1, "config alias", "aliasCheck"),
            (2, "npm package version", "packageCheck"),
            (3, "generated declaration", "generatedCheck"),
        ] {
            let changes = match index {
                0 => {
                    let path = project.join("src/local.d.ts");
                    fs::write(&path, "export declare const local: number;\n")?;
                    json!({"fileNotifications":{"changed":[path]},"ensurePrograms":true})
                }
                1 => {
                    let path = project.join("tsconfig.json");
                    let mut config: Value = serde_json::from_slice(&fs::read(&path)?)?;
                    config["compilerOptions"]["paths"]["@model"] =
                        json!(["./src/alias-number.d.ts"]);
                    fs::write(&path, serde_json::to_vec(&config)?)?;
                    json!({"fileNotifications":{"changed":[path]},"ensurePrograms":true})
                }
                2 => {
                    let path = project.join("node_modules/e2-package/package.json");
                    fs::write(
                        &path,
                        "{\"name\":\"e2-package\",\"version\":\"2.0.0\",\"types\":\"v2.d.ts\"}\n",
                    )?;
                    json!({"fileNotifications":{"changed":[path]},"ensurePrograms":true})
                }
                _ => {
                    json!({"fileSystem":{"kind":"layer","files":{virtual_root.join("generated.d.ts").to_string_lossy().as_ref():"export declare const generated: number;\n"}},"ensurePrograms":true})
                }
            };
            snapshot.update(client, &project, changes)?;
            snapshot.expect(client, Some(name), &text)?;
            types[index] = "number";
            text = source(types, false);
            snapshot.update(client, &project, overlay(&project, &text))?;
            snapshot.expect(client, None, &text)?;
            edits.push(label);
        }
        let files = client.call(
            "getSourceFileNames",
            json!({"snapshot":snapshot.id,"project":snapshot.production}),
        )?;
        let files = files
            .as_array()
            .context("missing production source files")?;
        ensure!(
            files
                .iter()
                .all(|f| !f.as_str().is_some_and(|s| s.contains("/.tangi/"))),
            "virtual file leaked into production program"
        );
        let emitted = client.call(
            "emitToString",
            json!({"snapshot":snapshot.id,"project":snapshot.production}),
        )?;
        ensure!(
            emitted["emitSkipped"] == false,
            "production emit skipped: {emitted}"
        );
        let outputs = emitted["outputFiles"]
            .as_array()
            .context("missing emitted files")?;
        ensure!(
            outputs.iter().any(|f| f["fileName"]
                .as_str()
                .is_some_and(|s| s.ends_with("index.js"))),
            "production JavaScript not emitted"
        );
        ensure!(
            outputs.iter().all(
                |f| f["fileName"].as_str().is_some_and(|s| !s.contains(".tangi")
                    && !s.contains("generated")
                    && !s.contains("probe"))
            ),
            "virtual output leaked"
        );
        ensure!(!virtual_root.exists(), "virtual files reached disk");
        ensure!(
            !project.join("dist").exists(),
            "in-memory emission wrote to disk"
        );
        Ok(
            json!({"crossModule":true,"generatedDeclaration":true,"npmResolution":true,"aliasResolution":true,"invalidation":edits,"unicodeMapping":mapping,"productionLeakage":false,"snapshotIsolation":true,"releasedSnapshots":true,"realEdits":"disposable copy","virtualFilesOnDisk":false}),
        )
    })();
    let released = client.release(snapshot.id);
    let evidence = result?;
    released?;
    Ok(evidence)
}
