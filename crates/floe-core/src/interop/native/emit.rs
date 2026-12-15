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
    /// A single-use session: the virtual build revision dies with the project.
    pub fn emit(
        self,
        sources: &BTreeMap<PathBuf, String>,
        javascript: bool,
    ) -> Result<BTreeMap<PathBuf, String>, String> {
        let config_path = self.root.join(".floe-emit.json");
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
        let mut result = request(&self.session, "emitToString", &params)?;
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
