//! Compose framework and build-tool edits in a single preflighted plan.
use std::fs;
use std::path::Path;

use anyhow::{Context, Result, ensure};

use super::{CORE, Framework, Plan, VITE, bundler, integrate};

const BUN: &str = include_str!("../../../../integrations/bun-plugin/src/index.ts");
const ESBUILD: &str = include_str!("../../../../integrations/esbuild-plugin/src/index.ts");
const ROLLDOWN: &str = include_str!("../../../../integrations/rolldown-plugin/src/index.ts");

#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub(crate) enum Target {
    React,
    Tanstack,
    /// Register .fl imports with bun --preload ./floe/preload.ts
    #[value(alias = "bun-runtime")]
    Bun,
    /// Bundle an entry with bun floe/bun-build.ts [entry]
    BunBuild,
    Vite,
    Tsdown,
    Bunup,
    /// Bundle an entry with bun floe/esbuild-build.ts [entry]
    Esbuild,
}

pub(crate) fn add(targets: &[Target], dry_run: bool) -> Result<()> {
    let root = Path::new(".");
    let has = |target| targets.contains(&target);
    ensure!(
        !(has(Target::React) && has(Target::Tanstack)),
        "choose one React starter"
    );
    let mut plan = Plan {
        root,
        writes: Vec::new(),
    };
    let starter = has(Target::React) || has(Target::Tanstack);
    if starter {
        let framework = if has(Target::React) {
            Framework::React
        } else {
            Framework::Tanstack
        };
        integrate(&mut plan, framework, None)?;
    } else {
        let package =
            fs::read_to_string("package.json").context("run floe add in a package directory")?;
        serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(&package)
            .context("invalid package.json")?;
        let dir = root.join("floe");
        ensure!(
            !dir.is_symlink() && (!dir.exists() || dir.is_dir()),
            "expected a regular floe/ directory"
        );
        plan.create("floe/core.ts", CORE)?;
    }
    if has(Target::Bun) || has(Target::BunBuild) || has(Target::Bunup) {
        plugin(&mut plan, "bun", BUN)?;
    }
    if has(Target::Bun) {
        plan.create(
            "floe/preload.ts",
            "import floe from './bun.ts';\nBun.plugin(floe());\n",
        )?;
    }
    if has(Target::BunBuild) {
        plan.create("floe/bun-build.ts", include_str!("tools/bun-build.ts"))?;
    }
    if has(Target::Esbuild) {
        plugin(&mut plan, "esbuild", ESBUILD)?;
        plan.create(
            "floe/esbuild-build.ts",
            include_str!("tools/esbuild-build.ts"),
        )?;
    }
    if has(Target::Vite) && !starter {
        plugin(&mut plan, "vite", VITE)?;
        config(
            &mut plan,
            "vite",
            "vite",
            "build: { outDir: 'dist/vite', sourcemap: true }",
        )?;
    }
    if has(Target::Tsdown) {
        plugin(&mut plan, "rolldown", ROLLDOWN)?;
        config(
            &mut plan,
            "tsdown",
            "rolldown",
            "entry: ['src/index.fl'], outDir: 'dist/tsdown', clean: false, dts: false, sourcemap: true",
        )?;
    }
    if has(Target::Bunup) {
        config(
            &mut plan,
            "bunup",
            "bun",
            "entry: ['src/index.fl'], outDir: 'dist/bunup', clean: false, dts: false, sourcemap: 'linked'",
        )?;
    }
    plan.apply(dry_run)
}

fn plugin(plan: &mut Plan<'_>, name: &str, source: &str) -> Result<()> {
    plan.create(
        &format!("floe/{name}.ts"),
        &source.replace("@floeorg/core", "./core.ts"),
    )
}

fn config(plan: &mut Plan<'_>, tool: &str, adapter: &str, defaults: &str) -> Result<()> {
    let module = format!("./floe/{adapter}.ts");
    let mut existing = None;
    for extension in ["ts", "mts", "js", "mjs", "cts", "cjs"] {
        let path = format!("{tool}.config.{extension}");
        let file = plan.root.join(&path);
        ensure!(!file.is_symlink(), "refusing to follow symlink: {path}");
        if file.try_exists()? {
            ensure!(existing.is_none(), "multiple {tool} configurations");
            ensure!(
                !matches!(extension, "cts" | "cjs"),
                "expected an ESM configuration: {path}"
            );
            existing = Some(path);
        }
    }
    if let Some(path) = existing {
        plan.edit(&path, |source| {
            bundler::install(source, tool, &module, None)
        })
    } else {
        let source = format!(
            "import {{ defineConfig }} from '{tool}'\n\nexport default defineConfig({{ {defaults} }})\n"
        );
        plan.create(
            &format!("{tool}.config.ts"),
            &bundler::install(&source, tool, &module, None)?,
        )
    }
}
