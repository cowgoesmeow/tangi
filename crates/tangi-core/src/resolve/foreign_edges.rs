use std::path::Path;

use oxc_allocator::Allocator;
use oxc_ast::ast::{
    ExportAllDeclaration, ExportNamedDeclaration, Expression, ImportDeclaration,
    ImportDeclarationSpecifier, ImportExpression, ImportOrExportKind, TSImportEqualsDeclaration,
    TSModuleReference,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::SourceType;

/// Collect runtime module requests, retaining unknown dynamic requests explicitly.
/// Unmarked TypeScript bindings are deliberately retained: their eventual erasure
/// depends on the consumer's emitter policy, not just their syntax.
pub(super) fn requests(path: &Path, source: &str) -> Result<Vec<Option<String>>, String> {
    let allocator = Allocator::default();
    let source_type =
        SourceType::from_path(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let parsed = Parser::new(&allocator, source, source_type).parse();
    if let Some(error) = parsed.errors.first() {
        return Err(format!("{}: {error}", path.display()));
    }
    let mut visitor = Requests(Vec::new());
    visitor.visit_program(&parsed.program);
    Ok(visitor.0)
}

struct Requests(Vec<Option<String>>);

impl<'a> Visit<'a> for Requests {
    fn visit_import_declaration(&mut self, declaration: &ImportDeclaration<'a>) {
        if declaration.import_kind == ImportOrExportKind::Type {
            return;
        }
        // An empty import clause, like a bare import, still evaluates the module.
        if let Some(specifiers) = &declaration.specifiers
            && !specifiers.is_empty()
            && specifiers.iter().all(|specifier| {
                matches!(specifier, ImportDeclarationSpecifier::ImportSpecifier(named)
                    if named.import_kind == ImportOrExportKind::Type)
            })
        {
            return;
        }
        self.0.push(Some(declaration.source.value.to_string()));
    }

    fn visit_ts_import_equals_declaration(&mut self, declaration: &TSImportEqualsDeclaration<'a>) {
        if declaration.import_kind != ImportOrExportKind::Type
            && let TSModuleReference::ExternalModuleReference(reference) =
                &declaration.module_reference
        {
            self.0.push(Some(reference.expression.value.to_string()));
        }
    }

    fn visit_export_all_declaration(&mut self, declaration: &ExportAllDeclaration<'a>) {
        if declaration.export_kind != ImportOrExportKind::Type {
            self.0.push(Some(declaration.source.value.to_string()));
        }
    }

    fn visit_export_named_declaration(&mut self, declaration: &ExportNamedDeclaration<'a>) {
        if declaration.export_kind == ImportOrExportKind::Type {
            return;
        }
        if let Some(source) = &declaration.source
            && (declaration.specifiers.is_empty()
                || declaration
                    .specifiers
                    .iter()
                    .any(|specifier| specifier.export_kind != ImportOrExportKind::Type))
        {
            self.0.push(Some(source.value.to_string()));
        }
        // Exported initializers and function bodies can contain dynamic imports.
        walk::walk_export_named_declaration(self, declaration);
    }

    fn visit_import_expression(&mut self, expression: &ImportExpression<'a>) {
        let request = match &expression.source {
            Expression::StringLiteral(literal) => Some(literal.value.to_string()),
            Expression::TemplateLiteral(template) if template.expressions.is_empty() => template
                .quasis
                .first()
                .and_then(|element| element.value.cooked.as_ref())
                .map(ToString::to_string),
            _ => None,
        };
        self.0.push(request);
        // The source expression and options may themselves contain imports.
        walk::walk_import_expression(self, expression);
    }
}

#[cfg(test)]
mod tests {
    use super::requests;
    use std::path::Path;

    fn collect(extension: &str, source: &str) -> Vec<Option<String>> {
        requests(Path::new(&format!("module.{extension}")), source).unwrap()
    }

    fn known(requests: &[&str]) -> Vec<Option<String>> {
        requests
            .iter()
            .map(|request| Some((*request).into()))
            .collect()
    }

    #[test]
    fn keeps_value_imports_side_effects_and_reexports() {
        assert_eq!(
            collect(
                "ts",
                r#"
                import unused from "default";
                import * as namespace from "namespace";
                import { value, type Shape } from "mixed";
                import "side-effect";
                import {} from "empty";
                export { value as renamed } from "named";
                export * from "star";
                export * as group from "group";
                export {} from "empty-export";
            "#
            ),
            known(&[
                "default",
                "namespace",
                "mixed",
                "side-effect",
                "empty",
                "named",
                "star",
                "group",
                "empty-export"
            ])
        );
    }

    #[test]
    fn erases_only_explicit_type_requests() {
        assert_eq!(
            collect(
                "ts",
                r#"
                import type Default from "type-default";
                import type * as Namespace from "type-namespace";
                import { type Shape } from "inline-type";
                export type { Shape } from "type-export";
                export type * from "type-star";
                export { type Shape } from "inline-export";
                type FromImport = import("type-expression").Shape;
                import { Unmarked } from "unmarked";
                type Alias = Unmarked;
                export { type Shape, value } from "mixed-export";
            "#
            ),
            known(&["unmarked", "mixed-export"])
        );
    }

    #[test]
    fn keeps_runtime_import_equals() {
        assert_eq!(
            collect(
                "ts",
                r#"
                import value = require("runtime");
                import type Shape = require("types");
            "#
            ),
            known(&["runtime"])
        );
    }

    #[test]
    fn decodes_literals_and_records_unknown_dynamic_requests() {
        assert_eq!(
            collect(
                "js",
                r#"
                const a = import("./escaped\u002ejs");
                const b = import(`./template\x2ejs`);
                const c = import(`./${name}.js`);
                const d = import(name);
                export const nested = () => import("./nested.js");
                import(import("./inner.js"));
                // import("./comment.js")
                const text = 'import("./text.js")';
            "#
            ),
            vec![
                Some("./escaped.js".into()),
                Some("./template.js".into()),
                None,
                None,
                Some("./nested.js".into()),
                None,
                Some("./inner.js".into())
            ]
        );
    }

    #[test]
    fn visits_jsx_and_tsx_expressions() {
        for extension in ["jsx", "tsx"] {
            assert_eq!(
                collect(
                    extension,
                    r#"export const view = <Component load={() => import("./view.js")} />;"#
                ),
                known(&["./view.js"])
            );
        }
    }

    #[test]
    fn reports_invalid_source_with_its_path() {
        let error = requests(Path::new("broken.ts"), "import {").unwrap_err();
        assert!(error.contains("broken.ts"));
    }
}
