use std::collections::{HashMap, HashSet};
use std::path::Path;

use oxc_allocator::Allocator;
use oxc_ast::ast::{
    BindingPattern, Declaration, ExportDefaultDeclarationKind, FormalParameters, Function,
    Statement,
};
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType, Span};
use tower_lsp::lsp_types::{Location, Url};

use super::{Document, FloeLsp, offset_to_range};

pub(super) struct ForeignSymbol {
    pub location: Location,
    pub signature: String,
    pub documentation: String,
    pub parameters: Vec<String>,
    pub literal_type: Option<&'static str>,
}

struct DeclarationInfo {
    selection: Span,
    signature: Span,
    parameters: Vec<String>,
    literal_type: Option<&'static str>,
}

pub(super) fn resolve_definition(
    documents: &HashMap<Url, Document>,
    path: &Path,
    name: &str,
) -> Option<Location> {
    resolve_path(documents, path, name, &mut HashSet::new()).map(|symbol| symbol.location)
}

pub(super) fn resolve_symbol(
    documents: &HashMap<Url, Document>,
    source: &Url,
    specifier: &str,
    name: &str,
) -> Option<ForeignSymbol> {
    resolve_inner(documents, source, specifier, name, &mut HashSet::new())
}

fn resolve_inner(
    documents: &HashMap<Url, Document>,
    source: &Url,
    specifier: &str,
    name: &str,
    seen: &mut HashSet<(Url, String)>,
) -> Option<ForeignSymbol> {
    let path = FloeLsp::resolve_editor_import(documents, source, specifier)?;
    resolve_path(documents, &path, name, seen)
}

fn jsdoc(content: &str, span: Span, declaration: u32) -> Option<String> {
    if !content[span.end as usize..declaration as usize]
        .trim()
        .is_empty()
    {
        return None;
    }
    let body = slice(content, span)
        .strip_prefix("/**")?
        .strip_suffix("*/")?;
    Some(
        body.lines()
            .map(|line| line.trim().trim_start_matches('*').trim_start())
            .collect::<Vec<_>>()
            .join("\n")
            .trim()
            .to_owned(),
    )
}

fn resolve_path(
    documents: &HashMap<Url, Document>,
    path: &Path,
    name: &str,
    seen: &mut HashSet<(Url, String)>,
) -> Option<ForeignSymbol> {
    if seen.len() >= 64 || path.extension().is_some_and(|ext| ext == "fl") {
        return None;
    }
    let uri = Url::from_file_path(path).ok()?;
    if !seen.insert((uri.clone(), name.to_owned())) {
        return None;
    }
    let disk;
    let content = if let Some(doc) = documents.get(&uri) {
        &doc.content
    } else {
        disk = std::fs::read_to_string(path).ok()?;
        &disk
    };
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, content, SourceType::from_path(path).ok()?).parse();
    let mut local = name.to_owned();
    let mut exported_local = false;
    for stmt in &parsed.program.body {
        if let Statement::ExportNamedDeclaration(export) = stmt {
            for spec in &export.specifiers {
                if spec.exported.name() == name {
                    if let Some(source) = &export.source {
                        return resolve_inner(
                            documents,
                            &uri,
                            source.value.as_str(),
                            spec.local.name().as_str(),
                            seen,
                        );
                    }
                    local = spec.local.name().to_string();
                    exported_local = true;
                }
            }
        }
        if name == "default"
            && let Statement::ExportDefaultDeclaration(export) = stmt
            && let ExportDefaultDeclarationKind::Identifier(id) = &export.declaration
        {
            local = id.name.to_string();
            exported_local = true;
        }
    }
    for stmt in &parsed.program.body {
        let info = match stmt {
            Statement::ExportNamedDeclaration(export) => export
                .declaration
                .as_ref()
                .and_then(|decl| declaration_info(decl, &local, content)),
            Statement::ExportDefaultDeclaration(export) if name == "default" => {
                match &export.declaration {
                    ExportDefaultDeclarationKind::FunctionDeclaration(function) => {
                        function_info(function, content)
                    }
                    _ => None,
                }
            }
            _ if exported_local => stmt
                .as_declaration()
                .and_then(|decl| declaration_info(decl, &local, content)),
            _ => None,
        };
        if let Some(info) = info {
            let documentation = parsed
                .program
                .comments
                .iter()
                .rev()
                .find(|comment| comment.span.end <= stmt.span().start)
                .and_then(|comment| jsdoc(content, comment.span, stmt.span().start))
                .unwrap_or_default();
            return Some(info.into_symbol(uri, content, documentation));
        }
    }
    for stmt in &parsed.program.body {
        if let Statement::ExportAllDeclaration(export) = stmt
            && export.exported.is_none()
            && let Some(symbol) =
                resolve_inner(documents, &uri, export.source.value.as_str(), name, seen)
        {
            return Some(symbol);
        }
    }
    None
}

impl DeclarationInfo {
    fn into_symbol(self, uri: Url, content: &str, documentation: String) -> ForeignSymbol {
        ForeignSymbol {
            location: Location {
                uri,
                range: offset_to_range(
                    content,
                    self.selection.start as usize,
                    self.selection.end as usize,
                ),
            },
            signature: slice(content, self.signature)
                .trim()
                .trim_end_matches(';')
                .to_owned(),
            documentation,
            parameters: self.parameters,
            literal_type: self.literal_type,
        }
    }
}

fn slice(source: &str, span: Span) -> &str {
    &source[span.start as usize..span.end as usize]
}

fn parameters(params: &FormalParameters<'_>, source: &str) -> Vec<String> {
    params
        .items
        .iter()
        .map(|param| slice(source, param.span()).to_owned())
        .chain(
            params
                .rest
                .iter()
                .map(|rest| slice(source, rest.span()).to_owned()),
        )
        .collect()
}

fn function_info(function: &Function<'_>, source: &str) -> Option<DeclarationInfo> {
    Some(DeclarationInfo {
        selection: function.id.as_ref()?.span,
        signature: Span::new(
            function.span.start,
            function
                .body
                .as_ref()
                .map_or(function.span.end, |body| body.span.start),
        ),
        parameters: parameters(&function.params, source),
        literal_type: None,
    })
}

fn declaration_info(decl: &Declaration<'_>, name: &str, source: &str) -> Option<DeclarationInfo> {
    let (selection, signature) = match decl {
        Declaration::FunctionDeclaration(function) => {
            return function
                .id
                .as_ref()
                .filter(|id| id.name == name)
                .and_then(|_| function_info(function, source));
        }
        Declaration::VariableDeclaration(variable) => {
            for binding in &variable.declarations {
                if let BindingPattern::BindingIdentifier(id) = &binding.id
                    && id.name == name
                {
                    let mut info = DeclarationInfo {
                        selection: id.span,
                        signature: binding.span,
                        parameters: Vec::new(),
                        literal_type: None,
                    };
                    if let Some(expression) = &binding.init {
                        match expression {
                            oxc_ast::ast::Expression::ArrowFunctionExpression(function) => {
                                info.signature.end = function.body.span.start;
                                info.parameters = parameters(&function.params, source);
                            }
                            oxc_ast::ast::Expression::FunctionExpression(function) => {
                                info.signature.end = function
                                    .body
                                    .as_ref()
                                    .map_or(function.span.end, |body| body.span.start);
                                info.parameters = parameters(&function.params, source);
                            }
                            _ if binding.type_annotation.is_none() => {
                                // The name map can hold the exported name rather than a
                                // primitive type, especially for aliased imports.
                                use oxc_ast::ast::Expression;
                                info.literal_type = match expression {
                                    Expression::NumericLiteral(_) => Some("number"),
                                    Expression::BooleanLiteral(_) => Some("boolean"),
                                    Expression::StringLiteral(_) => Some("string"),
                                    _ => None,
                                };
                            }
                            _ => {}
                        }
                    }
                    return Some(info);
                }
            }
            return None;
        }
        Declaration::TSTypeAliasDeclaration(alias) if alias.id.name == name => {
            (alias.id.span, alias.span)
        }
        Declaration::TSInterfaceDeclaration(interface) if interface.id.name == name => (
            interface.id.span,
            Span::new(interface.span.start, interface.body.span.start),
        ),
        Declaration::ClassDeclaration(class) => {
            let id = class.id.as_ref().filter(|id| id.name == name)?;
            (id.span, Span::new(class.span.start, class.body.span.start))
        }
        Declaration::TSEnumDeclaration(enumeration) if enumeration.id.name == name => {
            (enumeration.id.span, enumeration.span)
        }
        _ => return None,
    };
    Some(DeclarationInfo {
        selection,
        signature,
        parameters: Vec::new(),
        literal_type: None,
    })
}
