use crate::pretty::{self, Document};
use crate::syntax::{SyntaxKind, SyntaxNode};

use super::Formatter;

impl Formatter<'_> {
    pub(crate) fn fmt_item(&mut self, node: &SyntaxNode) -> Document {
        let mut parts = Vec::new();
        for element in node.children_with_tokens() {
            match element.kind() {
                SyntaxKind::KW_EXPORT => parts.push(pretty::str("export ")),
                SyntaxKind::KW_INTERNAL => parts.push(pretty::str("internal ")),
                SyntaxKind::ATTRIBUTE => {
                    if let Some(attr) = element.as_node() {
                        parts.push(self.fmt_attribute(attr));
                        parts.push(pretty::line());
                    }
                }
                _ => {
                    if let Some(child) = element.as_node() {
                        parts.push(self.fmt_node(child));
                    }
                }
            }
        }
        pretty::concat(parts)
    }

    fn fmt_attribute(&mut self, node: &SyntaxNode) -> Document {
        let mut parts = vec![
            pretty::str("#["),
            pretty::str(self.first_ident(node).unwrap_or_default()),
        ];
        if self.has_token(node, SyntaxKind::L_PAREN) {
            parts.push(self.fmt_list(node, "(", ")", false));
        }
        parts.push(pretty::str("]"));
        pretty::concat(parts)
    }

    pub(crate) fn fmt_expr_item(&mut self, node: &SyntaxNode) -> Document {
        if let Some(child) = node.children().next() {
            return self.fmt_node(&child);
        }
        if let Some(text) = self.first_content_token(node) {
            return pretty::str(text);
        }
        pretty::nil()
    }

    // ── Import ──────────────────────────────────────────────────

    pub(crate) fn fmt_import(&mut self, node: &SyntaxNode) -> Document {
        let mut parts = vec![pretty::str("import ")];

        if self.has_token(node, SyntaxKind::L_BRACE) {
            parts.push(self.fmt_list(node, "{", "}", false));
            parts.push(pretty::str(" "));
        }

        parts.push(pretty::str("from "));

        for t in node.children_with_tokens() {
            if let Some(tok) = t.as_token()
                && tok.kind() == SyntaxKind::STRING
            {
                parts.push(pretty::str(tok.text()));
            }
        }

        pretty::concat(parts)
    }

    pub(super) fn fmt_import_specifier(node: &SyntaxNode) -> Document {
        let idents: Vec<_> = node
            .children_with_tokens()
            .filter_map(|t| t.into_token())
            .filter(|t| t.kind() == SyntaxKind::IDENT || t.kind() == SyntaxKind::BANNED)
            .collect();

        let mut parts = Vec::new();

        if let Some(name) = idents.first() {
            parts.push(pretty::str(name.text()));
        }
        if idents.len() > 1 {
            parts.push(pretty::str(" as "));
            if let Some(alias) = idents.last() {
                parts.push(pretty::str(alias.text()));
            }
        }
        pretty::concat(parts)
    }

    pub(super) fn fmt_import_for_specifier(&self, node: &SyntaxNode) -> Document {
        let mut parts = vec![pretty::str("for ")];
        if let Some(name) = self.first_ident(node) {
            parts.push(pretty::str(name));
        }
        pretty::concat(parts)
    }

    // ── Re-export ───────────────────────────────────────────────

    pub(crate) fn fmt_reexport(&mut self, node: &SyntaxNode) -> Document {
        let mut parts = vec![pretty::str("{ ")];
        let specifiers: Vec<_> = node
            .children()
            .filter(|c| c.kind() == SyntaxKind::REEXPORT_SPECIFIER)
            .collect();
        for (i, spec) in specifiers.iter().enumerate() {
            if i > 0 {
                parts.push(pretty::str(", "));
            }
            parts.push(self.fmt_reexport_specifier(spec));
        }
        parts.push(pretty::str(" } from "));
        for t in node.children_with_tokens() {
            if let Some(tok) = t.as_token()
                && tok.kind() == SyntaxKind::STRING
            {
                parts.push(pretty::str(tok.text()));
            }
        }
        pretty::concat(parts)
    }

    #[allow(clippy::unused_self)]
    fn fmt_reexport_specifier(&self, node: &SyntaxNode) -> Document {
        let idents: Vec<_> = node
            .children_with_tokens()
            .filter_map(|t| t.into_token())
            .filter(|t| t.kind() == SyntaxKind::IDENT || t.kind() == SyntaxKind::BANNED)
            .collect();
        let mut parts = Vec::new();
        if let Some(name) = idents.first() {
            parts.push(pretty::str(name.text()));
        }
        if idents.len() > 1 {
            parts.push(pretty::str(" as "));
            if let Some(alias) = idents.last() {
                parts.push(pretty::str(alias.text()));
            }
        }
        pretty::concat(parts)
    }

    // ── Const ───────────────────────────────────────────────────

    pub(crate) fn fmt_const(&mut self, node: &SyntaxNode) -> Document {
        let keyword = if self.has_token(node, SyntaxKind::KW_LET) {
            "let "
        } else {
            "const "
        };
        let mut parts = vec![pretty::str(keyword)];

        let has_lbracket = self.has_token(node, SyntaxKind::L_BRACKET);
        let has_lbrace_before_eq = self.has_brace_destructuring(node);
        let has_lparen_before_eq = self.has_paren_destructuring(node);

        if has_lbracket {
            parts.push(pretty::str("["));
            let idents = self.collect_idents(node);
            parts.push(pretty::str(idents.join(", ")));
            parts.push(pretty::str("]"));
        } else if has_lbrace_before_eq {
            parts.push(pretty::str("{ "));
            let fields = self.collect_destructure_fields(node);
            parts.push(pretty::str(fields.join(", ")));
            parts.push(pretty::str(" }"));
        } else if has_lparen_before_eq {
            parts.push(pretty::str("("));
            let idents = self.collect_idents_before_eq(node);
            parts.push(pretty::str(idents.join(", ")));
            parts.push(pretty::str(")"));
        } else {
            let idents = self.collect_idents_before_colon_or_eq(node);
            if let Some(name) = idents.first() {
                parts.push(pretty::str(name));
            }
        }

        let type_exprs: Vec<_> = node
            .children()
            .filter(|c| c.kind() == SyntaxKind::TYPE_EXPR)
            .collect();
        if let Some(type_expr) = type_exprs.first() {
            parts.push(pretty::str(": "));
            parts.push(self.fmt_type_expr(type_expr));
        }

        parts.push(pretty::str(" = "));
        parts.push(self.fmt_expr_after_eq(node));

        pretty::concat(parts)
    }

    pub(crate) fn fmt_assignment(&mut self, node: &SyntaxNode) -> Document {
        pretty::concat(vec![
            if let Some(place) = node
                .children_with_tokens()
                .take_while(|element| {
                    element
                        .as_token()
                        .is_none_or(|token| token.kind() != SyntaxKind::EQUAL)
                })
                .find_map(|element| element.into_node())
            {
                self.fmt_node(&place)
            } else {
                pretty::str(self.first_ident(node).unwrap_or_default())
            },
            pretty::str(" = "),
            self.fmt_expr_after_eq(node),
        ])
    }

    // ── Function ────────────────────────────────────────────────

    pub(crate) fn fmt_function(&mut self, node: &SyntaxNode) -> Document {
        let mut parts = Vec::new();
        // Named functions use `fn NAME(params): Ret { body }`.

        if self.has_token(node, SyntaxKind::KW_ASYNC) {
            parts.push(pretty::str("async "));
        }
        parts.push(pretty::str("fn "));

        if let Some(name) = self.first_ident(node) {
            parts.push(pretty::str(name));
        }

        parts.push(self.fmt_type_params(node));

        let return_type = node
            .children_with_tokens()
            .skip_while(|element| element.kind() != SyntaxKind::R_PAREN)
            .filter_map(|element| element.into_node())
            .find(|child| child.kind() == SyntaxKind::TYPE_EXPR);
        let block = node.children().find(|c| c.kind() == SyntaxKind::BLOCK_EXPR);

        let mut sig = vec![self.fmt_list_body(node, "(", ")", false)];

        if let Some(rt) = &return_type {
            sig.push(pretty::str(": "));
            sig.push(self.fmt_type_expr(rt));
        }

        parts.push(pretty::group(pretty::concat(sig)));

        let mut clauses = Vec::new();
        for clause in node
            .children()
            .filter(|c| c.kind() == SyntaxKind::CONTRACT_CLAUSE)
        {
            clauses.push(pretty::soft_space());
            if let Some(kind) = self.first_ident(&clause) {
                clauses.push(pretty::str(kind));
                clauses.push(pretty::str(" "));
            }
            for condition in clause.children() {
                clauses.push(self.fmt_node(&condition));
            }
        }

        if !clauses.is_empty() {
            parts.push(pretty::group(pretty::concat([
                pretty::nest(4, pretty::concat(clauses)),
                pretty::soft_space(),
            ])));
        } else if block.is_some() {
            parts.push(pretty::str(" "));
        }
        if let Some(block) = &block {
            parts.push(self.fmt_block(block));
        } else if let Some(semicolon) = node
            .children_with_tokens()
            .filter_map(|element| element.into_token())
            .find(|token| token.kind() == SyntaxKind::SEMICOLON)
        {
            // A declaration terminator is part of the call contract, not
            // optional statement punctuation. Its preceding comments belong
            // to this signature rather than the next overload.
            let mut previous = semicolon
                .prev_token()
                .expect("signature precedes semicolon");
            while previous.kind().is_trivia() {
                previous = previous.prev_token().expect("signature precedes trivia");
            }
            let from = u32::from(previous.text_range().end());
            let to = u32::from(semicolon.text_range().start());
            self.emit_gap(&mut parts, from, to, false);
            if self
                .between(from, to)
                .last()
                .is_some_and(|&span| self.text(span).starts_with("//"))
            {
                parts.push(pretty::line());
            }
            parts.push(pretty::str(";"));
        }

        pretty::concat(parts)
    }

    // ── Use declaration ─────────────────────────────────────────

    pub(crate) fn fmt_use_decl(&mut self, node: &SyntaxNode) -> Document {
        let binding = self.fmt_use_binding(node);
        let mut parts = vec![pretty::str("use")];
        if !binding.is_empty() {
            parts.push(pretty::str(" "));
            parts.push(pretty::str(binding));
        }
        parts.push(pretty::str(" <- "));
        parts.push(self.fmt_use_rhs(node));
        pretty::concat(parts)
    }

    #[allow(clippy::unused_self)]
    fn fmt_use_binding(&self, node: &SyntaxNode) -> String {
        let mut out = String::new();
        for child in node.children_with_tokens() {
            let Some(tok) = child.as_token() else {
                continue;
            };
            match tok.kind() {
                SyntaxKind::LEFT_ARROW => break,
                SyntaxKind::KW_USE => {}
                k if k.is_trivia() => {}
                SyntaxKind::L_PAREN => out.push('('),
                SyntaxKind::R_PAREN => out.push(')'),
                SyntaxKind::L_BRACE => out.push_str("{ "),
                SyntaxKind::R_BRACE => out.push_str(" }"),
                SyntaxKind::COMMA => out.push_str(", "),
                SyntaxKind::COLON => out.push_str(": "),
                _ => out.push_str(tok.text()),
            }
        }
        out
    }

    fn fmt_use_rhs(&mut self, node: &SyntaxNode) -> Document {
        let mut past_arrow = false;
        let mut parts = Vec::new();
        for child in node.children_with_tokens() {
            if !past_arrow {
                if child
                    .as_token()
                    .is_some_and(|t| t.kind() == SyntaxKind::LEFT_ARROW)
                {
                    past_arrow = true;
                }
                continue;
            }
            match child {
                rowan::NodeOrToken::Node(n) => parts.push(self.fmt_node(&n)),
                rowan::NodeOrToken::Token(tok) if !tok.kind().is_trivia() => {
                    parts.push(pretty::str(tok.text().to_string()));
                }
                rowan::NodeOrToken::Token(_) => {}
            }
        }
        pretty::concat(parts)
    }

    fn fmt_type_params(&mut self, node: &SyntaxNode) -> Document {
        let mut in_angle = false;
        let mut started = false;
        let mut parts = Vec::new();
        let mut comma = false;

        for token in node.children_with_tokens() {
            if let Some(tok) = token.as_token() {
                match tok.kind() {
                    SyntaxKind::LESS_THAN => {
                        parts.push(pretty::str("<"));
                        in_angle = true;
                        started = true;
                    }
                    SyntaxKind::GREATER_THAN if in_angle => {
                        parts.push(pretty::str(">"));
                        return pretty::concat(parts);
                    }
                    SyntaxKind::IDENT if in_angle => {
                        if comma {
                            parts.push(pretty::str(", "));
                            comma = false;
                        }
                        parts.push(pretty::str(tok.text()));
                    }
                    SyntaxKind::COLON if in_angle => {
                        parts.push(pretty::str(": "));
                    }
                    SyntaxKind::EQUAL if in_angle => {
                        parts.push(pretty::str(" = "));
                    }
                    SyntaxKind::COMMA if in_angle => {
                        comma = true;
                    }
                    _ if in_angle => {}
                    SyntaxKind::L_PAREN if !started => return pretty::nil(),
                    _ => {}
                }
            } else if in_angle && let Some(child) = token.as_node() {
                if child.kind() == SyntaxKind::TYPE_EXPR {
                    parts.push(self.fmt_type_expr(child));
                } else if let Some(default) = child
                    .children()
                    .find(|node| node.kind() == SyntaxKind::TYPE_EXPR)
                {
                    parts.push(self.fmt_type_expr(&default));
                }
            }
        }
        pretty::nil()
    }

    pub(crate) fn fmt_param(&mut self, node: &SyntaxNode) -> Document {
        let mut parts = Vec::new();
        if self.has_token(node, SyntaxKind::DOT_DOT_DOT) {
            parts.push(pretty::str("..."));
        }

        let has_lbrace = self.has_token(node, SyntaxKind::L_BRACE);
        let has_lparen = self.has_paren_destructuring(node);
        let has_underscore = node.children_with_tokens().any(|t| {
            t.as_token()
                .is_some_and(|tok| tok.kind() == SyntaxKind::UNDERSCORE)
        });
        let has_self = self.has_token(node, SyntaxKind::KW_SELF);

        if has_self {
            parts.push(pretty::str("self"));
            if self.has_token(node, SyntaxKind::DOT) {
                parts.push(pretty::str("."));
                if let Some(name) = self.first_ident(node) {
                    parts.push(pretty::str(name));
                }
            }
        } else if has_lbrace {
            let fields = self.collect_destructure_fields(node);
            parts.push(pretty::str("{ "));
            parts.push(pretty::str(fields.join(", ")));
            parts.push(pretty::str(" }"));
        } else if has_lparen {
            let idents = self.collect_idents_before_colon_or_eq(node);
            parts.push(pretty::str("("));
            parts.push(pretty::str(idents.join(", ")));
            parts.push(pretty::str(")"));
        } else if has_underscore {
            parts.push(pretty::str("_"));
        } else if let Some(name) = self.first_ident(node) {
            parts.push(pretty::str(name));
        }

        if let Some(type_expr) = node.children().find(|c| c.kind() == SyntaxKind::TYPE_EXPR) {
            parts.push(pretty::str(": "));
            parts.push(self.fmt_type_expr(&type_expr));
        }

        if self.has_token(node, SyntaxKind::EQUAL) {
            parts.push(pretty::str(" = "));
            parts.push(self.fmt_expr_after_eq(node));
        }

        pretty::concat(parts)
    }

    // ── Type Declaration ────────────────────────────────────────

    pub(crate) fn fmt_type_decl(&mut self, node: &SyntaxNode) -> Document {
        let mut parts = Vec::new();

        let nominal = self.has_token(node, SyntaxKind::KW_STRUCT)
            || self.has_token(node, SyntaxKind::KW_ENUM);
        parts.push(pretty::str(
            if self.has_token(node, SyntaxKind::KW_STRUCT) {
                "struct "
            } else if self.has_token(node, SyntaxKind::KW_ENUM) {
                "enum "
            } else if self.has_token(node, SyntaxKind::KW_BRAND) {
                "brand "
            } else {
                "type "
            },
        ));

        if let Some(name) = self.first_ident(node) {
            parts.push(pretty::str(name));
        }
        parts.push(self.fmt_type_params(node));

        for child in node.children() {
            match child.kind() {
                SyntaxKind::TYPE_DEF_UNION => {
                    parts.push(pretty::str(" "));
                    parts.push(self.fmt_union(&child));
                }
                SyntaxKind::TYPE_DEF_RECORD => {
                    parts.push(pretty::str(if nominal { " " } else { " = " }));
                    parts.push(self.fmt_record_def(&child));
                }
                SyntaxKind::TYPE_DEF_ALIAS | SyntaxKind::TYPE_DEF_STRING_UNION => {
                    parts.push(pretty::str(" = "));
                    parts.push(self.fmt_type_alias_def(&child));
                }
                _ => {}
            }
        }

        pretty::concat(parts)
    }

    pub(crate) fn fmt_union(&mut self, node: &SyntaxNode) -> Document {
        self.fmt_list(node, "{", "}", false)
    }

    pub(super) fn fmt_variant(&mut self, node: &SyntaxNode) -> Document {
        let mut parts = Vec::new();
        if let Some(name) = self.first_ident(node) {
            parts.push(pretty::str(name));
        }
        if self.has_token(node, SyntaxKind::L_PAREN) {
            parts.push(self.fmt_list(node, "(", ")", false));
        } else if self.has_token(node, SyntaxKind::L_BRACE) {
            parts.push(pretty::str(" "));
            parts.push(self.fmt_list(node, "{", "}", false));
        }
        pretty::concat(parts)
    }

    pub(super) fn fmt_variant_field(&mut self, node: &SyntaxNode) -> Document {
        let mut parts = Vec::new();
        if self.has_token(node, SyntaxKind::COLON)
            && let Some(name) = self.first_ident(node)
        {
            parts.push(pretty::str(name));
            parts.push(pretty::str(": "));
        }
        if let Some(type_expr) = node.children().find(|c| c.kind() == SyntaxKind::TYPE_EXPR) {
            parts.push(self.fmt_type_expr(&type_expr));
        }
        pretty::concat(parts)
    }

    pub(crate) fn fmt_record_def(&mut self, node: &SyntaxNode) -> Document {
        self.fmt_list(node, "{", "}", true)
    }

    pub(super) fn fmt_record_spread(&mut self, node: &SyntaxNode) -> Document {
        let mut parts = vec![pretty::str("...")];
        if let Some(type_expr) = node.children().find(|c| c.kind() == SyntaxKind::TYPE_EXPR) {
            parts.push(self.fmt_type_expr(&type_expr));
        } else if let Some(name) = self.first_ident(node) {
            parts.push(pretty::str(name));
        }
        pretty::concat(parts)
    }

    pub(crate) fn fmt_record_field(&mut self, node: &SyntaxNode) -> Document {
        let mut parts = Vec::new();
        for attr in node
            .children()
            .filter(|n| n.kind() == SyntaxKind::ATTRIBUTE)
        {
            parts.push(self.fmt_attribute(&attr));
            parts.push(pretty::str(" "));
        }
        // Contextual modifiers and property names share IDENT tokens. Keep
        // every significant token before the colon, including `private`,
        // instead of mistaking the first modifier for the field's name.
        let mut name = String::new();
        for token in node
            .children_with_tokens()
            .filter_map(|element| element.into_token())
            .take_while(|token| token.kind() != SyntaxKind::COLON)
            .filter(|token| !token.kind().is_trivia())
        {
            if !name.is_empty() {
                name.push(' ');
            }
            name.push_str(token.text());
        }
        parts.push(pretty::str(name));
        parts.push(pretty::str(": "));
        if let Some(type_expr) = node.children().find(|c| c.kind() == SyntaxKind::TYPE_EXPR) {
            parts.push(self.fmt_type_expr(&type_expr));
        }
        if self.has_token(node, SyntaxKind::EQUAL) {
            parts.push(pretty::str(" = "));
            parts.push(self.fmt_expr_after_eq(node));
        }
        pretty::concat(parts)
    }

    pub(crate) fn fmt_type_alias_def(&mut self, node: &SyntaxNode) -> Document {
        if let Some(type_expr) = node.children().find(|c| c.kind() == SyntaxKind::TYPE_EXPR) {
            self.fmt_type_expr(&type_expr)
        } else if node.kind() == SyntaxKind::TYPE_DEF_STRING_UNION {
            self.fmt_string_union_def(node)
        } else {
            self.fmt_verbatim(node)
        }
    }

    #[allow(clippy::unused_self)]
    fn fmt_string_union_def(&self, node: &SyntaxNode) -> Document {
        let mut parts = Vec::new();
        let mut first = true;
        for t in node.children_with_tokens() {
            if let Some(tok) = t.as_token()
                && tok.kind() == SyntaxKind::STRING
            {
                if !first {
                    parts.push(pretty::str(" | "));
                }
                parts.push(pretty::str(tok.text()));
                first = false;
            }
        }
        pretty::concat(parts)
    }

    // ── Impl Block ──────────────────────────────────────────────

    pub(crate) fn fmt_impl_block(&mut self, node: &SyntaxNode) -> Document {
        let mut parts = vec![pretty::str("impl ")];

        // Only trait implementations have an identifier outside the target type.
        if let Some(trait_name) = node
            .children_with_tokens()
            .filter_map(|t| t.into_token())
            .find(|t| t.kind() == SyntaxKind::IDENT)
        {
            parts.push(pretty::str(trait_name.text().to_string()));
            parts.push(pretty::str(" for "));
        }

        if let Some(type_expr) = node.children().find(|c| c.kind() == SyntaxKind::TYPE_EXPR) {
            parts.push(self.fmt_type_expr(&type_expr));
        }

        // Body is optional — empty impl means "use trait defaults"
        let has_body = node.children_with_tokens().any(|t| {
            t.as_token()
                .is_some_and(|tok| tok.kind() == SyntaxKind::L_BRACE)
        });

        if !has_body {
            return pretty::concat(parts);
        }

        parts.push(pretty::str(" {"));

        let mut methods = Vec::new();
        let mut modifier = "";
        for child_or_tok in node.children_with_tokens() {
            if let Some(tok) = child_or_tok.as_token()
                && matches!(tok.kind(), SyntaxKind::KW_EXPORT | SyntaxKind::KW_INTERNAL)
            {
                modifier = if tok.kind() == SyntaxKind::KW_INTERNAL {
                    "internal "
                } else {
                    "export "
                };
            }
            if let Some(child) = child_or_tok.into_node()
                && child.kind() == SyntaxKind::FUNCTION_DECL
            {
                methods.push((modifier, child));
                modifier = "";
            }
        }

        parts.push(self.fmt_method_list(node, &methods));

        pretty::concat(parts)
    }

    // ── Trait Declaration ───────────────────────────────────────

    pub(crate) fn fmt_trait_decl(&mut self, node: &SyntaxNode) -> Document {
        let mut parts = vec![pretty::str("trait ")];

        if let Some(name) = self.first_ident(node) {
            parts.push(pretty::str(name));
        }

        parts.push(pretty::str(" {"));

        let methods: Vec<(&'static str, SyntaxNode)> = node
            .children()
            .filter(|c| c.kind() == SyntaxKind::FUNCTION_DECL)
            .map(|c| ("", c))
            .collect();

        parts.push(self.fmt_method_list(node, &methods));

        pretty::concat(parts)
    }

    fn fmt_method_list(
        &mut self,
        node: &SyntaxNode,
        methods: &[(&'static str, SyntaxNode)],
    ) -> Document {
        let mut inner = Vec::new();
        let mut prev = Self::body_start(node);
        for (i, (modifier, func)) in methods.iter().enumerate() {
            if i > 0 {
                inner.push(pretty::line());
            }
            self.emit_gap(&mut inner, prev, func.text_range().start().into(), false);
            prev = Self::content_end(func);
            inner.push(pretty::line());
            inner.push(pretty::concat([
                pretty::str(*modifier),
                self.fmt_function(func),
            ]));
        }
        self.emit_gap(&mut inner, prev, Self::content_end(node), false);
        if inner.is_empty() {
            return pretty::str("}");
        }

        pretty::concat(vec![
            pretty::nest(4, pretty::concat(inner)),
            pretty::line(),
            pretty::str("}"),
        ])
    }

    // ── Type Expressions ────────────────────────────────────────

    pub(crate) fn fmt_fn_type_param(&mut self, node: &SyntaxNode) -> Document {
        let label = self
            .has_token(node, SyntaxKind::COLON)
            .then(|| self.collect_idents(node).into_iter().next())
            .flatten();
        let type_expr = node.children().find(|c| c.kind() == SyntaxKind::TYPE_EXPR);
        let mut parts = Vec::new();
        if self.has_token(node, SyntaxKind::DOT_DOT_DOT) {
            parts.push(pretty::str("..."));
        }
        if let Some(label) = label {
            parts.push(pretty::str(label));
            parts.push(pretty::str(": "));
        }
        if let Some(te) = type_expr {
            parts.push(self.fmt_type_expr(&te));
        }
        if self.has_token(node, SyntaxKind::EQUAL) {
            parts.push(pretty::str(" = None"));
        }
        pretty::concat(parts)
    }

    #[allow(clippy::too_many_lines, clippy::cognitive_complexity)]
    pub(crate) fn fmt_type_expr(&mut self, node: &SyntaxNode) -> Document {
        if node
            .children_with_tokens()
            .filter_map(|child| child.into_token())
            .any(|token| token.kind() == SyntaxKind::IDENT && token.text() == "is")
        {
            let mut types = node
                .children()
                .filter(|child| child.kind() == SyntaxKind::TYPE_EXPR);
            if let (Some(parameter), Some(target)) = (types.next(), types.next()) {
                return pretty::concat([
                    self.fmt_type_expr(&parameter),
                    pretty::str(" is "),
                    self.fmt_type_expr(&target),
                ]);
            }
        }
        if self.has_token(node, SyntaxKind::NUMBER) || self.has_token(node, SyntaxKind::BOOL) {
            return pretty::str(
                node.children_with_tokens()
                    .filter_map(|element| {
                        element.into_token().filter(|token| {
                            matches!(
                                token.kind(),
                                SyntaxKind::NUMBER | SyntaxKind::BOOL | SyntaxKind::MINUS
                            )
                        })
                    })
                    .map(|token| token.text().to_string())
                    .collect::<String>(),
            );
        }
        if self.has_token(node, SyntaxKind::L_BRACKET)
            && node
                .children_with_tokens()
                .next()
                .is_some_and(|element| element.as_node().is_some())
        {
            let mut children = node
                .children()
                .filter(|child| child.kind() == SyntaxKind::TYPE_EXPR);
            if let (Some(target), Some(index)) = (children.next(), children.next()) {
                return pretty::concat([
                    self.fmt_type_expr(&target),
                    pretty::str("["),
                    self.fmt_type_expr(&index),
                    pretty::str("]"),
                ]);
            }
        }
        if self.has_token(node, SyntaxKind::VERT_BAR) {
            let mut parts = Vec::new();
            for child in node
                .children()
                .filter(|c| c.kind() == SyntaxKind::TYPE_EXPR)
            {
                if !parts.is_empty() {
                    parts.push(pretty::str(" | "));
                }
                parts.push(self.fmt_type_expr(&child));
            }
            return pretty::concat(parts);
        }
        if self.has_token(node, SyntaxKind::AMP) {
            let mut parts = Vec::new();
            for child in node
                .children()
                .filter(|child| child.kind() == SyntaxKind::TYPE_EXPR)
            {
                if !parts.is_empty() {
                    parts.push(pretty::str(" & "));
                }
                parts.push(self.fmt_type_expr(&child));
            }
            return pretty::concat(parts);
        }
        if self.has_token(node, SyntaxKind::NULL) {
            return pretty::str("null");
        }
        let idents = self.collect_idents(node);
        let has_function_arrow = self.has_token(node, SyntaxKind::THIN_ARROW);
        let has_lbracket = self.has_token(node, SyntaxKind::L_BRACKET);
        let has_lparen = self.has_token(node, SyntaxKind::L_PAREN);
        let has_record_braces = self.has_token(node, SyntaxKind::L_BRACE);
        let child_type_exprs: Vec<_> = node
            .children()
            .filter(|c| c.kind() == SyntaxKind::TYPE_EXPR)
            .collect();

        // String literal type
        let string_token = node.children_with_tokens().find_map(|t| {
            t.as_token()
                .filter(|tok| tok.kind() == SyntaxKind::STRING)
                .map(|tok| tok.text().to_string())
        });
        if let Some(s) = string_token {
            return pretty::str(s);
        }

        // Unit type: ()
        if has_lparen && idents.is_empty() && !has_function_arrow && child_type_exprs.is_empty() {
            return pretty::str("()");
        }

        // Tuple type: (T, U)
        if has_lparen && !has_function_arrow && !child_type_exprs.is_empty() && idents.is_empty() {
            let mut parts = vec![pretty::str("(")];
            for (i, te) in child_type_exprs.iter().enumerate() {
                if i > 0 {
                    parts.push(pretty::str(", "));
                }
                parts.push(self.fmt_type_expr(te));
            }
            parts.push(pretty::str(")"));
            return pretty::concat(parts);
        }

        // Function type: (params) -> ReturnType
        if has_function_arrow {
            let mut parts = vec![
                self.fmt_type_params(node),
                self.fmt_list(node, "(", ")", false),
                pretty::str(" -> "),
            ];
            if let Some(ret) = child_type_exprs.last() {
                parts.push(self.fmt_type_expr(ret));
            }
            return pretty::concat(parts);
        }

        // Array type: [T, U]
        if has_lbracket {
            let mut parts = vec![pretty::str("[")];
            for (i, te) in child_type_exprs.iter().enumerate() {
                if i > 0 {
                    parts.push(pretty::str(", "));
                }
                parts.push(self.fmt_type_expr(te));
            }
            parts.push(pretty::str("]"));
            return pretty::concat(parts);
        }

        // The shared record formatter retains spreads, empty records and comments.
        if has_record_braces {
            return self.fmt_list(node, "{", "}", false);
        }

        // typeof type expression
        let mut parts = Vec::new();
        let has_typeof = self.has_token(node, SyntaxKind::KW_TYPEOF);
        if has_typeof {
            parts.push(pretty::str("typeof "));
        }

        // Named type with dots
        let has_dot = self.has_token(node, SyntaxKind::DOT);
        if has_dot {
            parts.push(pretty::str(idents.join(".")));
        } else if let Some(name) = idents.first() {
            parts.push(pretty::str(name));
        }

        // Type args
        if !child_type_exprs.is_empty() {
            parts.push(self.fmt_list(node, "<", ">", false));
        }

        pretty::concat(parts)
    }
}
