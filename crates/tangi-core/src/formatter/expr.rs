use crate::pretty::{self, Document};
use crate::syntax::{SyntaxKind, SyntaxNode, token_names_member};

use super::Formatter;

enum NamedArgValue {
    Ident(String),
    Other,
    None,
}

pub(crate) enum PipeSegment {
    Node(SyntaxNode),
    Token(crate::syntax::SyntaxToken),
}

impl Formatter<'_> {
    pub(super) fn fmt_for(&mut self, node: &SyntaxNode) -> Document {
        let mut docs = Vec::new();
        let mut needs_space = false;
        for element in node.children_with_tokens() {
            match element {
                rowan::NodeOrToken::Node(child) => {
                    if needs_space {
                        docs.push(pretty::str(" "));
                    }
                    if child.kind() == SyntaxKind::GROUPED_EXPR {
                        // This grouping delimits the source, not source parentheses.
                        for part in child.children_with_tokens() {
                            match part {
                                rowan::NodeOrToken::Node(expr) => docs.push(self.fmt_node(&expr)),
                                rowan::NodeOrToken::Token(token)
                                    if matches!(
                                        token.kind(),
                                        SyntaxKind::COMMENT | SyntaxKind::BLOCK_COMMENT
                                    ) =>
                                {
                                    docs.push(pretty::str(token.text()));
                                    docs.push(if token.kind() == SyntaxKind::COMMENT {
                                        pretty::line()
                                    } else {
                                        pretty::str(" ")
                                    });
                                }
                                rowan::NodeOrToken::Token(token) if !token.kind().is_trivia() => {
                                    docs.push(pretty::str(token.text()))
                                }
                                _ => {}
                            }
                        }
                    } else {
                        docs.push(self.fmt_node(&child));
                    }
                    needs_space = true;
                }
                rowan::NodeOrToken::Token(token)
                    if matches!(
                        token.kind(),
                        SyntaxKind::COMMENT | SyntaxKind::BLOCK_COMMENT
                    ) =>
                {
                    if needs_space {
                        docs.push(pretty::str(" "));
                    }
                    docs.push(pretty::str(token.text()));
                    docs.push(if token.kind() == SyntaxKind::COMMENT {
                        pretty::line()
                    } else {
                        pretty::str(" ")
                    });
                    needs_space = false;
                }
                rowan::NodeOrToken::Token(token) if !token.kind().is_trivia() => {
                    match token.kind() {
                        SyntaxKind::COMMA => {
                            docs.push(pretty::str(", "));
                            needs_space = false;
                        }
                        SyntaxKind::R_PAREN => {
                            docs.push(pretty::str(")"));
                            needs_space = true;
                        }
                        _ => {
                            if needs_space {
                                docs.push(pretty::str(" "));
                            }
                            docs.push(pretty::str(token.text()));
                            needs_space = token.kind() != SyntaxKind::L_PAREN;
                        }
                    }
                }
                _ => {}
            }
        }
        pretty::concat(docs)
    }

    // ── Block ───────────────────────────────────────────────────

    pub(crate) fn fmt_block(&mut self, node: &SyntaxNode) -> Document {
        self.fmt_body(node, false)
    }

    pub(super) fn fmt_test(&mut self, node: &SyntaxNode) -> Document {
        let name = node
            .children_with_tokens()
            .filter_map(|t| t.into_token())
            .find(|t| t.kind() == SyntaxKind::STRING);
        let Some(name) = name else {
            return self.fmt_verbatim(node);
        };
        let mut parts = vec![
            pretty::str(if node.kind() == SyntaxKind::PROPERTY_BLOCK {
                "property "
            } else {
                "test "
            }),
            pretty::str(name.text()),
        ];
        if node.kind() == SyntaxKind::PROPERTY_BLOCK {
            parts.push(pretty::str(" "));
            parts.push(pretty::group(self.fmt_list_body(node, "(", ")", false)));
        }
        parts.push(pretty::str(" "));
        parts.push(self.fmt_body(node, true));
        pretty::concat(parts)
    }

    fn fmt_body(&mut self, node: &SyntaxNode, test: bool) -> Document {
        let mut children = node.children_with_tokens();
        let Some(open) = children.find(|t| t.kind() == SyntaxKind::L_BRACE) else {
            return self.fmt_verbatim(node);
        };
        let mut prev = open.text_range().end().into();
        let mut inner = Vec::new();
        let mut entries = children
            .filter(|c| !c.kind().is_trivia() && c.kind() != SyntaxKind::R_BRACE)
            .peekable();
        let mut first = true;
        while let Some(entry) = entries.next() {
            let start = entry.text_range().start().into();
            let gap = self.between(prev, start);
            let after_comments = gap.last().map_or(prev, |c| c.end);
            self.emit_gap(&mut inner, prev, start, false);
            if !first
                && (self.has_empty_line_between(after_comments, start)
                    || (!test && entries.peek().is_none()))
            {
                inner.push(pretty::line());
            }
            inner.push(pretty::line());
            match entry {
                rowan::NodeOrToken::Node(child) => {
                    prev = Self::content_end(&child);
                    inner.push(self.fmt_node(&child));
                }
                rowan::NodeOrToken::Token(tok) => {
                    prev = tok.text_range().end().into();
                    inner.push(pretty::str(tok.text()));
                }
            }
            first = false;
        }
        self.emit_gap(&mut inner, prev, Self::content_end(node), false);
        if inner.is_empty() {
            return pretty::str("{}");
        }
        pretty::concat(vec![
            pretty::str("{"),
            pretty::nest(4, pretty::concat(inner)),
            pretty::line(),
            pretty::str("}"),
        ])
    }

    // ── Pipe ────────────────────────────────────────────────────

    pub(crate) fn fmt_pipe(&mut self, node: &SyntaxNode) -> Document {
        let mut segments = Vec::new();
        let mut ops: Vec<&'static str> = Vec::new();
        self.collect_pipe_segments(node, &mut segments, &mut ops);

        if segments.is_empty() {
            return pretty::nil();
        }

        // Nest only the break + operator, NOT the segment content.
        // This way, forced breaks inside a segment (e.g. a match) see only
        // their own indent stack, not the pipe's continuation indent.
        let first = self.fmt_pipe_segment(&segments[0]);
        let mut docs = vec![first];
        let bounds = |segment: &PipeSegment| match segment {
            PipeSegment::Node(n) => (u32::from(n.text_range().start()), Self::content_end(n)),
            PipeSegment::Token(t) => (t.text_range().start().into(), t.text_range().end().into()),
        };
        for i in 1..segments.len() {
            let op_with_space = if ops[i - 1] == "|>" { "|> " } else { "|>? " };
            let mut step = Vec::new();
            if self.emit_gap(
                &mut step,
                bounds(&segments[i - 1]).1,
                bounds(&segments[i]).0,
                false,
            ) {
                docs.push(pretty::force_break());
            }
            step.push(pretty::break_("", " "));
            step.push(pretty::str(op_with_space));
            docs.push(pretty::nest(4, pretty::concat(step)));
            docs.push(self.fmt_pipe_segment(&segments[i]));
        }

        pretty::group(pretty::concat(docs))
    }

    fn collect_pipe_segments(
        &self,
        node: &SyntaxNode,
        segments: &mut Vec<PipeSegment>,
        ops: &mut Vec<&'static str>,
    ) {
        if node.kind() != SyntaxKind::PIPE_EXPR {
            segments.push(PipeSegment::Node(node.clone()));
            return;
        }

        let mut op: &'static str = "|>";
        let mut left_nodes = Vec::new();
        let mut right_nodes = Vec::new();
        let mut past_pipe = false;

        for child_or_tok in node.children_with_tokens() {
            match child_or_tok {
                rowan::NodeOrToken::Token(tok) => {
                    if tok.kind() == SyntaxKind::PIPE {
                        past_pipe = true;
                        op = "|>";
                    } else if tok.kind() == SyntaxKind::PIPE_UNWRAP {
                        past_pipe = true;
                        op = "|>?";
                    } else if !tok.kind().is_trivia() {
                        if past_pipe {
                            right_nodes.push(PipeSegment::Token(tok));
                        } else {
                            left_nodes.push(PipeSegment::Token(tok));
                        }
                    }
                }
                rowan::NodeOrToken::Node(child) => {
                    if past_pipe {
                        right_nodes.push(PipeSegment::Node(child));
                    } else if child.kind() == SyntaxKind::PIPE_EXPR {
                        self.collect_pipe_segments(&child, segments, ops);
                    } else {
                        left_nodes.push(PipeSegment::Node(child));
                    }
                }
            }
        }

        for ln in left_nodes {
            segments.push(ln);
        }
        ops.push(op);
        for rn in right_nodes {
            segments.push(rn);
        }
    }

    fn fmt_pipe_segment(&mut self, seg: &PipeSegment) -> Document {
        match seg {
            PipeSegment::Node(node) => self.fmt_node(node),
            PipeSegment::Token(tok) => pretty::str(tok.text()),
        }
    }

    // ── Conditional ────────────────────────────────────────────

    pub(crate) fn fmt_if(&mut self, node: &SyntaxNode) -> Document {
        let mut parts = Vec::new();
        let mut prev = node.text_range().start().into();
        for child in node.children_with_tokens() {
            if child.kind().is_trivia() {
                continue;
            }
            if !parts.is_empty() {
                let commented =
                    self.emit_gap(&mut parts, prev, child.text_range().start().into(), false);
                parts.push(if commented {
                    pretty::line()
                } else {
                    pretty::str(" ")
                });
            }
            match child {
                rowan::NodeOrToken::Node(child) => {
                    prev = Self::content_end(&child);
                    parts.push(self.fmt_node(&child));
                }
                rowan::NodeOrToken::Token(token) => {
                    prev = token.text_range().end().into();
                    parts.push(pretty::str(token.text()));
                }
            }
        }
        pretty::concat(parts)
    }

    // ── Match ───────────────────────────────────────────────────

    pub(crate) fn fmt_match(&mut self, node: &SyntaxNode) -> Document {
        let mut parts = vec![pretty::str("match")];

        let mut wrote_subject = false;
        for child in node.children() {
            if child.kind() == SyntaxKind::MATCH_ARM {
                break;
            }
            if !wrote_subject {
                parts.push(pretty::str(" "));
                parts.push(self.fmt_node(&child));
                wrote_subject = true;
            }
        }
        if !wrote_subject {
            // Subjectless match (piped): the first non-trivia token after `match` is `{`
            let is_subjectless = {
                let mut past_kw = false;
                let mut result = false;
                for t in node.children_with_tokens() {
                    if let Some(tok) = t.as_token() {
                        if tok.kind() == SyntaxKind::KW_MATCH {
                            past_kw = true;
                            continue;
                        }
                        if past_kw && !tok.kind().is_trivia() {
                            result = tok.kind() == SyntaxKind::L_BRACE;
                            break;
                        }
                    }
                }
                result
            };
            if !is_subjectless {
                parts.push(pretty::str(" "));
                parts.push(self.fmt_expr_after_keyword(node, SyntaxKind::KW_MATCH));
            }
        }

        parts.push(pretty::str(" {"));

        let arms: Vec<_> = node
            .children()
            .filter(|c| c.kind() == SyntaxKind::MATCH_ARM)
            .collect();

        let mut arm_docs = Vec::new();
        let mut prev = Self::body_start(node);
        for arm in &arms {
            self.emit_gap(&mut arm_docs, prev, arm.text_range().start().into(), false);
            prev = Self::content_end(arm);
            arm_docs.push(pretty::line());
            arm_docs.push(self.fmt_match_arm(arm));
            arm_docs.push(pretty::str(","));
        }
        self.emit_gap(&mut arm_docs, prev, Self::content_end(node), false);

        parts.push(pretty::nest(4, pretty::concat(arm_docs)));
        parts.push(pretty::line());
        parts.push(pretty::str("}"));

        pretty::concat(parts)
    }

    fn fmt_match_arm(&mut self, node: &SyntaxNode) -> Document {
        let mut parts = Vec::new();
        for pattern in node.children().filter(|c| c.kind() == SyntaxKind::PATTERN) {
            if !parts.is_empty() {
                parts.push(pretty::str(" | "));
            }
            parts.push(self.fmt_pattern(&pattern));
        }

        // Guard: when expr
        if let Some(guard) = node
            .children()
            .find(|c| c.kind() == SyntaxKind::MATCH_GUARD)
        {
            parts.push(pretty::str(" when "));
            for t in guard.children_with_tokens() {
                if let Some(tok) = t.as_token() {
                    if tok.kind() == SyntaxKind::KW_WHEN || tok.kind().is_trivia() {
                        continue;
                    }
                    parts.push(pretty::str(tok.text()));
                    break;
                }
                if let Some(child) = t.into_node() {
                    parts.push(self.fmt_node(&child));
                    break;
                }
            }
        }

        // Body: expression after ->
        let body_node = {
            let mut past_arrow = false;
            let mut found = None;
            for t in node.children_with_tokens() {
                if let Some(tok) = t.as_token() {
                    if tok.kind() == SyntaxKind::THIN_ARROW {
                        past_arrow = true;
                    }
                } else if let Some(child) = t.into_node()
                    && past_arrow
                {
                    found = Some(child);
                    break;
                }
            }
            found
        };

        let break_after_arrow = body_node.as_ref().is_some_and(|n| {
            n.kind() == SyntaxKind::JSX_ELEMENT && self.jsx_has_multiline_props(n)
        });

        if break_after_arrow {
            parts.push(pretty::str(" ->"));
            parts.push(pretty::nest(
                4,
                pretty::concat(vec![
                    pretty::line(),
                    self.fmt_node(body_node.as_ref().unwrap()),
                ]),
            ));
            return pretty::concat(parts);
        }

        parts.push(pretty::str(" -> "));

        if let Some(body) = body_node {
            parts.push(self.fmt_node(&body));
        } else {
            // Token-only body
            let mut past_arrow = false;
            for t in node.children_with_tokens() {
                if let Some(tok) = t.as_token() {
                    if tok.kind() == SyntaxKind::THIN_ARROW {
                        past_arrow = true;
                        continue;
                    }
                    if past_arrow && !tok.kind().is_trivia() {
                        parts.push(pretty::str(tok.text()));
                        break;
                    }
                }
            }
        }

        pretty::concat(parts)
    }

    #[allow(clippy::too_many_lines)]
    pub(crate) fn fmt_pattern(&mut self, node: &SyntaxNode) -> Document {
        if let Some(target) = node
            .children()
            .find(|child| child.kind() == SyntaxKind::TYPE_EXPR)
            && node
                .children_with_tokens()
                .filter_map(|child| child.into_token())
                .any(|token| token.kind() == SyntaxKind::IDENT && token.text() == "is")
        {
            return pretty::concat([pretty::str("is "), self.fmt_type_expr(&target)]);
        }
        let sub_patterns: Vec<_> = node
            .children()
            .filter(|c| c.kind() == SyntaxKind::PATTERN)
            .collect();

        for t in node.children_with_tokens() {
            if let Some(tok) = t.as_token() {
                match tok.kind() {
                    SyntaxKind::UNDERSCORE => return pretty::str("_"),
                    SyntaxKind::BOOL
                    | SyntaxKind::NULL
                    | SyntaxKind::STRING
                    | SyntaxKind::NUMBER => {
                        if self.has_token(node, SyntaxKind::DOT_DOT) {
                            let numbers: Vec<_> = node
                                .children_with_tokens()
                                .filter_map(|t| t.into_token())
                                .filter(|t| t.kind() == SyntaxKind::NUMBER)
                                .collect();
                            if numbers.len() >= 2 {
                                return pretty::concat(vec![
                                    pretty::str(numbers[0].text()),
                                    pretty::str(".."),
                                    pretty::str(numbers[1].text()),
                                ]);
                            }
                        }
                        return pretty::str(tok.text());
                    }
                    SyntaxKind::IDENT => {
                        let name = tok.text().to_string();
                        if name.starts_with(char::is_uppercase) {
                            let mut parts = vec![pretty::str(name)];
                            let named_fields: Vec<_> = node
                                .children()
                                .filter(|c| c.kind() == SyntaxKind::VARIANT_FIELD_PATTERN)
                                .collect();
                            if !named_fields.is_empty() {
                                parts.push(pretty::str(" { "));
                                for (i, field) in named_fields.iter().enumerate() {
                                    if i > 0 {
                                        parts.push(pretty::str(", "));
                                    }
                                    parts.push(self.fmt_variant_field_pattern(field));
                                }
                                parts.push(pretty::str(" }"));
                            } else if !sub_patterns.is_empty() {
                                parts.push(pretty::str("("));
                                for (i, p) in sub_patterns.iter().enumerate() {
                                    if i > 0 {
                                        parts.push(pretty::str(", "));
                                    }
                                    parts.push(self.fmt_pattern(p));
                                }
                                parts.push(pretty::str(")"));
                            }
                            return pretty::concat(parts);
                        }
                        return pretty::str(name);
                    }
                    SyntaxKind::L_PAREN => {
                        let mut parts = vec![pretty::str("(")];
                        for (i, p) in sub_patterns.iter().enumerate() {
                            if i > 0 {
                                parts.push(pretty::str(", "));
                            }
                            parts.push(self.fmt_pattern(p));
                        }
                        parts.push(pretty::str(")"));
                        return pretty::concat(parts);
                    }
                    SyntaxKind::L_BRACKET => {
                        let mut parts = vec![pretty::str("[")];
                        let mut first_elem = true;
                        let mut saw_dotdot = false;
                        for inner in node.children_with_tokens() {
                            match &inner {
                                rowan::NodeOrToken::Token(t) => match t.kind() {
                                    SyntaxKind::DOT_DOT => {
                                        if !first_elem {
                                            parts.push(pretty::str(", "));
                                        }
                                        parts.push(pretty::str(".."));
                                        saw_dotdot = true;
                                        first_elem = false;
                                    }
                                    SyntaxKind::IDENT if saw_dotdot => {
                                        parts.push(pretty::str(t.text()));
                                        saw_dotdot = false;
                                    }
                                    SyntaxKind::UNDERSCORE if saw_dotdot => {
                                        parts.push(pretty::str("_"));
                                        saw_dotdot = false;
                                    }
                                    _ => {}
                                },
                                rowan::NodeOrToken::Node(child)
                                    if child.kind() == SyntaxKind::PATTERN =>
                                {
                                    if !first_elem {
                                        parts.push(pretty::str(", "));
                                    }
                                    parts.push(self.fmt_pattern(child));
                                    first_elem = false;
                                }
                                rowan::NodeOrToken::Node(_) => {}
                            }
                        }
                        parts.push(pretty::str("]"));
                        return pretty::concat(parts);
                    }
                    SyntaxKind::L_BRACE => {
                        let mut parts = vec![pretty::str("{ ")];
                        let fields = node
                            .children()
                            .filter(|c| c.kind() == SyntaxKind::VARIANT_FIELD_PATTERN);
                        for (i, field) in fields.enumerate() {
                            if i > 0 {
                                parts.push(pretty::str(", "));
                            }
                            parts.push(self.fmt_variant_field_pattern(&field));
                        }
                        parts.push(pretty::str(" }"));
                        return pretty::concat(parts);
                    }
                    _ => {}
                }
            }
        }
        pretty::nil()
    }

    /// Format one field in a brace-form variant pattern: either shorthand
    /// (`width`) or a rename/nested pattern (`width: pat`).
    fn fmt_variant_field_pattern(&mut self, node: &SyntaxNode) -> Document {
        let name = node
            .children_with_tokens()
            .filter_map(|t| t.into_token())
            .find(|t| t.kind() == SyntaxKind::IDENT)
            .map(|t| t.text().to_string())
            .unwrap_or_default();
        let nested = node.children().find(|c| c.kind() == SyntaxKind::PATTERN);
        match nested {
            Some(p) => pretty::concat(vec![
                pretty::str(name),
                pretty::str(": "),
                self.fmt_pattern(&p),
            ]),
            None => pretty::str(name),
        }
    }

    // ── Binary / Unary ──────────────────────────────────────────

    pub(crate) fn fmt_binary(&mut self, node: &SyntaxNode) -> Document {
        let mut parts = Vec::new();
        let mut phase = 0;

        for child_or_tok in node.children_with_tokens() {
            match child_or_tok {
                rowan::NodeOrToken::Node(child) => {
                    if phase == 0 {
                        parts.push(self.fmt_node(&child));
                        phase = 1;
                    } else {
                        parts.push(self.fmt_node(&child));
                        phase = 3;
                    }
                }
                rowan::NodeOrToken::Token(tok) => {
                    if tok.kind().is_trivia() {
                        continue;
                    }
                    let op_str = match tok.kind() {
                        SyntaxKind::PLUS => Some("+"),
                        SyntaxKind::MINUS => Some("-"),
                        SyntaxKind::STAR => Some("*"),
                        SyntaxKind::SLASH => Some("/"),
                        SyntaxKind::PERCENT => Some("%"),
                        SyntaxKind::EQUAL_EQUAL => Some("=="),
                        SyntaxKind::BANG_EQUAL => Some("!="),
                        SyntaxKind::LESS_THAN => Some("<"),
                        SyntaxKind::GREATER_THAN => Some(">"),
                        SyntaxKind::LESS_EQUAL => Some("<="),
                        SyntaxKind::GREATER_EQUAL => Some(">="),
                        SyntaxKind::AMP_AMP => Some("&&"),
                        SyntaxKind::PIPE_PIPE => Some("||"),
                        SyntaxKind::IDENT if phase == 1 && tok.text() == "is" => Some("is"),
                        SyntaxKind::IDENT if phase == 1 && tok.text() == "implies" => {
                            Some("implies")
                        }
                        _ => None,
                    };
                    if let Some(op) = op_str {
                        parts.push(pretty::str(" "));
                        parts.push(pretty::str(op));
                        parts.push(pretty::str(" "));
                        phase = 2;
                    } else if phase == 0 {
                        parts.push(pretty::str(tok.text()));
                        phase = 1;
                    } else if phase >= 2 {
                        parts.push(pretty::str(tok.text()));
                        phase = 3;
                    }
                }
            }
        }
        pretty::concat(parts)
    }

    pub(crate) fn fmt_unary(&mut self, node: &SyntaxNode) -> Document {
        if node
            .children_with_tokens()
            .any(|element| element.kind() == SyntaxKind::QUESTION)
        {
            let mut parts = Vec::new();
            for element in node.children_with_tokens() {
                match element {
                    rowan::NodeOrToken::Node(child) => parts.push(self.fmt_node(&child)),
                    rowan::NodeOrToken::Token(token) if token.kind() == SyntaxKind::QUESTION => {
                        break;
                    }
                    rowan::NodeOrToken::Token(token) if !token.kind().is_trivia() => {
                        parts.push(pretty::str(token.text()))
                    }
                    _ => {}
                }
            }
            parts.push(pretty::str("?."));
            return pretty::concat(parts);
        }
        let mut parts = Vec::new();
        for t in node.children_with_tokens() {
            if let Some(tok) = t.as_token() {
                match tok.kind() {
                    SyntaxKind::IDENT if matches!(tok.text(), "readonly" | "new") => {
                        parts.push(pretty::str(format!("{} ", tok.text())));
                        break;
                    }
                    SyntaxKind::BANG => {
                        parts.push(pretty::str("!"));
                        break;
                    }
                    SyntaxKind::MINUS => {
                        parts.push(pretty::str("-"));
                        break;
                    }
                    _ => {}
                }
            }
        }

        if let Some(child) = node.children().next() {
            parts.push(self.fmt_node(&child));
        } else {
            // Token-only operand
            let mut past_op = false;
            for t in node.children_with_tokens() {
                if let Some(tok) = t.as_token() {
                    if matches!(tok.kind(), SyntaxKind::BANG | SyntaxKind::MINUS)
                        || (tok.kind() == SyntaxKind::IDENT
                            && matches!(tok.text(), "readonly" | "new"))
                    {
                        past_op = true;
                        continue;
                    }
                    if past_op && !tok.kind().is_trivia() {
                        parts.push(pretty::str(tok.text()));
                        break;
                    }
                }
            }
        }
        pretty::concat(parts)
    }

    // ── Call ────────────────────────────────────────────────────

    pub(crate) fn fmt_call(&mut self, node: &SyntaxNode) -> Document {
        let mut parts = Vec::new();
        let mut wrote_callee = false;
        let mut in_type_args = false;

        for child_or_tok in node.children_with_tokens() {
            match &child_or_tok {
                rowan::NodeOrToken::Token(tok) => {
                    if tok.kind() == SyntaxKind::L_PAREN {
                        break;
                    }
                    if tok.kind().is_trivia() {
                        continue;
                    }
                    if tok.kind() == SyntaxKind::LESS_THAN {
                        parts.push(self.fmt_list(node, "<", ">", false));
                        in_type_args = true;
                        wrote_callee = true;
                        continue;
                    }
                    if tok.kind() == SyntaxKind::GREATER_THAN {
                        in_type_args = false;
                        continue;
                    }
                    if !wrote_callee {
                        parts.push(pretty::str(tok.text()));
                        wrote_callee = true;
                    }
                }
                rowan::NodeOrToken::Node(child) => {
                    if child.kind() == SyntaxKind::ARG {
                        break;
                    }
                    if !in_type_args {
                        parts.push(self.fmt_node(child));
                        wrote_callee = true;
                    }
                }
            }
        }
        if !wrote_callee && let Some(text) = self.first_content_token(node) {
            parts.push(pretty::str(text));
        }

        let mut args = node.children().filter(|c| c.kind() == SyntaxKind::ARG);
        // A single closure hugs the call delimiters: its body already nests.
        if let Some(arg) = args.next()
            && args.next().is_none()
            && let Some(arrow) = arg.children().find(|c| c.kind() == SyntaxKind::ARROW_EXPR)
            && self
                .between(
                    node.text_range().start().into(),
                    arg.text_range().start().into(),
                )
                .is_empty()
            && self
                .between(Self::content_end(&arg), Self::content_end(node))
                .is_empty()
            && arrow.children().any(|body| {
                matches!(
                    body.kind(),
                    SyntaxKind::BLOCK_EXPR | SyntaxKind::OBJECT_EXPR
                ) || self.is_multiline_jsx(&body)
            })
        {
            parts.push(pretty::str("("));
            parts.push(self.fmt_arg(&arg));
            if self.arg_has_jsx_arrow_body(&arg) {
                parts.push(pretty::line());
            }
            parts.push(pretty::str(")"));
            return pretty::concat(parts);
        }

        parts.push(self.fmt_list(node, "(", ")", false));
        pretty::concat(parts)
    }

    pub(super) fn fmt_list(
        &mut self,
        node: &SyntaxNode,
        open: &str,
        close: &str,
        vertical: bool,
    ) -> Document {
        pretty::group(self.fmt_list_body(node, open, close, vertical))
    }

    /// Use the delimiter tokens even in nodes with a callee,
    /// return type or body. Bare elements (e.g. array literals) are tokens.
    pub(super) fn fmt_list_body(
        &mut self,
        node: &SyntaxNode,
        open: &str,
        close: &str,
        vertical: bool,
    ) -> Document {
        let pad = if open == "{" { " " } else { "" };
        let mut children = node.children_with_tokens();
        let Some(left) = children.find(|t| t.as_token().is_some_and(|tok| tok.text() == open))
        else {
            return pretty::nil();
        };
        let mut prev = left.text_range().end().into();
        let mut inner = Vec::new();
        let mut broken = vertical;
        let mut saw_method = false;
        let mut first = true;
        for elem in children {
            if elem.kind().is_trivia() || elem.kind() == SyntaxKind::COMMA {
                continue;
            }
            let last = elem.as_token().is_some_and(|tok| tok.text() == close);
            let start = elem.text_range().start().into();
            if !first {
                inner.push(if last {
                    pretty::if_broken(pretty::str(","), pretty::nil())
                } else {
                    pretty::str(",")
                });
            }
            broken |= self.emit_gap(&mut inner, prev, start, true);
            if last {
                break;
            }
            inner.push(pretty::break_("", if first { pad } else { " " }));
            first = false;
            match elem {
                rowan::NodeOrToken::Node(child) => {
                    prev = Self::content_end(&child);
                    if matches!(
                        child.kind(),
                        SyntaxKind::OBJECT_FIELD | SyntaxKind::BRACE_CONSTRUCT_FIELD
                    ) && child
                        .children()
                        .any(|value| value.kind() == SyntaxKind::ARROW_EXPR)
                    {
                        broken |= saw_method;
                        saw_method = true;
                    }
                    inner.push(match child.kind() {
                        SyntaxKind::ARG => self.fmt_arg(&child),
                        SyntaxKind::PARAM => self.fmt_param(&child),
                        SyntaxKind::FN_TYPE_PARAM => self.fmt_fn_type_param(&child),
                        SyntaxKind::BRACE_CONSTRUCT_FIELD => self.fmt_brace_construct_field(&child),
                        SyntaxKind::OBJECT_FIELD => self.fmt_object_field(&child),
                        SyntaxKind::SPREAD_EXPR => self.fmt_spread(&child),
                        SyntaxKind::RECORD_FIELD => self.fmt_record_field(&child),
                        SyntaxKind::RECORD_SPREAD => self.fmt_record_spread(&child),
                        SyntaxKind::IMPORT_SPECIFIER => Self::fmt_import_specifier(&child),
                        SyntaxKind::VARIANT => self.fmt_variant(&child),
                        SyntaxKind::VARIANT_FIELD => self.fmt_variant_field(&child),
                        SyntaxKind::IMPORT_FOR_SPECIFIER => self.fmt_import_for_specifier(&child),
                        _ => self.fmt_node(&child),
                    });
                }
                rowan::NodeOrToken::Token(tok) => {
                    prev = tok.text_range().end().into();
                    inner.push(pretty::str(tok.text()));
                }
            }
        }
        if inner.is_empty() {
            return pretty::concat(vec![pretty::str(open), pretty::str(close)]);
        }
        let body = pretty::concat(vec![
            pretty::str(open),
            pretty::nest(4, pretty::concat(inner)),
            pretty::break_("", pad),
            pretty::str(close),
        ]);
        if broken {
            pretty::force_broken(body)
        } else {
            body
        }
    }

    fn fmt_object_field(&mut self, field: &SyntaxNode) -> Document {
        let Some(name) = self.first_content_token(field) else {
            return pretty::nil();
        };
        if !self.has_token(field, SyntaxKind::COLON) {
            return pretty::str(name);
        }
        pretty::concat(vec![
            pretty::str(name),
            pretty::str(": "),
            self.fmt_expr_after_keyword(field, SyntaxKind::COLON),
        ])
    }

    fn arg_has_jsx_arrow_body(&self, arg: &SyntaxNode) -> bool {
        arg.children().any(|c| {
            c.kind() == SyntaxKind::ARROW_EXPR
                && c.children().any(|body| self.is_multiline_jsx(&body))
        })
    }

    pub(crate) fn fmt_arg(&mut self, node: &SyntaxNode) -> Document {
        let has_colon = self.has_token(node, SyntaxKind::COLON);
        if has_colon {
            let name = self.first_ident(node);
            let value_kind = self.named_arg_value_kind(node);

            // Pun: emit `name:` when value is same identifier as label, or no value
            if let Some(ref label) = name {
                match &value_kind {
                    NamedArgValue::Ident(val) if label == val => {
                        return pretty::concat(vec![pretty::str(label.clone()), pretty::str(":")]);
                    }
                    NamedArgValue::None => {
                        return pretty::concat(vec![pretty::str(label.clone()), pretty::str(":")]);
                    }
                    _ => {}
                }
            }

            let mut parts = Vec::new();
            if let Some(name) = name {
                parts.push(pretty::str(name));
                parts.push(pretty::str(": "));
            }

            let mut past_colon = false;
            for child_or_tok in node.children_with_tokens() {
                if let Some(tok) = child_or_tok.as_token() {
                    if tok.kind() == SyntaxKind::COLON {
                        past_colon = true;
                        continue;
                    }
                    if past_colon && !tok.kind().is_trivia() {
                        parts.push(pretty::str(tok.text()));
                        return pretty::concat(parts);
                    }
                }
                if let Some(child) = child_or_tok.into_node()
                    && past_colon
                {
                    parts.push(self.fmt_node(&child));
                    return pretty::concat(parts);
                }
            }
            pretty::concat(parts)
        } else {
            if let Some(child) = node.children().next() {
                return self.fmt_node(&child);
            }
            if let Some(text) = self.first_content_token(node) {
                return pretty::str(text);
            }
            pretty::nil()
        }
    }

    #[allow(clippy::unused_self)]
    fn named_arg_value_kind(&self, node: &SyntaxNode) -> NamedArgValue {
        let mut past_colon = false;
        for child_or_tok in node.children_with_tokens() {
            if let Some(tok) = child_or_tok.as_token() {
                if tok.kind() == SyntaxKind::COLON {
                    past_colon = true;
                    continue;
                }
                if past_colon && !tok.kind().is_trivia() {
                    if tok.kind() == SyntaxKind::IDENT {
                        return NamedArgValue::Ident(tok.text().to_string());
                    }
                    return NamedArgValue::Other;
                }
            }
            if child_or_tok.as_node().is_some() && past_colon {
                return NamedArgValue::Other;
            }
        }
        NamedArgValue::None
    }

    // ── Construct ───────────────────────────────────────────────

    pub(crate) fn fmt_construct(&mut self, node: &SyntaxNode) -> Document {
        let mut parts = Vec::new();

        let idents = self.collect_idents_before_lparen(node);
        if idents.is_empty() {
            if let Some(name) = self.first_ident(node) {
                parts.push(pretty::str(name));
            }
        } else {
            for (i, ident) in idents.iter().enumerate() {
                if i > 0 {
                    parts.push(pretty::str("."));
                }
                parts.push(pretty::str(ident.clone()));
            }
        }

        parts.push(self.fmt_list(node, "(", ")", false));
        pretty::concat(parts)
    }

    /// Format brace construction, retaining the order of fields and spreads.
    pub(crate) fn fmt_brace_construct(&mut self, node: &SyntaxNode) -> Document {
        let mut parts = Vec::new();

        if let Some(name) = self.first_ident(node) {
            parts.push(pretty::str(name));
        }
        parts.push(pretty::str(" "));

        parts.push(self.fmt_list(node, "{", "}", false));

        pretty::concat(parts)
    }

    fn fmt_brace_construct_field(&mut self, node: &SyntaxNode) -> Document {
        let has_colon = self.has_token(node, SyntaxKind::COLON);
        let name = self.first_ident(node);

        // Punning: `{ name }` and `{ name: }` (no value) both round-trip
        // as the bare-shorthand form. Also collapse `{ name: name }` so
        // explicit and shorthand stay in canonical form after a re-format.
        if has_colon {
            let value_kind = self.named_arg_value_kind(node);
            if let Some(ref label) = name {
                match &value_kind {
                    NamedArgValue::Ident(val) if label == val => {
                        return pretty::str(label.clone());
                    }
                    NamedArgValue::None => {
                        return pretty::str(label.clone());
                    }
                    _ => {}
                }
            }
        } else {
            // Bare shorthand `{ name }`
            if let Some(name) = name {
                return pretty::str(name);
            }
            return pretty::nil();
        }

        let mut parts = Vec::new();
        if let Some(name) = name {
            parts.push(pretty::str(name));
            parts.push(pretty::str(": "));
        }

        let mut past_colon = false;
        for child_or_tok in node.children_with_tokens() {
            if let Some(tok) = child_or_tok.as_token() {
                if tok.kind() == SyntaxKind::COLON {
                    past_colon = true;
                    continue;
                }
                if past_colon && !tok.kind().is_trivia() {
                    parts.push(pretty::str(tok.text()));
                    return pretty::concat(parts);
                }
            }
            if let Some(child) = child_or_tok.into_node()
                && past_colon
            {
                parts.push(self.fmt_node(&child));
                return pretty::concat(parts);
            }
        }
        pretty::concat(parts)
    }

    fn fmt_spread(&mut self, spread: &SyntaxNode) -> Document {
        let mut parts = vec![pretty::str("...")];
        if let Some(child) = spread.children().next() {
            parts.push(self.fmt_node(&child));
        } else {
            let mut past_dots = false;
            for t in spread.children_with_tokens() {
                if let Some(tok) = t.as_token() {
                    if matches!(tok.kind(), SyntaxKind::DOT_DOT | SyntaxKind::DOT_DOT_DOT) {
                        past_dots = true;
                        continue;
                    }
                    if past_dots && !tok.kind().is_trivia() {
                        parts.push(pretty::str(tok.text()));
                        break;
                    }
                }
            }
        }
        pretty::concat(parts)
    }

    // ── Member / Index / Unwrap ─────────────────────────────────

    pub(crate) fn fmt_member(&mut self, node: &SyntaxNode) -> Document {
        let mut parts = Vec::new();
        if let Some(child) = node.children().next() {
            parts.push(self.fmt_node(&child));
        } else if let Some(text) = self.first_content_token(node) {
            parts.push(pretty::str(text));
        }
        let has_dot = node
            .children_with_tokens()
            .any(|element| element.kind() == SyntaxKind::DOT);
        if has_dot {
            parts.push(pretty::str("."));
        }
        let mut found_dot = !has_dot;
        for t in node.children_with_tokens() {
            if let Some(tok) = t.as_token() {
                if tok.kind() == SyntaxKind::DOT {
                    found_dot = true;
                } else if found_dot && token_names_member(tok.kind(), tok.text()) {
                    parts.push(pretty::str(tok.text()));
                    break;
                }
            }
        }
        pretty::concat(parts)
    }

    pub(crate) fn fmt_index(&mut self, node: &SyntaxNode) -> Document {
        // A primary receiver or index can be a bare token, while compound
        // expressions are nodes. Walk both in source order rather than
        // treating the first child node as the receiver.
        let mut parts = Vec::new();
        for element in node.children_with_tokens() {
            match element {
                rowan::NodeOrToken::Node(child) => parts.push(self.fmt_node(&child)),
                rowan::NodeOrToken::Token(token) if !token.kind().is_trivia() => {
                    parts.push(pretty::str(token.text()));
                }
                rowan::NodeOrToken::Token(_) => {}
            }
        }
        pretty::concat(parts)
    }

    pub(crate) fn fmt_tagged_template(&mut self, node: &SyntaxNode) -> Document {
        let mut parts = Vec::new();
        for child_or_tok in node.children_with_tokens() {
            match child_or_tok {
                rowan::NodeOrToken::Node(child) if parts.is_empty() => {
                    parts.push(self.fmt_node(&child));
                }
                rowan::NodeOrToken::Token(tok) => match tok.kind() {
                    SyntaxKind::TEMPLATE_LITERAL => {
                        parts.push(pretty::str(tok.text()));
                        break;
                    }
                    k if parts.is_empty() && !k.is_trivia() => {
                        parts.push(pretty::str(tok.text()));
                    }
                    _ => {}
                },
                rowan::NodeOrToken::Node(_) => {}
            }
        }
        pretty::concat(parts)
    }

    pub(crate) fn fmt_unwrap(&mut self, node: &SyntaxNode) -> Document {
        let mut parts = Vec::new();
        if let Some(child) = node.children().next() {
            parts.push(self.fmt_node(&child));
        } else if let Some(text) = self.first_content_token(node) {
            parts.push(pretty::str(text));
        }
        parts.push(pretty::str("?"));
        pretty::concat(parts)
    }

    // ── Arrow ───────────────────────────────────────────────────

    pub(crate) fn fmt_arrow(&mut self, node: &SyntaxNode) -> Document {
        let mut parts = vec![self.fmt_list(node, "(", ")", false)];

        // Body may be a child node (block, binary expr, call, …) or a bare
        // token (identifier, string, number, bool), since single-token
        // expressions like `"poop"` aren't wrapped in a node.
        let body = node
            .children_with_tokens()
            .skip_while(|t| {
                t.as_token()
                    .is_none_or(|tok| tok.kind() != SyntaxKind::FAT_ARROW)
            })
            .skip(1)
            .find(|t| match t {
                rowan::NodeOrToken::Token(tok) => !tok.kind().is_trivia(),
                rowan::NodeOrToken::Node(child) => child.kind() != SyntaxKind::PARAM,
            });

        match body {
            Some(rowan::NodeOrToken::Node(body)) if self.is_multiline_jsx(&body) => {
                parts.push(pretty::str(" =>"));
                parts.push(pretty::nest(
                    4,
                    pretty::concat(vec![pretty::line(), self.fmt_node(&body)]),
                ));
            }
            Some(rowan::NodeOrToken::Node(body)) => {
                parts.push(pretty::str(" => "));
                parts.push(self.fmt_node(&body));
            }
            Some(rowan::NodeOrToken::Token(tok)) => {
                parts.push(pretty::str(" => "));
                parts.push(pretty::str(tok.text().to_string()));
            }
            None => parts.push(pretty::str(" =>")),
        }

        pretty::concat(parts)
    }

    pub(crate) fn fmt_exception(&mut self, node: &SyntaxNode) -> Document {
        let mut parts = Vec::new();
        let mut needs_space = false;
        for element in node.children_with_tokens() {
            match element {
                rowan::NodeOrToken::Node(child) => {
                    if needs_space {
                        parts.push(pretty::str(" "));
                    }
                    parts.push(self.fmt_node(&child));
                    needs_space = true;
                }
                rowan::NodeOrToken::Token(token)
                    if matches!(
                        token.kind(),
                        SyntaxKind::COMMENT | SyntaxKind::BLOCK_COMMENT
                    ) =>
                {
                    if needs_space {
                        parts.push(pretty::str(" "));
                    }
                    parts.push(pretty::str(token.text()));
                    parts.push(if token.kind() == SyntaxKind::COMMENT {
                        pretty::line()
                    } else {
                        pretty::str(" ")
                    });
                    needs_space = false;
                }
                rowan::NodeOrToken::Token(token) if !token.kind().is_trivia() => {
                    match token.kind() {
                        SyntaxKind::L_PAREN => {
                            parts.push(pretty::str(" ("));
                            needs_space = false;
                        }
                        SyntaxKind::R_PAREN => {
                            parts.push(pretty::str(")"));
                            needs_space = true;
                        }
                        _ => {
                            if needs_space {
                                parts.push(pretty::str(" "));
                            }
                            parts.push(pretty::str(token.text()));
                            needs_space = true;
                        }
                    }
                }
                rowan::NodeOrToken::Token(_) => {}
            }
        }
        pretty::concat(parts)
    }
    // ── Return ──────────────────────────────────────────────────

    pub(crate) fn fmt_return(&mut self, node: &SyntaxNode) -> Document {
        let mut parts = vec![pretty::str("return")];

        if let Some(child) = node.children().next() {
            parts.push(pretty::str(" "));
            parts.push(self.fmt_node(&child));
            return pretty::concat(parts);
        }

        let has_value = node.children_with_tokens().any(|t| {
            t.as_token()
                .is_some_and(|tok| !tok.kind().is_trivia() && tok.kind() != SyntaxKind::KW_RETURN)
        });
        if has_value {
            parts.push(pretty::str(" "));
            parts.push(self.fmt_expr_after_keyword(node, SyntaxKind::KW_RETURN));
        }
        pretty::concat(parts)
    }

    // ── Grouped / Tuple / Array / Wrapper ───────────────────────

    pub(crate) fn fmt_tuple(&mut self, node: &SyntaxNode) -> Document {
        self.fmt_list(node, "(", ")", false)
    }

    pub(crate) fn fmt_grouped(&mut self, node: &SyntaxNode) -> Document {
        let mut parts = vec![pretty::str("(")];
        let mut had_child = false;
        for child in node.children() {
            parts.push(self.fmt_node(&child));
            had_child = true;
        }
        if !had_child {
            // Token-only inner content
            let mut inside = false;
            for t in node.children_with_tokens() {
                if let Some(tok) = t.as_token() {
                    if tok.kind() == SyntaxKind::L_PAREN {
                        inside = true;
                        continue;
                    }
                    if tok.kind() == SyntaxKind::R_PAREN {
                        break;
                    }
                    if inside && !tok.kind().is_trivia() {
                        parts.push(pretty::str(tok.text()));
                        break;
                    }
                }
            }
        }
        parts.push(pretty::str(")"));
        pretty::concat(parts)
    }

    pub(crate) fn fmt_array(&mut self, node: &SyntaxNode) -> Document {
        self.fmt_list(node, "[", "]", false)
    }

    pub(crate) fn fmt_parse_expr(&mut self, node: &SyntaxNode) -> Document {
        let mut parts = vec![pretty::str("parse<")];
        for child in node.children() {
            if child.kind() == SyntaxKind::TYPE_EXPR {
                parts.push(self.fmt_type_expr(&child));
                break;
            }
        }
        parts.push(pretty::str(">"));
        if self.has_token(node, SyntaxKind::L_PAREN) {
            parts.push(pretty::str("("));
            parts.push(self.fmt_expr_after_keyword(node, SyntaxKind::L_PAREN));
            parts.push(pretty::str(")"));
        }
        pretty::concat(parts)
    }

    pub(crate) fn fmt_mock_expr(&mut self, node: &SyntaxNode) -> Document {
        let mut parts = vec![pretty::str("mock<")];
        for child in node.children() {
            if child.kind() == SyntaxKind::TYPE_EXPR {
                parts.push(self.fmt_type_expr(&child));
                break;
            }
        }
        parts.push(pretty::str(">"));
        let args: Vec<_> = node
            .children()
            .filter(|c| c.kind() == SyntaxKind::ARG)
            .collect();
        if !args.is_empty() {
            parts.push(pretty::str("("));
            for (i, arg) in args.iter().enumerate() {
                if i > 0 {
                    parts.push(pretty::str(", "));
                }
                parts.push(self.fmt_arg(arg));
            }
            parts.push(pretty::str(")"));
        }
        pretty::concat(parts)
    }

    pub(crate) fn fmt_wrapper_expr(&mut self, node: &SyntaxNode) -> Document {
        let mut parts = vec![pretty::str("Value"), pretty::str("(")];
        if let Some(child) = node.children().next() {
            parts.push(self.fmt_node(&child));
        } else {
            // Token-only inside parens
            let mut inside = false;
            for t in node.children_with_tokens() {
                if let Some(tok) = t.as_token() {
                    if tok.kind() == SyntaxKind::L_PAREN {
                        inside = true;
                        continue;
                    }
                    if tok.kind() == SyntaxKind::R_PAREN {
                        break;
                    }
                    if inside && !tok.kind().is_trivia() {
                        parts.push(pretty::str(tok.text()));
                        break;
                    }
                }
            }
        }
        parts.push(pretty::str(")"));
        pretty::concat(parts)
    }
}
