use std::collections::HashMap;

use floe_core::checker::Type;
use floe_core::parser::ast::{ExprKind, ItemKind, TypedExpr};
use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::{
    CodeAction, CodeActionKind, CodeActionOrCommand, CodeActionParams, CodeActionResponse,
    Diagnostic, TextEdit, Url, WorkspaceEdit,
};

use super::{Document, FloeLsp, offset_to_range, position_to_offset};

impl FloeLsp {
    #[allow(clippy::too_many_lines)]
    pub(super) async fn handle_code_action(
        &self,
        params: CodeActionParams,
    ) -> Result<Option<CodeActionResponse>> {
        if params.context.only.as_ref().is_some_and(|kinds| {
            !kinds
                .iter()
                .any(|kind| CodeActionKind::QUICKFIX.as_str().starts_with(kind.as_str()))
        }) {
            return Ok(None);
        }
        let docs = self.documents.read().await;
        let uri = &params.text_document.uri;
        let Some(doc) = docs.get(uri) else {
            return Ok(None);
        };
        let Some(program) = &doc.typed_program else {
            return Ok(None);
        };
        if floe_core::parser::Parser::parse(&doc.content).is_err() {
            return Ok(None);
        }
        let mut actions = Vec::new();
        let mut current_diagnostics = None;
        for diagnostic in &params.context.diagnostics {
            if diagnostic.range.end < params.range.start
                || diagnostic.range.start > params.range.end
            {
                continue;
            }
            let start = position_to_offset(&doc.content, diagnostic.range.start);
            let end = position_to_offset(&doc.content, diagnostic.range.end);
            if diagnostic.message.starts_with("unused import `") {
                for item in &program.items {
                    let ItemKind::Import(import) = &item.kind else {
                        continue;
                    };
                    let Some(spec) = import.specifiers.iter().find(|spec| {
                        spec.span.start == start
                            && spec.span.end == end
                            && diagnostic.message.starts_with(&format!(
                                "unused import `{}`",
                                spec.alias.as_ref().unwrap_or(&spec.name)
                            ))
                    }) else {
                        continue;
                    };
                    if !doc.references.find_references(spec.span).is_empty() {
                        continue;
                    }
                    let mut spans: Vec<_> = import
                        .specifiers
                        .iter()
                        .map(|s| s.span)
                        .chain(import.for_specifiers.iter().map(|s| s.span))
                        .collect();
                    spans.sort_by_key(|s| s.start);
                    let index = spans.iter().position(|s| *s == spec.span).unwrap();
                    let removal = if spans.len() == 1 && import.default_import.is_none() {
                        (!contains_comment(&doc.content[item.span.start..item.span.end]))
                            .then_some((item.span.start, item.span.end))
                    } else if let Some(next) = spans.get(index + 1) {
                        clean_separator(&doc.content, spec.span.end, next.start)
                            .then_some((spec.span.start, next.start))
                    } else if index > 0 {
                        clean_separator(&doc.content, spans[index - 1].end, spec.span.start)
                            .then_some((spans[index - 1].end, spec.span.end))
                    } else {
                        None
                    };
                    if let Some((a, b)) = removal {
                        if contains_comment(&doc.content[a..b]) {
                            continue;
                        }
                        actions.push(action(
                            uri,
                            doc,
                            diagnostic,
                            "Remove unused import",
                            a,
                            b,
                            String::new(),
                        ));
                    }
                }
            } else if diagnostic.message.contains("is not defined") {
                let Some(name) = doc.content.get(start..end) else {
                    continue;
                };
                if diagnostic.message.lines().next()
                    != Some(format!("`{name}` is not defined").as_str())
                    || doc.references.definition_at_offset(start).is_some()
                {
                    continue;
                }
                for (target, other) in &*docs {
                    if target == uri {
                        continue;
                    }
                    let Some(target_program) = &other.typed_program else {
                        continue;
                    };
                    if !super::completion::workspace::exported_names(target_program)
                        .iter()
                        .any(|(export, _)| export == name)
                    {
                        continue;
                    }
                    let (Ok(from), Ok(to)) = (uri.to_file_path(), target.to_file_path()) else {
                        continue;
                    };
                    let Some(path) = from
                        .parent()
                        .and_then(|base| relative_import_path(base, &to))
                    else {
                        continue;
                    };
                    if path.contains(['"', '\n', '\r', '\\']) {
                        continue;
                    }
                    actions.push(action(
                        uri,
                        doc,
                        diagnostic,
                        &format!("Import `{name}` from `{path}`"),
                        0,
                        0,
                        format!("import {{ {name} }} from \"{path}\"\n"),
                    ));
                }
            } else if diagnostic.message.starts_with("non-exhaustive match") {
                match_actions(&docs, uri, doc, diagnostic, &mut actions);
            } else if diagnostic.message.contains("expected")
                && diagnostic.message.contains("found")
            {
                // Diagnostic context may outlive edits that leave its range
                // unchanged. Only a current checker mismatch authorizes an
                // annotation change; aliases and contextual types matter.
                let current = current_diagnostics.get_or_insert_with(|| {
                    let overlays = docs
                        .iter()
                        .map(|(uri, doc)| (uri.clone(), doc.content.clone()))
                        .collect();
                    Self::analyse_document(
                        &mut None,
                        false,
                        &overlays,
                        uri,
                        &doc.content,
                        doc.version,
                    )
                    .1
                });
                if !current.iter().any(|current| {
                    current.range == diagnostic.range
                        && current.code == diagnostic.code
                        && current.message == diagnostic.message
                }) {
                    continue;
                }
                for item in &program.items {
                    let Some((annotation, ty)) =
                        correction_target(item, start, end, &diagnostic.message)
                    else {
                        continue;
                    };
                    let replacement = match ty {
                        Type::Number => "number",
                        Type::String => "string",
                        Type::Bool => "boolean",
                        _ => continue,
                    };
                    if doc.content.get(annotation.start..annotation.end) == Some(replacement) {
                        continue;
                    }
                    actions.push(action(
                        uri,
                        doc,
                        diagnostic,
                        &format!("Change type to `{replacement}`"),
                        annotation.start,
                        annotation.end,
                        replacement.into(),
                    ));
                }
            }
        }
        Ok((!actions.is_empty()).then_some(actions))
    }
}

fn clean_separator(source: &str, start: usize, end: usize) -> bool {
    source
        .get(start..end)
        .is_some_and(|s| s.chars().all(|c| c.is_whitespace() || c == ','))
}

#[allow(clippy::too_many_arguments)]
fn action(
    uri: &Url,
    doc: &Document,
    diagnostic: &Diagnostic,
    title: &str,
    start: usize,
    end: usize,
    new_text: String,
) -> CodeActionOrCommand {
    CodeActionOrCommand::CodeAction(CodeAction {
        title: title.into(),
        kind: Some(CodeActionKind::QUICKFIX),
        diagnostics: Some(vec![diagnostic.clone()]),
        edit: Some(WorkspaceEdit {
            changes: Some(HashMap::from([(
                uri.clone(),
                vec![TextEdit {
                    range: offset_to_range(&doc.content, start, end),
                    new_text,
                }],
            )])),
            ..Default::default()
        }),
        ..Default::default()
    })
}

// Resolve nominal match subjects through their actual module, not an
// unrelated same-spelled type in another open document.
fn match_type(
    docs: &HashMap<Url, Document>,
    uri: &Url,
    ty: &Type,
    seen: &mut std::collections::HashSet<(Url, String)>,
) -> Type {
    use floe_core::parser::ast::TypeDef;
    let Type::Named(name) = ty else {
        return ty.clone();
    };
    if !seen.insert((uri.clone(), name.clone())) {
        return ty.clone();
    }
    let Some(doc) = docs.get(uri) else {
        return ty.clone();
    };
    if let Some(program) = &doc.typed_program {
        for item in &program.items {
            if let ItemKind::TypeDecl(decl) = &item.kind
                && decl.name == *name
            {
                return match &decl.def {
                    TypeDef::Union(variants) => Type::Union {
                        name: name.clone(),
                        variants: variants
                            .iter()
                            .map(|variant| {
                                (
                                    variant.name.clone(),
                                    vec![Type::Unknown; variant.fields.len()],
                                )
                            })
                            .collect(),
                    },
                    TypeDef::StringLiteralUnion(values) => Type::TsUnion(
                        values
                            .iter()
                            .map(|value| Type::StringLiteral(value.clone()))
                            .collect(),
                    ),
                    TypeDef::Alias(alias) => match_type(
                        docs,
                        uri,
                        &floe_core::checker::simple_resolve_type_expr(alias),
                        seen,
                    ),
                    TypeDef::Record(_) => ty.clone(),
                };
            }
        }
    }
    for symbol in &doc.index.symbols {
        if symbol.name != *name {
            continue;
        }
        let Some(source) = &symbol.import_source else {
            continue;
        };
        let Some(path) = FloeLsp::resolve_editor_import(docs, uri, source) else {
            continue;
        };
        let Ok(target) = Url::from_file_path(path) else {
            continue;
        };
        return match_type(
            docs,
            &target,
            &Type::Named(super::goto_def::imported_name(symbol, &doc.content).to_owned()),
            seen,
        );
    }
    ty.clone()
}

fn named_variant_fields(
    docs: &HashMap<Url, Document>,
    uri: &Url,
    owner: &str,
    variant: &str,
    seen: &mut std::collections::HashSet<Url>,
) -> Option<Vec<String>> {
    use floe_core::parser::ast::TypeDef;
    if !seen.insert(uri.clone()) {
        return None;
    }
    let doc = docs.get(uri)?;
    for item in &doc.typed_program.as_ref()?.items {
        if let ItemKind::TypeDecl(decl) = &item.kind
            && decl.name == owner
            && let TypeDef::Union(variants) = &decl.def
        {
            let fields = &variants
                .iter()
                .find(|candidate| candidate.name == variant)?
                .fields;
            if fields.is_empty() {
                return None;
            }
            return fields.iter().map(|field| field.name.clone()).collect();
        }
    }
    for symbol in &doc.index.symbols {
        let Some(source) = &symbol.import_source else {
            continue;
        };
        if symbol.name != owner && super::goto_def::imported_name(symbol, &doc.content) != owner {
            continue;
        }
        let path = FloeLsp::resolve_editor_import(docs, uri, source)?;
        let target = Url::from_file_path(path).ok()?;
        return named_variant_fields(
            docs,
            &target,
            super::goto_def::imported_name(symbol, &doc.content),
            variant,
            seen,
        );
    }
    None
}

#[allow(clippy::too_many_lines)]
fn match_actions(
    docs: &HashMap<Url, Document>,
    uri: &Url,
    doc: &Document,
    diagnostic: &Diagnostic,
    actions: &mut Vec<CodeActionOrCommand>,
) {
    let Some(program) = &doc.typed_program else {
        return;
    };
    let start = position_to_offset(&doc.content, diagnostic.range.start);
    let end = position_to_offset(&doc.content, diagnostic.range.end);
    floe_core::walk::walk_program(program, &mut |expr: &TypedExpr| {
        let ExprKind::Match { subject, arms } = &expr.kind else {
            return;
        };
        if expr.span.start != start || expr.span.end != end {
            return;
        }
        let subject_type = match_type(
            docs,
            uri,
            &subject.ty,
            &mut std::collections::HashSet::new(),
        );
        let missing = floe_core::exhaustiveness::check_match_exhaustiveness(
            &subject_type,
            arms,
            expr.span,
            &Clone::clone,
        );
        if missing.is_empty() {
            return;
        }
        use floe_core::parser::ast::{LiteralPattern, PatternKind};
        let mut patterns = Vec::new();
        if let Type::Union {
            name: owner,
            variants,
        } = &subject_type
        {
            for (name, fields) in variants {
                if arms.iter().any(|arm| arm.guard.is_none()
                    && matches!(&arm.pattern.kind, PatternKind::Variant { name: covered, .. } if covered == name))
                {
                    continue;
                }
                let pattern = if let Some(names) = named_variant_fields(
                    docs,
                    uri,
                    owner,
                    name,
                    &mut std::collections::HashSet::new(),
                ) {
                    format!(
                        "{name} {{ {} }}",
                        names
                            .iter()
                            .map(|field| format!("{field}: _"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                } else if fields.is_empty() {
                    name.to_owned()
                } else {
                    format!("{name}({})", vec!["_"; fields.len()].join(", "))
                };
                patterns.push(pattern);
            }
        }
        if let Type::TsUnion(values) = &subject_type
            && values
                .iter()
                .all(|value| matches!(value, Type::StringLiteral(_)))
        {
            for value in values {
                let Type::StringLiteral(value) = value else {
                    continue;
                };
                if !arms.iter().any(|arm| arm.guard.is_none()
                    && matches!(&arm.pattern.kind, PatternKind::Literal(LiteralPattern::String(covered)) if covered == value))
                {
                    // JSON string escaping is valid Floe literal syntax.
                    patterns.push(serde_json::to_string(value).expect("strings serialize"));
                }
            }
        }
        if matches!(&subject_type, Type::Bool) {
            for value in [true, false] {
                let covered = arms.iter().any(|arm| {
                    arm.guard.is_none()
                        && matches!(
                            arm.pattern.kind,
                            floe_core::parser::ast::PatternKind::Literal(
                                floe_core::parser::ast::LiteralPattern::Bool(b)
                            ) if b == value
                        )
                });
                if !covered {
                    patterns.push(value.to_string());
                }
            }
        }
        if patterns.is_empty() {
            patterns.push("_".into());
        }
        patterns.sort();
        patterns.dedup();
        let Some(close) = doc
            .content
            .get(start..end)
            .and_then(|s| s.strip_suffix('}'))
        else {
            return;
        };
        let (relative_insertion, prefix) = match_insertion(close);
        let insertion = start + relative_insertion;
        let branches = patterns
            .iter()
            .map(|pattern| format!("    {pattern} -> todo,\n"))
            .collect::<String>();
        actions.push(action(
            uri,
            doc,
            diagnostic,
            "Generate missing match branches",
            insertion,
            insertion,
            format!("{prefix}\n{branches}"),
        ));
    });
}

fn correction_target<'a>(
    item: &'a floe_core::parser::ast::TypedItem,
    start: usize,
    end: usize,
    message: &str,
) -> Option<(floe_core::lexer::span::Span, &'a Type)> {
    let (annotation, value) = match &item.kind {
        ItemKind::Const(decl) if start == decl.value.span.start && end == decl.value.span.end => {
            (decl.type_ann.as_ref(), &decl.value)
        }
        ItemKind::Function(decl)
            if !decl.async_fn
                && start >= decl.body.span.start
                && end <= decl.body.span.end
                && message
                    .starts_with(&format!("function `{}`: expected return type", decl.name)) =>
        {
            (decl.return_type.as_ref(), decl.body.as_ref())
        }
        _ => return None,
    };
    Some((annotation?.span, &value.ty))
}

fn relative_import_path(base: &std::path::Path, target: &std::path::Path) -> Option<String> {
    use std::path::Component;
    if !base.is_absolute() || !target.is_absolute() {
        return None;
    }
    let from: Vec<_> = base.components().collect();
    let to: Vec<_> = target.components().collect();
    let common = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    // Different drive letters or UNC prefixes cannot form relative imports.
    // Remaining components must be normal names, never a new root/prefix.
    if common == 0
        || from[common..]
            .iter()
            .chain(&to[common..])
            .any(|part| !matches!(part, Component::Normal(_)))
    {
        return None;
    }
    let mut parts = vec![".."; from.len() - common];
    for part in &to[common..] {
        let Component::Normal(name) = part else {
            return None;
        };
        parts.push(name.to_str()?);
    }
    let path = parts.join("/");
    if path.starts_with("./") || path.starts_with("../") {
        Some(path)
    } else {
        Some(format!("./{path}"))
    }
}

fn contains_comment(source: &str) -> bool {
    use floe_core::lexer::token::TokenKind;
    let mut lexer = floe_core::lexer::Lexer::new(source);
    loop {
        match lexer.next_token_with_trivia().kind {
            TokenKind::Comment | TokenKind::BlockComment => return true,
            TokenKind::Eof => return false,
            _ => {}
        }
    }
}

fn match_insertion(source: &str) -> (usize, &'static str) {
    use floe_core::lexer::token::TokenKind;
    let mut lexer = floe_core::lexer::Lexer::new(source);
    let mut end = 0;
    let mut separator = "";
    loop {
        let token = lexer.next_token();
        if token.kind == TokenKind::Eof {
            return (end, separator);
        }
        end = token.span.end;
        separator = if matches!(token.kind, TokenKind::LeftBrace | TokenKind::Comma) {
            ""
        } else {
            ","
        };
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn relative_imports_use_module_separators_and_hidden_names() {
        let root = std::env::temp_dir();
        let base = root.join("app");
        assert_eq!(
            relative_import_path(&base, &base.join(".hidden.fl")).as_deref(),
            Some("./.hidden.fl")
        );
        assert_eq!(
            relative_import_path(&base, &base.join("nested/helper.fl")).as_deref(),
            Some("./nested/helper.fl")
        );
        assert_eq!(
            relative_import_path(&base, &root.join("lib/helper.fl")).as_deref(),
            Some("../lib/helper.fl")
        );
        assert_eq!(relative_import_path(Path::new("relative"), &base), None);
    }

    #[cfg(windows)]
    #[test]
    fn windows_imports_reject_other_drives_and_unc_shares() {
        assert_eq!(
            relative_import_path(Path::new(r"C:\app"), Path::new(r"C:\lib\helper.fl")).as_deref(),
            Some("../lib/helper.fl")
        );
        assert_eq!(
            relative_import_path(Path::new(r"C:\app"), Path::new(r"D:\lib\helper.fl")),
            None
        );
        assert_eq!(
            relative_import_path(
                Path::new(r"\\server\one\app"),
                Path::new(r"\\server\two\helper.fl")
            ),
            None
        );
    }

    #[test]
    fn detects_import_comments_without_confusing_string_contents() {
        assert!(contains_comment(
            "import { /* retained */ unused } from \"./helper.fl\""
        ));
        assert!(contains_comment(
            "import { unused // retained\n } from \"./helper.fl\""
        ));
        assert!(!contains_comment(
            "import { unused } from \"https://example.test/helper\""
        ));
    }
}
