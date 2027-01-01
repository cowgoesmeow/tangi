//! Validate runtime class relationships with the native TypeScript checker.
//! Constructor overloads, abstract requirements and foreign brands stay native.
use std::collections::HashMap;
use std::path::Path;

use oxc_ast::ast::{Declaration, MethodDefinitionKind, Statement};

use super::TsrsResolver;
use crate::diagnostic::Diagnostic;
use crate::lexer::span::Span;
use crate::parser::ast::{ItemKind, TypedProgram};
use crate::resolve::ResolvedImports;

impl TsrsResolver {
    pub(crate) fn check_class_contracts(
        &mut self,
        dir: &Path,
        program: &TypedProgram,
        imports: &HashMap<String, ResolvedImports>,
    ) -> Result<Vec<Diagnostic>, String> {
        let declarations: HashMap<_, _> = program
            .items
            .iter()
            .filter_map(|item| match &item.kind {
                ItemKind::TypeDecl(decl)
                    if decl
                        .attrs
                        .class
                        .as_ref()
                        .is_some_and(|base| !base.is_empty())
                        || !decl.attrs.satisfies.is_empty() =>
                {
                    Some((decl.name.as_str(), (decl, item.span)))
                }
                _ => None,
            })
            .collect();
        if declarations.is_empty() {
            return Ok(Vec::new());
        }
        let output = crate::codegen::Codegen::with_imports(imports).preview_lowering(program);
        if !output.diagnostics.is_empty() {
            return Ok(output.diagnostics);
        }
        let mut source = output.code;
        let allocator = oxc_allocator::Allocator::default();
        let parsed =
            oxc_parser::Parser::new(&allocator, &source, oxc_span::SourceType::ts()).parse();
        if !parsed.errors.is_empty() {
            return Err("cannot validate malformed generated class contracts".into());
        }
        let mut regions = Vec::new();
        for statement in &parsed.program.body {
            let class = match statement {
                Statement::ClassDeclaration(class) => Some(class.as_ref()),
                Statement::ExportNamedDeclaration(export) => match &export.declaration {
                    Some(Declaration::ClassDeclaration(class)) => Some(class.as_ref()),
                    _ => None,
                },
                _ => None,
            };
            let Some(class) = class else { continue };
            let Some((_, span)) = class
                .id
                .as_ref()
                .and_then(|id| declarations.get(id.name.as_str()))
            else {
                continue;
            };
            let constructor_origin = program.items.iter().find_map(|item| match &item.kind {
                ItemKind::ForBlock(block)
                    if block.type_name.base_name().as_deref()
                        == class.id.as_ref().map(|id| id.name.as_str()) =>
                {
                    block
                        .functions
                        .iter()
                        .find(|function| function.name == "constructor")
                        .map(|function| function.body.span)
                }
                _ => None,
            });
            for element in &class.body.body {
                if let oxc_ast::ast::ClassElement::MethodDefinition(method) = element
                    && method.kind == MethodDefinitionKind::Constructor
                    && let Some(origin) = constructor_origin
                {
                    regions.push((method.span.start as usize..method.span.end as usize, origin));
                }
            }
            regions.push((class.span.start as usize..class.span.end as usize, *span));
        }
        drop(parsed);
        for (name, (declaration, span)) in &declarations {
            if declaration.attrs.class.is_some() {
                continue;
            }
            let generics = if declaration.type_params.is_empty() {
                String::new()
            } else {
                format!("<{}>", declaration.type_params.join(", "))
            };
            for (index, contract) in declaration.attrs.satisfies.iter().enumerate() {
                let start = source.len();
                source.push_str(&format!("\nfunction $classContract${name}${index}{generics}($value: {name}{generics}) {{ const $contract: {contract} = $value; return $contract; }}\n"));
                regions.push((start..source.len(), *span));
            }
        }
        let project = super::super::native::Project::acquire(&mut self.native, &self.project_dir)?;
        let file = dir
            .canonicalize()
            .map_err(|error| error.to_string())?
            .join(".tangi-class-contracts.ts");
        let snapshot = project.snapshot_in_revision(&file, &source)?;
        Ok(snapshot
            .diagnostics()?
            .into_iter()
            .filter_map(|problem| {
                let (_, span): &(_, Span) = regions
                    .iter()
                    .find(|(region, _)| region.contains(&problem.start))?;
                Some(
                    Diagnostic::error(problem.message, *span)
                        .with_code(format!("TS{}", problem.code)),
                )
            })
            .collect())
    }
}
