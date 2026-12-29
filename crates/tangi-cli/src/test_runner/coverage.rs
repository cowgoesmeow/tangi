use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use oxc_allocator::Allocator;
use oxc_ast::ast::{Declaration, Statement};
use oxc_span::SourceType;
use serde_json::json;
use tangi_core::parser::Parser;
use tangi_core::parser::ast::ItemKind;

// Probe only named top-level Tangi functions, never generated helpers, host code
// or foreign modules. The normal build and its source maps stay untouched.
pub(crate) fn instrument(
    sources: &mut BTreeMap<PathBuf, String>,
    originals: &BTreeMap<PathBuf, PathBuf>,
) -> Result<()> {
    let mut helper = String::from("__tangi_coverage.mjs");
    while sources.contains_key(Path::new(&helper)) {
        helper.insert(0, '_');
    }
    for (path, file) in originals {
        if file.extension().is_none_or(|e| e != "tg") {
            continue;
        }
        let js;
        let path = if sources.contains_key(path) {
            path
        } else {
            js = path.with_extension("js");
            &js
        };
        let code = sources
            .get_mut(path)
            .context("missing emitted Tangi module")?;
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
        let mut binding = String::from("__tangiCounters");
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
        "export const counters = globalThis[Symbol.for('tangi.coverage')] ??= Object.create(null);"
            .into(),
    );
    Ok(())
}

#[test]
fn foreign_siblings_do_not_contribute_to_function_coverage() -> Result<()> {
    let root = tempfile::tempdir()?;
    let file = root.path().join("math.tg");
    std::fs::write(&file, "export fn twice(x: number): number { x * 2 }")?;
    let foreign = "export function twice(x) { return x * 2; }";
    let originals = BTreeMap::from([(PathBuf::from("math.ts"), file)]);
    let mut sources = BTreeMap::from([
        (PathBuf::from("math.js"), foreign.to_owned()),
        (PathBuf::from("math.mjs"), foreign.to_owned()),
        (
            PathBuf::from("math.cjs"),
            "module.exports = function twice(x) { return x * 2; }".to_owned(),
        ),
    ]);
    instrument(&mut sources, &originals)?;
    assert_eq!(sources[Path::new("math.mjs")], foreign);
    assert!(sources[Path::new("math.cjs")].starts_with("module.exports"));
    Ok(())
}
