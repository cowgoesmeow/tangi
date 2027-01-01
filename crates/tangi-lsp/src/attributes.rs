//! Compiler attributes are contextual, not ordinary value names.
use tower_lsp::lsp_types::{CompletionItem, CompletionItemKind};

const ATTRIBUTES: &[(&str, &str)] = &[
    (
        "overload",
        "Expose an exhaustive literal match as checked call signatures.",
    ),
    (
        "class",
        "Use JS identity, prototype methods and optional base initialization.",
    ),
    (
        "satisfies",
        "Check the complete public shape without widening it.",
    ),
    (
        "opaque",
        "Restrict construction and representation access to the defining module.",
    ),
    ("derive", "Generate explicit capabilities: Eq and Patch."),
    (
        "validate",
        "Check a brand using a Boolean or Result predicate; optional message: and code:.",
    ),
    (
        "patch",
        "Select Patch fields with only:, skip: or nested:. only and skip are mutually exclusive.",
    ),
    (
        "sensitive",
        "Redact presentation without changing equality, patching or serialization.",
    ),
    (
        "inline",
        "Request safe call-site inlining; this is a hint, not a guarantee.",
    ),
];

fn context(source: &str, offset: usize) -> Option<&str> {
    let before = source.get(..offset)?;
    let start = before.rfind("#[")?;
    let text = &before[start + 2..];
    // Nested field lists close before the outer attribute does.
    let mut depth = 1usize;
    for ch in text.chars() {
        match ch {
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    return None;
                }
            }
            _ => {}
        }
    }
    Some(text)
}

pub(super) fn help(source: &str, offset: usize, word: &str) -> Option<&'static str> {
    let text = context(source, offset)?;
    if text.contains("derive(") {
        return match word {
            "Eq" => {
                Some("Explicit structural equality: eq(other), Type.eq(value, other) and pipes.")
            }
            "Patch" => Some(
                "Generate the associated Patch type and immutable diff(other) and patch(changes) operations.",
            ),
            _ => None,
        };
    }
    ATTRIBUTES
        .iter()
        .find(|(name, _)| *name == word)
        .map(|(_, help)| *help)
}

pub(super) fn completions(
    source: &str,
    offset: usize,
    prefix: &str,
) -> Option<Vec<CompletionItem>> {
    let text = context(source, offset)?;
    let names: Vec<(&str, &str)> = if text.contains("derive(") {
        vec![
            ("Eq", "Explicit structural equality: eq(other)."),
            (
                "Patch",
                "Immutable diff(other), patch(changes) and the associated Patch type.",
            ),
        ]
    } else if text.contains("validate(") {
        vec![
            ("message", "Boolean validation failure message."),
            ("code", "Stable Boolean validation issue code."),
        ]
    } else if text.contains("patch(") {
        // Field-list completion is supplied from the declaration's field index.
        if text.rfind('[').is_some() {
            return None;
        }
        vec![
            ("only", "Include selected fields."),
            ("skip", "Exclude selected fields."),
            ("nested", "Recursively patch selected required records."),
        ]
    } else {
        ATTRIBUTES.to_vec()
    };
    Some(
        names
            .into_iter()
            .filter(|(name, _)| name.starts_with(prefix))
            .map(|(name, help)| CompletionItem {
                label: name.to_owned(),
                kind: Some(CompletionItemKind::KEYWORD),
                detail: Some(help.to_owned()),
                ..Default::default()
            })
            .collect(),
    )
}

/// Recover source identity from the lossless tree: AST patch options contain
/// names, while editor operations need the exact identifier tokens.
pub(super) fn patch_sites(
    source: &str,
    index: &super::index::SymbolIndex,
) -> Vec<(tangi_core::lexer::span::Span, tangi_core::lexer::span::Span)> {
    if !source.contains("#[patch") {
        return Vec::new();
    }
    use tangi_core::{
        cst::CstParser,
        lexer::{Lexer, span::Span},
        syntax::SyntaxKind,
    };
    let tokens = Lexer::new(source).tokenize_with_trivia();
    let tree = CstParser::new(source, tokens).parse().syntax();
    let mut sites = Vec::new();
    for attribute in tree
        .descendants()
        .filter(|node| node.kind() == SyntaxKind::ATTRIBUTE)
    {
        let text = attribute.text().to_string();
        if !text.trim_start().starts_with("#[patch") {
            continue;
        }
        let Some(parent) = attribute.parent() else {
            continue;
        };
        let range = parent.text_range();
        let start = u32::from(range.start()) as usize;
        let end = u32::from(range.end()) as usize;
        let Some(owner) = index.symbols.iter().find(|symbol| {
            symbol.kind == tower_lsp::lsp_types::SymbolKind::TYPE_PARAMETER
                && symbol.owner_type.is_none()
                && symbol.start >= start
                && symbol.end <= end
        }) else {
            continue;
        };
        for arg in attribute
            .children()
            .filter(|node| node.kind() == SyntaxKind::ARG)
        {
            let arg_text = arg.text().to_string();
            let Some((key, _)) = arg_text.split_once(':') else {
                continue;
            };
            if !matches!(key.trim(), "only" | "skip" | "nested") {
                continue;
            }
            let mut in_list = false;
            for element in arg.descendants_with_tokens() {
                let Some(token) = element.into_token() else {
                    continue;
                };
                let spelling = token.text();
                if spelling == "[" {
                    in_list = true;
                    continue;
                }
                if spelling == "]" {
                    in_list = false;
                    continue;
                }
                if !in_list {
                    continue;
                }
                if let Some(field) = index.symbols.iter().find(|symbol| {
                    symbol.kind == tower_lsp::lsp_types::SymbolKind::PROPERTY
                        && symbol.owner_type.as_deref() == Some(owner.name.as_str())
                        && symbol.name == spelling
                }) {
                    let range = token.text_range();
                    sites.push((
                        Span::new(
                            u32::from(range.start()) as usize,
                            u32::from(range.end()) as usize,
                            0,
                            0,
                        ),
                        Span::new(field.start, field.end, 0, 0),
                    ));
                }
            }
        }
    }
    sites
}

pub(super) fn patch_completions(
    doc: &super::Document,
    offset: usize,
    prefix: &str,
) -> Option<Vec<CompletionItem>> {
    let text = context(&doc.content, offset)?;
    if !text.contains("patch(") || !text.contains('[') {
        return None;
    }
    let owner = doc
        .index
        .symbols
        .iter()
        .filter(|symbol| {
            symbol.kind == tower_lsp::lsp_types::SymbolKind::TYPE_PARAMETER
                && symbol.owner_type.is_none()
                && symbol.start <= offset
                && offset <= symbol.end
        })
        .min_by_key(|symbol| symbol.end - symbol.start)?;
    Some(
        doc.index
            .symbols
            .iter()
            .filter(|symbol| {
                symbol.kind == tower_lsp::lsp_types::SymbolKind::PROPERTY
                    && symbol.owner_type.as_deref() == Some(owner.name.as_str())
                    && symbol.name.starts_with(prefix)
            })
            .map(|symbol| CompletionItem {
                label: symbol.name.clone(),
                kind: Some(CompletionItemKind::FIELD),
                detail: Some(symbol.detail.clone()),
                ..Default::default()
            })
            .collect(),
    )
}

/// Attributes can mention the declaration's name before its binding token.
pub(super) fn name_range(
    source: &str,
    start: usize,
    end: usize,
    name: &str,
) -> Option<(usize, usize)> {
    use tangi_core::lexer::{Lexer, token::TokenKind};
    let text = source.get(start..end.min(source.len()))?;
    let mut depth = 0usize;
    let mut after_fn = false;
    let mut first = None;
    for token in Lexer::new(text).tokenize() {
        match token.kind {
            TokenKind::AttributeStart => {
                depth += 1;
                continue;
            }
            TokenKind::LeftBracket if depth > 0 => {
                depth += 1;
                continue;
            }
            TokenKind::RightBracket if depth > 0 => {
                depth -= 1;
                continue;
            }
            _ if depth > 0 => continue,
            _ => {}
        }
        if text.get(token.span.start..token.span.end) == Some(name) {
            let range = (start + token.span.start, start + token.span.end);
            if after_fn {
                return Some(range);
            }
            first.get_or_insert(range);
        }
        after_fn = token.kind == TokenKind::Fn;
    }
    first
}

pub(super) fn record_default_references(
    source: &str,
    program: &tangi_core::parser::ast::TypedProgram,
    references: &mut tangi_core::reference::ReferenceTracker,
) {
    use tangi_core::parser::ast::{ExprKind, ItemKind};
    for item in &program.items {
        let ItemKind::TypeDecl(decl) = &item.kind else {
            continue;
        };
        for field in decl.def.record_fields() {
            let Some(default) = &field.default else {
                continue;
            };
            tangi_core::walk::walk_expr(default, &mut |expr| {
                let ExprKind::Member {
                    object,
                    field: name,
                } = &expr.kind
                else {
                    return;
                };
                if !matches!(&object.kind, ExprKind::Identifier(name) if name == "self") {
                    return;
                }
                let Some(target) = decl.def.record_fields().find(|candidate| {
                    candidate.name == *name && candidate.span.start < field.span.start
                }) else {
                    return;
                };
                let Some(start) = expr.span.end.checked_sub(name.len()) else {
                    return;
                };
                if source.get(start..expr.span.end) != Some(name.as_str()) {
                    return;
                }
                let mut site = expr.span;
                site.start = start;
                references.register_binding(name, target.span);
                references.record(target.span, site);
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declaration_name_skips_attribute_identifiers_and_nested_lists() {
        let source = "#[patch(only: [Model])]\n#[validate(Model)]\nexport brand Model = string";
        let range = name_range(source, 0, source.len(), "Model").unwrap();
        assert_eq!(range.0, source.rfind("Model").unwrap());
        assert_eq!(&source[range.0..range.1], "Model");
    }

    #[test]
    fn attribute_completion_stops_after_the_outer_bracket() {
        let source = "#[patch(only: [name])]\nconst value = 1";
        assert!(completions(source, source.len(), "").is_none());
        let source = "#[derive(P";
        let items = completions(source, source.len(), "P").unwrap();
        assert_eq!(
            items.into_iter().map(|item| item.label).collect::<Vec<_>>(),
            ["Patch"]
        );
    }
}
