//! Real ambient packages from experiments/tsrs-interop; run each mode in a fresh process.
use std::fs;
use std::path::Path;
use std::time::Instant;

use serde_json::{Value, json};

use super::super::{Project, Snapshot, number, request};
use super::COUNTS;

const TARGETS: [&str; 3] = ["bun", "node", "browser"];

fn fixture(root: &Path) {
    let package = root.join("node_modules/bridge");
    fs::create_dir_all(&package).unwrap();
    fs::write(package.join("package.json"), r#"{"name":"bridge","exports":{".":{"bun":"./bun.d.ts","node":"./node.d.ts","browser":"./browser.d.ts"}}}"#).unwrap();
    fs::write(root.join("base.json"), r#"{"compilerOptions":{"target":"esnext","module":"esnext","moduleResolution":"bundler","paths":{"peer":["./peer.ts"]},"skipLibCheck":true,"strict":true}}"#).unwrap();
    fs::write(root.join("peer.ts"), "export const peer = 1 as const;").unwrap();
    fs::write(
        root.join("pollute.d.ts"),
        "/// <reference types=\"node\" />\nexport {}; declare global { const injected: number; }",
    )
    .unwrap();
    for target in TARGETS {
        let (lib, types) = match target {
            "browser" => (json!(["esnext", "dom"]), json!([])),
            _ => (json!(["esnext"]), json!([target])),
        };
        let config = json!({"extends":"./base.json","files":["query.ts",format!("{target}.d.ts")],
            "compilerOptions":{"lib":lib,"types":types,"customConditions":[target]}});
        fs::write(root.join(format!("{target}.json")), config.to_string()).unwrap();
        fs::write(
            root.join(format!("{target}.d.ts")),
            format!("declare const expected: '{target}';"),
        )
        .unwrap();
        fs::write(
            package.join(format!("{target}.d.ts")),
            format!("export const actual: '{target}';"),
        )
        .unwrap();
    }
}

struct Group<'a> {
    project: Project,
    targets: &'a [&'a str],
    snapshot: Option<u64>,
    handles: Vec<u64>,
    queries: usize,
}

impl Group<'_> {
    fn edit(&mut self, file: &Path, text: &str, augmented: bool) {
        let session = &self.project.session;
        let layer = json!({"kind":"layer","files":{(file.to_str().unwrap()):text}});
        let configs: Vec<_> = self
            .targets
            .iter()
            .map(|t| self.project.root.join(format!("{t}.json")))
            .collect();
        let change = match self.snapshot {
            None => request(
                session,
                "createSnapshot",
                &json!({"openProjects":configs,"fileSystem":layer}),
            ),
            Some(id) => request(
                session,
                "updateSnapshot",
                &json!({"snapshot":id,"changes":{"ensurePrograms":true,"fileSystem":layer}}),
            ),
        }
        .unwrap();
        let id = number(&change, "snapshot").unwrap();
        for (index, config) in configs.iter().enumerate() {
            if let Some(p) = change["projects"]
                .as_array()
                .and_then(|list| list.iter().find(|p| p["configFileName"] == json!(config)))
            {
                self.handles[index] = number(p, "handle").unwrap();
            }
            let snapshot = Snapshot {
                session,
                id,
                project: self.handles[index],
                file,
                source: text,
                revision: None,
            };
            let diagnostics = snapshot.diagnostics().unwrap();
            self.queries += 1;
            let mut failed: Vec<_> = diagnostics.iter().map(|d| &text[d.start..d.end]).collect();
            failed.sort_unstable();
            let target = self.targets[index];
            let mut expected = match target {
                "bun" => vec!["document"],
                "node" => vec!["Bun", "document"],
                "browser" if augmented => vec!["Bun"],
                "browser" => vec!["Bun", "process"],
                _ => unreachable!(),
            };
            if !augmented {
                expected.push("injected");
            }
            expected.sort_unstable();
            assert_eq!(failed, expected, "{target}: {diagnostics:?}");
        }
        if let Some(old) = self.snapshot.replace(id) {
            assert_eq!(
                request(session, "release", &json!({"snapshot":old})).unwrap(),
                Value::Bool(true)
            );
        }
    }
}

fn measure(shared: bool) {
    let base = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../experiments/tsrs-interop")
        .canonicalize()
        .unwrap();
    let dir = tempfile::tempdir_in(base).unwrap();
    let root = dir.path();
    fixture(root);
    let file = root.join("query.ts");
    COUNTS.take();
    let start = Instant::now();
    let mut groups: Vec<_> = TARGETS
        .chunks(if shared { 3 } else { 1 })
        .map(|targets| Group {
            project: Project::open(root).unwrap(),
            targets,
            snapshot: None,
            handles: vec![0; targets.len()],
            queries: 0,
        })
        .collect();
    let mut warm = Vec::new();
    for i in 0..=10 {
        let augmented = i % 2 == 1;
        let import = if augmented { "import './pollute';" } else { "" };
        let text = format!(
            "{import} import {{ actual }} from 'bridge'; import {{ peer }} from 'peer'; const one: 1 = peer; const check: typeof expected = actual; Bun.serve({{fetch() {{ return new Response('ok'); }} }}); process.pid; document.title; injected; export const edit = {i};"
        );
        let edit = Instant::now();
        for group in &mut groups {
            group.edit(&file, &text, augmented);
        }
        if i == 0 {
            for group in &mut groups {
                group.queries = 0;
            }
            eprintln!(
                "cold_us={} {:?}",
                start.elapsed().as_micros(),
                COUNTS.take()
            );
        } else {
            warm.push(edit.elapsed().as_micros());
        }
    }
    warm.sort_unstable();
    let status = fs::read_to_string("/proc/self/status").unwrap();
    let peak = status
        .lines()
        .find(|line| line.starts_with("VmHWM:"))
        .unwrap();
    eprintln!(
        "shared={shared} warm_us={warm:?} checker_queries={} {:?} {peak}",
        groups.iter().map(|g| g.queries).sum::<usize>(),
        COUNTS.take()
    );
}

#[test]
#[ignore = "requires frozen experiment dependencies"]
fn shared_session() {
    measure(true);
}

#[test]
#[ignore = "requires frozen experiment dependencies"]
fn isolated_sessions() {
    measure(false);
}
