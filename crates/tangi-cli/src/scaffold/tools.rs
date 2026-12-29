//! Compose framework and build-tool edits in a single preflighted plan.
use std::fs;
use std::path::Path;

use anyhow::{Context, Result, ensure};

use serde_json::Value;

use super::{CORE, Framework, Plan, VITE, bundler, integrate};
use crate::project::Project;

const BUN: &str = include_str!("../../../../integrations/bun-plugin/src/index.ts");
const ESBUILD: &str = include_str!("../../../../integrations/esbuild-plugin/src/index.ts");
const ROLLDOWN: &str = include_str!("../../../../integrations/rolldown-plugin/src/index.ts");

#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub(crate) enum Target {
    /// Configure #tangi/* package imports for JS builds and watch mode
    Imports,
    React,
    Tanstack,
    /// Register .tg imports with bun --preload ./tangi/preload.ts
    #[value(alias = "bun-runtime")]
    Bun,
    /// Bundle an entry with bun tangi/bun-build.ts [entry]
    BunBuild,
    Vite,
    Tsdown,
    Bunup,
    /// Bundle an entry with bun tangi/esbuild-build.ts [entry]
    Esbuild,
    /// Add fmt:all for Tangi and JS/TS (install oxfmt separately)
    Oxfmt,
    /// Add lint:all for Tangi and JS/TS (install oxlint separately)
    Oxlint,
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
    ensure!(
        !(starter && has(Target::Imports)),
        "React and TanStack require TypeScript output for .tg imports; omit imports"
    );
    if starter {
        let framework = if has(Target::React) {
            Framework::React
        } else {
            Framework::Tanstack
        };
        integrate(&mut plan, framework, None)?;
    } else if targets
        .iter()
        .any(|t| !matches!(t, Target::Imports | Target::Oxfmt | Target::Oxlint))
    {
        let package =
            fs::read_to_string("package.json").context("run tangi add in a package directory")?;
        serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(&package)
            .context("invalid package.json")?;
        let dir = root.join("tangi");
        ensure!(
            !dir.is_symlink() && (!dir.exists() || dir.is_dir()),
            "expected a regular tangi/ directory"
        );
        plan.create("tangi/core.ts", CORE)?;
    }
    configure_manifest(&mut plan, targets)?;
    if has(Target::Bun) || has(Target::BunBuild) || has(Target::Bunup) {
        plugin(&mut plan, "bun", BUN)?;
    }
    if has(Target::Bun) {
        plan.create(
            "tangi/preload.ts",
            "import tangi from './bun.ts';\nBun.plugin(tangi());\n",
        )?;
    }
    if has(Target::BunBuild) {
        plan.create("tangi/bun-build.ts", include_str!("tools/bun-build.ts"))?;
    }
    if has(Target::Esbuild) {
        plugin(&mut plan, "esbuild", ESBUILD)?;
        plan.create(
            "tangi/esbuild-build.ts",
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
            "entry: ['src/index.tg'], outDir: 'dist/tsdown', clean: false, dts: false, sourcemap: true",
        )?;
    }
    if has(Target::Bunup) {
        config(
            &mut plan,
            "bunup",
            "bun",
            "entry: ['src/index.tg'], outDir: 'dist/bunup', clean: false, dts: false, sourcemap: 'linked'",
        )?;
    }
    plan.apply(dry_run)
}

fn configure_manifest(plan: &mut Plan<'_>, targets: &[Target]) -> Result<()> {
    let has = |target| targets.contains(&target);
    if has(Target::Imports) || has(Target::Oxfmt) || has(Target::Oxlint) {
        ensure!(
            !plan.root.join("package.json").is_symlink(),
            "refusing to follow symlink: package.json"
        );
        if has(Target::Imports) {
            let project = Project::load()?;
            if project
                .manifest
                .as_ref()
                .and_then(|pkg| pkg.pointer("/tangi/outDir"))
                .is_none()
            {
                crate::project::check_boundary(
                    &project.root,
                    &project.root.join("dist"),
                    "output",
                )?;
            }
            plan.edit("package.json", package_imports)?;
        }
        if has(Target::Oxfmt) || has(Target::Oxlint) {
            plan.edit("package.json", |source| quality_scripts(source, targets))?;
        }
    }
    Ok(())
}

/// Install a package-private mapping. Keep unrelated import conditions in
/// source order: Node takes the first matching condition.
pub(super) fn package_imports(source: &str) -> Result<String> {
    let mut pkg: Value = serde_json::from_str(source)?;
    let package = pkg.as_object_mut().context("expected a package object")?;
    ensure!(
        package.get("type").is_some_and(|kind| kind == "module"),
        "#tangi imports require an explicit `type: module` package"
    );
    ensure!(
        package
            .get("scripts")
            .and_then(|s| s.get("tangi:build"))
            .and_then(Value::as_str)
            != Some("tangi build src"),
        "keep TypeScript output for the framework starter and import .tg files directly"
    );
    let settings = package
        .entry("tangi")
        .or_insert_with(|| serde_json::json!({}));
    let settings = settings
        .as_object_mut()
        .context("cannot replace a tangi source entry with build settings")?;
    let emit = settings.entry("emit").or_insert_with(|| "js".into());
    ensure!(emit == "js", "#tangi imports require tangi.emit to be js");
    let output = settings.entry("outDir").or_insert_with(|| "dist".into());
    let dir = output.as_str().context("expected a string tangi.outDir")?;
    let dir = dir.trim_start_matches("./").trim_end_matches('/');
    ensure!(
        !dir.is_empty()
            && dir
                .split('/')
                .all(|part| !matches!(part, "" | "." | ".." | "node_modules"))
            && !dir.contains(['*', '?', '#', '%', '\\']),
        "invalid package import directory: {dir}"
    );
    let target = serde_json::json!({
        "types": format!("./{dir}/*.d.ts"),
        "default": format!("./{dir}/*.js"),
    });
    let imports = package
        .entry("imports")
        .or_insert_with(|| serde_json::json!({}));
    let imports = imports
        .as_object_mut()
        .context("expected an imports object in package.json")?;
    const KEY: &str = "#tangi/*";
    for (key, value) in imports.iter() {
        if key == KEY {
            ensure!(
                value == &target || value == &target["default"],
                "conflicting package import: {key}"
            );
        } else {
            let prefix = key
                .split_once('*')
                .map_or(key.as_str(), |(prefix, _)| prefix);
            ensure!(
                !prefix.starts_with("#tangi/")
                    && !(key.contains('*') && "#tangi/".starts_with(prefix)),
                "conflicting package import: {key}"
            );
        }
    }
    imports.entry(KEY).or_insert(target);
    let source = super::typescript::replace_field(source, "tangi", &pkg["tangi"])?;
    super::typescript::replace_field(&source, "imports", &pkg["imports"])
}

fn quality_scripts(source: &str, targets: &[Target]) -> Result<String> {
    let project = Project::load()?;
    let mut pkg: Value = serde_json::from_str(source)?;
    let scripts = pkg
        .as_object_mut()
        .context("expected a package object")?
        .entry("scripts")
        .or_insert_with(|| Value::Object(Default::default()))
        .as_object_mut()
        .context("expected scripts in package.json")?;
    let mut fmt = String::from(
        "tangi fmt && oxfmt --write --no-error-on-unmatched-pattern '**/*.{js,jsx,ts,tsx,cjs,mjs,cts,mts}'",
    );
    let mut lint = String::from(
        "tangi check && oxlint --no-error-on-unmatched-pattern . --ignore-pattern='**/*.{astro,svelte,vue,html,htm,md,mdx,tg}'",
    );
    let mut exclude = |pattern: &str| {
        fmt.push_str(&format!(" '!{pattern}'"));
        lint.push_str(&format!(" --ignore-pattern='{pattern}'"));
    };
    exclude("**/{node_modules,.tangi,dist,.output,.tanstack}/**");
    exclude("tangi/**");
    exclude("**/routeTree.gen.ts");
    // Never interpolate shell syntax or glob operators from the manifest.
    let output = project
        .output
        .strip_prefix(&project.root)?
        .to_string_lossy();
    if !matches!(output.as_ref(), ".tangi" | "dist") {
        ensure!(
            output
                .chars()
                .all(|c| c.is_alphanumeric() || " ./_-".contains(c)),
            "cannot safely represent tangi.outDir in an ignore pattern: {output}"
        );
        exclude(&format!("{output}/**"));
    }
    for (target, name, command) in [
        (Target::Oxfmt, "fmt:all", fmt),
        (Target::Oxlint, "lint:all", lint),
    ] {
        if targets.contains(&target) {
            ensure!(
                scripts.get(name).is_none_or(|value| value == &command),
                "conflicting script: {name}"
            );
            scripts.insert(name.to_owned(), Value::String(command));
        }
    }
    super::typescript::replace_field(source, "scripts", &pkg["scripts"])
}

fn plugin(plan: &mut Plan<'_>, name: &str, source: &str) -> Result<()> {
    plan.create(
        &format!("tangi/{name}.ts"),
        &source.replace("@tangilang/core", "./core.ts"),
    )
}

fn config(plan: &mut Plan<'_>, tool: &str, adapter: &str, defaults: &str) -> Result<()> {
    let module = format!("./tangi/{adapter}.ts");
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
