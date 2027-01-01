use std::fmt::Write;
use std::path::Path;

use anyhow::{Result, bail, ensure};
use tangi_core::analyse::AnalysedModule;
use tangi_core::checker::Type;
use tangi_core::parser::ast::{
    ItemKind, RecordEntry, TypeDef, TypedRecordField, TypedTypeDecl, type_expr_to_string,
};

pub(super) fn run(file: &Path, symbol: Option<&str>) -> Result<()> {
    let source = super::read_fl_file(file)?;
    let compiler = super::package_compiler(super::source_project(file));
    let module = match compiler.analyse_path(file, &source) {
        Ok(pass) => pass.analysed,
        Err(errors) => {
            super::report_diagnostics(&file.to_string_lossy(), &source, &errors);
            bail!("cannot expand {}", file.display());
        }
    };
    ensure!(
        !super::report_diagnostics(&file.to_string_lossy(), &source, &module.diagnostics),
        "cannot expand {}",
        file.display()
    );
    let mut output = String::new();
    let fields = std::cell::LazyCell::new(|| tangi_core::codegen::record_expander(&module));
    for item in &module.program.items {
        if let ItemKind::TypeDecl(decl) = &item.kind
            && symbol.is_none_or(|s| decl.name == s)
        {
            let expanded = match &decl.def {
                TypeDef::Record(entries)
                    if entries.iter().any(|entry| entry.as_spread().is_some()) =>
                {
                    fields(&decl.name)
                }
                _ => None,
            };
            expand(&mut output, &module, decl, &source, expanded)?;
        }
    }
    if let Some(name) = symbol {
        ensure!(!output.is_empty(), "no generated declarations for `{name}`");
    }
    print!("{output}");
    Ok(())
}

fn expand(
    out: &mut String,
    module: &AnalysedModule,
    decl: &TypedTypeDecl,
    source: &str,
    expanded: Option<Vec<TypedRecordField>>,
) -> Result<()> {
    let name = &decl.name;
    let params = if decl.type_params.is_empty() {
        String::new()
    } else {
        format!("<{}>", decl.type_params.join(", "))
    };
    let owner = format!("{name}{params}");
    if decl.attrs.brand
        && let TypeDef::Alias(input) = &decl.def
    {
        let ty = source[input.span.start..input.span.end].trim();
        let visibility = if decl.opaque {
            "// module-private\n"
        } else {
            ""
        };
        let Some(Type::Function { return_type, .. }) =
            module.name_type_map.get(name).map(AsRef::as_ref)
        else {
            bail!("missing constructor signature for `{name}`");
        };
        writeln!(out, "{visibility}fn {owner}(value: {ty}): {return_type}")?;
    }
    if !decl.opaque
        && let TypeDef::Record(entries) = &decl.def
    {
        let flattened;
        let entries = if let Some(fields) = expanded {
            flattened = fields
                .into_iter()
                .map(|field| RecordEntry::Field(Box::new(field)))
                .collect::<Vec<_>>();
            flattened.as_slice()
        } else {
            entries.as_slice()
        };
        writeln!(out, "type {name}.Input{params} = {{")?;
        let mut optional = true;
        for entry in entries {
            match entry {
                RecordEntry::Field(field) => {
                    let ty = type_expr_to_string(&field.type_ann);
                    let suffix = if field.default.is_some() || field.type_ann.is_option_field() {
                        "?"
                    } else {
                        optional = false;
                        ""
                    };
                    writeln!(out, "    {}{suffix}: {ty},", field.name)?;
                }
                RecordEntry::Spread(spread) => {
                    optional = false;
                    writeln!(out, "    ...{}.Input,", spread.type_name)?;
                }
            }
        }
        writeln!(out, "}}")?;
        let default = if optional { " = {}" } else { "" };
        writeln!(
            out,
            "fn {owner}(input: {name}.Input{params}{default}): {owner}"
        )?;
        if let Some(patch) = &decl.attrs.patch {
            for kind in ["Mutation", "Changes"] {
                writeln!(out, "type {name}.{kind}{params} = {{")?;
                for field in entries.iter().filter_map(RecordEntry::as_field) {
                    if patch
                        .only
                        .as_ref()
                        .is_some_and(|fields| !fields.contains(&field.name))
                        || patch
                            .skip
                            .as_ref()
                            .is_some_and(|fields| fields.contains(&field.name))
                    {
                        continue;
                    }
                    let ty = type_expr_to_string(&field.type_ann);
                    let ty = if kind == "Changes" {
                        format!("Change<{ty}>")
                    } else if patch.nested.contains(&field.name) {
                        format!("Mutation<{ty}>")
                    } else {
                        ty
                    };
                    writeln!(out, "    {}?: {ty},", field.name)?;
                }
                writeln!(out, "}}")?;
            }
            writeln!(
                out,
                "fn {name}.diff(self: {owner}, other: {owner}): {name}.Changes{params}\nfn {name}.patch(self: {owner}, mutation: {name}.Mutation{params}): {owner}\nfn {name}.patchWithChanges(self: {owner}, mutation: {name}.Mutation{params}): {{ value: {owner}, changes: {name}.Changes{params} }}"
            )?;
        }
    }
    if decl.attrs.eq {
        writeln!(out, "fn {name}.eq(self: {owner}, other: {owner}): boolean")?;
    }
    Ok(())
}
