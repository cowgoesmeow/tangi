//! Emit in memory. The virtual roots sit beside their original sources so that
//! package lookup is independent of the destination and previous builds.
use std::collections::BTreeMap;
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
    /// Probe declarations beside the original source. Both the synthetic input
    /// and all emitted files live only in this single-use TSRS session.
    pub(crate) fn probe_declarations(self, dir: &Path, source: String) -> Result<String, String> {
        let file = dir
            .canonicalize()
            .map_err(|e| e.to_string())?
            .join(".floe-probe.ts");
        let mut config = json!({"files":[file], "include":[], "compilerOptions":{
            "module":"esnext", "moduleResolution":"bundler", "target":"es2022",
            "jsx":"react-jsx", "strictNullChecks":true, "noImplicitAny":false,
            "declaration":true, "emitDeclarationOnly":true, "noEmit":false,
            "composite":false, "incremental":false, "skipLibCheck":true,
            "noEmitOnError":false, "rootDir":"/", "outDir":self.root.join(".floe-probe-out")
        }});
        if self.root.join("tsconfig.json").is_file() {
            config["extends"] = json!("./tsconfig.json");
        }
        let mut files = serde_json::Map::new();
        files.insert(
            file.to_str().ok_or("non-UTF8 probe path")?.into(),
            Value::String(source),
        );
        let mut emitted = self.emit_virtual(files, &config)?;
        let output = emitted["outputFiles"]
            .as_array_mut()
            .and_then(|files| {
                files.iter_mut().find(|output| {
                    output["fileName"]
                        .as_str()
                        .is_some_and(|path| Path::new(path).ends_with(".floe-probe.d.ts"))
                })
            })
            .ok_or("TSRS did not emit the virtual declaration")?;
        match output["text"].take() {
            Value::String(text) => Ok(text),
            _ => Err("TSRS: missing declaration text".into()),
        }
    }

    fn emit_virtual(
        &self,
        mut files: serde_json::Map<String, Value>,
        config: &Value,
    ) -> Result<Value, String> {
        let config_path = self.root.join(".floe-emit.json");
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
        let params = json!({"snapshot":number(&opened,"snapshot")?,"project":number(&opened["projects"][0],"handle")?});
        request(&self.session, "emitToString", &params)
    }

    /// A single-use session: the virtual build revision dies with the project.
    pub fn emit(
        self,
        sources: &BTreeMap<PathBuf, String>,
        javascript: bool,
    ) -> Result<BTreeMap<PathBuf, String>, String> {
        let out = self.root.join(".floe-emit");
        let mut files = serde_json::Map::new();
        for (path, code) in sources {
            let full = self.root.join(path);
            files.insert(
                full.to_str().ok_or("non-UTF8 file name")?.into(),
                json!(code),
            );
        }
        let config = json!({"files":files.keys().collect::<Vec<_>>(), "include":[], "compilerOptions":{
            "target":"es2022", "module":"esnext", "moduleResolution":"bundler", "strict":true,
            "jsx":"react-jsx", "skipLibCheck":true, "rootDir":self.root, "outDir":out,
            "declaration":true, "emitDeclarationOnly":!javascript, "sourceMap":javascript,
            "inlineSources":javascript, "noEmitOnError":javascript, "newLine":"lf"
        }});
        let mut result = self.emit_virtual(files, &config)?;
        check(&result["diagnostics"])?;
        if result["emitSkipped"] != false {
            return Err("TSRS skipped emit".into());
        }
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
            let relative = name
                .strip_prefix(&out)
                .map_err(|_| format!("output outside build root: {}", name.display()))?
                .to_owned();
            let Value::String(text) = file["text"].take() else {
                return Err("TSRS: missing output text".into());
            };
            if outputs.insert(relative, text).is_some() {
                return Err("TSRS: conflicting outputs".into());
            }
        }
        Ok(outputs)
    }
}
