use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use tangi_core::build::PackageCompiler;
use tangi_core::diagnostic::{Diagnostic, Severity};
use tangi_core::parser::Parser;
use tangi_core::suggestions;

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
            let compiler = PackageCompiler::new(tangi_core::find_project_dir(&file));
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
                && !tangi_core::build::package_compiler::is_test_module(target)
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

/// Recover old declaration heads first. The CST then distinguishes lambda
/// arrows from match arms and function types, even with nested parameters.
fn migrate_declarations(source: &str) -> Option<String> {
    use tangi_core::cst::CstParser;
    use tangi_core::lexer::{Lexer, token::TokenKind};
    use tangi_core::syntax::SyntaxKind as K;

    let mut tokens = Lexer::new(source).tokenize_with_trivia();
    let mut legacy_functions = false;
    for i in 0..tokens.len() {
        if tokens[i].kind != TokenKind::Let {
            continue;
        }
        let mut next = tokens[i + 1..].iter().filter(|t| !t.kind.is_trivia());
        if next.next().is_some_and(|t| t.kind.can_bind())
            && next
                .next()
                .is_some_and(|t| matches!(t.kind, TokenKind::LeftParen | TokenKind::LessThan))
        {
            legacy_functions = true;
            tokens[i].kind = TokenKind::Fn;
        }
    }
    let root = CstParser::new(source, tokens).parse().syntax();
    let has_assignment = root.descendants().any(|node| node.kind() == K::ASSIGNMENT);
    let mut edits = Vec::new();
    for node in root.descendants() {
        let expression_body = (node.kind() == K::FUNCTION_DECL)
            .then(|| node.children().find(|c| c.kind() == K::EXPR_ITEM))
            .flatten();
        if let Some(body) = &expression_body {
            // Trailing trivia belongs after the closing brace, including line comments.
            let mut last = body.last_token()?;
            while last.kind().is_trivia() {
                last = last.prev_token()?;
            }
            let end = usize::from(last.text_range().end());
            edits.push(suggestions::Edit {
                start: end,
                end,
                expected: String::new(),
                replacement: " }".into(),
            });
        }
        for token in node
            .children_with_tokens()
            .filter_map(|child| child.into_token())
        {
            let replacement = match (node.kind(), token.kind()) {
                (K::FUNCTION_DECL, K::KW_FN) if token.text() == "let" => "fn",
                (K::FUNCTION_DECL, K::THIN_ARROW) => ":",
                (K::FUNCTION_DECL, K::EQUAL) if expression_body.is_some() => {
                    if source[usize::from(token.text_range().end())..]
                        .starts_with(char::is_whitespace)
                    {
                        " {"
                    } else {
                        " { "
                    }
                }
                (K::FUNCTION_DECL, K::EQUAL) => "",
                (K::ARROW_EXPR, K::THIN_ARROW) => "=>",
                (K::CONST_DECL, K::KW_LET)
                    if (legacy_functions && !has_assignment)
                        || node
                            .parent()
                            .and_then(|item| item.parent())
                            .is_some_and(|p| matches!(p.kind(), K::PROGRAM | K::TEST_BLOCK)) =>
                {
                    "const"
                }
                _ => continue,
            };
            let range = token.text_range();
            let mut start = usize::from(range.start());
            let end = usize::from(range.end());
            if matches!(token.kind(), K::THIN_ARROW | K::EQUAL) && node.kind() == K::FUNCTION_DECL {
                start = source[..start].trim_end_matches([' ', '\t']).len();
            }
            edits.push(suggestions::Edit {
                start,
                end,
                expected: source[start..end].to_owned(),
                replacement: replacement.to_owned(),
            });
        }
    }
    if edits.is_empty() {
        return None;
    }
    edits.sort_by_key(|edit| edit.start);
    suggestions::apply(source, &edits)
}

pub(super) fn run(project: &Project, dry_run: bool) -> Result<()> {
    let snapshots = capture(project)?;
    let mut failed = 0;
    let mut plans = Vec::new();
    for (file, source, _, diagnostics) in &snapshots {
        if tangi_core::environment::is_config_file(file) {
            crate::validate_config_file(file)?;
            continue;
        }
        if errors(diagnostics)
            && let Some(candidate) = migrate_declarations(source)
        {
            println!("{}: migrate declarations and lambdas", file.display());
            // Validate together so imports see the migrated dependency, not its old syntax.
            plans.push((file, source, candidate));
            continue;
        }
        let root = tangi_core::find_project_dir(file.parent().context("source has no parent")?);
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
        // Other files may be fixed in the same plan. Check generated dependencies
        // only after their proposed sources are visible in the combined overlay.
        let checked = match PackageCompiler::new(root).analyse_path(file, &candidate) {
            Ok(pass) => pass.analysed.diagnostics,
            Err(errors) => errors,
        };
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
    let return_fix = snapshots.iter().any(|(path, _, _, diagnostics)| {
        plans.iter().any(|(planned, _, _)| *planned == path)
            && diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code.as_deref() == Some("W012"))
    });
    let originals = return_fix.then(|| overlays.clone());
    for (path, _, proposed) in plans {
        overlays.insert(path.as_path(), proposed);
    }
    for (file, _, _, baseline) in snapshots {
        if tangi_core::environment::is_config_file(file) {
            continue;
        }
        let source = overlays[file.as_path()];
        let analysed = check_overlay(file, source, &overlays);
        let checked = &analysed.diagnostics;
        let planned = plans.iter().any(|(path, _, _)| *path == file);
        if checked.iter().any(|diagnostic| {
            diagnostic.severity == Severity::Error && (planned || !baseline.contains(diagnostic))
        }) {
            report_diagnostics(&file.to_string_lossy(), source, &checked);
            bail!("combined correction plan is invalid; no files were changed");
        }
        if return_fix
            && !baseline.iter().any(|diagnostic| {
                diagnostic.severity == Severity::Error
                    && !diagnostic
                        .code
                        .as_deref()
                        .is_some_and(|code| code.starts_with('W'))
            })
        {
            let originals = originals
                .as_ref()
                .expect("return plan has original overlays");
            let original = check_overlay(file, originals[file.as_path()], originals);
            if tangi_core::checker::return_fix_semantics(&original.program)
                != tangi_core::checker::return_fix_semantics(&analysed.program)
            {
                bail!(
                    "{}: return annotations change checked expression types or overloads in the combined overlay; no files were changed",
                    file.display()
                );
            }
        }
    }
    Ok(())
}

fn check_overlay(
    file: &Path,
    source: &str,
    overlays: &std::collections::HashMap<&Path, &str>,
) -> tangi_core::analyse::AnalysedModule {
    let program = match Parser::new(source).parse_program() {
        Ok(program) => program,
        Err(_) => return tangi_core::analyse::analyse_module(source, Default::default()),
    };
    let compiler = PackageCompiler::new(tangi_core::find_project_dir(file));
    let overlay = |path: &Path| overlays.get(path).copied();
    let (mut pass, _) = compiler.analyse_editor(file, source, program, overlay);
    compiler.validate_overlay(file, source, &mut pass, overlay);
    pass.analysed
}

pub(super) fn replace(path: &Path, expected: &str, replacement: &str) -> Result<()> {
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
        let path = root.path().join("main.tg");
        std::fs::write(&path, "const newer = 2\n").unwrap();
        assert!(replace(&path, "const old = 1\n", "const fixed = 1\n").is_err());
        assert_eq!(std::fs::read_to_string(path).unwrap(), "const newer = 2\n");
    }

    #[cfg(unix)]
    #[test]
    fn replacement_preserves_permissions_and_refuses_hardlinks() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("main.tg");
        std::fs::write(&path, "const old = 1\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
        replace(&path, "const old = 1\n", "const fixed = 1\n").unwrap();
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o640
        );
        let alias = root.path().join("alias.tg");
        std::fs::hard_link(&path, &alias).unwrap();
        assert!(replace(&path, "const fixed = 1\n", "const changed = 2\n").is_err());
        assert_eq!(std::fs::read_to_string(alias).unwrap(), "const fixed = 1\n");
    }
}
