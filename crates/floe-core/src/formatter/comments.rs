use crate::parse::extra::SrcSpan;
use crate::pretty::{self, Document};
use crate::syntax::SyntaxNode;

use super::Formatter;

impl Formatter<'_> {
    pub(super) fn body_start(node: &SyntaxNode) -> u32 {
        node.children_with_tokens()
            .find(|t| t.kind() == crate::syntax::SyntaxKind::L_BRACE)
            .map_or_else(
                || node.text_range().start().into(),
                |t| t.text_range().end().into(),
            )
    }

    // The parser often consumes following trivia inside the previous child.
    // Use the last real token, not the enclosing rowan range, as the boundary.
    pub(super) fn content_end(node: &SyntaxNode) -> u32 {
        let mut token = node.last_token();
        while let Some(t) = token {
            if t.text_range().start() < node.text_range().start() {
                break;
            }
            if !t.kind().is_trivia() {
                return t.text_range().end().into();
            }
            token = t.prev_token();
        }
        node.text_range().start().into()
    }

    pub(super) fn text(&self, span: SrcSpan) -> &str {
        &self.source[span.start as usize..span.end as usize]
    }

    pub(super) fn between(&self, from: u32, to: u32) -> &[SrcSpan] {
        let rest = &self.comments[self.comments.partition_point(|s| s.start < from)..];
        &rest[..rest.partition_point(|s| s.start < to)]
    }

    pub(super) fn same_line(&self, from: u32, to: u32) -> bool {
        !self.source[from as usize..to as usize].contains('\n')
    }

    /// Emit only comments in the gap, never those owned by nested expressions.
    /// A trailing comment precedes the line break separating two entries.
    pub(super) fn emit_gap(
        &self,
        docs: &mut Vec<Document>,
        mut from: u32,
        to: u32,
        list: bool,
    ) -> bool {
        let comments = self.between(from, to);
        for &c in comments {
            let trailing = !docs.is_empty()
                && self.same_line(from, c.start)
                && (!list
                    || self.text(c).starts_with("//")
                    || self.source[c.end as usize..to as usize].contains('\n'));
            if trailing {
                docs.push(pretty::str(" "));
            } else {
                if !list && !docs.is_empty() && self.has_empty_line_between(from, c.start) {
                    docs.push(pretty::line());
                }
                docs.push(pretty::line());
            }
            docs.push(pretty::str(self.text(c)));
            from = c.end;
        }
        !comments.is_empty()
    }
}
