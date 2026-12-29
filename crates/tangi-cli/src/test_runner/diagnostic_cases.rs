use anyhow::{Result, ensure};
use tangi_core::diagnostic::Severity;

use crate::{project::Project, read_fl_file, report_diagnostics, source_project};

pub(super) fn run(project: &Project, expected: &[String]) -> Result<()> {
    ensure!(
        !project.implicit
            && project.source.is_file()
            && project.source.extension().is_some_and(|ext| ext == "tg"),
        "--expect-error requires one explicit .tg file"
    );
    ensure!(
        expected
            .iter()
            .all(|code| code.strip_prefix('E').is_some_and(
                |digits| digits.len() == 3 && digits.bytes().all(|byte| byte.is_ascii_digit())
            )),
        "expected diagnostic codes must use the form E001"
    );
    let source = read_fl_file(&project.source)?;
    let compiler = crate::package_compiler(source_project(&project.source));
    let diagnostics = compiler.check_file(&project.source, &source);
    let mut actual: Vec<&str> = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .map(|diagnostic| diagnostic.code.as_deref().unwrap_or("<uncoded>"))
        .collect();
    let mut expected: Vec<&str> = expected.iter().map(String::as_str).collect();
    actual.sort_unstable();
    expected.sort_unstable();
    if actual != expected {
        report_diagnostics(&project.source.to_string_lossy(), &source, &diagnostics);
        anyhow::bail!(
            "diagnostic mismatch: expected [{}], got [{}]",
            expected.join(", "),
            actual.join(", ")
        );
    }
    println!(
        "{}: expected compiler errors [{}] matched (no execution)",
        project.source.display(),
        actual.join(", ")
    );
    Ok(())
}
