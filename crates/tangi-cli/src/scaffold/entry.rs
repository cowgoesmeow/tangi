use anyhow::{Context, Result, ensure};
use oxc_allocator::Allocator;
use oxc_ast::ast::{
    ExportDefaultDeclarationKind, Expression, ImportDeclarationSpecifier, Statement,
};
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType};

/// Only wrap the returned JSX of the starter component. Preserve hooks, route
/// options, imports and all original markup, including fragments.
pub(super) fn integrate(source: &str, tanstack: bool) -> Result<String> {
    let (name, path) = if tanstack {
        ("Home", "../TangiReview")
    } else {
        ("App", "./TangiReview")
    };
    let import = format!("import {{ TangiReview }} from '{path}'");
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, SourceType::tsx()).parse();
    ensure!(parsed.errors.is_empty(), "invalid TSX entry");
    let program = &parsed.program;
    for statement in &program.body {
        let Statement::ImportDeclaration(decl) = statement else {
            continue;
        };
        if decl.source.value == path {
            ensure!(decl.specifiers.iter().flatten().any(|spec| matches!(spec, ImportDeclarationSpecifier::ImportSpecifier(named) if named.local.name == "TangiReview" && named.imported.name() == "TangiReview")), "conflicting TangiReview import");
            return Ok(source.to_owned());
        }
    }
    ensure!(
        !source.contains("TangiReview"),
        "conflicting TangiReview in entry"
    );
    let component = program
        .body
        .iter()
        .find_map(|statement| {
            let function = match statement {
                Statement::FunctionDeclaration(function) => function,
                Statement::ExportDefaultDeclaration(export) => {
                    let ExportDefaultDeclarationKind::FunctionDeclaration(function) =
                        &export.declaration
                    else {
                        return None;
                    };
                    function
                }
                _ => return None,
            };
            function
                .id
                .as_ref()
                .filter(|id| id.name == name)
                .and(function.body.as_ref())
        })
        .with_context(|| format!("expected a function named {name}"))?;
    let Some(Statement::ReturnStatement(ret)) = component.statements.last() else {
        anyhow::bail!("expected a final JSX return in {name}")
    };
    let jsx = ret
        .argument
        .as_ref()
        .context("missing JSX return")?
        .without_parentheses();
    ensure!(
        matches!(jsx, Expression::JSXElement(_) | Expression::JSXFragment(_)),
        "expected a static JSX return in {name}"
    );
    let mut output = source.to_owned();
    output.insert_str(jsx.span().end as usize, "</>");
    output.insert_str(
        jsx.span().start as usize,
        r#"<>
      <div style={{ textAlign: 'center', padding: '1rem' }}>
        <TangiReview title="Publish with Tangi" />
      </div>
      "#,
    );
    output.insert_str(
        program.body[0].span().start as usize,
        &format!("{import}\n"),
    );
    Ok(output)
}
