mod api;
mod build_cache;
mod docs;
mod doctor;
mod emit;
mod env;
mod execute;
mod expand;
mod fixes;
mod helpers;
mod impact;
mod inspect;
mod navigate;
mod neovim;
mod project;
mod prove;
mod publish;
mod scaffold;
mod service;
mod test_runner;
mod watch;
mod workspace;

use emit::Emit;
use project::Project;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use clap::{Parser, Subcommand};

use tangi_core::build::package_compiler::is_test_module;
use tangi_core::build::{CompiledFile, PackageCompiler};
use tangi_core::diagnostic;
use tangi_core::find_project_dir;
static QUIET_STATUS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The working directory, with every symlink resolved.
///
/// The build names a source file relative to this directory, and it
/// canonicalizes the source first. Both sides of that comparison must be
/// canonical, or the comparison fails on a machine whose working directory
/// holds a symlink.
fn current_working_dir() -> Result<PathBuf> {
    let cwd = std::env::current_dir().context("failed to get current directory")?;

    Ok(cwd.canonicalize().unwrap_or(cwd))
}

/// Name a canonical source path relative to the working directory.
///
/// The build writes to `out_dir.join(relative)`, and `Path::join` throws the
/// base away when the argument is absolute. A source that sits outside the
/// working directory therefore used to escape `out_dir` and land beside its
/// own `.tg` file: `tangi build ../other/src/` wrote TypeScript into the
/// source tree. That is how the example apps grew 30 committed emitted
/// files, and issue #1557 removed them.
///
/// This function refuses instead. No invented name is safe, because every
/// one of them writes output that no `rootDirs` entry reads, which is the
/// same silent failure under a new path. The caller reports the error, and
/// the message names the one action that fixes it.
fn source_relative_to_cwd<'a>(canonical: &'a Path, cwd: &Path) -> Result<&'a Path> {
    canonical.strip_prefix(cwd).map_err(|_| {
        anyhow!(
            "cannot place the output for {}: the source is outside the working directory {}. \
             Run `tangi build` from a directory that contains the source.",
            canonical.display(),
            cwd.display()
        )
    })
}

fn source_project(file_path: &Path) -> PathBuf {
    let source_dir = file_path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .canonicalize()
        .unwrap_or_else(|_| file_path.parent().unwrap_or(Path::new(".")).to_path_buf());
    find_project_dir(&source_dir)
}

#[derive(Parser)]
#[command(name = "tangi", version, about = "The Tangi compiler")]
struct Cli {
    /// Emit newline-delimited source diagnostics on stderr for editor tasks.
    #[arg(long, global = true)]
    diagnostics_json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Check a pure function against a postcondition with local Z3
    Prove(prove::Options),
    /// Verify inline contracts and caller obligations with local Z3
    Verify(prove::VerifyOptions),
    /// Download the latest verified compiler side by side (requires Node 22+)
    Upgrade {
        /// Report versions without downloading a compiler
        #[arg(long)]
        check: bool,
    },
    /// Query checked source and preview local repairs without executing it
    Inspect(inspect::Options),
    /// Show generated declarations for a Tangi source file.
    Expand {
        file: PathBuf,
        #[arg(long)]
        symbol: Option<String>,
    },
    /// Search this compiler’s signatures and examples offline
    Docs(docs::Options),
    /// Trace dependencies, affected tests and exports before changing a package
    Impact(impact::Options),
    /// Explain a checker diagnostic without loading a project
    Explain {
        code: String,
        /// Return a stable machine-readable record
        #[arg(long)]
        json: bool,
    },
    /// Compile and execute a Tangi entrypoint using an installed runtime (offline)
    Run {
        path: PathBuf,
        #[arg(long, value_enum, default_value_t = execute::Host::Bun)]
        host: execute::Host,
        /// Arguments passed unchanged to the entrypoint
        #[arg(last = true)]
        args: Vec<std::ffi::OsString>,
    },
    /// Compile unsaved stdin as FILE, printing TypeScript without writing files
    Preview { path: PathBuf },
    /// Keep a local compiler session available for check and build
    Serve,
    /// Compile .tg files to TypeScript or deployable ESM
    Build {
        /// Disable discretionary typed passes, never required lowering
        #[arg(long)]
        no_optimize: bool,
        /// Explain applied and skipped compiler decisions, not measured speedups
        #[arg(long, conflicts_with_all = ["module_session", "explain"])]
        explain_optimizations: bool,
        /// Print a versioned optimization report on stdout
        #[arg(long, conflicts_with_all = ["emit_stdout", "module_json"])]
        json: bool,
        /// Report phase times on stderr (use --timings=json for tooling)
        #[arg(long, value_enum, num_args=0..=1, require_equals=true, default_missing_value="text", conflicts_with="module_session")]
        timings: Option<TimingFormat>,
        /// File or directory to compile (default: package sources; "-" for stdin)
        path: Option<PathBuf>,
        #[command(flatten)]
        selection: workspace::Selection,
        /// Override the package output directory (default: .tangi/)
        #[arg(short, long)]
        out_dir: Option<PathBuf>,
        /// Directory to strip from output paths (JS: input directory; TS: project root)
        #[arg(long, conflicts_with_all = ["emit_stdout", "module_json"])]
        root_dir: Option<PathBuf>,
        /// Emit compiled output to stdout instead of writing files
        #[arg(long)]
        emit_stdout: bool,
        /// Return one bundler module and its dependencies as JSON, without writing files
        #[arg(long, conflicts_with_all = ["emit_stdout", "out_dir", "emit"])]
        module_json: bool,
        /// Read newline-delimited module paths until stdin closes (bundler-owned worker).
        #[arg(long, requires = "module_json", hide = true)]
        module_session: bool,
        /// Resolve linked sources in the emitted module for runtimes without resolver hooks
        #[arg(long, requires = "module_json")]
        resolve_imports: bool,
        /// Select the runtime for a bundler request
        #[arg(long, requires = "module_json")]
        platform: Option<emit::Platform>,
        /// Select a named environment from tangi.config.tg or tangi.jsonc
        #[arg(long, requires = "module_json")]
        environment: Option<String>,
        /// Emit bundler TypeScript or ESM with declarations and source maps
        #[arg(long, value_enum)]
        emit: Option<Emit>,
        /// Preserve host module identity (default), or emit standalone dependencies
        #[arg(long, value_enum, conflicts_with_all = ["emit_stdout", "module_json"])]
        dependencies: Option<emit::Dependencies>,
        /// Code generation backend (Oxc)
        #[arg(long, default_value = "oxc", value_parser = ["oxc"])]
        backend: String,
    },
    /// Type-check .tg files without emitting output
    Check {
        /// Report phase times on stderr (use --timings=json for tooling)
        #[arg(long, value_enum, num_args=0..=1, require_equals=true, default_missing_value="text", conflicts_with="watch")]
        timings: Option<TimingFormat>,
        /// File or directory to check (default: package sources)
        path: Option<PathBuf>,
        #[command(flatten)]
        selection: workspace::Selection,
        #[arg(long, requires = "explain")]
        json: bool,
        /// Recheck changes without writing build artifacts or a disk cache
        #[arg(long)]
        watch: bool,
        /// Apply only unambiguous, rechecked source corrections
        #[arg(long, conflicts_with = "watch")]
        fix: bool,
        /// Preview safe corrections without writing source files
        #[arg(long, requires = "fix")]
        dry_run: bool,
    },
    /// Watch .tg files and recompile on change
    Watch {
        /// File or directory to watch (default: package sources)
        path: Option<PathBuf>,
        #[command(flatten)]
        selection: workspace::Selection,
        /// Override the package output directory (default: .tangi/)
        #[arg(short, long)]
        out_dir: Option<PathBuf>,
        /// Directory to strip from output paths (JS: input directory; TS: project root)
        #[arg(long)]
        root_dir: Option<PathBuf>,
        /// Emit bundler TypeScript or ESM with declarations and source maps
        #[arg(long, value_enum)]
        emit: Option<Emit>,
        /// Preserve host module identity (default), or emit standalone dependencies
        #[arg(long, value_enum)]
        dependencies: Option<emit::Dependencies>,
    },
    /// Create a standalone app, package or React 19 project
    Init {
        /// Project directory (defaults to current directory)
        path: Option<PathBuf>,
        /// Choose a project layout (use react for the Vite starter)
        #[arg(long, value_enum, default_value_t = scaffold::Template::Standalone)]
        template: scaffold::Template,
        /// Require Bun workspace membership and leave installation to the root
        #[arg(long)]
        workspace: bool,
        /// Show the generator and integration steps without writing or installing
        #[arg(long)]
        dry_run: bool,
    },
    /// Integrate build tools, formatters, linters or a React 19 starter without installing packages
    Add {
        #[arg(value_enum, required=true, num_args=1..)]
        targets: Vec<scaffold::Target>,
        /// Validate configuration and list changes without writing or installing
        #[arg(long)]
        dry_run: bool,
    },
    /// Run generated suites on their configured runtime hosts
    Test {
        /// Report phase times on stderr (use --timings=json for tooling)
        #[arg(long, value_enum, num_args=0..=1, require_equals=true, default_missing_value="text", conflicts_with="watch")]
        timings: Option<TimingFormat>,
        /// File or directory to test (default: package sources)
        path: Option<PathBuf>,
        /// Run only test blocks whose names contain this text
        #[arg(short, long)]
        filter: Option<String>,
        #[command(flatten)]
        options: test_runner::Options,
        /// Rerun affected suites when their dependencies change
        #[arg(long)]
        watch: bool,
        /// Maximum concurrent isolated host processes
        #[arg(short, long, default_value_t = default_test_jobs(), value_parser = clap::value_parser!(u16).range(1..=64))]
        jobs: u16,
    },
    /// Capture and compare public package declarations (explicit opt-in)
    #[command(subcommand)]
    Api(api::ApiCommand),
    /// Resolve saved Tangi and TypeScript locations for editors (JSON)
    Navigate {
        #[arg(value_parser = ["definition", "references", "generated"])]
        kind: String,
        source: PathBuf,
        /// One-based line number
        row: usize,
        /// Zero-based UTF-8 byte column
        column: usize,
    },
    /// Install the bundled Neovim plugin, parser and queries offline
    InstallNeovim {
        /// Check the installed files without writing
        #[arg(long)]
        check: bool,
    },
    /// Remove the unmodified Neovim package installed by Tangi
    UninstallNeovim,
    /// Explain package settings and check integrations and imports without writing
    Doctor {
        /// Verify the built package as an isolated Node and TypeScript consumer
        #[arg(long, conflicts_with = "editors")]
        package: bool,
        /// Inspect editor compatibility without changing configuration
        #[arg(long)]
        editors: bool,
    },
    /// Create, validate or inspect runtime configuration
    #[command(subcommand)]
    Config(env::ConfigCommand),
    /// Explain active runtime environments and the rule selecting them
    Env {
        /// File or directory to explain (defaults to current directory)
        path: Option<PathBuf>,
    },
    /// Format .tg files
    Fmt {
        /// File or directory to format (default: package sources)
        path: Option<PathBuf>,
        /// Check without writing; fail if files need formatting or cannot be checked
        #[arg(long)]
        check: bool,
    },
    /// Start the language server (LSP)
    Lsp,
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum TimingFormat {
    Text,
    Json,
}

impl TimingFormat {
    fn report(self, command: &str, success: bool, elapsed: std::time::Duration) {
        let total_ms = elapsed.as_secs_f64() * 1000.0;
        let phases = tangi_core::timings::PHASES.map(|p| (p.name, p.milliseconds()));
        let exclusive_ms: std::collections::BTreeMap<_, _> = tangi_core::timings::PHASES
            .map(|p| (p.name, p.exclusive_milliseconds()))
            .into_iter()
            .collect();
        let main_thread_ms: std::collections::BTreeMap<_, _> = tangi_core::timings::PHASES
            .map(|p| (p.name, p.main_thread_milliseconds()))
            .into_iter()
            .collect();
        let main_thread_covered_ms: f64 = main_thread_ms.values().sum();
        let worker_exclusive_ms: std::collections::BTreeMap<_, _> = exclusive_ms
            .iter()
            .map(|(name, ms)| (*name, (ms - main_thread_ms[name]).max(0.0)))
            .collect();
        let worker_time_ms: f64 = worker_exclusive_ms.values().sum();
        // Only non-overlapping spans on the measurement thread cover wall time.
        // Worker work overlaps that coverage; never subtract it from the residual.
        let unattributed_ms = (total_ms - main_thread_covered_ms).max(0.0);
        let counters: std::collections::BTreeMap<_, _> = tangi_core::timings::COUNTERS
            .map(|counter| (counter.name, counter.value()))
            .into_iter()
            .collect();
        let paths = tangi_core::timings::paths();
        match self {
            Self::Text => {
                eprintln!("Timings: {command} {total_ms:.3} ms total");
                for (name, ms) in phases {
                    eprintln!("  {name}: {ms:.3} ms");
                }
                eprintln!(
                    "  unattributed wall time: {unattributed_ms:.3} ms; worker work: {worker_time_ms:.3} ms"
                );
                for (name, value) in counters {
                    eprintln!("  {name}: {value}");
                }
                for (work, files) in paths {
                    eprintln!("  {work}: {} file(s)", files.len());
                }
            }
            Self::Json => {
                let phases_ms: std::collections::BTreeMap<_, _> = phases.into_iter().collect();
                eprintln!(
                    "\n{}",
                    serde_json::json!({ "command": command, "success": success, "total_ms": total_ms, "phases_ms": phases_ms, "exclusive_ms": exclusive_ms, "main_thread_ms": main_thread_ms, "worker_exclusive_ms": worker_exclusive_ms, "main_thread_covered_ms": main_thread_covered_ms, "worker_time_ms": worker_time_ms, "unattributed_ms": unattributed_ms, "counters": counters, "paths": paths })
                );
            }
        }
    }
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    STRUCTURED_DIAGNOSTICS.store(cli.diagnostics_json, std::sync::atomic::Ordering::Relaxed);
    let (name, format) = match &cli.command {
        Command::Build { timings, .. } => ("build", *timings),
        Command::Check { timings, .. } => ("check", *timings),
        Command::Test { timings, .. } => ("test", *timings),
        _ => return run(cli.command),
    };
    let Some(format) = format else {
        return run(cli.command);
    };
    tangi_core::timings::enable();
    let start = std::time::Instant::now();
    let result = run(cli.command);
    format.report(name, result.is_ok(), start.elapsed());
    result
}

fn upgrade(check: bool) -> Result<()> {
    let script = include_str!("../../../install.sh")
        .split_once("<<'TANGI_NODE'\n")
        .and_then(|(_, script)| script.strip_suffix("TANGI_NODE\n"))
        .context("invalid embedded Tangi installer")?;
    let status = std::process::Command::new("node")
        .args([
            "--input-type=module",
            "--eval",
            script,
            "--",
            "tangi",
            if check { "check" } else { "upgrade" },
            "latest",
            env!("CARGO_PKG_VERSION"),
        ])
        .status()
        .context("tangi upgrade requires Node 22 or later")?;
    if !status.success() {
        bail!("could not verify the Tangi release")
    }
    Ok(())
}

fn explain(code: &str, json: bool) -> Result<()> {
    let code = code.to_ascii_uppercase();
    let help = tangi_core::checker::ErrorCode::explain(&code).with_context(|| {
        format!("unknown diagnostic {code}; check the code and compiler version")
    })?;
    if json {
        println!(
            "{}",
            serde_json::json!({"schema": 1, "code": code, "help": help})
        );
    } else {
        println!("{code}: {help}");
    }
    Ok(())
}

fn run(command: Command) -> Result<()> {
    match command {
        Command::Upgrade { check } => upgrade(check),
        Command::Prove(options) => options.run(),
        Command::Verify(options) => options.run(),
        Command::Explain { code, json } => explain(&code, json),
        Command::Inspect(options) => options.run(),
        Command::Expand { file, symbol } => expand::run(&file, symbol.as_deref()),
        Command::Docs(options) => options.run(),
        Command::Impact(options) => options.run(),
        Command::Serve => service::serve(),
        Command::Run { path, host, args } => execute::run(&path, host, &args),
        Command::Preview { path } => execute::preview(&path),
        Command::Build {
            path,
            selection,
            out_dir,
            root_dir,
            emit_stdout,
            module_json,
            module_session,
            resolve_imports,
            platform,
            environment,
            emit,
            dependencies,
            no_optimize,
            explain_optimizations,
            json,
            ..
        } => {
            anyhow::ensure!(
                !json || path.as_deref() != Some(Path::new("-")),
                "--json optimization reports require a filesystem input"
            );
            let (result, report) = tangi_core::optimizer::with_options(
                tangi_core::optimizer::Options {
                    enabled: !no_optimize,
                    explain: explain_optimizations,
                },
                || {
                    if !module_json && !emit_stdout && path.as_deref() != Some(Path::new("-")) {
                        if let Some(plan) = workspace::Plan::discover(
                            &selection,
                            path.as_deref(),
                            out_dir.clone(),
                            emit,
                            root_dir.clone(),
                            dependencies,
                        )? {
                            return plan.run(false, selection.explain, json);
                        }
                    }
                    if !module_json {
                        return build_output(
                            path,
                            out_dir,
                            root_dir,
                            emit,
                            dependencies,
                            emit_stdout,
                        );
                    }
                    let env = environment.as_deref();
                    if module_session {
                        return cmd_module_session(resolve_imports, platform, env);
                    }
                    let file = path.as_deref().context("--module-json requires a file")?;
                    cmd_module(file, resolve_imports, platform, env)
                },
            );
            if explain_optimizations {
                if json {
                    serde_json::to_writer(std::io::stdout().lock(), &report)?;
                    println!();
                } else {
                    for decision in &report.decisions {
                        eprintln!(
                            "{}:{}:{}: {} {} [{}]: {}",
                            decision.file.display(),
                            decision.line,
                            decision.column,
                            decision.optimization,
                            decision.decision,
                            decision.reason,
                            decision.explanation
                        );
                    }
                }
            }
            result
        }
        Command::Check {
            path,
            selection,
            json,
            watch,
            fix,
            dry_run,
            ..
        } => {
            if !fix {
                if let Some(plan) =
                    workspace::Plan::discover(&selection, path.as_deref(), None, None, None, None)?
                {
                    return if watch {
                        workspace::watch(plan, true, selection.explain)
                    } else {
                        plan.run(true, selection.explain, json)
                    };
                }
            } else {
                anyhow::ensure!(
                    !selection.workspace && selection.packages.is_empty(),
                    "workspace fixes require an explicit package invocation"
                );
            }
            fixes::check(path, watch, fix, dry_run)
        }
        Command::Api(command) => command.run(),
        Command::Navigate {
            kind,
            source,
            row,
            column,
        } => navigate::run(&kind, &source, row, column),
        Command::InstallNeovim { check } => neovim::install(check),
        Command::UninstallNeovim => neovim::uninstall(),
        Command::Doctor { package: true, .. } => doctor::package(),
        Command::Doctor { editors: true, .. } => doctor::editors(),
        Command::Doctor { .. } => doctor::run(),
        Command::Config(command) => command.run(),
        Command::Env { path } => env::run(path.as_deref()),
        Command::Test {
            timings: _,
            path,
            filter,
            options,
            watch,
            jobs,
        } => cmd_test(path, filter, watch, usize::from(jobs), options),
        Command::Fmt { path, check } => match path {
            Some(path) => cmd_fmt(&path, false, check),
            None => cmd_fmt(&Project::load()?.source, true, check),
        },
        Command::Watch {
            path,
            selection,
            out_dir,
            root_dir,
            emit,
            dependencies,
        } => {
            if let Some(plan) = workspace::Plan::discover(
                &selection,
                path.as_deref(),
                out_dir.clone(),
                emit,
                root_dir.clone(),
                dependencies,
            )? {
                return workspace::watch(plan, false, selection.explain);
            }
            watch::run(
                &Project::build(path, out_dir, emit, root_dir, dependencies)?,
                &watch::Mode::Build,
            )
        }
        Command::Init {
            path,
            template,
            workspace,
            dry_run,
        } => scaffold::init(
            path.as_deref().unwrap_or(Path::new(".")),
            template,
            workspace,
            dry_run,
        ),
        Command::Add { targets, dry_run } => scaffold::add(&targets, dry_run),
        Command::Lsp => run_lsp(),
    }
}

fn run_lsp() -> Result<()> {
    // Analysis already uses the blocking pool. Keep protocol traffic on
    // two workers so bursts don't retain large buffers on every core.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let result = runtime.block_on(tangi_lsp::run_lsp());
    // Tokio's blocking stdin read cannot be cancelled by dropping
    // the transport. Do not wait for the editor to close its pipe.
    runtime.shutdown_background();
    Ok(result?)
}

fn build_output(
    path: Option<PathBuf>,
    out_dir: Option<PathBuf>,
    root_dir: Option<PathBuf>,
    emit: Option<Emit>,
    dependencies: Option<emit::Dependencies>,
    emit_stdout: bool,
) -> Result<()> {
    let stdin = path.as_deref() == Some(Path::new("-"));
    if stdin && root_dir.is_some() {
        bail!("--root-dir requires a filesystem input");
    }
    if emit.is_some_and(|mode| mode != Emit::Ts) && (emit_stdout || stdin) {
        bail!("--emit js/dts requires a filesystem input and output directory");
    }
    if stdin {
        cmd_build_stdin()
    } else if emit_stdout {
        cmd_build_file_stdout(path.as_deref().context("--emit-stdout requires a file")?)
    } else {
        cmd_build(
            &Project::build(path, out_dir, emit, root_dir, dependencies)?,
            None,
        )
    }
}

// ── Shared Compilation Pipeline ──────────────────────────────────

fn compile_checked(
    compiler: &PackageCompiler,
    path: &Path,
    source: String,
) -> Result<CompiledFile> {
    check_output(path, compiler.compile_file(path, source))
}

fn check_output(path: &Path, output: CompiledFile) -> Result<CompiledFile> {
    if report_diagnostics(&path.to_string_lossy(), &output.source, &output.diagnostics) {
        bail!("compilation failed for {}", path.display());
    }
    Ok(output)
}

// ── Build (file -> stdout) ────────────────────────────────────────

fn cmd_module_session(
    resolve_imports: bool,
    platform: Option<emit::Platform>,
    environment: Option<&str>,
) -> Result<()> {
    use std::io::{BufRead, Write};

    let mut stdout = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        let result = serde_json::from_str::<PathBuf>(&line)
            .map_err(anyhow::Error::from)
            .and_then(|path| module_result(&path, resolve_imports, platform, environment, true));
        let response = match result {
            Ok(value) => serde_json::json!({ "result": value }),
            Err(error) => serde_json::json!({ "error": format!("{error:#}") }),
        };
        serde_json::to_writer(&mut stdout, &response)?;
        writeln!(stdout)?;
        stdout.flush()?;
    }
    Ok(())
}

fn cmd_module(
    path: &Path,
    resolve_imports: bool,
    platform: Option<emit::Platform>,
    environment: Option<&str>,
) -> Result<()> {
    serde_json::to_writer(
        std::io::stdout().lock(),
        &module_result(path, resolve_imports, platform, environment, false)?,
    )?;
    Ok(())
}

fn module_result(
    path: &Path,
    resolve_imports: bool,
    platform: Option<emit::Platform>,
    environment: Option<&str>,
    framed_diagnostics: bool,
) -> Result<serde_json::Value> {
    if tangi_core::environment::is_config_file(path) {
        if framed_diagnostics {
            tangi_core::environment::Config::load(path).map_err(anyhow::Error::msg)?;
        } else {
            validate_config_file(path)?;
        }
        bail!("environment configuration is not an executable module");
    }
    let root = current_working_dir()?;
    let path = path.canonicalize()?;
    anyhow::ensure!(
        !is_test_module(&path),
        "cannot build test-only module {}",
        path.display()
    );
    // A module request is read-only. Vite may load sibling sources but not
    // arbitrary files outside the app or its declared workspace members.
    if !path.starts_with(&root) {
        let member = tangi_core::resolve::workspace::manifest(&path)
            .context("no package for external module")?;
        let workspace = scaffold::workspace(member.parent().context("missing package directory")?)?;
        source_relative_to_cwd(&root, workspace)?;
    }
    let compiler = if framed_diagnostics {
        PackageCompiler::new(source_project(&path))
    } else {
        package_compiler(source_project(&path))
    };
    let target = emit::module_target(&compiler, &path, platform, environment)?;
    let conditions = target
        .map(tangi_core::environment::Environment::effective_conditions)
        .unwrap_or_default();
    let environment = target.map(|env| env.name.clone());
    let compiler = match &environment {
        Some(name) => compiler.with_emit_target(name.clone()),
        None => compiler,
    };
    let module = compiler.compile_file(&path, read_fl_file(&path)?);
    let diagnostics = if framed_diagnostics {
        diagnostic::render_diagnostics(&path.to_string_lossy(), &module.source, &module.diagnostics)
    } else {
        String::new()
    };
    let mut module = if framed_diagnostics {
        if module.has_errors() {
            bail!("{diagnostics}compilation failed for {}", path.display());
        }
        module
    } else {
        check_output(&path, module)?
    };
    module
        .dependencies
        .extend(tangi_core::resolve::project_inputs(
            path.parent().context("missing source directory")?,
        ));
    let resolutions =
        emit::bundler_imports(&path, &mut module, &compiler, &conditions, resolve_imports)?;
    let mut dependencies: Vec<_> = module.dependencies.into_iter().collect();
    dependencies.sort_unstable();
    Ok(serde_json::json!({
        "version": 1,
        "source": path,
        "environment": environment,
        "code": module.code,
        "dependencies": dependencies,
        "resolutions": resolutions,
        "diagnostics": diagnostics,
    }))
}

fn cmd_build_file_stdout(path: &Path) -> Result<()> {
    anyhow::ensure!(
        !is_test_module(path),
        "cannot build test-only module {}",
        path.display()
    );
    if tangi_core::environment::is_config_file(path) {
        return validate_config_file(path);
    }
    let compiler = package_compiler(source_project(path));
    let output = compile_checked(&compiler, path, read_fl_file(path)?)?;

    let cwd = current_working_dir()?;
    let canonical = path.canonicalize()?;
    let relative = source_relative_to_cwd(&canonical, &cwd)?;
    let mut artifacts = emit::artifacts(
        &cwd,
        vec![output],
        Emit::Ts,
        emit::OutputLayout {
            prefix: Path::new(""),
            directory: &cwd,
            dependencies: emit::Dependencies::Preserve,
        },
    )?;
    let body = artifacts
        .remove(&relative.with_extension("ts"))
        .or_else(|| artifacts.remove(&relative.with_extension("tsx")))
        .context("missing TypeScript output")?;
    publish::publish(
        &cwd.join(".tangi"),
        &relative.with_extension("d.tg.ts"),
        &artifacts,
    )?;
    print!("{body}");

    Ok(())
}

// ── Build (stdin -> stdout) ───────────────────────────────────────

fn cmd_build_stdin() -> Result<()> {
    use std::io::Read;

    let mut source = String::new();
    std::io::stdin()
        .read_to_string(&mut source)
        .context("failed to read from stdin")?;

    let filename = std::env::var("TANGI_FILENAME").unwrap_or_else(|_| "<stdin>".to_string());
    let file_path = Path::new(&filename);
    anyhow::ensure!(
        !is_test_module(file_path),
        "cannot build test-only module {}",
        file_path.display()
    );

    if tangi_core::environment::is_config_file(file_path) {
        env::warn_if_shadowed(file_path);
        return tangi_core::environment::validate_source(file_path, &source)
            .map_err(anyhow::Error::msg);
    }
    let compiler = package_compiler(source_project(file_path));
    let output = compile_checked(&compiler, file_path, source)?;
    print!("{}", output.code);

    Ok(())
}

// ── Build ────────────────────────────────────────────────────────

fn cmd_build(project: &Project, inputs: Option<&mut watch::Inputs>) -> Result<()> {
    build_project(project, inputs, true, None)
}

fn compile_project_inputs(
    cwd: &Path,
    files: &[PathBuf],
    mut inputs: Option<&mut watch::Inputs>,
    mut standalone: Option<&mut build_cache::Standalone>,
) -> Result<Vec<CompiledFile>> {
    let mut compilers = Compilers::default();
    let _inputs = tangi_core::timings::INPUTS.start();
    let mut service = service::Client::connect(
        inputs.is_none() && !tangi_core::optimizer::requires_fresh_build(),
    );
    // Validate the entire input before publishing even the first module.
    let mut pending = Vec::with_capacity(files.len());
    let mut errors = 0;
    if let Some(inputs) = &mut inputs {
        inputs.retain(files);
    }

    for (index, file) in files.iter().enumerate() {
        let canonical = file.canonicalize()?;
        if tangi_core::environment::is_config_file(file) {
            let compiler = package(&mut compilers, &canonical, &mut inputs, false)?;
            compiler.config().map_err(|error| anyhow!("{error}"))?;
            if let Some(inputs) = &mut inputs {
                inputs.observe(&tangi_core::environment::inputs(file))?;
            }
            continue;
        }
        source_relative_to_cwd(&canonical, cwd)?;
        if let Some(output) = standalone.as_ref().and_then(|cache| cache.cached(index)) {
            pending.push(output);
            continue;
        }
        if inputs
            .as_ref()
            .is_some_and(|inputs| inputs.cached(file).is_some())
        {
            inputs.as_ref().unwrap().checked(file);
            continue;
        }
        tangi_core::timings::record_path("requested", &canonical);
        let output = match (!tangi_core::optimizer::requires_fresh_build())
            .then(|| service::request(&mut service, file, true, &mut compilers.warned_configs))
            .flatten()
        {
            Some(output) => output,
            None => package(&mut compilers, &canonical, &mut inputs, false)?.compile_file(
                file,
                standalone
                    .as_mut()
                    .and_then(|cache| cache.source(index))
                    .map(Ok)
                    .unwrap_or_else(|| read_fl_file(file))?,
            ),
        };
        let dependencies = if let Some(inputs) = &mut inputs {
            let dependencies = watch::Dependencies::discover(output.dependencies.iter().cloned());
            inputs.observe_dependencies(&dependencies)?;
            Some(dependencies)
        } else {
            None
        };
        match check_output(file, output) {
            Ok(output) => {
                if let Some(inputs) = &mut inputs {
                    inputs.remember_observed(
                        file,
                        dependencies.unwrap(),
                        Some(watch::emission_input(&output)),
                    );
                    inputs.remember_source(file, &output.source);
                    inputs.remember_dependencies(
                        file,
                        package(&mut compilers, &canonical, &mut None, false)?
                            .dependency_signatures(&output.dependencies),
                    );
                }
                pending.push(output);
            }
            Err(e) => {
                eprintln!("  error {}: {e}", file.display());
                errors += 1;
            }
        }
    }

    if errors > 0 {
        if let Some(cache) = &standalone {
            cache.remove();
        }
        bail!("no output written, {errors} failed");
    }
    Ok(pending)
}

fn build_project(
    project: &Project,
    mut inputs: Option<&mut watch::Inputs>,
    allow_standalone: bool,
    generated: Option<&mut std::collections::BTreeSet<PathBuf>>,
) -> Result<()> {
    let path = &project.source;
    let mut skipped = Vec::new();
    let files = discover_fl_files(path, project.implicit, &mut |dir| {
        skipped.push(dir.strip_prefix(&project.root)?.to_owned());
        Ok(())
    })?;
    let files: Vec<_> = files
        .into_iter()
        .filter(|file| !is_test_module(file))
        .collect();
    if project.implicit && files.is_empty() && inputs.is_none() {
        bail!("{}", no_sources_message(path, project.implicit));
    }
    let mut standalone =
        (allow_standalone && inputs.is_none() && !tangi_core::optimizer::requires_fresh_build())
            .then(|| build_cache::Standalone::new(project, &files))
            .flatten();
    if let Some(cache) = &mut standalone {
        cache.replay_public_return_diagnostics(project)?;
    }
    if let Some(cache) = standalone.as_ref().filter(|cache| cache.unchanged()) {
        cache.republish_if_needed(project, &skipped)?;
        if !QUIET_STATUS.load(std::sync::atomic::Ordering::Relaxed) {
            println!("\n{} file(s) compiled successfully", files.len());
        }
        return Ok(());
    }
    let cwd = &project.root;
    let pending = compile_project_inputs(cwd, &files, inputs.as_deref_mut(), standalone.as_mut())?;
    let source = path.canonicalize()?;
    let scope = source_relative_to_cwd(&source, cwd)?;
    let compiled = files.len();
    let mut stamp = None;
    let artifacts = if let Some(inputs) = &mut inputs {
        inputs.artifacts(project, &files)?
    } else if let Some(cache) = standalone.as_mut().filter(|cache| cache.reusing()) {
        if !cache.validate_changed(
            &pending,
            build_cache::Receipt::new(project, &pending).is_some(),
        ) {
            cache.remove();
            // A read-only cache may still contain this stamp. Never retry
            // a rejected partial build with the same cached inputs.
            return build_project(project, None, false, generated);
        }
        std::borrow::Cow::Owned(emit::artifacts_reusing(
            cwd,
            pending,
            project.emit,
            emit::OutputLayout {
                prefix: &project.prefix,
                directory: &project.output,
                dependencies: project.dependencies,
            },
            cache.changed(),
            cache.take_artifacts(),
        )?)
    } else {
        let receipt = build_cache::Receipt::new(project, &pending);
        if let Some(cache) = &mut standalone {
            cache.finish(&pending, receipt.is_some());
        }
        std::borrow::Cow::Owned(
            if let Some(files) = receipt.as_ref().and_then(|r| r.reuse(&project.output)) {
                files
            } else {
                let files = emit::artifacts(
                    cwd,
                    pending,
                    project.emit,
                    emit::OutputLayout {
                        prefix: &project.prefix,
                        directory: &project.output,
                        dependencies: project.dependencies,
                    },
                )?;
                stamp = receipt
                    .filter(|_| !standalone.as_ref().is_some_and(|cache| cache.complete()))
                    .map(|r| (r.digest(&files), r));
                files
            },
        )
    };
    if let Some(cache) = &mut standalone {
        cache.fingerprint_outputs(&artifacts);
    }
    if project.emit == Emit::Dts {
        publish::publish_declarations(
            &project.output,
            scope,
            &artifacts,
            &skipped,
            &project.prefix,
            generated,
        )?;
    } else if let Some(generated) = generated {
        publish::publish_excluding_tracked(
            &project.output,
            scope,
            &artifacts,
            &skipped,
            &project.prefix,
            generated,
        )?;
    } else {
        publish::publish_excluding(
            &project.output,
            scope,
            &artifacts,
            &skipped,
            &project.prefix,
        )?;
    }
    if let Some((digest, receipt)) = stamp {
        let _ = receipt.save(digest);
    }
    if let Some(cache) = standalone {
        cache.save(project);
    }
    if !tangi_core::optimizer::options().explain {
        if !QUIET_STATUS.load(std::sync::atomic::Ordering::Relaxed) {
            println!("\n{compiled} file(s) compiled successfully");
        }
    }
    Ok(())
}

// ── Check ────────────────────────────────────────────────────────

fn cmd_check(project: &Project, mut inputs: Option<&mut watch::Inputs>, cache: bool) -> Result<()> {
    let files = test_runner::discover(project)?;
    if let Some(inputs) = &mut inputs {
        inputs.retain(&files);
    }

    // One session per package: sibling tsconfig paths must not leak into each other.
    let mut compilers = Compilers::default();
    let mut service = service::Client::connect(inputs.is_none());
    let mut batches = std::collections::BTreeMap::new();

    let mut checked = 0usize;
    let mut errors = 0;

    for file in &files {
        if inputs.as_ref().is_some_and(|inputs| inputs.checked(file)) {
            checked += 1;
            continue;
        }
        if tangi_core::environment::is_config_file(file) {
            package(&mut compilers, file, &mut inputs, cache)?
                .config()
                .map_err(|error| anyhow!("{error}"))?;
            if let Some(inputs) = &mut inputs {
                inputs.observe(&tangi_core::environment::inputs(file))?;
            }
            checked += 1;
            continue;
        }
        if let Some(output) =
            service::request(&mut service, file, false, &mut compilers.warned_configs)
        {
            if report_diagnostics(&file.to_string_lossy(), &output.source, &output.diagnostics) {
                errors += 1;
            } else {
                checked += 1;
            }
            continue;
        }
        let compiler = package(&mut compilers, file, &mut inputs, cache)?;
        let source = read_fl_file(file)?;
        let filename = file.to_string_lossy();
        let diagnostics = if let Some(inputs) = &mut inputs {
            match compiler.analyse_path(file, &source) {
                Ok(mut pass) => {
                    compiler.validate_pass(file, &source, &mut pass);
                    let dependencies =
                        watch::Dependencies::discover(pass.dep_paths.iter().cloned());
                    inputs.observe_dependencies(&dependencies)?;
                    if !pass
                        .analysed
                        .diagnostics
                        .iter()
                        .any(|d| d.severity == tangi_core::diagnostic::Severity::Error)
                    {
                        inputs.remember_observed(
                            file,
                            dependencies,
                            Some(CompiledFile {
                                source_path: file.to_owned(),
                                dependencies: Default::default(),
                                code: String::new(),
                                declaration_code: None,
                                has_jsx: false,
                                diagnostics: pass.analysed.diagnostics.clone(),
                                source: if pass.analysed.diagnostics.is_empty() {
                                    String::new()
                                } else {
                                    source.clone()
                                },
                            }),
                        );
                        inputs.remember_source(file, &source);
                        inputs.remember_dependencies(
                            file,
                            compiler.dependency_signatures(&pass.dep_paths),
                        );
                    }
                    pass.analysed.diagnostics
                }
                Err(diagnostics) => diagnostics,
            }
        } else {
            let root = compiler.project_root();
            compiler.check_into(file, &source, batches.entry(root.to_owned()).or_default())
        };
        if report_diagnostics(&filename, &source, &diagnostics) {
            errors += 1;
        } else {
            checked += 1;
        }
    }
    for (root, batch) in batches {
        let failures = compilers.packages[&root].finish_checks(batch);
        for (path, diagnostics) in failures {
            let source = read_fl_file(&path)?;
            if report_diagnostics(&path.to_string_lossy(), &source, &diagnostics) {
                checked = checked.saturating_sub(1);
                errors += 1;
            }
        }
    }

    if !QUIET_STATUS.load(std::sync::atomic::Ordering::Relaxed) {
        println!();
    }
    if errors > 0 {
        bail!("{checked} ok, {errors} with errors");
    }
    if !QUIET_STATUS.load(std::sync::atomic::Ordering::Relaxed) {
        println!("{checked} file(s) checked, no errors");
    }
    Ok(())
}

// ── Test ─────────────────────────────────────────────────────────

fn default_test_jobs() -> u16 {
    std::thread::available_parallelism().map_or(1, |count| count.get().min(8) as u16)
}

// ── Fmt ──────────────────────────────────────────────────────────

fn cmd_fmt(path: &Path, implicit: bool, check_only: bool) -> Result<()> {
    let files = ensure_fl_files_found(path, implicit)?;
    let mut unformatted = 0;
    let mut formatted = 0;
    let mut skipped = 0;

    for file in &files {
        if tangi_core::environment::is_config_file(file) {
            validate_config_file(file)?;
        }
        let source = read_fl_file(file)?;

        let result = match tangi_core::formatter::format_with_error(&source) {
            Ok(result) => result,
            Err(error) => {
                let (offset, reason, suggestion) = match error {
                    tangi_core::formatter::FormatError::Parse(error) => (
                        error.span.start,
                        format!("parse error: {}", error.message),
                        "fix the syntax error, then run tangi fmt again",
                    ),
                    tangi_core::formatter::FormatError::UnsafeComment { offset } => (
                        offset,
                        "unsafe comment change: formatting would alter or remove this comment"
                            .into(),
                        "move the comment to its own line, then run tangi fmt again",
                    ),
                    tangi_core::formatter::FormatError::UnsafeStructure { offset, reason } => (
                        offset,
                        format!("unsafe program change: {reason}"),
                        "keep the original source and report this formatter defect",
                    ),
                };
                let before = &source[..offset.min(source.len())];
                let line = before.bytes().filter(|&b| b == b'\n').count() + 1;
                let column = before.rsplit('\n').next().unwrap_or("").len() + 1;
                eprintln!("  skipping {}:{line}:{column}: {reason}", file.display());
                eprintln!("    help: {suggestion}; file left unchanged");
                skipped += 1;
                continue;
            }
        };

        if result == source {
            formatted += 1;
            continue;
        }

        if check_only {
            println!("  would reformat {}", file.display());
            unformatted += 1;
        } else {
            std::fs::write(file, &result)
                .with_context(|| format!("failed to write {}", file.display()))?;
            println!("  formatted {}", file.display());
            formatted += 1;
        }
    }

    println!();
    if check_only && (unformatted > 0 || skipped > 0) {
        bail!("{unformatted} file(s) would be reformatted, {skipped} file(s) skipped");
    }

    let total = formatted + unformatted;
    if check_only {
        println!("{total} file(s) already formatted");
    } else {
        println!("{total} file(s) formatted");
    }
    if skipped > 0 {
        bail!("{skipped} file(s) skipped; refused formatting left their source unchanged");
    }
    Ok(())
}

// Both caches live for one filesystem revision. Discovery groups siblings,
// so the last directory is enough to avoid probing its ancestors per file.
#[derive(Default)]
struct Compilers {
    last: Option<(PathBuf, PathBuf)>,
    packages: std::collections::HashMap<PathBuf, PackageCompiler>,
    warned_configs: std::collections::HashSet<PathBuf>,
}

fn package<'a>(
    compilers: &'a mut Compilers,
    file: &Path,
    inputs: &mut Option<&mut watch::Inputs>,
    cache: bool,
) -> Result<&'a PackageCompiler> {
    let directory = file.parent().context("missing source directory")?;
    if let Some((previous, root)) = &compilers.last
        && previous == directory
    {
        return Ok(&compilers.packages[root]);
    }
    let root = source_project(file);
    let compiler = match compilers.packages.entry(root.clone()) {
        std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
        std::collections::hash_map::Entry::Vacant(entry) => {
            if let Some(inputs) = inputs {
                inputs.observe(&tangi_core::resolve::project_inputs(&root))?;
            }
            let mut compiler = PackageCompiler::new(root.clone()).in_revision();
            if let Ok(Some(config)) = compiler.config()
                && compilers.warned_configs.insert(config.path.clone())
            {
                env::warn_if_shadowed(&config.path);
            }
            if cache {
                compiler = compiler.with_cache(root.join(".tangi/cache"));
            }
            entry.insert(compiler)
        }
    };
    compilers.last = Some((directory.to_owned(), root));
    Ok(compiler)
}

// ── File I/O Helpers ─────────────────────────────────────────────

/// Read a .tg source file with error context.
fn read_fl_file(path: &Path) -> Result<String> {
    std::fs::read_to_string(path)
        .with_context(|| format!("failed to read {}", path.display()))
        .inspect(|_| tangi_core::timings::record_path("read", path))
}

fn package_compiler(root: PathBuf) -> PackageCompiler {
    let compiler = PackageCompiler::new(root);
    if let Ok(Some(config)) = compiler.config() {
        env::warn_if_shadowed(&config.path);
    }
    compiler
}

fn validate_config_file(path: &Path) -> Result<()> {
    if let Some(config) = tangi_core::environment::Config::load(path).map_err(anyhow::Error::msg)? {
        env::warn_if_shadowed(&config.path);
    }
    Ok(())
}

// ── File Discovery ───────────────────────────────────────────────

/// Discover .tg files under `path` and bail with a friendly error if
/// none are found. Use this from any subcommand that needs at least one
/// .tg file to do its work.
fn ensure_fl_files_found(path: &Path, implicit: bool) -> Result<Vec<PathBuf>> {
    let files = discover_fl_files(path, implicit, &mut |_| Ok(()))?;
    if files.is_empty() {
        bail!("{}", no_sources_message(path, implicit));
    }
    Ok(files)
}

fn no_sources_message(path: &Path, implicit: bool) -> String {
    let help = if implicit {
        "check tangi.source in package.json or pass a .tg file or source directory explicitly"
    } else {
        "pass a .tg file or a directory containing Tangi sources"
    };
    format!(
        "no .tg files found in {}\nhelp: {help}; hidden directories, node_modules and target are excluded",
        path.display()
    )
}

static STRUCTURED_DIAGNOSTICS: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Show all diagnostics; only errors fail the command.
fn report_diagnostics(filename: &str, source: &str, diags: &[diagnostic::Diagnostic]) -> bool {
    if diags.is_empty() {
        return false;
    }
    if STRUCTURED_DIAGNOSTICS.load(std::sync::atomic::Ordering::Relaxed) {
        let lines = tangi_core::line_numbers::LineNumbers::new(source);
        for diag in diags {
            let (line, column) = lines.line_and_column_number(diag.span.start as u32);
            eprintln!(
                "{}",
                serde_json::json!({
                    "type": "diagnostic", "file": filename, "line": line, "column": column,
                    "severity": diag.severity, "message": diag.message, "code": diag.code,
                })
            );
        }
    } else {
        eprint!(
            "{}",
            diagnostic::render_diagnostics(filename, source, diags)
        );
    }
    diags
        .iter()
        .any(|d| d.severity == diagnostic::Severity::Error)
}

fn discover_fl_files(
    path: &Path,
    implicit: bool,
    skip_package: &mut dyn FnMut(&Path) -> Result<()>,
) -> Result<Vec<PathBuf>> {
    let _discovery = tangi_core::timings::DISCOVERY.start();
    if path.is_file() {
        if path.extension().is_some_and(|ext| ext == "tg") {
            tangi_core::timings::record_path("discovered", path);
            return Ok(vec![path.to_path_buf()]);
        }
        bail!(
            "{} is not a .tg file\nhelp: pass a Tangi source file ending in .tg, or its containing directory",
            path.display()
        );
    }

    if !path.is_dir() {
        bail!(
            "{} does not exist or is not a source file or directory\nhelp: check the path relative to {}; {}",
            path.display(),
            current_working_dir()?.display(),
            if implicit {
                "check tangi.source in package.json, or pass an existing source path explicitly"
            } else {
                "pass an existing .tg file or source directory"
            }
        );
    }

    let mut files = Vec::new();
    collect_fl_files(path, &mut files, implicit, skip_package)?;
    files.sort();
    if tangi_core::timings::enabled() {
        for file in &files {
            tangi_core::timings::record_path("discovered", file);
        }
    }
    Ok(files)
}

fn collect_fl_files(
    dir: &Path,
    files: &mut Vec<PathBuf>,
    implicit: bool,
    skip_package: &mut dyn FnMut(&Path) -> Result<()>,
) -> Result<()> {
    for entry in std::fs::read_dir(dir)
        .with_context(|| format!("failed to discover Tangi sources in {}", dir.display()))?
    {
        let entry =
            entry.with_context(|| format!("failed to read a source entry in {}", dir.display()))?;
        let path = entry.path();
        let kind = entry.file_type()?;
        if path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with('.') || name == "node_modules" || name == "target")
            && path.is_dir()
        {
            continue;
        }
        if implicit && kind.is_symlink() {
            continue;
        }
        if kind.is_symlink() && path.is_dir() {
            bail!(
                "cannot traverse symlinked directory {}\nhelp: pass the symlink target directory explicitly, or remove the link from the selected source tree",
                path.display()
            );
        }
        if kind.is_dir() {
            if implicit && path.join("package.json").is_file() {
                skip_package(&path)?;
                continue;
            }
            collect_fl_files(&path, files, implicit, skip_package)?;
        } else if path.extension().is_some_and(|ext| ext == "tg") {
            files.push(path);
        }
    }
    Ok(())
}

fn cmd_test(
    path: Option<PathBuf>,
    filter: Option<String>,
    watch: bool,
    jobs: usize,
    options: test_runner::Options,
) -> Result<()> {
    let project = Project::resolve(path, None, None).inspect_err(|error| {
        if options.reporting.json() {
            println!("{}", serde_json::json!({"version":1,"success":false,"cases":[],"passed":0,"failed":0,"environment_ms":{},"errors":[],"error":error.to_string()}));
        }
    })?;
    if watch {
        anyhow::ensure!(
            !options.emit_only,
            "--watch cannot be combined with --emit-only"
        );
        watch::run(
            &project,
            &watch::Mode::Test {
                filter,
                jobs,
                options,
            },
        )
    } else {
        test_runner::run(&project, None, filter.as_deref(), jobs, &options)
    }
}
