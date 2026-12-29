use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path};

use anyhow::{Context, Result, bail, ensure};
use globset::GlobBuilder;
use serde_json::Value;

use super::{Layout, Plan, Template};

/// Resolve the nearest workspace, not a more distant root that happens to
/// match. An ancestor symlink must not turn a member into an external write.
pub(crate) fn workspace(target: &Path) -> Result<&Path> {
    enclosing_workspace(target)?
        .context("no enclosing Bun workspace; define workspaces in the root package.json first")
}

pub(crate) fn enclosing_workspace(target: &Path) -> Result<Option<&Path>> {
    ensure!(
        !target.components().any(|c| c == Component::ParentDir),
        "use a workspace path without '..'"
    );
    for dir in target.ancestors().skip(1) {
        ensure!(
            !dir.is_symlink(),
            "symlink in workspace path: {}",
            dir.display()
        );
        let manifest = dir.join("package.json");
        let text = match fs::read_to_string(&manifest) {
            Ok(text) => text,
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => return Err(e).with_context(|| manifest.display().to_string()),
        };
        let package: Value =
            serde_json::from_str(&text).with_context(|| manifest.display().to_string())?;
        let Some(workspaces) = package.get("workspaces") else {
            continue;
        };
        let patterns = workspace_patterns(workspaces)
            .with_context(|| format!("invalid workspaces in {}", manifest.display()))?;
        let member = target.strip_prefix(dir)?;
        let mut included = false;
        for pattern in patterns {
            let (exclude, glob) = pattern?;
            if glob.is_match(member) {
                if exclude {
                    bail!("{} excludes {}", manifest.display(), member.display());
                }
                included = true;
            }
        }
        ensure!(
            included,
            "{} is not a workspace member of {}; add a matching workspaces entry first",
            member.display(),
            manifest.display()
        );
        return Ok(Some(dir));
    }
    Ok(None)
}

pub(crate) fn workspace_patterns(
    workspaces: &Value,
) -> Result<impl Iterator<Item = Result<(bool, globset::GlobMatcher)>> + '_> {
    let patterns = workspaces
        .get("packages")
        .unwrap_or(workspaces)
        .as_array()
        .context("invalid workspaces; expected an array of package patterns")?;
    Ok(patterns.iter().map(|pattern| {
        let pattern = pattern
            .as_str()
            .context("workspace patterns must be strings")?;
        let (exclude, pattern) = match pattern.strip_prefix('!') {
            Some(pattern) => (true, pattern),
            None => (false, pattern),
        };
        let glob = GlobBuilder::new(pattern.trim_start_matches("./").trim_end_matches('/'))
            .literal_separator(true)
            .build()?
            .compile_matcher();
        Ok((exclude, glob))
    }))
}

const ROOT_INSTALL: &str = "Run `bun install` at the workspace root, then return to this member. Do not create a nested lockfile. Tangi and the Tangi Vite plugin read linked sources directly; build producers for plain Node, tsc and distribution.";

pub(super) fn init(
    root: &Path,
    name: &str,
    template: Template,
    layout: Layout,
    dry_run: bool,
) -> Result<()> {
    let member = layout == Layout::Workspace;
    let (kind, setup) = match template {
        Template::Library if member => ("workspace library", ROOT_INSTALL),
        Template::Standalone if member => ("workspace app", ROOT_INSTALL),
        Template::Library => (
            "library",
            "Run `bun install` here. After building, run `bun pm pack` and install the tarball in a consumer with `bun add /path/to/package.tgz`.",
        ),
        Template::Standalone => (
            "standalone app",
            "Run `bun install` here. After building, run `bun run start` to execute the app. Deploy `package.json`, `main.mjs` and `dist/` together and run `bun main.mjs` or `node main.mjs`. For a reusable package, choose `--template library` instead.",
        ),
        Template::React | Template::Tanstack => unreachable!("framework generator"),
    };
    // Bare folder names such as domain and path resolve to Node built-ins.
    let name = &format!("@local/{name}");
    let heading = format!("# Tangi {kind}: {name}");
    if root.try_exists()? && fs::read_dir(root)?.next().is_some() {
        // Never reconcile an edited starter against defaults: even a deleted
        // sample or script may be intentional.
        ensure!(
            root.join("package.json").is_file()
                && fs::read_to_string(root.join("integration.md"))
                    .is_ok_and(|doc| doc.lines().next() == Some(&heading)),
            "{} is not an empty directory; refusing to overwrite an existing project",
            root.display()
        );
        println!("Already initialized; keeping existing files.");
        return Ok(());
    }
    let app = matches!(template, Template::Standalone);
    let mut plan = Plan {
        root,
        writes: Vec::new(),
    };
    let manifest = include_str!("project/package.json.in")
        .replace("$NAME", name)
        .replace(
            "$SOURCE",
            if member {
                "\n      \"tangi\": \"./src/index.tg\","
            } else {
                ""
            },
        )
        .replace(
            "$PRIVATE",
            if !member && matches!(template, Template::Library) {
                "false"
            } else {
                "true"
            },
        )
        .replace(
            "$START",
            if app {
                "\n    \"start\": \"node main.mjs\","
            } else {
                ""
            },
        );
    let manifest = manifest.replace(
        "$RUNTIME_TYPES",
        if app {
            ",\n    \"@types/node\": \"^22.0.0\""
        } else {
            ""
        },
    );
    plan.create("package.json", &super::tools::package_imports(&manifest)?)?;
    plan.create(
        "tangi.jsonc",
        if app {
            include_str!("project/node.jsonc.in")
        } else {
            include_str!("project/es.jsonc.in")
        },
    )?;
    plan.create("tsconfig.json", include_str!("project/tsconfig.json.in"))?;
    plan.create(".gitignore", "node_modules/\n.tangi/\ndist/\n*.tgz\n")?;
    plan.create("src/index.tg", include_str!("project/index.tg"))?;
    plan.create(
        "test/consumer.ts",
        &include_str!("project/consumer.ts.in").replace("$NAME", name),
    )?;
    if app {
        plan.create(
            "main.mjs",
            "import { greet } from '#tangi/index';\nconsole.log(greet('Tangi').message);\n",
        )?;
    }
    let guide = include_str!("project/integration.md.in")
        .replace("$HEADING", &heading)
        .replace("$SETUP", setup)
        .replace("$NAME", name)
        .replace("$INTEROP", include_str!("project/interop.md.in"));
    plan.create("integration.md", &guide)?;
    plan.apply(dry_run)?;
    if !dry_run {
        println!("Created {}. {setup}", root.display());
    }
    Ok(())
}

pub(super) fn react_guide(tanstack: bool, layout: Layout) -> String {
    let install = match layout {
        Layout::Workspace => ROOT_INSTALL,
        Layout::Independent => "Bun installed the dependencies.",
    };
    let (entry, check) = if tanstack {
        ("src/routes/index.tsx", "bun x tsc --noEmit")
    } else {
        ("src/App.tsx", "bun x tsc -b")
    };
    format!(
        "# Tangi in React 19\n\n{install} Run `bun run dev` and try the publishing workflow in `{entry}`. `src/TangiReview.tsx` owns React hooks, events and markup. `src/review.tg` owns typed state transitions, exhaustive ADT matching and checklist transformations. Complete the checklist, submit for review, publish, then reset the draft. Keep `tangi` on PATH.\n\nRun `bun run tangi:fmt`, `bun run tangi:check`, `bun run build` and `{check}` to test changes. Build before type-checking so generated declarations and routes exist. Use `bun run tangi:build` to refresh declarations while developing. Add a state or action in Tangi and update every match; TypeScript consumers use exported action factories and generated declarations without handwritten duplicate types.\n\n{}",
        include_str!("project/interop.md.in")
    )
}
