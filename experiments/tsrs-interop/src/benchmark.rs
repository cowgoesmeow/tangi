use std::fs;
use std::path::Path;
use std::time::Instant;

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

use crate::session::{Client, Mode};

fn rss_kib(pid: u32) -> Result<u64> {
    let status = fs::read_to_string(format!("/proc/{pid}/status"))?;
    Ok(status
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))
        .and_then(|line| line.split_whitespace().next())
        .context("missing VmRSS")?
        .parse()?)
}

// One fresh OS process per cold sample. Each update changes the inferred type,
// so a no-op update or a cached answer cannot produce a fast passing sample.
pub fn run(mode: Mode, root: &Path) -> Result<Value> {
    let cwd = root.join("bench");
    let file = cwd.join("probe.ts");
    let config = cwd.join("tsconfig.json");
    let start = Instant::now();
    let mut client = Client::new(mode, &cwd)?;
    let mut previous = None;
    let mut project = None;
    let mut samples = Vec::new();
    for i in 0..=30 {
        let (arg, flags) = if i % 2 == 0 {
            ("1", 64)
        } else {
            ("'tangi'", 32)
        };
        let source = format!(
            "import {{ identity }} from './identity';\nexport const probe = identity({arg}); // {i}"
        );
        let position = source.find("probe").context("missing probe")?;
        let changes = json!({"ensurePrograms":true,"fileSystem":{"kind":"layer","files":{(file.to_str().context("path")?):source}}});
        let tick = if i == 0 { start } else { Instant::now() };
        let reply = if let Some(snapshot) = previous {
            client.call(
                "updateSnapshot",
                json!({"snapshot":snapshot,"changes":changes}),
            )?
        } else {
            let mut params = changes;
            params["openProjects"] = json!([config]);
            client.call("createSnapshot", params)?
        };
        let loaded = Instant::now();
        let snapshot = reply["snapshot"].as_u64().context("snapshot")?;
        project = reply["projects"][0]["handle"].as_u64().or(project);
        let ty = client.call("getTypeAtPosition", json!({"snapshot":snapshot,"project":project.context("project")?,"file":file,"position":position}))?;
        let queried = Instant::now();
        ensure!(
            ty["flags"] == flags,
            "unexpected type at iteration {i}: {ty}"
        );
        if let Some(old) = previous.replace(snapshot) {
            client.release(old)?;
        }
        samples.push(json!({"load_us": (loaded-tick).as_micros(), "query_us":(queried-loaded).as_micros(), "rss_kib":rss_kib(client.pid())?}));
    }
    client.release(previous.context("no samples")?)?;
    let released = rss_kib(client.pid())?;
    client.close()?;
    Ok(json!({"samples":samples, "released_kib":released}))
}
