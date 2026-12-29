//! Delegate framework files to official generators. Plan every integration edit
//! before touching an existing project, including on a dry run.
mod tools;
pub(super) use tools::{Target, add};
mod entry;
mod project;
pub(super) use project::{enclosing_workspace, workspace, workspace_patterns};
mod bundler;
mod typescript;

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;

#[derive(Clone, Copy, clap::ValueEnum)]
pub(super) enum Template {
    Standalone,
    Library,
    React,
    Tanstack,
}

#[derive(Clone, Copy, clap::ValueEnum)]
pub(super) enum Framework {
    React,
    Tanstack,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Layout {
    Independent,
    Workspace,
}

const REVIEW: &str = include_str!("scaffold/review.tg");
const REVIEW_UI: &str = include_str!("scaffold/TangiReview.tsx");
const CORE: &str = include_str!("../../../integrations/core/src/index.ts");
const VITE: &str = include_str!("../../../integrations/vite-plugin/src/index.ts");

fn bun(dir: &Path, args: &[&str]) -> Result<()> {
    let status = Command::new("bun")
        .current_dir(dir)
        .args(args)
        .stdin(Stdio::null())
        .status()
        .context("could not start Bun; install Bun and put bun on PATH")?;
    ensure!(status.success(), "bun {} failed ({status})", args.join(" "));
    Ok(())
}

pub(super) fn init(path: &Path, template: Template, workspace: bool, dry_run: bool) -> Result<()> {
    let target = std::path::absolute(path)?;
    ensure!(
        !target.is_symlink(),
        "refusing symlink target {}",
        target.display()
    );
    let layout = if workspace {
        let parent = project::workspace(&target)?;
        println!("Bun workspace: {}", parent.display());
        Layout::Workspace
    } else {
        Layout::Independent
    };
    let name = target
        .file_name()
        .context("expected a project directory")?
        .to_string_lossy();
    let slug: String = name
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() {
                ch.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let slug = slug.trim_matches('-');
    let name = if slug.is_empty() { "tangi-app" } else { slug };
    let template = match template {
        Template::React => Framework::React,
        Template::Tanstack => Framework::Tanstack,
        _ => return project::init(&target, name, template, layout, dry_run),
    };
    framework(&target, name, template, layout, dry_run)
}

fn framework(
    target: &Path,
    name: &str,
    template: Framework,
    layout: Layout,
    dry_run: bool,
) -> Result<()> {
    if target.try_exists()? {
        ensure!(
            target.is_dir() && fs::read_dir(target)?.next().is_none(),
            "{} is not an empty directory; use tangi add in an existing app",
            target.display()
        );
    }
    let args: &[&str] = match template {
        Framework::React => &[
            "x",
            "create-vite@9.4.1",
            name,
            "--template",
            "react-ts",
            "--no-interactive",
            "--no-immediate",
        ],
        Framework::Tanstack => &[
            "x",
            "@tanstack/cli@0.72.16",
            "create",
            name,
            "--framework",
            "React",
            "--build-tool",
            "vite",
            "--package-manager",
            "bun",
            "--blank",
            "--no-install",
            "--no-git",
            "--no-intent",
            "--non-interactive",
        ],
    };
    println!("{}: bun {}", target.display(), args.join(" "));
    let next = match layout {
        Layout::Workspace => "Run bun install at the workspace root, then bun run dev in the app.",
        Layout::Independent => "Run bun run dev in the app.",
    };
    if dry_run {
        println!(
            "Integrate the Tangi Vite plugin, strict TypeScript, src/review.tg and src/TangiReview.tsx."
        );
        if layout == Layout::Independent {
            println!("Install dependencies with bun install.");
        }
        println!("{next}");
        return Ok(());
    }
    // Generate under a safe package name, even for `.` or paths with spaces.
    // The generator never sees the user's existing files or an overwrite flag.
    let parent = target.parent().context("expected a project directory")?;
    fs::create_dir_all(parent)?;
    let staging = tempfile::tempdir_in(parent)?;
    bun(staging.path(), args)?;
    let app = staging.path().join(name);
    let mut plan = Plan {
        root: &app,
        writes: Vec::new(),
    };
    integrate(&mut plan, template, Some(layout))?;
    plan.apply(false)?;
    if layout == Layout::Independent {
        bun(&app, &["install"])?;
    }
    if target.exists() {
        // Renaming over the current directory would leave the invoking shell
        // inside an unlinked directory. Move the generated entries instead.
        ensure!(
            fs::read_dir(target)?.next().is_none(),
            "destination changed during generation"
        );
        for entry in fs::read_dir(&app)? {
            let entry = entry?;
            fs::rename(entry.path(), target.join(entry.file_name()))?;
        }
    } else {
        fs::rename(&app, target)?;
    }
    println!("Created {}. {next}", target.display());
    Ok(())
}

fn package(source: &str, fresh: Option<Layout>) -> Result<String> {
    let mut pkg: Value = serde_json::from_str(source).context("invalid package.json")?;
    ensure!(
        pkg.pointer("/tangi/emit").is_none_or(|emit| emit == "ts"),
        "React and TanStack require TypeScript output for .tg imports"
    );
    for key in ["react", "react-dom"] {
        let version = pkg["dependencies"][key]
            .as_str()
            .or_else(|| pkg["devDependencies"][key].as_str());
        ensure!(
            version.is_some_and(|s| s.trim_start_matches(['~', '^']).starts_with("19.")),
            "expected React 19 ({key}) in package.json"
        );
    }
    for dependency in [
        "typescript",
        "vite",
        "@types/react",
        "@types/react-dom",
        "@types/node",
    ] {
        ensure!(
            pkg["dependencies"][dependency].is_string()
                || pkg["devDependencies"][dependency].is_string(),
            "missing {dependency} in package.json"
        );
    }
    if fresh.is_some()
        && let Some(map) = pkg.as_object_mut()
    {
        map.remove("pnpm");
        if fresh == Some(Layout::Workspace) {
            let name = map
                .get("name")
                .and_then(Value::as_str)
                .context("missing generated app name")?;
            map.insert("name".into(), Value::from(format!("@local/{name}")));
        }
    }
    let scripts = pkg["scripts"]
        .as_object_mut()
        .context("expected scripts in package.json")?;
    for (name, cmd) in [
        ("tangi:fmt", "tangi fmt src"),
        ("tangi:check", "tangi check src"),
        ("tangi:build", "tangi build src"),
    ] {
        ensure!(
            scripts.get(name).is_none_or(|value| value == cmd),
            "conflicting script: {name}"
        );
        scripts.insert(name.to_owned(), Value::from(cmd));
    }
    for name in ["dev", "build"] {
        let script = scripts
            .get_mut(name)
            .with_context(|| format!("missing {name} script"))?;
        let cmd = script.as_str().context("invalid package script")?;
        if !cmd.starts_with("tangi build src && ") {
            *script = Value::from(format!("tangi build src && {cmd}"));
        }
    }
    if fresh.is_some() {
        return Ok(serde_json::to_string_pretty(&pkg)? + "\n");
    }
    typescript::replace_field(source, "scripts", &pkg["scripts"])
}

struct Plan<'a> {
    root: &'a Path,
    writes: Vec<(PathBuf, String)>,
}

impl Plan<'_> {
    fn edit(&mut self, file: &str, transform: impl FnOnce(&str) -> Result<String>) -> Result<()> {
        let path = self.root.join(file);
        if let Some((_, text)) = self.writes.iter_mut().find(|(file, _)| file == &path) {
            *text = transform(text).with_context(|| format!("cannot integrate {file}"))?;
            return Ok(());
        }
        let input = fs::read_to_string(&path).with_context(|| format!("cannot read {file}"))?;
        let output = transform(&input).with_context(|| format!("cannot integrate {file}"))?;
        if output != input {
            self.writes.push((path, output));
        }
        Ok(())
    }

    fn create(&mut self, file: &str, contents: &str) -> Result<()> {
        let path = self.root.join(file);
        ensure!(!path.is_symlink(), "refusing to follow symlink: {file}");
        match fs::read_to_string(&path) {
            Ok(text) if text == contents => (),
            Ok(_) => bail!("refusing to overwrite {file}"),
            Err(e) if e.kind() == ErrorKind::NotFound => {
                self.writes.push((path, contents.to_owned()))
            }
            Err(e) => return Err(e.into()),
        }
        Ok(())
    }
}

fn integrate(plan: &mut Plan<'_>, template: Framework, fresh: Option<Layout>) -> Result<()> {
    let root = plan.root;
    let tanstack = matches!(template, Framework::Tanstack);
    let config = if root.join("tsconfig.app.json").exists() {
        "tsconfig.app.json"
    } else {
        "tsconfig.json"
    };
    let app = if tanstack {
        "src/routes/index.tsx"
    } else {
        "src/App.tsx"
    };
    for file in [
        "src",
        "src/routes",
        "tangi",
        "package.json",
        "vite.config.ts",
        config,
        app,
        "src/review.tg",
        "src/TangiReview.tsx",
        "tangi/core.ts",
        "tangi/vite.ts",
        ".gitignore",
    ] {
        ensure!(
            !root.join(file).is_symlink(),
            "refusing to follow symlink: {file}"
        );
    }
    ensure!(
        !root.join("tangi").exists() || root.join("tangi").is_dir(),
        "expected tangi/ directory"
    );
    // Vite and TypeScript resolve extensionless imports in different orders.
    for suffix in ["", ".mjs", ".js", ".mts", ".ts", ".jsx", ".json"] {
        let sibling = root.join(format!("src/TangiReview{suffix}"));
        ensure!(
            !sibling.try_exists()? && !sibling.is_symlink(),
            "conflicting module: {}",
            sibling.display()
        );
    }
    plan.edit("package.json", |s| package(s, fresh))?;
    plan.edit("vite.config.ts", |s| bundler::integrate(s, tanstack))?;
    let manifest: Value = serde_json::from_str(&fs::read_to_string(root.join("package.json"))?)?;
    let output = manifest
        .pointer("/tangi/outDir")
        .map(|value| {
            value
                .as_str()
                .filter(|dir| !dir.trim().is_empty())
                .context("tangi.outDir must be a non-empty string")
        })
        .transpose()?
        .unwrap_or(".tangi");
    let validated_output = crate::project::configured_output(root, output)?;
    let output = validated_output
        .strip_prefix(root)?
        .to_str()
        .context("tangi.outDir must be UTF-8")?;
    plan.edit(config, |source| typescript::integrate(source, output))?;
    plan.edit(app, |s| entry::integrate(s, tanstack))?;
    plan.create("src/review.tg", REVIEW)?;
    plan.create("src/TangiReview.tsx", REVIEW_UI)?;
    // Ship the matching integration sources inside the standalone binary.
    // Vite bundles these two TS files with its config, not with the client.
    plan.create("tangi/core.ts", CORE)?;
    plan.create(
        "tangi/vite.ts",
        &VITE.replace("@tangilang/core", "./core.ts"),
    )?;
    let ignore = root.join(".gitignore");
    if ignore.try_exists()? {
        plan.edit(".gitignore", |s| {
            Ok(if s.lines().any(|l| l.trim_matches('/') == ".tangi") {
                s.to_owned()
            } else {
                format!("{s}\n.tangi/\n")
            })
        })?;
    } else {
        plan.create(".gitignore", ".tangi/\n")?;
    }
    if let Some(layout) = fresh {
        plan.create("integration.md", &project::react_guide(tanstack, layout))?;
        plan.create(
            "tangi.jsonc",
            if tanstack {
                include_str!("scaffold/project/tanstack.jsonc.in")
            } else {
                include_str!("scaffold/project/browser.jsonc.in")
            },
        )?;
    }
    Ok(())
}

impl Plan<'_> {
    fn apply(self, dry_run: bool) -> Result<()> {
        if self.writes.is_empty() {
            println!("Tangi is already configured.");
        }
        for (path, text) in self.writes {
            println!(
                "{} {}",
                if dry_run { "Would write" } else { "Writing" },
                path.display()
            );
            if !dry_run {
                if let Some(parent) = path.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::write(path, text)?;
            }
        }
        Ok(())
    }
}
