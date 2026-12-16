mod emit;
mod publish;
mod watch;

use emit::Emit;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use clap::{Parser, Subcommand};

use floe_core::analyse::{self, ModuleInputs};
use floe_core::backend::Backend;
use floe_core::build::{CompiledFile, PackageCompiler};
use floe_core::codegen::Codegen;
use floe_core::diagnostic;
use floe_core::find_project_dir;
use floe_core::resolve::{self, TsconfigPaths};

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
/// own `.fl` file: `floe build ../other/src/` wrote TypeScript into the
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
             Run `floe build` from a directory that contains the source.",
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
#[command(name = "floe", version, about = "The Floe compiler")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Compile .fl files to TypeScript or deployable ESM
    Build {
        /// File or directory to compile ("-" for stdin)
        path: PathBuf,
        /// Output directory (defaults to .floe/ in the working directory)
        #[arg(short, long)]
        out_dir: Option<PathBuf>,
        /// Emit compiled output to stdout instead of writing files
        #[arg(long)]
        emit_stdout: bool,
        /// Return one bundler module and its dependencies as JSON, without writing files
        #[arg(long, conflicts_with_all = ["emit_stdout", "out_dir", "emit"])]
        module_json: bool,
        /// Emit bundler TypeScript or ESM with declarations and source maps
        #[arg(long, value_enum, default_value_t = Emit::Ts)]
        emit: Emit,
        /// Code generation backend
        #[arg(long, default_value = "legacy", value_parser = parse_backend)]
        backend: Backend,
    },
    /// Type-check .fl files without emitting output
    Check {
        /// File or directory to check
        path: PathBuf,
    },
    /// Watch .fl files and recompile on change
    Watch {
        /// File or directory to watch
        path: PathBuf,
        /// Output directory (defaults to .floe/ in the working directory)
        #[arg(short, long)]
        out_dir: Option<PathBuf>,
    },
    /// Scaffold a new Floe project
    Init {
        /// Project directory (defaults to current directory)
        path: Option<PathBuf>,
    },
    /// Run inline test blocks
    Test {
        /// File or directory to test
        path: PathBuf,
    },
    /// Format .fl files
    Fmt {
        /// File or directory to format
        path: PathBuf,
        /// Check formatting without writing (exit 1 if unformatted)
        #[arg(long)]
        check: bool,
    },
    /// Start the language server (LSP)
    Lsp,
}

fn parse_backend(value: &str) -> std::result::Result<Backend, String> {
    match value {
        "legacy" => Ok(Backend::Legacy),
        "oxc" => Ok(Backend::Oxc),
        _ => Err(format!("invalid backend '{value}': expected legacy or oxc")),
    }
}

fn main() -> Result<()> {
    let cli = Cli::parse();

    match cli.command {
        Command::Build {
            path,
            out_dir,
            emit_stdout,
            module_json,
            emit,
            backend,
        } => {
            if module_json {
                return cmd_module(&path, backend);
            }
            if emit == Emit::Js && (emit_stdout || path.as_os_str() == "-") {
                bail!("--emit js requires a filesystem input and output directory");
            }
            if path.as_os_str() == "-" {
                cmd_build_stdin(backend)
            } else if emit_stdout {
                cmd_build_file_stdout(&path, backend)
            } else {
                cmd_build(&path, out_dir.as_deref(), emit, backend)
            }
        }
        Command::Check { path } => cmd_check(&path),
        Command::Test { path } => cmd_test(&path),
        Command::Fmt { path, check } => cmd_fmt(&path, check),
        Command::Watch { path, out_dir } => cmd_watch(&path, out_dir.as_deref()),
        Command::Init { path } => cmd_init(path.as_deref()),
        Command::Lsp => {
            tokio::runtime::Runtime::new()?.block_on(floe_lsp::run_lsp());
            Ok(())
        }
    }
}

// ── Shared Compilation Pipeline ──────────────────────────────────

fn compile_checked(
    compiler: &PackageCompiler,
    path: &Path,
    source: String,
) -> Result<CompiledFile> {
    let output = compiler.compile_file(path, source);
    if output.has_errors() {
        report_diagnostics(&path.to_string_lossy(), &output.source, &output.diagnostics);
        bail!("compilation failed for {}", path.display());
    }
    Ok(output)
}

// ── Build (file -> stdout) ────────────────────────────────────────

fn cmd_module(path: &Path, backend: Backend) -> Result<()> {
    let root = current_working_dir()?;
    let path = path.canonicalize()?;
    source_relative_to_cwd(&path, &root)?;
    // The bundler's root scopes inputs; semantic resolution must also see
    // workspace dependencies hoisted above that directory, just like build.
    let compiler = PackageCompiler::new(source_project(&path)).with_backend(backend);
    let mut module = compile_checked(&compiler, &path, read_fl_file(&path)?)?;
    emit::bundler_imports(&path, &mut module.code, &compiler)?;
    let mut dependencies: Vec<_> = module.dependencies.into_iter().collect();
    dependencies.sort_unstable();
    serde_json::to_writer(
        std::io::stdout().lock(),
        &serde_json::json!({
            "version": 1,
            "source": path,
            "code": module.code,
            "dependencies": dependencies,
        }),
    )?;
    Ok(())
}

fn cmd_build_file_stdout(path: &Path, backend: Backend) -> Result<()> {
    let compiler = PackageCompiler::new(source_project(path)).with_backend(backend);
    let output = compile_checked(&compiler, path, read_fl_file(path)?)?;

    let cwd = current_working_dir()?;
    let canonical = path.canonicalize()?;
    let relative = source_relative_to_cwd(&canonical, &cwd)?;
    let mut artifacts = emit::artifacts(&cwd, &compiler, vec![output], Emit::Ts)?;
    let body = artifacts
        .remove(&relative.with_extension("ts"))
        .or_else(|| artifacts.remove(&relative.with_extension("tsx")))
        .context("missing TypeScript output")?;
    publish::publish(
        &cwd.join(".floe"),
        &relative.with_extension("d.fl.ts"),
        artifacts,
    )?;
    print!("{body}");

    Ok(())
}

// ── Build (stdin -> stdout) ───────────────────────────────────────

fn cmd_build_stdin(backend: Backend) -> Result<()> {
    use std::io::Read;

    let mut source = String::new();
    std::io::stdin()
        .read_to_string(&mut source)
        .context("failed to read from stdin")?;

    let filename = std::env::var("FLOE_FILENAME").unwrap_or_else(|_| "<stdin>".to_string());
    let file_path = Path::new(&filename);

    let compiler = PackageCompiler::new(source_project(file_path)).with_backend(backend);
    let output = compile_checked(&compiler, file_path, source)?;
    print!("{}", output.code);

    Ok(())
}

// ── Build ────────────────────────────────────────────────────────

fn cmd_build(path: &Path, out_dir: Option<&Path>, emit: Emit, backend: Backend) -> Result<()> {
    let files = discover_fl_files(path)?;
    let cwd = current_working_dir()?;
    let root = cwd.join(out_dir.unwrap_or(Path::new(".floe")));
    let project = files
        .first()
        .map_or_else(|| find_project_dir(&cwd), |file| source_project(file));
    let compiler = PackageCompiler::new(project)
        .in_revision()
        .with_backend(backend);
    // Validate the entire input before publishing even the first module.
    let mut pending = Vec::with_capacity(files.len());
    let mut errors = 0;

    for file in &files {
        let canonical = file.canonicalize()?;
        source_relative_to_cwd(&canonical, &cwd)?;
        match compile_checked(&compiler, file, read_fl_file(file)?) {
            Ok(output) => pending.push(output),
            Err(e) => {
                eprintln!("  error {}: {e}", file.display());
                errors += 1;
            }
        }
    }

    if errors > 0 {
        bail!("no output written, {errors} failed");
    }
    let source = path.canonicalize()?;
    let scope = source_relative_to_cwd(&source, &cwd)?;
    let artifacts = emit::artifacts(&cwd, &compiler, pending, emit)?;
    publish::publish(&root, scope, artifacts)?;
    println!("\n{} file(s) compiled successfully", files.len());
    Ok(())
}

// ── Check ────────────────────────────────────────────────────────

fn cmd_check(path: &Path) -> Result<()> {
    let files = ensure_fl_files_found(path)?;

    // All files in a check run share the project root, so one compiler
    // instance serves the whole pass — ambient types and tsconfig paths
    // load once instead of once per file. The on-disk cache skips
    // unchanged modules on subsequent runs.
    let first_project_dir = source_project(&files[0]);
    let cache_dir = first_project_dir.join(".floe").join("cache");
    let compiler = PackageCompiler::new(first_project_dir)
        .in_revision()
        .with_cache(cache_dir);

    let mut checked = 0;
    let mut errors = 0;

    for file in &files {
        let source = read_fl_file(file)?;
        let filename = file.to_string_lossy();
        let diagnostics = compiler.check_file(file, &source);
        if has_errors(&diagnostics) {
            report_diagnostics(&filename, &source, &diagnostics);
            errors += 1;
        } else {
            checked += 1;
        }
    }

    println!();
    if errors > 0 {
        bail!("{checked} ok, {errors} with errors");
    }
    println!("{checked} file(s) checked, no errors");
    Ok(())
}

// ── Test ─────────────────────────────────────────────────────────

#[allow(clippy::too_many_lines)]
fn cmd_test(path: &Path) -> Result<()> {
    let files = ensure_fl_files_found(path)?;

    // Find all files that contain test blocks
    let mut test_files = Vec::new();
    for file in &files {
        let source = read_fl_file(file)?;

        // Quick check: does the file contain "test " keyword?
        if source.contains("test ") {
            let filename = file.to_string_lossy();
            match floe_core::parser::Parser::new(&source).parse_program() {
                Ok(program) => {
                    // Check if program has any test blocks
                    let has_tests = program.items.iter().any(|item| {
                        matches!(item.kind, floe_core::parser::ast::ItemKind::TestBlock(_))
                    });
                    if has_tests {
                        test_files.push((
                            file.clone(),
                            source.clone(),
                            filename.to_string(),
                            program,
                        ));
                    }
                }
                Err(errs) => {
                    let diags = diagnostic::from_parse_errors(&errs);
                    report_diagnostics(&filename, &source, &diags);
                }
            }
        }
    }

    if test_files.is_empty() {
        println!("no test blocks found");
        return Ok(());
    }

    let mut total_files = 0;
    let mut errors = 0;

    for (file, source, filename, program) in &mut test_files {
        let tsconfig_paths = TsconfigPaths::from_project_dir(&source_project(file));
        let resolved = resolve::resolve_imports(file, program, &tsconfig_paths);

        let analysed = analyse::analyse_parsed(
            program.clone(),
            ModuleInputs {
                resolved_imports: resolved.clone(),
                ..Default::default()
            },
        );
        if has_errors(&analysed.diagnostics) {
            report_diagnostics(filename, source, &analysed.diagnostics);
            errors += 1;
            continue;
        }

        let output = Codegen::with_imports(&resolved)
            .with_test_mode()
            .generate(&analysed.program);
        if has_errors(&output.diagnostics) {
            report_diagnostics(filename, source, &output.diagnostics);
            errors += 1;
            continue;
        }

        // Write to a temp file and execute with a JS runtime
        let ext = if output.has_jsx { "tsx" } else { "ts" };
        let temp_dir = std::env::temp_dir().join("floe-tests");
        std::fs::create_dir_all(&temp_dir)?;
        let temp_file = temp_dir.join(file.file_stem().unwrap()).with_extension(ext);
        std::fs::write(&temp_file, &output.code)?;

        println!("testing {}...", file.display());

        let status = std::process::Command::new("bun")
            .arg(&temp_file)
            .status()
            .context("failed to run TypeScript tests with Bun")?;
        if !status.success() {
            errors += 1;
        }

        total_files += 1;
    }

    println!();
    if errors > 0 {
        bail!("{total_files} file(s) tested, {errors} with failures");
    }
    println!("{total_files} file(s) tested, all passed");
    Ok(())
}

// ── Fmt ──────────────────────────────────────────────────────────

fn cmd_fmt(path: &Path, check_only: bool) -> Result<()> {
    let files = ensure_fl_files_found(path)?;
    let mut unformatted = 0;
    let mut formatted = 0;
    let mut skipped = 0;

    for file in &files {
        let source = read_fl_file(file)?;

        let Some(result) = floe_core::formatter::format(&source) else {
            eprintln!(
                "  skipping {} (parse error or unsafe comment change)",
                file.display()
            );
            skipped += 1;
            continue;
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
    if check_only && unformatted > 0 {
        bail!("{unformatted} file(s) would be reformatted");
    }

    let total = formatted + unformatted;
    if check_only {
        println!("{total} file(s) already formatted");
    } else {
        println!("{total} file(s) formatted");
    }
    if skipped > 0 {
        eprintln!("{skipped} file(s) skipped");
    }
    Ok(())
}

// ── Watch ────────────────────────────────────────────────────────

fn cmd_watch(path: &Path, out_dir: Option<&Path>) -> Result<()> {
    watch::run(path, out_dir)
}

// ── Init ─────────────────────────────────────────────────────────

fn cmd_init(path: Option<&Path>) -> Result<()> {
    let dir = path.unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;

    let src_dir = dir.join("src");
    std::fs::create_dir_all(&src_dir)?;

    // Create a sample main.fl
    let main_zs = src_dir.join("main.fl");
    if !main_zs.exists() {
        std::fs::write(
            &main_zs,
            r#"import { useState } from "react"

type Todo = {
  id: string,
  text: string,
  done: bool,
}

export function App() {
  let (todos, setTodos) = useState([])

  return <div>
    <h1>Floe App</h1>
    {todos |> map(t => <p key={t.id}>{t.text}</p>)}
  </div>
}
"#,
        )?;
        println!("  created {}", main_zs.display());
    }

    // Create tsconfig.json if missing
    let tsconfig = dir.join("tsconfig.json");
    if !tsconfig.exists() {
        std::fs::write(
            &tsconfig,
            r#"{
  "compilerOptions": {
    "target": "ES2022",
    "module": "ESNext",
    "moduleResolution": "bundler",
    "jsx": "react-jsx",
    "strict": true,
    "skipLibCheck": true
  },
  "include": ["src/**/*.ts", "src/**/*.tsx"]
}
"#,
        )?;
        println!("  created {}", tsconfig.display());
    }

    println!("\nFloe project initialized!");
    println!("  floe build src/   - compile .fl files");
    println!("  floe watch src/   - watch and recompile");

    Ok(())
}

// ── File I/O Helpers ─────────────────────────────────────────────

/// Read a .fl source file with error context.
fn read_fl_file(path: &Path) -> Result<String> {
    std::fs::read_to_string(path).with_context(|| format!("failed to read {}", path.display()))
}

// ── File Discovery ───────────────────────────────────────────────

/// Discover .fl files under `path` and bail with a friendly error if
/// none are found. Use this from any subcommand that needs at least one
/// .fl file to do its work.
fn ensure_fl_files_found(path: &Path) -> Result<Vec<PathBuf>> {
    let files = discover_fl_files(path)?;
    if files.is_empty() {
        bail!("no .fl files found in {}", path.display());
    }
    Ok(files)
}

/// Returns `true` if any diagnostic has error severity.
fn has_errors(diags: &[diagnostic::Diagnostic]) -> bool {
    diags
        .iter()
        .any(|d| d.severity == diagnostic::Severity::Error)
}

/// Render diagnostics with file context and print them to stderr.
fn report_diagnostics(filename: &str, source: &str, diags: &[diagnostic::Diagnostic]) {
    let rendered = diagnostic::render_diagnostics(filename, source, diags);
    eprint!("{rendered}");
}

fn discover_fl_files(path: &Path) -> Result<Vec<PathBuf>> {
    if path.is_file() {
        if path.extension().is_some_and(|ext| ext == "fl") {
            return Ok(vec![path.to_path_buf()]);
        }
        bail!("{} is not a .fl file", path.display());
    }

    if !path.is_dir() {
        bail!("{} does not exist", path.display());
    }

    let mut files = Vec::new();
    collect_fl_files(path, &mut files)?;
    files.sort();
    Ok(files)
}

fn collect_fl_files(dir: &Path, files: &mut Vec<PathBuf>) -> Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_symlink() && path.is_dir() {
            bail!("cannot traverse symlinked directory {}", path.display());
        }
        if path.is_dir() {
            // Skip node_modules and hidden dirs
            if let Some(name) = path.file_name().and_then(|n| n.to_str())
                && (name.starts_with('.') || name == "node_modules" || name == "target")
            {
                continue;
            }
            collect_fl_files(&path, files)?;
        } else if path.extension().is_some_and(|ext| ext == "fl") {
            files.push(path);
        }
    }
    Ok(())
}
