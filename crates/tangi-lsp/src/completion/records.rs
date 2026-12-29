use std::collections::{HashMap, HashSet};

use tangi_core::interop::TsType;
use tangi_core::lexer::{Lexer, token::TokenKind};
use tower_lsp::lsp_types::{CompletionItem, CompletionTextEdit, InsertTextFormat, Range, TextEdit};

use super::{SymbolIndex, type_field_completions};
use crate::offset_to_position;

/// Offer only unsupplied keys at the immediate field position of a named
/// record literal. Lexical delimiters keep strings, comments and nested values
/// from being mistaken for separators, even while the literal is unfinished.
pub(crate) fn completions<'a>(
    source: &str,
    offset: usize,
    prefix: &str,
    type_map: &HashMap<String, String>,
    index: &SymbolIndex,
    imported_type: impl Fn(&str) -> Option<&'a TsType>,
) -> Option<Vec<CompletionItem>> {
    let tokens = Lexer::new(source).tokenize();
    let start = offset - prefix.len();
    let mut stack = Vec::new();
    for (i, token) in tokens.iter().enumerate() {
        if token.span.start >= start {
            break;
        }
        match token.kind {
            TokenKind::LeftBrace | TokenKind::LeftParen | TokenKind::LeftBracket => stack.push(i),
            TokenKind::RightBrace | TokenKind::RightParen | TokenKind::RightBracket => {
                stack.pop();
            }
            _ => {}
        }
    }
    let &open = stack.last()?;
    if tokens[open].kind != TokenKind::LeftBrace {
        return None;
    }
    let name_index = open.checked_sub(1)?;
    let TokenKind::Identifier(name) = &tokens[name_index].kind else {
        return None;
    };
    if !name.chars().next()?.is_uppercase()
        || name_index.checked_sub(1).is_some_and(|i| {
            matches!(
                tokens[i].kind,
                TokenKind::Match
                    | TokenKind::For
                    | TokenKind::Impl
                    | TokenKind::Struct
                    | TokenKind::Enum
            )
        })
    {
        return None;
    }

    let mut supplied = HashSet::new();
    let mut depth = 0usize;
    let mut field_start = true;
    let mut at_key = false;
    let mut replacement_end = offset;
    let mut cursor_seen = false;
    let mut has_colon = false;
    for (i, token) in tokens.iter().enumerate().skip(open + 1) {
        if depth == 0 {
            // A comma touching the prefix belongs to the previous field. Let
            // the next token determine the full label range and existing colon.
            if !cursor_seen && (token.span.end > start || token.span.start >= start) {
                cursor_seen = true;
                at_key =
                    field_start && (token.span.start >= start || token.kind.ident_role().is_some());
                if at_key && token.kind.ident_role().is_some() && token.span.start <= start {
                    replacement_end = token.span.end;
                    has_colon = tokens
                        .get(i + 1)
                        .is_some_and(|t| t.kind == TokenKind::Colon);
                }
            }
            if field_start && token.kind.ident_role().is_some() {
                if !(token.span.start <= start && start <= token.span.end) {
                    supplied.insert(&source[token.span.start..token.span.end]);
                }
                field_start = false;
            } else if token.kind == TokenKind::Comma {
                field_start = true;
            } else if token.kind != TokenKind::Eof {
                field_start = false;
            }
        }
        match token.kind {
            TokenKind::LeftBrace | TokenKind::LeftParen | TokenKind::LeftBracket => depth += 1,
            TokenKind::RightBrace if depth == 0 => break,
            TokenKind::RightBrace | TokenKind::RightParen | TokenKind::RightBracket => {
                depth = depth.saturating_sub(1);
            }
            _ => {}
        }
    }
    if !at_key {
        return None;
    }
    let mut items = type_field_completions(name, "", type_map, index, imported_type);
    if items.is_empty() {
        return None;
    }
    let range = Range::new(
        offset_to_position(source, start),
        offset_to_position(source, replacement_end),
    );
    items.retain(|item| item.label.starts_with(prefix) && !supplied.contains(item.label.as_str()));
    for item in &mut items {
        let text = if has_colon {
            item.label.clone()
        } else {
            format!("{}: ${{1}}", item.label)
        };
        item.insert_text = None;
        item.insert_text_format = Some(InsertTextFormat::SNIPPET);
        item.text_edit = Some(CompletionTextEdit::Edit(TextEdit::new(range, text)));
    }
    Some(items)
}
