//! Validate generated roots together. Never publish a receipt for a source-only success.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::{AnalysePass, Diagnostic, ModuleInterface, PackageCompiler, Severity};
use crate::lexer::span::Span;

#[derive(Default)]
pub struct CheckBatch {
    sources: BTreeMap<PathBuf, String>,
    declarations: BTreeMap<PathBuf, String>,
    originals: BTreeMap<PathBuf, PathBuf>,
    dependencies: BTreeSet<PathBuf>,
    rejected: BTreeSet<PathBuf>,
    receipts: Vec<(PathBuf, ModuleInterface)>,
}

type Failures = BTreeMap<PathBuf, Vec<Diagnostic>>;

impl CheckBatch {
    fn add(&mut self, path: &Path, source: &str, pass: &mut AnalysePass) {
        if pass
            .analysed
            .diagnostics
            .iter()
            .any(|d| d.severity == Severity::Error)
        {
            self.reject(path);
            return;
        }
        self.dependencies.extend(
            pass.dep_paths
                .iter()
                // Config affects invalidation but is never a runtime module.
                .filter(|p| p.extension().is_some_and(|ext| ext == "tg"))
                .filter(|p| !crate::environment::is_config_file(p))
                .cloned(),
        );
        let (output, declaration) = pass.generate(path, source);
        pass.analysed.diagnostics.extend(output.diagnostics);
        let absolute = path
            .canonicalize()
            .unwrap_or_else(|_| crate::environment::absolute(path));
        // Project::open and SourceGraph use drive/UNC paths, not the
        // verbatim prefix returned by Windows canonicalization.
        #[cfg(windows)]
        let absolute = crate::environment::absolute(&absolute);
        let target = absolute.with_extension(if output.has_jsx { "tsx" } else { "ts" });
        if let Some(code) = declaration {
            self.declarations.insert(target.clone(), code);
        }
        self.originals.insert(target.clone(), path.to_owned());
        self.sources.insert(target, output.code);
    }

    fn reject(&mut self, path: &Path) {
        self.rejected.insert(
            path.canonicalize()
                .unwrap_or_else(|_| crate::environment::absolute(path)),
        );
    }

    #[cfg(feature = "native")]
    fn validate(&self, compiler: &PackageCompiler, failures: &mut Failures) -> Result<(), String> {
        let mut slot = compiler.validation.borrow_mut();
        let mut validate = |declarations: bool| {
            crate::interop::native::Project::validate_sources(
                &mut slot,
                &compiler.project_dir,
                self.sources.iter().map(|(path, code)| {
                    let input = if declarations {
                        self.declarations.get(path).unwrap_or(code)
                    } else {
                        code
                    };
                    (path, input.as_str())
                }),
                &self.originals,
            )
        };
        let mut problems = validate(false)?;
        if !self.declarations.is_empty() && problems.is_empty() {
            problems = validate(true)?;
        }
        for (path, mut diagnostic) in problems {
            let original = if let Some(original) = self.originals.get(&path) {
                original
            } else {
                // A host or an imported module has its own coordinates; do not
                // highlight an unrelated span in the root document.
                diagnostic.span = Span::new(0, 0, 1, 1);
                self.originals
                    .values()
                    .next()
                    .ok_or("missing validation root")?
            };
            let list = failures.entry(original.clone()).or_default();
            if !list.contains(&diagnostic) {
                list.push(diagnostic);
            }
        }
        Ok(())
    }
}

impl PackageCompiler {
    pub fn project_root(&self) -> &Path {
        &self.project_dir
    }

    pub fn validate_pass(&self, path: &Path, source: &str, pass: &mut AnalysePass) {
        self.validate_overlay(path, source, pass, |_| None);
    }

    pub fn validate_overlay<'a>(
        &self,
        path: &Path,
        source: &str,
        pass: &mut AnalysePass,
        overlay: impl Fn(&Path) -> Option<&'a str>,
    ) {
        let mut batch = CheckBatch::default();
        batch.add(path, source, pass);
        for (origin, diagnostics) in self.finish_with_overlay(batch, overlay) {
            for mut diagnostic in diagnostics {
                if origin != path {
                    diagnostic.message = format!(
                        "{}:{}:{}: {}",
                        origin.display(),
                        diagnostic.span.line,
                        diagnostic.span.column,
                        diagnostic.message
                    );
                    diagnostic.span = Span::new(0, 0, 1, 1);
                }
                pass.analysed.diagnostics.push(diagnostic);
            }
        }
    }

    /// Check native rules immediately and queue the generated module for TSRS.
    pub fn check_into(&self, path: &Path, source: &str, batch: &mut CheckBatch) -> Vec<Diagnostic> {
        if self.cache.as_ref().is_some_and(|cache| {
            self.relative_source(path)
                .is_some_and(|relative| cache.check(&relative, source))
        }) {
            return Vec::new();
        }
        let mut pass = match self.analyse_path(path, source) {
            Ok(pass) => pass,
            Err(errors) => {
                batch.reject(path);
                return errors;
            }
        };
        batch.add(path, source, &mut pass);
        if let Some(receipt) = self.receipt(path, source, &mut pass) {
            batch.receipts.push(receipt);
        }
        pass.analysed.diagnostics
    }

    pub fn finish_checks(&self, batch: CheckBatch) -> Failures {
        self.finish_with_overlay(batch, |_| None)
    }

    fn finish_with_overlay<'a>(
        &self,
        mut batch: CheckBatch,
        overlay: impl Fn(&Path) -> Option<&'a str>,
    ) -> Failures {
        let mut failures = Failures::new();
        // A single editor buffer or a cache miss may depend on unchanged
        // modules. Supply the entire closed graph, including unsaved edits.
        let mut seen: BTreeSet<_> = batch
            .originals
            .values()
            .map(|path| {
                path.canonicalize()
                    .unwrap_or_else(|_| crate::environment::absolute(path))
            })
            .collect();
        while let Some(path) = batch.dependencies.pop_first() {
            // A rejected root already has its source diagnostic. Asking the
            // generated project to load it from disk would repeat that error
            // against an unrelated consumer and could read stale output.
            if batch.rejected.contains(&path) {
                return failures;
            }
            if !seen.insert(path.clone()) {
                continue;
            }
            let disk;
            let source = if let Some(text) = overlay(&path) {
                text
            } else {
                let Ok(text) = std::fs::read_to_string(&path) else {
                    continue;
                };
                disk = text;
                &disk
            };
            let Ok(program) = crate::parser::Parser::new(source).parse_program() else {
                continue;
            };
            let mut pass = self.analyse_parsed(&path, source, program, &overlay);
            batch.add(&path, source, &mut pass);
            if pass
                .analysed
                .diagnostics
                .iter()
                .any(|d| d.severity == Severity::Error)
            {
                failures.insert(path, pass.analysed.diagnostics);
            }
        }
        if !failures.is_empty() {
            return failures;
        }
        #[cfg(feature = "native")]
        if let Some(first) = batch.originals.values().next()
            && let Err(message) = batch.validate(self, &mut failures)
        {
            failures
                .entry(first.clone())
                .or_default()
                .push(Diagnostic::error(message, Span::new(0, 0, 1, 1)).with_code("E059"));
        }
        if failures.is_empty()
            && let Some(cache) = &self.cache
        {
            for (relative, interface) in batch.receipts {
                let _ = cache.write(&relative, &interface);
            }
        }
        failures
    }
}

#[cfg(all(test, feature = "native"))]
mod tests {
    use super::{CheckBatch, PackageCompiler};

    #[test]
    fn generated_consumer_checks_report_a_broken_producer_once() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let producer = root.join("producer.tg");
        let consumer = root.join("consumer.tg");
        let broken = "export fn price(): number { \"invalid\" }";
        let user = "import { price } from \"./producer\"\nexport fn total(): number { price() }";
        std::fs::write(&producer, broken).unwrap();
        std::fs::write(&consumer, user).unwrap();
        let compiler = PackageCompiler::new(root.to_owned()).in_revision();
        let mut batch = CheckBatch::default();
        let errors = compiler.check_into(&producer, broken, &mut batch);
        assert!(errors.iter().any(|d| d.message.contains("number")));
        compiler.check_into(&consumer, user, &mut batch);
        assert!(compiler.finish_checks(batch).is_empty());
    }

    #[test]
    fn generated_consumer_checks_disk_edits_renames_and_recovery() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let host = root.join("host.ts");
        let moved = root.join("moved.ts");
        let consumer = root.join("consumer.tg");
        let compiler = PackageCompiler::new(root.to_owned()).in_revision();
        let check = |name| {
            let mut batch = CheckBatch::default();
            let target = consumer.with_extension("ts");
            batch.originals.insert(target.clone(), consumer.clone());
            batch.sources.insert(
                target,
                format!("import {{value}} from './{name}'; export const label: string = value;"),
            );
            compiler.finish_checks(batch)
        };
        let valid = "export const value = 'valid';";
        std::fs::write(&host, valid).unwrap();
        assert!(check("host").is_empty());
        std::fs::write(&host, "export const value = 123;").unwrap();
        assert_eq!(check("host")[&consumer][0].code.as_deref(), Some("TS2322"));
        std::fs::rename(&host, &moved).unwrap();
        assert_eq!(check("host")[&consumer][0].code.as_deref(), Some("TS2307"));
        std::fs::write(&moved, valid).unwrap();
        assert!(check("moved").is_empty());
        std::fs::remove_file(&moved).unwrap();
        assert_eq!(check("moved")[&consumer][0].code.as_deref(), Some("TS2307"));
        std::fs::write(&host, valid).unwrap();
        assert!(check("host").is_empty());
    }

    #[test]
    fn generated_consumer_checks_the_current_producer_and_recovers_without_disk_output() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let producer = root.join("producer.tg");
        let consumer = root.join("consumer.tg");
        let compiler = PackageCompiler::new(root.to_owned());
        let check = |value: &str| {
            let mut batch = CheckBatch::default();
            for (path, code) in [
                (&producer, format!("export const value = {value};")),
                (
                    &consumer,
                    "import {value} from './producer'; export const label: string = value;".into(),
                ),
            ] {
                batch
                    .originals
                    .insert(path.with_extension("ts"), path.clone());
                batch.sources.insert(path.with_extension("ts"), code);
            }
            compiler.finish_checks(batch)
        };
        assert!(check("'ready'").is_empty());
        assert_eq!(check("12")[&consumer][0].code.as_deref(), Some("TS2322"));
        assert!(check("'recovered'").is_empty());
        assert!(!root.join("consumer.d.ts").exists());
    }
}
