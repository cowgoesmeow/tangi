//! Bounded, non-executing source queries. Clients supply a revision, never replacement text.
use std::path::{Component, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use tangi_core::analyse::AnalysedModule;
use tangi_core::build::{ModuleInterface, PackageCompiler};
use tangi_core::checker::ErrorCode;
use tangi_core::diagnostic::{Diagnostic, Severity};
use tangi_core::parser::ast::{ConstBinding, ItemKind};
use tangi_core::suggestions::{self, Edit};

#[derive(clap::Args)]
pub(super) struct Options {
    /// Show ordered lowering operations and source ranges without executing the module
    #[arg(long, requires = "path", conflicts_with_all = ["apply", "at", "symbol"])]
    mir: bool,
    /// Restrict MIR inspection to one top-level function
    #[arg(long, requires = "mir")]
    function: Option<String>,
    /// A regular .tg file beneath the working directory
    #[arg(required_unless_present = "capabilities")]
    path: Option<PathBuf>,
    /// Zero-based UTF-8 byte in the selected expression
    #[arg(long, requires = "path", conflicts_with = "apply")]
    at: Option<usize>,
    /// Limit JSON context to one declaration and its diagnostics, without repair authority
    #[arg(long, requires_all = ["path", "json"], conflicts_with_all = ["at", "apply"])]
    symbol: Option<String>,
    /// Recompute and apply the checked edits for exactly this revision
    #[arg(long, requires = "path", value_name = "REVISION")]
    apply: Option<String>,
    /// Show the protocol without reading a project
    #[arg(long, conflicts_with = "path")]
    capabilities: bool,
    /// Emit one schema-versioned record instead of prose
    #[arg(long)]
    json: bool,
}

fn revision(path: &str, source: &str, edits: &[Edit]) -> Result<String> {
    let input = ModuleInterface::fingerprint(source.as_bytes());
    let proposal = serde_json::to_vec(&(path, input, edits))?;
    Ok(format!("{:016x}", ModuleInterface::fingerprint(&proposal)))
}

impl Options {
    pub(super) fn run(self) -> Result<()> {
        let Some(path) = self.path.as_deref() else {
            let capabilities = json!({"schema": 1, "compiler": env!("CARGO_PKG_VERSION"),
                "offsets": "utf8-bytes-half-open", "revision": "xxh3-64",
                "queries": ["declarations", "expression", "functions", "diagnostics", "edits", "mir"],
                "context": ["--symbol", "--at"], "offlineDocs": true, "impact": true,
                "apply": "one-file-checked", "executesProject": false});
            println!("{capabilities}");
            return Ok(());
        };
        ensure!(
            path.extension().is_some_and(|ext| ext == "tg")
                && path
                    .components()
                    .all(|c| matches!(c, Component::Normal(_) | Component::CurDir)),
            "expected a relative .tg path without .."
        );
        let root = std::env::current_dir()?.canonicalize()?;
        let mut file = root.clone();
        for part in path.components() {
            file.push(part);
            ensure!(
                !file.symlink_metadata()?.is_symlink(),
                "refusing symlink in source path"
            );
        }
        ensure!(file.is_file(), "expected a regular source file");
        let source = crate::read_fl_file(&file)?;
        if let Some(at) = self.at {
            ensure!(
                at < source.len() && source.is_char_boundary(at),
                "expected a UTF-8 byte boundary inside the file"
            );
        }
        let mut compiler = PackageCompiler::new(crate::source_project(&file));
        if let Some(at) = self.at {
            compiler = compiler.at_offset(at);
        }
        let relative = file
            .strip_prefix(&root)?
            .to_str()
            .context("path must be UTF-8")?
            .replace(std::path::MAIN_SEPARATOR, "/");
        if self.mir {
            let pass = compiler
                .analyse_path(&file, &source)
                .map_err(|_| anyhow::anyhow!("could not analyse {relative}; run tangi check"))?;
            ensure!(
                !pass
                    .analysed
                    .diagnostics
                    .iter()
                    .any(|d| d.severity == Severity::Error),
                "cannot lower an invalid module; run tangi check {relative}"
            );
            let body = tangi_core::mir::inspect(&pass.analysed.program, self.function.as_deref())
                .context("no such top-level function")?;
            if self.json {
                println!("{body}");
            } else {
                println!("{}", serde_json::to_string_pretty(&body)?);
            }
            return Ok(());
        }
        let mut report = Report::read(&compiler, &file, &source);
        if let Some(name) = self.symbol {
            return report.focus(&relative, &name);
        }
        let current = revision(&relative, &source, &report.edits)?;
        if let Some(requested) = &self.apply {
            ensure!(
                *requested == current,
                "stale source revision or changed proposal; inspect again"
            );
        }
        let mut applied = false;
        let mut final_revision = current;
        if self.apply.is_some() && !report.edits.is_empty() {
            let candidate = suggestions::apply(&source, &report.edits)
                .context("overlapping or stale source edits")?;
            let checked = Report::read(&compiler, &file, &candidate);
            ensure!(
                checked.clean() && checked.edits.is_empty(),
                "repair does not converge to a clean check; no changes written"
            );
            final_revision = revision(&relative, &candidate, &checked.edits)?;
            crate::fixes::replace(&file, &source, &candidate)?;
            report = checked;
            applied = true;
        } else if self.apply.is_some() && !report.clean() {
            bail!("no safe local repair; no changes written");
        }
        if self.json {
            let result = json!({"schema": 1, "compiler": env!("CARGO_PKG_VERSION"), "file": relative,
                "revision": final_revision, "applied": applied, "ok": report.clean(),
                "declarations": report.declarations, "expression": report.expression,
                "diagnostics": report.diagnostics, "edits": report.edits});
            println!("{result}");
        } else {
            report.print(&relative, &final_revision, applied);
        }
        Ok(())
    }
}

#[derive(Default)]
struct Report {
    declarations: Vec<Value>,
    expression: Value,
    diagnostics: Vec<Value>,
    edits: Vec<Edit>,
    errors: usize,
}

impl Report {
    fn clean(&self) -> bool {
        self.errors == 0
    }

    fn read(compiler: &PackageCompiler, file: &std::path::Path, source: &str) -> Self {
        let mut report = Self::default();
        let mut diagnostics = match compiler.analyse_path(file, source) {
            Ok(mut pass) => {
                compiler.validate_pass(file, source, &mut pass);
                report.symbols(&pass.analysed);
                pass.analysed.diagnostics
            }
            Err(errors) => errors,
        };
        diagnostics.sort_by(|a, b| {
            (a.span.start, a.span.end, &a.code, &a.message).cmp(&(
                b.span.start,
                b.span.end,
                &b.code,
                &b.message,
            ))
        });
        for diagnostic in diagnostics {
            report.diagnostic(source, &diagnostic);
        }
        report.edits.sort_by_key(|edit| (edit.start, edit.end));
        report.edits.dedup();
        report
    }

    fn symbols(&mut self, module: &AnalysedModule) {
        for item in &module.program.items {
            let (name, kind, exported) = match &item.kind {
                ItemKind::Function(f) => (&f.name, "function", f.exported),
                ItemKind::TypeDecl(t) => (&t.name, "type", t.exported),
                ItemKind::Const(c) => {
                    let ConstBinding::Name(name) = &c.binding else {
                        continue;
                    };
                    (name, "value", c.exported)
                }
                _ => continue,
            };
            let mut uses = module.references.find_references(item.span).to_vec();
            let signature = module.name_type_map.get(name).map(ToString::to_string);
            uses.sort_by_key(|span| (span.start, span.end));
            self.declarations
                .push(json!({"name": name, "kind": kind, "exported": exported,
                "span": item.span, "type": signature, "uses": uses}));
        }
        if let Some(query) = &module.expression {
            self.expression = json!({"span": query.span, "actual": query.actual.to_string(),
                "expected": query.expected.as_ref().map(ToString::to_string), "functions": query.functions,
                "definition": module.references.definition_at(query.span)});
        }
    }

    fn diagnostic(&mut self, source: &str, d: &Diagnostic) {
        let cause = d.code.as_deref().and_then(ErrorCode::explain);
        let index = self.declarations.partition_point(|item| {
            item["span"]["start"]
                .as_u64()
                .is_some_and(|start| start <= d.span.start as u64)
        });
        let owner = self.declarations[..index].last().filter(|item| {
            item["span"]["end"]
                .as_u64()
                .is_some_and(|end| end >= d.span.end as u64)
        });
        self.diagnostics.push(
            json!({"code": d.code, "severity": d.severity, "message": d.message,
            "span": d.span, "label": d.label, "help": d.help, "cause": cause,
            "declaration": owner.map(|item| &item["name"])}),
        );
        if d.severity != Severity::Error {
            return;
        }
        self.errors += 1;
        // Missing identifiers need project-wide import disambiguation (check --fix).
        if suggestions::undefined_name(source, d.span, &d.message).is_some() {
            return;
        }
        let message = d.help.as_ref().map_or_else(
            || d.message.clone(),
            |help| format!("{}\nhelp: {help}", d.message),
        );
        if let Some(edit) = suggestions::suggest(source, d.span, &message, &[]).and_then(|s| s.edit)
        {
            self.edits.push(edit);
        }
    }

    fn focus(&self, file: &str, name: &str) -> Result<()> {
        let mut matches = self.declarations.iter().filter(|d| d["name"] == name);
        let declaration = matches.next().context("unknown top-level declaration")?;
        ensure!(matches.next().is_none(), "ambiguous declaration");
        let diagnostics: Vec<_> = self
            .diagnostics
            .iter()
            .filter(|d| d["declaration"] == name)
            .take(8)
            .collect();
        let uses = declaration["uses"]
            .as_array()
            .context("missing reference list")?;
        let result = json!({"schema":1,"compiler":env!("CARGO_PKG_VERSION"),"file":file,
            "ok":self.clean(),"name":name,"type":declaration["type"],"span":declaration["span"],
            "kind":declaration["kind"],"exported":declaration["exported"],
            "uses":&uses[..uses.len().min(16)],"useCount":uses.len(),
            "diagnostics":diagnostics,"fileDiagnosticCount":self.diagnostics.len()});
        println!("{result}");
        Ok(())
    }

    fn print(&self, file: &str, revision: &str, applied: bool) {
        println!(
            "{file} @ {revision}{}",
            if applied { " (repaired)" } else { "" }
        );
        for item in &self.declarations {
            println!(
                "{} {}: {}",
                item["kind"].as_str().unwrap_or_default(),
                item["name"].as_str().unwrap_or_default(),
                item["type"].as_str().unwrap_or("—")
            );
        }
        if let Some(actual) = self.expression["actual"].as_str() {
            println!(
                "Found {actual}; expected {}",
                self.expression["expected"]
                    .as_str()
                    .unwrap_or("unconstrained")
            );
            if let Some(functions) = self.expression["functions"].as_object() {
                for (name, ty) in functions {
                    println!("  {name}: {}", ty.as_str().unwrap_or_default());
                }
            }
        }
        for diagnostic in &self.diagnostics {
            println!(
                "{}:{}: {}",
                file,
                diagnostic["span"]["line"],
                diagnostic["message"].as_str().unwrap_or_default()
            );
        }
        for edit in &self.edits {
            println!(
                "{}..{}: {:?} -> {:?}",
                edit.start, edit.end, edit.expected, edit.replacement
            );
        }
    }
}
