use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use floe_core::parser::Parser;
use floe_core::parser::ast::ItemKind;
use oxc_allocator::Allocator;
use oxc_ast::ast::{Declaration, Statement};
use oxc_span::SourceType;
use serde_json::json;

// Probe only named top-level Floe functions, never generated helpers, host code
// or foreign modules. The normal build and its source maps stay untouched.
pub(crate) fn instrument(
    sources: &mut BTreeMap<PathBuf, String>,
    originals: &BTreeMap<PathBuf, PathBuf>,
) -> Result<()> {
    let mut helper = String::from("__floe_coverage.mjs");
    while sources.contains_key(Path::new(&helper)) {
        helper.insert(0, '_');
    }
    for (path, code) in &mut *sources {
        let Some(file) = originals
            .get(path)
            .or_else(|| originals.get(&path.with_extension("ts")))
            .or_else(|| originals.get(&path.with_extension("tsx")))
            .filter(|p| p.extension().is_some_and(|e| e == "fl"))
        else {
            continue;
        };
        let source = crate::read_fl_file(file)?;
        let program = Parser::new(&source)
            .parse_program()
            .map_err(|_| anyhow::anyhow!("cannot instrument {}", file.display()))?;
        let names: BTreeMap<_, _> = program
            .items
            .iter()
            .filter_map(|item| {
                if let ItemKind::Function(function) = &item.kind {
                    Some((
                        function.name.as_str(),
                        super::source_location(&source, item.span.start).0,
                    ))
                } else {
                    None
                }
            })
            .collect();
        if names.is_empty() {
            continue;
        }
        let name = super::slash(file);
        let mut binding = String::from("__floeCounters");
        while code.contains(&binding) {
            binding.push('_');
        }
        let allocator = Allocator::default();
        let ty = SourceType::from_path(path).context("invalid test module extension")?;
        let parsed = oxc_parser::Parser::new(&allocator, code, ty).parse();
        ensure!(parsed.errors.is_empty(), "cannot instrument {name}");
        let mut probes = Vec::new();
        for statement in &parsed.program.body {
            let function = match statement {
                Statement::FunctionDeclaration(function) => function,
                Statement::ExportNamedDeclaration(export) => {
                    let Some(Declaration::FunctionDeclaration(function)) = &export.declaration
                    else {
                        continue;
                    };
                    function
                }
                _ => continue,
            };
            let (Some(id), Some(body)) = (&function.id, &function.body) else {
                continue;
            };
            let Some(line) = names.get(id.name.as_str()) else {
                continue;
            };
            let key = json!(json!([name, id.name.as_str(), line]).to_string());
            let counter = format!("{binding}[{key}]");
            probes.push((body.span.start as usize + 1, counter));
        }
        if probes.is_empty() {
            continue;
        }
        let prefix = "../".repeat(path.components().count().saturating_sub(1));
        let mut output = format!("import {{ counters as {binding} }} from './{prefix}{helper}';");
        for (_, counter) in &probes {
            output.push_str(&format!("{counter} ??= 0;"));
        }
        let mut start = 0;
        for (offset, counter) in probes {
            output.push_str(&code[start..offset]);
            output.push_str(&format!("{counter} = ({counter} ?? 0) + 1;"));
            start = offset;
        }
        output.push_str(&code[start..]);
        *code = output;
    }
    // Keep global lookups outside the user's lexical scopes, including cycles.
    sources.insert(
        helper.into(),
        "export const counters = globalThis[Symbol.for('floe.coverage')] ??= Object.create(null);"
            .into(),
    );
    Ok(())
}
