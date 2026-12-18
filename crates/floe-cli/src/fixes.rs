use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use floe_core::build::PackageCompiler;
use floe_core::diagnostic::{Diagnostic, Severity};
use floe_core::parser::Parser;
use floe_core::suggestions;

use crate::{Project, read_fl_file, report_diagnostics, test_runner};

fn errors(diagnostics: &[Diagnostic]) -> bool {
    diagnostics.iter().any(|d| d.severity == Severity::Error)
}

pub(super) fn check(
    path: Option<std::path::PathBuf>,
    watch: bool,
    fix: bool,
    dry_run: bool,
) -> Result<()> {
    let project = Project::resolve(path, None, None)?;
    if watch {
        crate::watch::run(&project, &crate::watch::Mode::Check)
    } else if fix {
        run(&project, dry_run)
    } else {
        crate::cmd_check(&project, None, true)
    }
}

type Snapshot = (PathBuf, String, Vec<String>, Vec<Diagnostic>);
type Plan<'a> = (&'a PathBuf, &'a String, String);

fn capture(project: &Project) -> Result<Vec<Snapshot>> {
    let files = test_runner::discover(project)?;
    // Validate every discovered source before analysis can follow its imports.
    for file in &files {
        if !std::fs::symlink_metadata(file)?.file_type().is_file() {
            bail!("refusing non-regular source {}", file.display());
        }
    }
    // Capture all candidate modules once; never search dependencies or install anything.
    files
        .iter()
        .map(|file| {
            let source = read_fl_file(file)?;
            let file = file.canonicalize()?;
            let compiler = PackageCompiler::new(floe_core::find_project_dir(&file));
            let (exports, diagnostics) = match compiler.analyse_path(&file, &source) {
                Ok(pass) => (
                    suggestions::value_exports(
                        &pass.analysed.program,
                        &pass.analysed.resolved_imports,
                    ),
                    pass.analysed.diagnostics,
                ),
                Err(diagnostics) => (Vec::new(), diagnostics),
            };
            Ok((file, source, exports, diagnostics))
        })
        .collect()
}

fn imports_for(file: &Path, name: &str, snapshots: &[Snapshot]) -> Vec<String> {
    let mut imports: Vec<_> = snapshots
        .iter()
        .filter(|(target, _, names, _)| {
            target != file
                && names.iter().any(|export| export == name)
                && !floe_core::build::package_compiler::is_test_module(target)
        })
        .filter_map(|(target, _, _, _)| suggestions::relative_import_path(file.parent()?, target))
        .collect();
    imports.sort();
    imports.dedup();
    imports
}

fn corrections(
    file: &Path,
    source: &str,
    diagnostics: &[Diagnostic],
    snapshots: &[Snapshot],
) -> Vec<suggestions::Edit> {
    let import_choices: std::collections::HashSet<_> = diagnostics
        .iter()
        .filter(|diagnostic| {
            diagnostic
                .help
                .as_deref()
                .is_some_and(suggestions::has_spelling_choice)
        })
        .filter_map(|diagnostic| {
            suggestions::undefined_name(source, diagnostic.span, &diagnostic.message)
        })
        .collect();
    let mut edits = Vec::new();
    for diagnostic in diagnostics {
        let name = source
            .get(diagnostic.span.start..diagnostic.span.end)
            .unwrap_or_default();
        let imports = imports_for(file, name, snapshots);
        if !imports.is_empty()
            && import_choices.contains(name)
            && !diagnostic
                .help
                .as_deref()
                .is_some_and(suggestions::has_spelling_choice)
        {
            eprintln!(
                "{}:{}: Choose spelling or import for `{name}`: a module-wide import would resolve an occurrence requiring an explicit choice",
                file.display(),
                diagnostic.span.line
            );
            continue;
        }
        let message = diagnostic.help.as_ref().map_or_else(
            || diagnostic.message.clone(),
            |help| format!("{}\nhelp: {help}", diagnostic.message),
        );
        if let Some(suggestion) = suggestions::suggest(source, diagnostic.span, &message, &imports)
        {
            if let Some(edit) = suggestion.edit {
                println!(
                    "{}:{}: {}",
                    file.display(),
                    diagnostic.span.line,
                    suggestion.title
                );
                println!("  {:?} -> {:?}", edit.expected, edit.replacement);
                edits.push(edit);
            } else if let Some(reason) = suggestion.reason {
                eprintln!(
                    "{}:{}: {}: {reason}",
                    file.display(),
                    diagnostic.span.line,
                    suggestion.title
                );
            }
        }
    }
    edits.sort_by_key(|edit| (edit.start, edit.end));
    edits.dedup();
    edits
}

pub(super) fn run(project: &Project, dry_run: bool) -> Result<()> {
    let snapshots = capture(project)?;
    let mut failed = 0;
    let mut plans = Vec::new();
    for (file, source, _, diagnostics) in &snapshots {
        if floe_core::environment::is_config_file(file) {
            crate::validate_config_file(file)?;
            continue;
        }
        let root = floe_core::find_project_dir(file.parent().context("source has no parent")?);
        let edits = corrections(file, source, diagnostics, &snapshots);
        let candidate = (!edits.is_empty())
            .then(|| suggestions::apply(source, &edits))
            .flatten();
        let Some(candidate) = candidate else {
            failed += usize::from(report_diagnostics(
                &file.to_string_lossy(),
                source,
                diagnostics,
            ));
            continue;
        };
        // A correction must leave a genuinely checked module, not merely remove
        // the original diagnostic while introducing a different error.
        let checked = PackageCompiler::new(root).check_file(file, &candidate);
        if errors(&checked) {
            eprintln!(
                "{}: corrections withheld: proposed module still has errors",
                file.display()
            );
            report_diagnostics(&file.to_string_lossy(), source, diagnostics);
            failed += 1;
            continue;
        }
        report_diagnostics(&file.to_string_lossy(), &candidate, &checked);
        plans.push((file, source, candidate));
    }
    if !plans.is_empty() {
        validate_plan(&snapshots, &plans)?;
    }
    if !dry_run && !plans.is_empty() {
        for (path, expected, _, _) in &snapshots {
            if std::fs::read_to_string(path)? != *expected {
                bail!(
                    "{} changed during fix preview; rerun check --fix",
                    path.display()
                );
            }
        }
        for (path, expected, replacement) in plans {
            replace(path, expected, &replacement)?;
        }
    }
    if failed != 0 {
        bail!("{failed} file(s) require manual corrections");
    }
    Ok(())
}

fn validate_plan(snapshots: &[Snapshot], plans: &[Plan<'_>]) -> Result<()> {
    let mut overlays: std::collections::HashMap<&Path, &str> = snapshots
        .iter()
        .map(|(path, source, _, _)| (path.as_path(), source.as_str()))
        .collect();
    for (path, _, proposed) in plans {
        overlays.insert(path.as_path(), proposed);
    }
    for (file, _, _, baseline) in snapshots {
        if floe_core::environment::is_config_file(file) {
            continue;
        }
        let source = overlays[file.as_path()];
        let checked = check_overlay(file, source, &overlays);
        let planned = plans.iter().any(|(path, _, _)| *path == file);
        if checked.iter().any(|diagnostic| {
            diagnostic.severity == Severity::Error && (planned || !baseline.contains(diagnostic))
        }) {
            report_diagnostics(&file.to_string_lossy(), source, &checked);
            bail!("combined correction plan is invalid; no files were changed");
        }
    }
    Ok(())
}

fn check_overlay(
    file: &Path,
    source: &str,
    overlays: &std::collections::HashMap<&Path, &str>,
) -> Vec<Diagnostic> {
    let program = match Parser::new(source).parse_program() {
        Ok(program) => program,
        Err(errors) => return floe_core::diagnostic::from_parse_errors(&errors),
    };
    let compiler = PackageCompiler::new(floe_core::find_project_dir(file));
    compiler
        .analyse_editor(file, source, program, |path| overlays.get(path).copied())
        .0
        .analysed
        .diagnostics
}

fn replace(path: &Path, expected: &str, replacement: &str) -> Result<()> {
    let metadata = std::fs::symlink_metadata(path)?;
    if !metadata.file_type().is_file() {
        bail!("refusing to replace non-regular source {}", path.display());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.nlink() != 1 {
            bail!(
                "refusing to replace multiply linked source {}",
                path.display()
            );
        }
    }
    let mut staged =
        tempfile::NamedTempFile::new_in(path.parent().context("source has no parent")?)?;
    staged.as_file().set_permissions(metadata.permissions())?;
    staged.write_all(replacement.as_bytes())?;
    staged.as_file().sync_all()?;
    if std::fs::read_to_string(path)? != expected {
        bail!(
            "{} changed during correction; rerun check --fix",
            path.display()
        );
    }
    staged.persist(path).map_err(|error| error.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_replacement_preserves_newer_source() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("main.fl");
        std::fs::write(&path, "let newer = 2\n").unwrap();
        assert!(replace(&path, "let old = 1\n", "let fixed = 1\n").is_err());
        assert_eq!(std::fs::read_to_string(path).unwrap(), "let newer = 2\n");
    }

    #[cfg(unix)]
    #[test]
    fn replacement_preserves_permissions_and_refuses_hardlinks() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("main.fl");
        std::fs::write(&path, "let old = 1\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
        replace(&path, "let old = 1\n", "let fixed = 1\n").unwrap();
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o640
        );
        let alias = root.path().join("alias.fl");
        std::fs::hard_link(&path, &alias).unwrap();
        assert!(replace(&path, "let fixed = 1\n", "let changed = 2\n").is_err());
        assert_eq!(std::fs::read_to_string(alias).unwrap(), "let fixed = 1\n");
    }
}
