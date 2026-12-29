use tangi_core::checker::Type;
use tangi_core::lexer::Lexer;
use tangi_core::parser::ast::{ExprKind, TypedProgram};
use tower_lsp::lsp_types::{
    InlayHint, InlayHintKind, InlayHintLabel, InlayHintTooltip, MarkupContent, MarkupKind, Range,
};

use super::{offset_to_position, offset_to_range};

pub(super) struct OperatorInfo {
    pub start: usize,
    pub end: usize,
    pub position: usize,
    pub label: String,
    pub explanation: String,
}

fn known_type(ty: &Type) -> Option<String> {
    if ty.is_undetermined() || matches!(ty, Type::Error) {
        return None;
    }
    let rendered = ty.to_string();
    (!rendered.contains("?T") && !rendered.contains("unknown") && !rendered.contains("<error>"))
        .then_some(rendered)
}

/// Operator locations come from the typed AST and lexer, never textual matches
/// in strings or comments. All offsets remain bytes until the LSP boundary.
pub(super) fn operators(source: &str, program: &TypedProgram) -> Vec<OperatorInfo> {
    let mut result = Vec::new();
    tangi_core::walk::walk_program(program, &mut |expr| {
        let (start, end, position, label, explanation) = match &expr.kind {
            ExprKind::Pipe { left, right } => {
                let Some(input) = known_type(&left.ty) else {
                    return;
                };
                let Some(gap) = source.get(left.span.end..right.span.start) else {
                    return;
                };
                let Some(token) = Lexer::new(gap)
                    .tokenize_with_trivia()
                    .into_iter()
                    .find(|token| gap.get(token.span.start..token.span.end) == Some("|>"))
                else {
                    return;
                };
                let output = known_type(&expr.ty)
                    .map(|ty| format!("\n\nPipeline result: `{ty}`."))
                    .unwrap_or_default();
                (
                    left.span.end + token.span.start,
                    left.span.end + token.span.end,
                    source[..left.span.end].trim_end().len(),
                    format!(": {input}"),
                    format!(
                        "Pipe input: `{input}`.\n\n`|>` passes this value as the first argument of the next stage.{output}"
                    ),
                )
            }
            ExprKind::Match { subject, arms } => {
                let Some(input) = known_type(&subject.ty) else {
                    return;
                };
                let Some(first) = arms.first() else { return };
                let Some(gap) = source.get(subject.span.end..first.body.span.start) else {
                    return;
                };
                let Some(token) = Lexer::new(gap)
                    .tokenize_with_trivia()
                    .into_iter()
                    .find(|token| gap.get(token.span.start..token.span.end) == Some("|>"))
                else {
                    return;
                };
                (
                    subject.span.end + token.span.start,
                    subject.span.end + token.span.end,
                    source[..subject.span.end].trim_end().len(),
                    format!(": {input}"),
                    format!(
                        "Pipe input: `{input}`.\n\nThis pipeline matches the value against the next stage's patterns."
                    ),
                )
            }
            ExprKind::Unwrap(inner) => {
                let Some(output) = known_type(&expr.ty) else {
                    return;
                };
                let Some(input) = known_type(&inner.ty) else {
                    return;
                };
                let propagation = if let Some(error) = inner.ty.result_err().and_then(known_type) {
                    format!(
                        "Continues with the `Ok` value of type `{output}`; propagates `Err` of type `{error}`. In a `collect` block, errors are accumulated instead of returning immediately."
                    )
                } else if inner.ty.option_inner().is_some() {
                    format!(
                        "Continues with the `Some` value of type `{output}`; propagates `None` to the enclosing Option-returning context."
                    )
                } else {
                    return;
                };
                let Some(gap) = source.get(inner.span.end..expr.span.end) else {
                    return;
                };
                let Some(token) = Lexer::new(gap)
                    .tokenize_with_trivia()
                    .into_iter()
                    .find(|token| gap.get(token.span.start..token.span.end) == Some("?"))
                else {
                    return;
                };
                (
                    inner.span.end + token.span.start,
                    inner.span.end + token.span.end,
                    expr.span.end,
                    format!(": {output}"),
                    format!("`{input}` → `{output}`\n\n{propagation}"),
                )
            }
            _ => return,
        };
        result.push(OperatorInfo {
            start,
            end,
            position,
            label,
            explanation,
        });
    });
    result.sort_by_key(|info| (info.position, info.start));
    result
}

pub(super) fn hints(source: &str, program: &TypedProgram, range: Range) -> Vec<InlayHint> {
    operators(source, program)
        .into_iter()
        .filter_map(|info| {
            let position = offset_to_position(source, info.position);
            if position < range.start || position > range.end {
                return None;
            }
            Some(InlayHint {
                position,
                label: InlayHintLabel::String(info.label),
                kind: Some(InlayHintKind::TYPE),
                text_edits: None,
                tooltip: Some(InlayHintTooltip::MarkupContent(MarkupContent {
                    kind: MarkupKind::Markdown,
                    value: info.explanation,
                })),
                padding_left: Some(true),
                padding_right: Some(false),
                data: None,
            })
        })
        .collect()
}

pub(super) fn hover(
    source: &str,
    program: &TypedProgram,
    offset: usize,
) -> Option<tower_lsp::lsp_types::Hover> {
    if !matches!(source.as_bytes().get(offset), Some(b'|' | b'>' | b'?')) {
        return None;
    }
    let info = operators(source, program)
        .into_iter()
        .find(|info| info.start <= offset && offset < info.end)?;
    Some(tower_lsp::lsp_types::Hover {
        contents: tower_lsp::lsp_types::HoverContents::Markup(MarkupContent {
            kind: MarkupKind::Markdown,
            value: info.explanation,
        }),
        range: Some(offset_to_range(source, info.start, info.end)),
    })
}
