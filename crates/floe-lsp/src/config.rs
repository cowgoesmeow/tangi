//! Editor support for the static configuration language, before a project exists.
use std::path::Path;

use tower_lsp::lsp_types::{
    CompletionItem, CompletionItemKind, CompletionTextEdit, Range, TextEdit, Url,
};

use floe_core::diagnostic::Diagnostic;
use floe_core::environment::{self, Runtime};
use floe_core::lexer::{Lexer, span::Span, token::TokenKind};

use super::completion::{is_in_comment, is_in_string_literal};

pub(super) fn is_config(uri: &Url) -> bool {
    environment::is_config_file(Path::new(uri.path()))
}

pub(super) fn diagnostics(path: &Path, source: &str) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    if let Some(message) = environment::precedence_warning(path) {
        diagnostics.push(Diagnostic::warning(message, Span::new(0, 0, 1, 1)));
    }
    if let Err(message) = environment::validate_source(path, source) {
        diagnostics.push(Diagnostic::error(message, Span::new(0, source.len(), 1, 1)));
    }
    diagnostics
}

pub(super) fn help(word: &str) -> Option<&'static str> {
    Some(match word {
        "defineConfig" => {
            "Built-in from `floe/config`. Validates a static runtime configuration without executing the file."
        }
        "runtime" => "Runtime profile: `es`, `browser`, `worker`, `node` or `bun`.",
        "environments" => "Named targets. Shared modules must pass in every selected environment.",
        "types" => "Additional declaration packages or relative `.d.ts` paths that supply globals.",
        "conditions" => "Additional package export conditions for module resolution.",
        "include" => "Package-relative file globs selecting this environment.",
        "extends" => "Relative path to a base `.jsonc` file.",
        _ => return None,
    })
}

fn item(label: &str, kind: CompletionItemKind) -> CompletionItem {
    CompletionItem {
        label: label.to_owned(),
        kind: Some(kind),
        detail: help(label).map(str::to_owned),
        ..CompletionItem::default()
    }
}

/// The cursor is commonly in an unfinished record or string. Use the Floe
/// lexer so braces in comments and glob strings do not affect nesting.
pub(super) fn completions(
    source: &str,
    offset: usize,
    prefix: &str,
) -> Option<Vec<CompletionItem>> {
    if is_in_comment(source, offset) {
        return Some(Vec::new());
    }
    let before = &source[..offset];
    let in_string = is_in_string_literal(source, offset);
    let head = if in_string {
        before.rsplit_once('"')?.0
    } else {
        before.strip_suffix(prefix)?
    };
    let mut stack = Vec::new();
    let mut last = "";
    let mut prior = "";
    let mut lexer = Lexer::new(head);
    loop {
        let token = lexer.next_token();
        match token.kind {
            TokenKind::Eof => break,
            TokenKind::LeftBrace => stack.push(if last == ":" { prior } else { last }),
            TokenKind::RightBrace => {
                stack.pop();
            }
            _ => {}
        }
        prior = last;
        last = &head[token.span.start..token.span.end];
    }
    let parent = stack.last().copied();
    if in_string {
        if last == "from" {
            let mut module = item("floe/config", CompletionItemKind::MODULE);
            let start = super::offset_to_position(source, head.len() + 1);
            let end = super::offset_to_position(source, offset);
            module.text_edit = Some(CompletionTextEdit::Edit(TextEdit::new(
                Range::new(start, end),
                module.label.clone(),
            )));
            return Some(vec![module]);
        }
        if last == ":" && (prior == "runtime" || parent == Some("environments")) {
            return Some(
                [
                    Runtime::Es,
                    Runtime::Browser,
                    Runtime::Node,
                    Runtime::Bun,
                    Runtime::Worker,
                ]
                .into_iter()
                .map(|runtime| runtime.as_str())
                .filter(|name| name.starts_with(prefix))
                .map(|name| item(name, CompletionItemKind::ENUM_MEMBER))
                .collect(),
            );
        }
        return Some(Vec::new());
    }
    if parent == Some("import") || (last == "=" && "defineConfig".starts_with(prefix)) {
        return Some(vec![item("defineConfig", CompletionItemKind::FUNCTION)]);
    }
    if !matches!(last, "{" | ",") || parent.is_none() {
        return None;
    }
    let fields: &[&str] = match parent {
        Some("environments") => &[],
        _ if stack.contains(&"environments") => &["runtime", "types", "conditions", "include"],
        _ => &["runtime", "environments", "types", "conditions", "extends"],
    };
    Some(
        fields
            .iter()
            .filter(|name| name.starts_with(prefix))
            .map(|name| item(name, CompletionItemKind::PROPERTY))
            .collect(),
    )
}
