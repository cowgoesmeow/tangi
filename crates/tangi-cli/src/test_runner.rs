use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use tangi_core::build::{CompiledFile, PackageCompiler};
use tangi_core::codegen::Codegen;
use tangi_core::environment::{Config, Environment, Runtime};
use tangi_core::parser::Parser;
use tangi_core::parser::ast::{ItemKind, Program};

use crate::project::Project;
use crate::{
    diagnostic, emit, read_fl_file, report_diagnostics, source_project, source_relative_to_cwd,
    validate_config_file,
};

mod cache;
pub(crate) mod coverage;
mod diagnostic_cases;
mod report;
pub(super) mod stack;
use report::Reporting;

#[derive(Default, clap::Args)]
pub(super) struct Options {
    /// Check one explicit file for exactly these compiler errors, without execution
    #[arg(long, value_name = "CODE", value_delimiter = ',', requires = "path", conflicts_with_all = ["watch", "filter", "exact", "environment", "emit_only", "browser_harness", "host", "list", "failed", "coverage", "reporter"])]
    pub expect_error: Vec<String>,
    #[command(flatten)]
    pub reporting: Reporting,
    /// Match the whole test name instead of a substring
    #[arg(long, requires = "filter")]
    pub exact: bool,
    /// Select a configured environment name (does not change file eligibility)
    #[arg(long)]
    pub environment: Option<String>,
    /// Generate inspectable entries and manifests without running tests
    #[arg(long)]
    pub emit_only: bool,
    /// Project Node harness receiving a manifest path for browser/worker suites
    #[arg(long)]
    pub browser_harness: Option<PathBuf>,
    /// Host for portable ES suites (bun or node); never widens checked APIs
    #[arg(long, value_parser = ["bun", "node"])]
    pub host: Option<String>,
    /// Replay property inputs from an unsigned 32-bit seed
    #[arg(long, conflicts_with = "expect_error")]
    pub seed: Option<u32>,
    /// Number of generated cases per property (default 100)
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..=100_000), conflicts_with = "expect_error")]
    pub runs: Option<u32>,
}

/// Check and test share package discovery; explicit paths remain narrow.
pub(super) fn discover(project: &Project) -> Result<Vec<PathBuf>> {
    let tests = project.root.join("tests");
    let include_tests = project.implicit
        && tests.is_dir()
        && !tests.is_symlink()
        && !tests.join("package.json").is_file();
    let mut files = if project.source.exists() || !include_tests {
        crate::discover_fl_files(&project.source, project.implicit, &mut |_| Ok(()))?
    } else {
        Vec::new()
    };
    if include_tests && !tests.starts_with(&project.source) {
        files.extend(crate::discover_fl_files(&tests, true, &mut |_| Ok(()))?);
    }
    files.sort();
    files.dedup();
    ensure!(
        !files.is_empty(),
        "{}",
        crate::no_sources_message(&project.source, project.implicit)
    );
    Ok(files)
}

pub(super) fn run(
    project: &Project,
    inputs: Option<&mut crate::watch::Inputs>,
    filter: Option<&str>,
    jobs: usize,
    options: &Options,
) -> Result<()> {
    if !options.expect_error.is_empty() {
        return diagnostic_cases::run(project, &options.expect_error);
    }
    let mut state = Run::default();
    let run = || run_inner(project, inputs, filter, jobs, options, &mut state);
    // Coverage probes live at function entry. An inlined call bypasses them.
    let result = if options.reporting.coverage {
        tangi_core::optimizer::with_options(
            tangi_core::optimizer::Options {
                enabled: false,
                explain: false,
            },
            run,
        )
        .0
    } else {
        run()
    };
    let result = state.report.save(&project.root).and(result);
    state.report.print(&options.reporting, &result);
    result
}

fn run_inner(
    project: &Project,
    mut inputs: Option<&mut crate::watch::Inputs>,
    filter: Option<&str>,
    jobs: usize,
    options: &Options,
    state: &mut Run,
) -> Result<()> {
    if options.reporting.failed {
        state.report.load(&project.root)?;
    }
    let files = discover(project)?;
    if let Some(inputs) = inputs.as_deref_mut() {
        inputs.retain(&files);
    }
    let mut generated = Generated::default();
    if options.emit_only {
        generated.initialize(&files, options)?;
    }
    let collected = collect_suites(
        files,
        inputs.as_deref_mut(),
        filter,
        jobs,
        options,
        state,
        &mut generated,
    );
    flush(state, options)?;
    collected?;
    if let Some(inputs) = inputs {
        for (file, dependencies) in std::mem::take(&mut state.dependencies) {
            if !state.failed.contains(&file) {
                inputs.remember_test_suite(&file, dependencies);
            }
        }
    }
    ensure!(
        state.errors == 0,
        "{} file(s) tested, {} with failures",
        state.tested,
        state.errors
    );
    if state.selected == 0 {
        ensure!(
            !options.reporting.failed && options.environment.is_none() && filter.is_none(),
            "selected suite never ran: no applicable test cases"
        );
        if !options.emit_only {
            if !options.reporting.json() && !options.reporting.list {
                println!("no test blocks found");
            }
            return Ok(());
        }
    }
    if options.emit_only {
        generated.publish()?;
    } else if !options.reporting.json() && !options.reporting.list {
        println!("\n{} file(s) tested, all passed", state.tested);
    }
    Ok(())
}

type Execution = Result<(std::process::Output, Result<Value>, f64)>;

#[derive(Default)]
struct Run {
    report: report::Report,
    pending: VecDeque<std::thread::JoinHandle<(Suite, Execution)>>,
    tested: usize,
    errors: usize,
    selected: usize,
    failed: BTreeSet<PathBuf>,
    dependencies: BTreeMap<PathBuf, crate::watch::Dependencies>,
    // Revision-local only: disk/config changes start a new Run, including watch.
    compilers: BTreeMap<PathBuf, PackageCompiler>,
}

impl Drop for Run {
    fn drop(&mut self) {
        // A preparation/reporting error must not leave host processes running
        // after the command returns (especially before the next watch revision).
        for handle in self.pending.drain(..) {
            let _ = handle.join();
        }
    }
}

fn schedule(state: &mut Run, suite: Suite, jobs: usize, options: &Options) -> Result<()> {
    let harness = options.browser_harness.clone();
    state.pending.push_back(std::thread::spawn(move || {
        let result = execute(&suite, harness.as_deref());
        (suite, result)
    }));
    if state.pending.len() == jobs.clamp(1, 64) {
        flush_one(state, options)?;
    }
    Ok(())
}

impl Run {
    fn compiler(&mut self, root: &Path, environment: Option<&Environment>) -> PackageCompiler {
        let compiler = self
            .compilers
            .remove(root)
            .unwrap_or_else(|| crate::package_compiler(root.to_owned()));
        match environment {
            Some(env) => compiler.with_emit_target(env.name.clone()),
            None => compiler,
        }
    }
}

fn collect_suites(
    files: Vec<PathBuf>,
    mut inputs: Option<&mut crate::watch::Inputs>,
    filter: Option<&str>,
    jobs: usize,
    options: &Options,
    state: &mut Run,
    generated: &mut Generated,
) -> Result<()> {
    for file in files {
        if inputs
            .as_deref()
            .is_some_and(|inputs| inputs.checked(&file))
        {
            if inputs
                .as_deref()
                .is_some_and(|inputs| inputs.selected_test_suite(&file))
            {
                state.selected += 1;
            }
            continue;
        }
        if tangi_core::environment::is_config_file(&file) {
            validate_config_file(&file)?;
            continue;
        }
        let source = read_fl_file(&file)?;
        let Some((program, cases)) = parse_suite(&file, &source, filter, options.exact) else {
            flush(state, options)?;
            state.errors += 1;
            state.report.error(&file, "cannot parse suite");
            continue;
        };
        if cases.is_empty() {
            if let Some(inputs) = inputs.as_deref_mut() {
                inputs.remember(&file, [], None);
            }
            continue;
        }
        let file = file.canonicalize()?;
        let config = Config::load(&file).map_err(anyhow::Error::msg)?;
        // Config/ambient state may be changed by earlier suites. Only closed
        // projects retain a compiler across files; configured environments
        // still share the fingerprinted Tangi syntax cache for this one file.
        if config.is_some() || !cache::closed_project(&source_project(&file)) {
            state.compilers.clear();
        }
        let mut targets = selected_targets(config.as_ref(), &file, options)?
            .into_iter()
            .peekable();
        let mut original = Some((source, program));
        while let Some(environment) = targets.next() {
            // Only additional environments need a copy. Move the original into
            // the final target, including the usual single-environment case.
            let (source, mut program) = if targets.peek().is_none() {
                original.take().context("missing final suite input")?
            } else {
                original
                    .as_ref()
                    .context("missing shared suite input")?
                    .clone()
            };
            let mut selected;
            let cases = if options.reporting.failed || options.reporting.list {
                selected = cases.clone();
                let name = environment.map_or("es", |env| env.name.as_str());
                state
                    .report
                    .select(&file, name, &mut program, &mut selected, &options.reporting);
                if selected.is_empty() {
                    continue;
                }
                &selected
            } else {
                &cases
            };
            state.selected += 1;
            if options.reporting.list {
                continue;
            }
            let result = prepare_suite(
                &file,
                (source, program),
                cases,
                environment,
                options,
                inputs.as_deref_mut(),
                state,
            );
            match result {
                Ok(Some(suite)) if options.emit_only => generated.insert(suite)?,
                Ok(Some(suite)) => schedule(state, suite, jobs, options)?,
                result => {
                    flush(state, options)?;
                    let reason = result.err().map_or_else(
                        || "suite did not compile".to_owned(),
                        |error| error.to_string(),
                    );
                    state.report.error(&file, &reason);
                    state.failed.insert(file.clone());
                    state.errors += 1;
                }
            }
        }
    }
    Ok(())
}

fn host(runtime: Runtime, options: &Options) -> Result<&str> {
    let required = match runtime {
        Runtime::Es => return Ok(options.host.as_deref().unwrap_or("bun")),
        Runtime::Node => "node",
        Runtime::Bun => "bun",
        Runtime::Browser => "browser",
        Runtime::Worker => "worker",
    };
    ensure!(
        options.host.as_deref().is_none_or(|host| host == required),
        "--host is incompatible with configured runtime {}; required host {required}",
        runtime.as_str()
    );
    Ok(required)
}

fn selected_targets<'a>(
    config: Option<&'a Config>,
    file: &Path,
    options: &Options,
) -> Result<Vec<Option<&'a Environment>>> {
    if let Some(name) = &options.environment {
        ensure!(
            config.is_some_and(|config| config.environments.iter().any(|env| env.name == *name)),
            "unknown configured environment {name:?}"
        );
    }
    let mut targets: Vec<_> = match config {
        Some(config) => config
            .select(file)
            .map_err(anyhow::Error::msg)?
            .into_iter()
            .map(Some)
            .collect(),
        None => vec![None],
    };
    targets.retain(|env| {
        options
            .environment
            .as_deref()
            .is_none_or(|name| name == env.map_or("es", |env| env.name.as_str()))
    });
    Ok(targets)
}

fn parse_suite(
    file: &Path,
    source: &str,
    filter: Option<&str>,
    exact: bool,
) -> Option<(Program, Vec<Value>)> {
    let mut program = match Parser::new(source).parse_program() {
        Ok(program) => program,
        Err(errors) => {
            report_diagnostics(
                &file.to_string_lossy(),
                source,
                &diagnostic::from_parse_errors(&errors),
            );
            return None;
        }
    };
    program.items.retain(|item| match &item.kind {
        ItemKind::TestBlock(test) => filter.is_none_or(|name| {
            if exact {
                test.name == name
            } else {
                test.name.contains(name)
            }
        }),
        _ => true,
    });
    let cases = program.items.iter().filter_map(|item| match &item.kind {
        ItemKind::TestBlock(test) => {
            let (line, column) = source_location(source, test.span.start);
            let assertions: Vec<_> = test.body.iter().filter_map(|statement| {
                if let tangi_core::parser::ast::TestStatement::Assert(_, span) = statement {
                    let (line, column) = source_location(source, span.start);
                    Some(json!({"byte": span.start, "line": line, "column": column,
                        "byte_column": source[..span.start].rsplit('\n').next().unwrap_or("").len() + 1}))
                } else { None }
            }).collect();
            let statements: Vec<_> = test.body.iter().filter_map(|statement| {
                if let tangi_core::parser::ast::TestStatement::Expr(expr) = statement {
                    let (line, column) = source_location(source, expr.span.start);
                    Some(json!({"byte": expr.span.start, "line": line, "column": column,
                        "byte_column": source[..expr.span.start].rsplit('\n').next().unwrap_or("").len() + 1}))
                } else { None }
            }).collect();
            Some(json!({"name": test.name, "line": line, "column": column,
                "byte_column": source[..test.span.start].rsplit('\n').next().unwrap_or("").len() + 1,
                "assertions": assertions, "statements": statements}))
        }
        _ => None,
    }).collect();
    Some((program, cases))
}

fn suite_module(
    relative: &Path,
    direct_typescript: bool,
    artifacts: &BTreeMap<PathBuf, String>,
) -> PathBuf {
    if !direct_typescript {
        return relative.with_extension("js");
    }
    let tsx = relative.with_extension("tsx");
    if artifacts.contains_key(&tsx) {
        tsx
    } else {
        relative.with_extension("ts")
    }
}

fn prepare_suite(
    file: &Path,
    parsed: (String, Program),
    cases: &[Value],
    environment: Option<&Environment>,
    options: &Options,
    mut inputs: Option<&mut crate::watch::Inputs>,
    state: &mut Run,
) -> Result<Option<Suite>> {
    let root = source_project(file);
    let runtime = environment.map_or(Runtime::Es, |env| env.runtime);
    let host = host(runtime, options)?;
    let name = environment.map_or("es", |env| env.name.as_str());
    if let Some(inputs) = inputs.as_deref_mut() {
        inputs.observe(&tangi_core::resolve::project_inputs(&root))?;
    }
    let relative = source_relative_to_cwd(file, &root)?;
    let cache = (environment.is_none()
        && host == "bun"
        && !options.emit_only
        && options.seed.is_none()
        && options.runs.is_none()
        && !options.reporting.coverage
        && cache::closed_program(&parsed.1))
    .then(|| cache::Cache::new(&root, file, &parsed.0, cases))
    .flatten();
    if let Some(artifacts) = cache.as_ref().and_then(cache::Cache::load) {
        return Ok(Some(Suite::cached(root, file, relative, artifacts)));
    }
    // Warm artifact hits need no compiler, ambient setup or native sessions.
    let compiler = state.compiler(&root, environment);
    let compiled = compile(file, parsed.0, parsed.1, &compiler, inputs);
    state.compilers.insert(root.clone(), compiler);
    let Some((compiled, dependencies)) = compiled? else {
        return Ok(None);
    };
    let cacheable = compiled.diagnostics.is_empty()
        && compiled
            .dependencies
            .iter()
            .all(|dependency| dependency == file);
    let direct_typescript = host == "bun" && runtime == Runtime::Es && !options.emit_only;
    let directory = if options.emit_only {
        root.join(".tangi/tests")
            .join(name)
            .join("suites")
            .join(relative)
    } else {
        root.join(".tangi-tests-output")
    };
    let (mut artifacts, originals) = emit::test_artifacts(
        &root,
        compiled,
        environment,
        direct_typescript,
        &directory,
        options.reporting.coverage,
    )?;
    let source_name = slash(relative);
    let entry = relative.with_extension("entry.mjs");
    let runner = relative.with_extension("test.mjs");
    let module = suite_module(relative, direct_typescript, &artifacts);
    let module = module
        .file_name()
        .context("missing suite filename")?
        .to_string_lossy();
    let stack_mapper = stack::mapper(&artifacts, &originals, &entry, &root)?;
    artifacts.insert(
        entry.clone(),
        neutral_entry(&module, &source_name, cases, &stack_mapper, options)?,
    );
    if matches!(host, "node" | "bun") {
        artifacts.insert(runner.clone(), native_entry(&entry, host, name)?);
    }
    artifacts.insert(
        PathBuf::from("package.json"),
        "{\"type\":\"module\"}".into(),
    );
    let conditions = environment.map_or_else(
        || vec!["import".into(), "default".into()],
        Environment::effective_conditions,
    );
    let mut descriptor = json!({"id": source_name, "source": source_name, "entry": slash(&entry),
        "cases": cases, "conditions": conditions});
    if matches!(host, "node" | "bun") {
        descriptor["runner"] = json!(slash(&runner));
    }
    let manifest = json!({"version": 1, "environment": name, "runtime": runtime.as_str(),
        "host": host, "conditions": conditions, "project": root, "suites": [descriptor]});
    artifacts.insert(
        PathBuf::from("manifest.json"),
        serde_json::to_string_pretty(&manifest)?,
    );
    if cacheable && let Some(cache) = cache {
        let _ = cache.save(&artifacts);
    }
    Ok(Some(Suite {
        root,
        file: file.to_owned(),
        environment: name.into(),
        host: host.into(),
        conditions,
        runner,
        dependencies,
        artifacts,
    }))
}

#[derive(Default)]
struct Generated(BTreeMap<(PathBuf, String), GeneratedEnvironment>);

struct GeneratedEnvironment {
    runtime: Runtime,
    host: String,
    files: BTreeMap<PathBuf, String>,
    suites: Vec<Value>,
}

impl Generated {
    fn initialize(&mut self, files: &[PathBuf], options: &Options) -> Result<()> {
        let roots: BTreeSet<_> = files
            .iter()
            .map(|file| file.canonicalize().map(|file| source_project(&file)))
            .collect::<std::io::Result<_>>()?;
        for root in roots {
            let config = Config::load(&root).map_err(anyhow::Error::msg)?;
            let environments: Vec<_> = match config.as_ref() {
                Some(config) => config.environments.iter().map(Some).collect(),
                None => vec![None],
            };
            if let Some(name) = options.environment.as_deref() {
                ensure!(
                    environments
                        .iter()
                        .any(|env| env.is_some_and(|env| env.name == name)),
                    "unknown configured environment {name:?}"
                );
            }
            for environment in environments.into_iter().filter(|env| {
                options
                    .environment
                    .as_deref()
                    .is_none_or(|name| env.is_some_and(|env| env.name == name))
            }) {
                let runtime = environment.map_or(Runtime::Es, |env| env.runtime);
                let name = environment.map_or("es", |env| env.name.as_str());
                self.0.insert(
                    (root.clone(), name.into()),
                    GeneratedEnvironment {
                        runtime,
                        host: host(runtime, options)?.into(),
                        files: BTreeMap::new(),
                        suites: Vec::new(),
                    },
                );
            }
        }
        Ok(())
    }

    fn insert(&mut self, suite: Suite) -> Result<()> {
        let mut manifest: Value = serde_json::from_str(
            suite
                .artifacts
                .get(Path::new("manifest.json"))
                .context("missing generated manifest")?,
        )?;
        let prefix =
            PathBuf::from("suites").join(source_relative_to_cwd(&suite.file, &suite.root)?);
        let output = self
            .0
            .get_mut(&(suite.root, suite.environment))
            .context("missing generated environment")?;
        for (path, code) in suite.artifacts {
            output.files.insert(prefix.join(path), code);
        }
        let mut descriptor = manifest["suites"][0].take();
        let entry = descriptor["entry"]
            .as_str()
            .context("missing suite entry")?;
        descriptor["entry"] = json!(slash(&prefix.join(entry)));
        if let Some(runner) = descriptor["runner"].as_str() {
            descriptor["runner"] = json!(slash(&prefix.join(runner)));
        }
        output.suites.push(descriptor);
        Ok(())
    }

    fn publish(self) -> Result<()> {
        for ((root, name), mut output) in self.0 {
            let manifest = json!({"version": 1, "environment": name, "runtime": output.runtime.as_str(),
                "host": output.host, "project": root, "suites": output.suites});
            output.files.insert(
                PathBuf::from("manifest.json"),
                serde_json::to_string_pretty(&manifest)?,
            );
            output.files.insert(
                PathBuf::from("harness.mjs"),
                include_str!("test_harness.mjs").into(),
            );
            let directory = root.join(".tangi/tests").join(&name);
            crate::publish::publish(&directory, Path::new(""), &output.files)?;
            println!(
                "generated environment={name}: {} (not executed)",
                directory.join("manifest.json").display()
            );
        }
        Ok(())
    }
}

struct Suite {
    root: PathBuf,
    file: PathBuf,
    environment: String,
    host: String,
    conditions: Vec<String>,
    runner: PathBuf,
    dependencies: Option<crate::watch::Dependencies>,
    artifacts: BTreeMap<PathBuf, String>,
}

impl Suite {
    fn cached(
        root: PathBuf,
        file: &Path,
        relative: &Path,
        artifacts: BTreeMap<PathBuf, String>,
    ) -> Self {
        Self {
            root,
            file: file.to_owned(),
            environment: "es".into(),
            host: "bun".into(),
            conditions: vec!["import".into(), "default".into()],
            runner: relative.with_extension("test.mjs"),
            dependencies: Some(crate::watch::Dependencies::discover([])),
            artifacts,
        }
    }
}

fn slash(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn source_location(source: &str, byte: usize) -> (usize, usize) {
    let before = &source[..byte];
    (
        before.bytes().filter(|byte| *byte == b'\n').count() + 1,
        before.rsplit('\n').next().unwrap_or("").chars().count() + 1,
    )
}

fn neutral_entry(
    module: &str,
    source: &str,
    cases: &[Value],
    stack_mapper: &str,
    options: &Options,
) -> Result<String> {
    Ok(format!(
        r#"{stack_mapper}
export const cases = {cases};
export const source = {source};
export async function register(register) {{
  let count = 0;
  globalThis.__tangi_register = (name, callback) => {{
    const index = count++;
    if (cases[index]?.name !== name) throw new Error('unexpected test registration: ' + name);
    const blockLocation = `${{source}}:${{cases[index].line}}:${{cases[index].column}}`;
    register(name, async () => {{
      try {{ await callback({seed}, {runs}); }}
      catch (error) {{
        const assertion = /assertion failed at byte (\d+)/.exec(error?.message ?? '');
        const point = cases[index].statements.find(point => point.byte === error?.__tangi_statement)
          ?? (assertion && cases[index].assertions.find(point => point.byte === Number(assertion[1])));
        const cause = error?.__tangi_statement !== undefined ? error.cause : error;
        const frames = tangiFrames(cause).filter(frame => frame !== blockLocation);
        const location = assertion && point ? `${{source}}:${{point.line}}:${{point.column}}`
          : frames[0] ?? (point ? `${{source}}:${{point.line}}:${{point.column}}` : blockLocation);
        let diff = '';
        if (error && Object.hasOwn(error, 'expected') && Object.hasOwn(error, 'actual')) {{
          const display = value => {{ try {{ return JSON.stringify(value) ?? String(value); }} catch {{ return String(value); }} }};
          diff = `\n- expected: ${{display(error.expected)}}\n+ actual:   ${{display(error.actual)}}`;
        }}
        const trace = frames.length ? '\n' + frames.map(frame => '    at ' + frame).join('\n') : '';
        throw Object.assign(new Error(`${{location}}: ${{error?.message ?? error}}${{diff}}${{trace}}`, {{ cause: error }}),
          {{ tangiPoint: point ?? cases[index] }});
      }}
    }}, {{ index, source, ...cases[index] }});
  }};
  try {{ await import({module}); }} finally {{ delete globalThis.__tangi_register; }}
  if (count !== cases.length) throw new Error(`missing registrations: ${{count}}/${{cases.length}}`);
}}
"#,
        cases = serde_json::to_string(cases)?,
        seed = options.seed.unwrap_or(0x7461_6e67),
        runs = options.runs.unwrap_or(100),
        source = json!(source),
        module = json!(format!("./{module}"))
    ))
}

fn native_entry(entry: &Path, host: &str, environment: &str) -> Result<String> {
    let imports = if host == "node" {
        "import { test, after as finish } from 'node:test';\nimport { writeFileSync as write } from 'node:fs';"
    } else {
        "import { test, afterAll as finish } from 'bun:test';\nconst write = Bun.write;"
    };
    let name = entry
        .file_name()
        .context("missing native entry filename")?
        .to_string_lossy();
    let prefix = "../".repeat(
        entry
            .parent()
            .map_or(0, |parent| parent.components().count()),
    );
    Ok(format!(
        r#"{imports}
import {{ register, source }} from {entry};
const destination = new URL({results}, import.meta.url);
const results = [];
const report = () => write(destination, JSON.stringify({{ version: 1, environment: {environment}, results, coverage: globalThis[Symbol.for('tangi.coverage')] ?? {{}} }}));
// A host exiting before teardown must never leave a previous success behind.
await report();
finish(report);
await register((name, callback, metadata) => test(name, async () => {{
  try {{
    await callback();
    results[metadata.index] = {{ id: source, index: metadata.index, name, status: 'passed' }};
    console.log('PASS ' + name);
  }} catch (error) {{
    results[metadata.index] = {{ id: source, index: metadata.index, name, status: 'failed', error: String(error),
      failure_line: error.tangiPoint?.line ?? metadata.line,
      failure_column: error.tangiPoint?.byte_column ?? metadata.byte_column }};
    console.error('FAIL ' + name);
    throw error;
  }}
}}));
"#,
        entry = json!(format!("./{name}")),
        environment = json!(environment),
        results = json!(format!("{prefix}results.json"))
    ))
}

// A synchronous preparation failure must not overtake earlier host reports.
fn flush(state: &mut Run, options: &Options) -> Result<()> {
    while !state.pending.is_empty() {
        flush_one(state, options)?;
    }
    Ok(())
}

fn flush_one(state: &mut Run, options: &Options) -> Result<()> {
    if let Some(handle) = state.pending.pop_front() {
        let (suite, result) = handle
            .join()
            .map_err(|_| anyhow::anyhow!("test worker panicked"))?;
        // A completed host may have edited resolution inputs. Do not retain
        // compiler snapshots across that observable execution boundary.
        state.compilers.clear();
        if !options.reporting.json() {
            println!(
                "testing {}... environment={} host={}",
                suite.file.display(),
                suite.environment,
                suite.host
            );
        }
        state.tested += 1;
        match result {
            Ok((output, results, elapsed)) => {
                state.report.time(&suite.environment, elapsed);
                if !options.reporting.json() {
                    use std::io::Write;
                    std::io::stdout().write_all(&output.stdout)?;
                    std::io::stderr().write_all(&output.stderr)?;
                }
                match results {
                    Ok(results) => {
                        if crate::STRUCTURED_DIAGNOSTICS.load(std::sync::atomic::Ordering::Relaxed)
                            && let Some(rows) = results["results"].as_array()
                        {
                            for row in rows.iter().filter(|row| row["status"] == "failed") {
                                eprintln!(
                                    "{}",
                                    json!({
                                        "type": "diagnostic", "file": suite.file,
                                        "line": row.get("failure_line").unwrap_or(&row["line"]),
                                        "column": row.get("failure_column").unwrap_or(&row["column"]),
                                        "severity": "Error", "message": row["error"],
                                    })
                                );
                            }
                        }

                        state.report.record(&suite, &results, options)?;
                        let passed = results["results"]
                            .as_array()
                            .is_some_and(|rows| rows.iter().all(|row| row["status"] == "passed"));
                        if output.status.success() && passed {
                            if let Some(dependencies) = suite.dependencies {
                                match state.dependencies.entry(suite.file) {
                                    std::collections::btree_map::Entry::Vacant(entry) => {
                                        entry.insert(dependencies);
                                    }
                                    std::collections::btree_map::Entry::Occupied(mut entry) => {
                                        entry.get_mut().merge(dependencies);
                                    }
                                }
                            }
                            return Ok(());
                        }
                        if passed {
                            state
                                .report
                                .error(&suite.file, &format!("host exited with {}", output.status));
                        }
                    }
                    Err(error) => state.report.error(
                        &suite.file,
                        &format!("{error:#}: {}", String::from_utf8_lossy(&output.stderr)),
                    ),
                }
            }
            Err(error) => state.report.error(&suite.file, &format!("{error:#}")),
        }
        state.errors += 1;
        state.failed.insert(suite.file);
    }
    Ok(())
}

fn compile(
    file: &Path,
    source: String,
    program: Program,
    compiler: &PackageCompiler,
    inputs: Option<&mut crate::watch::Inputs>,
) -> Result<Option<(CompiledFile, Option<crate::watch::Dependencies>)>> {
    let pass = compiler.analyse_parsed(file, &source, program, |_| None);
    let dependencies = if let Some(inputs) = inputs {
        let dependencies = crate::watch::Dependencies::discover(pass.dep_paths.iter().cloned());
        inputs.observe_dependencies(&dependencies)?;
        Some(dependencies)
    } else {
        None
    };
    let analysed = pass.analysed;
    if report_diagnostics(&file.to_string_lossy(), &source, &analysed.diagnostics) {
        return Ok(None);
    }
    let output = Codegen::with_imports(&analysed.resolved_imports)
        .with_test_mode()
        .generate_mapped(&analysed.program, file, &source);
    if report_diagnostics(&file.to_string_lossy(), &source, &output.diagnostics) {
        return Ok(None);
    }
    Ok(Some((
        CompiledFile {
            source_path: file.to_owned(),
            dependencies: pass.dep_paths,
            code: output.code,
            declaration_code: None,
            has_jsx: output.has_jsx,
            diagnostics: analysed
                .diagnostics
                .into_iter()
                .chain(output.diagnostics)
                .collect(),
            source,
        },
        dependencies,
    )))
}

fn execute(suite: &Suite, browser_harness: Option<&Path>) -> Execution {
    let start = std::time::Instant::now();
    let _host = tangi_core::timings::HOST.start();
    let temp = tempfile::Builder::new()
        .prefix(".tangi-tests-")
        .tempdir_in(&suite.root)?;
    let mut packages = BTreeSet::new();
    for (path, code) in &suite.artifacts {
        ensure!(
            !path
                .components()
                .any(|part| part.as_os_str() == "node_modules"),
            "test graph cannot publish inside node_modules: {}",
            path.display()
        );
        let target = temp.path().join(path);
        std::fs::create_dir_all(target.parent().context("missing output directory")?)?;
        std::fs::write(target, code)?;
        if let Some(parent) = path.parent() {
            packages.extend(
                parent
                    .ancestors()
                    .filter(|path| !path.as_os_str().is_empty())
                    .map(Path::to_owned),
            );
        }
    }
    for directory in packages {
        let modules = suite.root.join(&directory).join("node_modules");
        if modules.is_dir() {
            link_packages(
                &modules,
                &temp.path().join(directory).join("node_modules"),
                &suite.host,
            )?;
        }
    }
    let mut command;
    match suite.host.as_str() {
        "node" => {
            command = std::process::Command::new("node");
            command
                .args(["--enable-source-maps", "--test"])
                .args(
                    suite
                        .conditions
                        .iter()
                        .map(|condition| format!("--conditions={condition}")),
                )
                .arg(temp.path().join(&suite.runner));
        }
        "bun" => {
            command = std::process::Command::new("bun");
            command
                .arg("test")
                .args(
                    suite
                        .conditions
                        .iter()
                        .map(|condition| format!("--conditions={condition}")),
                )
                .arg(temp.path().join(&suite.runner));
        }
        _ => {
            command = std::process::Command::new("node");
            if browser_harness.is_none() {
                std::fs::write(
                    temp.path().join("harness.mjs"),
                    include_str!("test_harness.mjs"),
                )?;
            }
            let harness = browser_harness
                .map(|path| suite.root.join(path))
                .unwrap_or_else(|| temp.path().join("harness.mjs"));
            command.arg(harness).arg(temp.path().join("manifest.json"));
        }
    }
    let output = command.current_dir(&suite.root).output().with_context(|| {
        format!(
            "required host {} unavailable for environment {}; no host substitution is performed",
            suite.host, suite.environment
        )
    })?;
    let elapsed = start.elapsed().as_secs_f64() * 1000.0;
    Ok((output, validate_results(suite, temp.path()), elapsed))
}

fn validate_results(suite: &Suite, directory: &Path) -> Result<Value> {
    let mut results: Value =
        serde_json::from_slice(&std::fs::read(directory.join("results.json")).context(
            "harness did not report results; selected suite never ran or worker was lost",
        )?)?;
    let manifest: Value = serde_json::from_str(
        suite
            .artifacts
            .get(Path::new("manifest.json"))
            .context("missing suite manifest")?,
    )?;
    ensure!(
        results["version"] == 1 && results["environment"] == manifest["environment"],
        "harness returned results for the wrong environment"
    );
    let actual = results["results"]
        .as_array_mut()
        .context("missing harness results array")?;
    let expected = manifest["suites"][0]["cases"]
        .as_array()
        .context("missing suite cases")?;
    ensure!(
        actual.len() == expected.len(),
        "harness omitted selected cases: {}/{}",
        actual.len(),
        expected.len()
    );
    for (index, (result, case)) in actual.iter_mut().zip(expected).enumerate() {
        ensure!(
            result["id"] == manifest["suites"][0]["id"]
                && result["index"] == index
                && result["name"] == case["name"]
                && matches!(result["status"].as_str(), Some("passed" | "failed")),
            "missing or failed harness result: {result}"
        );
        for key in ["line", "column", "ordinal"] {
            result[key] = case[key].clone();
        }
    }
    Ok(results)
}

#[cfg(unix)]
pub(crate) fn link_packages(modules: &Path, link: &Path, _host: &str) -> Result<()> {
    std::os::unix::fs::symlink(modules, link)?;
    Ok(())
}

#[cfg(windows)]
pub(crate) fn link_packages(modules: &Path, link: &Path, host: &str) -> Result<()> {
    let executable = if host == "bun" { "bun" } else { "node" };
    let output = std::process::Command::new(executable).args(["--eval", "const [target, path] = process.argv.slice(-2); require('node:fs').symlinkSync(target, path, 'junction');", "--"]).arg(modules).arg(link).output().context("failed to create package junction")?;
    ensure!(
        output.status.success(),
        "failed to create package junction: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}
