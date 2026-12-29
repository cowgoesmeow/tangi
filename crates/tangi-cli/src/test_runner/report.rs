use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use tangi_core::parser::ast::{ItemKind, Program};

use super::{Options, Suite};

#[derive(Default, clap::Args)]
pub(crate) struct Reporting {
    /// List matching cases without starting a host
    #[arg(long, conflicts_with_all = ["watch", "emit_only", "coverage"])]
    pub list: bool,
    /// Run only previously failing cases in the current selection
    #[arg(long, conflicts_with_all = ["watch", "emit_only"])]
    pub failed: bool,
    /// Count calls to named top-level Tangi functions in loaded modules
    #[arg(long, conflicts_with_all = ["watch", "emit_only", "browser_harness"])]
    pub coverage: bool,
    /// Produce one JSON report on stdout instead of host logs
    #[arg(long, value_parser = ["json", "text"], conflicts_with_all = ["watch", "emit_only"])]
    reporter: Option<String>,
}

impl Reporting {
    pub(crate) fn json(&self) -> bool {
        self.reporter.as_deref() == Some("json")
    }
}

// Duplicate labels are legal. A line edit must not lose a previous failure.
type Key = (String, String, String, usize);
const HISTORY: &str = ".tangi/failed-tests.json";

fn history(root: &Path) -> Result<BTreeSet<Key>> {
    let path = root.join(HISTORY);
    crate::publish::inspect(&path)?;
    match fs::read(&path) {
        Ok(data) => serde_json::from_slice(&data).context("invalid .tangi/failed-tests.json"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(BTreeSet::new()),
        Err(error) => Err(error.into()),
    }
}

#[derive(Default)]
pub(super) struct Report {
    previous: BTreeSet<Key>,
    outcomes: BTreeMap<Key, bool>,
    cases: Vec<Value>,
    errors: Vec<String>,
    elapsed: BTreeMap<String, f64>,
    functions: BTreeMap<(String, String, usize), u64>,
    passed: usize,
    failed: usize,
}

impl Report {
    pub fn load(&mut self, root: &Path) -> Result<()> {
        self.previous = history(root)?;
        ensure!(!self.previous.is_empty(), "no previously failed tests");
        Ok(())
    }

    pub fn select(
        &mut self,
        file: &Path,
        env: &str,
        program: &mut Program,
        cases: &mut Vec<Value>,
        options: &Reporting,
    ) {
        let mut counts = BTreeMap::new();
        let mut index = 0;
        let mut keep = Vec::new();
        cases.retain_mut(|case| {
            let name = case["name"].as_str().unwrap_or_default().to_owned();
            let ordinal = counts.entry(name.clone()).or_insert(0);
            let key = (super::slash(file), env.to_owned(), name, *ordinal);
            case["ordinal"] = json!(*ordinal);
            *ordinal += 1;
            let selected = !options.failed || self.previous.contains(&key);
            keep.push(selected);
            if selected && options.list {
                if options.json() {
                    self.cases.push(json!({"file":file,"environment":env,"name":case["name"],"line":case["line"],"column":case["column"],"ordinal":case["ordinal"],"status":"listed"}));
                } else {
                    println!("{}:{}:{} [{env}] {}", file.display(), case["line"], case["column"], key.2);
                }
            }
            selected
        });
        program.items.retain(|item| {
            if !matches!(item.kind, ItemKind::TestBlock(_)) {
                return true;
            }
            index += 1;
            keep[index - 1]
        });
    }

    pub fn error(&mut self, file: &Path, message: &str) {
        let message = format!("{}: {message}", file.display());
        eprintln!("  error {message}");
        self.errors.push(message);
    }

    pub fn record(&mut self, suite: &Suite, results: &Value, options: &Options) -> Result<()> {
        let mut counts = BTreeMap::new();
        for case in results["results"].as_array().context("missing results")? {
            let name = case["name"].as_str().context("missing case name")?;
            let ordinal = counts.entry(name).or_insert(0);
            let index = case["ordinal"].as_u64().map_or(*ordinal, |n| n as usize);
            *ordinal += 1;
            let failed = case["status"] == "failed";
            self.outcomes.insert(
                (
                    super::slash(&suite.file),
                    suite.environment.clone(),
                    name.to_owned(),
                    index,
                ),
                failed,
            );
            if failed {
                self.failed += 1;
            } else {
                self.passed += 1;
            }
            if options.reporting.json() || failed {
                let mut row = case.clone();
                row["file"] = json!(suite.file);
                row["environment"] = json!(suite.environment);
                row["host"] = json!(suite.host);
                row["ordinal"] = json!(index);
                self.cases.push(row);
            }
        }
        if options.reporting.coverage {
            for (key, hits) in results["coverage"]
                .as_object()
                .context("host omitted coverage")?
            {
                let identity: (String, String, usize) = serde_json::from_str(key)?;
                *self.functions.entry(identity).or_default() +=
                    hits.as_u64().context("invalid coverage count")?;
            }
        }
        Ok(())
    }

    pub fn time(&mut self, env: &str, ms: f64) {
        *self.elapsed.entry(env.to_owned()).or_default() += ms;
    }

    pub fn save(&self, root: &Path) -> Result<()> {
        let path = root.join(HISTORY);
        if self.outcomes.is_empty() || (self.failed == 0 && !path.try_exists()?) {
            return Ok(());
        }
        crate::publish::inspect(&path)?;
        let dir = path.parent().context("missing test history directory")?;
        fs::create_dir_all(dir)?;
        let lock = dir.join("failed-tests.lock");
        crate::publish::inspect(&lock)?;
        let guard = fs::File::options()
            .create(true)
            .read(true)
            .append(true)
            .open(lock)?;
        guard.lock()?;
        let mut failures = history(root)?;
        for (key, failed) in &self.outcomes {
            if *failed {
                failures.insert(key.clone());
            } else {
                failures.remove(key);
            }
        }
        let file = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer(&file, &failures)?;
        file.persist(path)?;
        Ok(())
    }

    pub fn print(&self, options: &Reporting, result: &Result<()>) {
        let hit = self.functions.values().filter(|n| **n > 0).count();
        if options.json() {
            let mut value = json!({"version":1,"success":result.is_ok(),"cases":self.cases,"errors":self.errors,
                "passed":self.passed,"failed":self.failed,"environment_ms":self.elapsed,"error":result.as_ref().err().map(ToString::to_string)});
            if options.coverage {
                let functions: Vec<_> = self.functions.iter().map(|((source, name, line), hits)| json!({"source":source,"name":name,"line":line,"hits":hits})).collect();
                value["coverage"] =
                    json!({"covered":hit,"total":functions.len(),"functions":functions});
            }
            println!("{value}");
        } else if !options.list {
            for (env, elapsed) in &self.elapsed {
                println!("  {env}: {elapsed:.2} ms (summed host time)");
            }
            if options.coverage {
                println!("Function coverage: {hit}/{}", self.functions.len());
                for ((file, name, line), hits) in &self.functions {
                    println!("  {file}:{line} {name}: {hits} calls");
                }
            }
            if !self.cases.is_empty() {
                eprintln!("Failures ({} failed, {} passed):", self.failed, self.passed);
                for row in &self.cases {
                    eprintln!(
                        "  {} [{}] {}: {}",
                        row["file"],
                        row["environment"],
                        row["name"],
                        row["error"].as_str().unwrap_or("failed")
                    );
                }
            }
        }
    }
}
