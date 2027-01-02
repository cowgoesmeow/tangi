mod attributes;
mod expr;
mod items;
mod jsx;
mod pattern;
mod types;

use crate::lexer::span::Span;
use crate::line_numbers::LineNumbers;
use crate::parser::ParseError;
use crate::parser::ast::{
    Arg, BinOp, ConstBinding, ConstDecl, DefaultExportDecl, Expr, ExprIdGen, ExprKind, FnTypeParam,
    ForBlock, ForImportSpecifier, FunctionDecl, ImportDecl, ImportSpecifier, Item, ItemKind,
    JsxChild, JsxElement, JsxElementKind, JsxProp, LiteralPattern, MatchArm,
    ObjectDestructureField, Param, ParamDestructure, Pattern, PatternKind, Program, ReExportDecl,
    ReExportSpecifier, RecordEntry, RecordField, RecordSpread, TemplatePart, TestBlock,
    TestStatement, TraitDecl, TraitMethod, TypeDecl, TypeDef, TypeExpr, TypeExprKind, TypeParam,
    UnaryOp, Variant, VariantField, VariantPatternFields, parse_string_pattern_segments,
};
use crate::syntax::{SyntaxKind, SyntaxNode, TangiLang};

/// Lower a CST `SyntaxNode` (rowan) tree into the existing AST.
pub fn lower_program(root: &SyntaxNode, source: &str) -> Result<Program, Vec<ParseError>> {
    let (program, errors) = lower_program_lossy(root, source);
    if errors.is_empty() {
        Ok(program)
    } else {
        Err(errors)
    }
}

/// Lower a CST into an AST on a best-effort basis, returning whatever was
/// successfully parsed along with any errors. Used by the LSP to build a
/// partial symbol index even when the source contains errors.
pub fn lower_program_lossy(root: &SyntaxNode, source: &str) -> (Program, Vec<ParseError>) {
    let id_gen = ExprIdGen::new();
    let mut lowerer = Lowerer {
        lines: LineNumbers::new(source),
        errors: Vec::new(),
        id_gen: &id_gen,
    };
    let mut program = lowerer.lower_root(root);
    for item in &mut program.items {
        crate::walk::walk_item_mut(item, &mut Lowerer::lower_pipe_projections);
    }
    (program, lowerer.errors)
}

struct Lowerer<'id> {
    lines: LineNumbers,
    errors: Vec<ParseError>,
    /// Borrowed, not owned, so that a nested lowerer draws from the same
    /// counter. A template interpolation lowers through its own `Lowerer`,
    /// and a second counter there restarts every id at 0. The checker keys
    /// `ExprTypeMap` by `ExprId`, so those ids collide with the ids of the
    /// file's first expressions and `annotate_types` writes the wrong type
    /// onto them. See #1530.
    id_gen: &'id ExprIdGen,
}

impl Lowerer<'_> {
    /// Create an untyped `Expr` with a fresh unique ID.
    fn expr(&self, kind: ExprKind, span: Span) -> Expr {
        Expr {
            id: self.id_gen.next(),
            kind,
            ty: (),
            span,
        }
    }
}

impl Lowerer<'_> {
    fn lower_root(&mut self, root: &SyntaxNode) -> Program {
        assert_eq!(root.kind(), SyntaxKind::PROGRAM);
        let span = self.node_span(root);
        let mut items = Vec::new();

        for child in root.children() {
            match child.kind() {
                SyntaxKind::ITEM => {
                    if let Some(item) = self.lower_item(&child) {
                        items.push(item);
                    }
                }
                SyntaxKind::EXPR_ITEM => {
                    if let Some(expr) = self.lower_first_expr(&child) {
                        let span = self.node_span(&child);
                        items.push(Item {
                            kind: ItemKind::Expr(expr),
                            span,
                        });
                    }
                }
                // ERROR nodes already have CST diagnostics. Reporting their
                // text again creates recovery cascades; lowering diagnostics
                // are reserved for syntax parsed here, such as interpolations.
                _ => {}
            }
        }
        self.group_overload_items(&mut items);

        Program {
            items,
            span,
            resolution: Default::default(),
            recovery: Vec::new(),
        }
    }

    pub(super) fn group_overload_items(&mut self, items: &mut Vec<Item>) {
        let mut grouped = Vec::with_capacity(items.len());
        let mut pending: Vec<FunctionDecl> = Vec::new();
        for mut item in std::mem::take(items) {
            if let ItemKind::Function(function) = &mut item.kind {
                if function.signature_only {
                    if pending
                        .first()
                        .is_some_and(|first| first.name != function.name)
                    {
                        self.missing_overload_body(&pending);
                        pending.clear();
                    }
                    pending.push(match item.kind {
                        ItemKind::Function(function) => function,
                        _ => unreachable!(),
                    });
                    continue;
                }
                if !pending.is_empty() {
                    if pending[0].name == function.name {
                        for signature in &pending {
                            if signature.exported != function.exported
                                || signature.internal != function.internal
                            {
                                self.errors.push(ParseError {
                                    message: "overload signatures and body must have identical explicit visibility".into(),
                                    span: signature.body.span,
                                    kind: crate::parser::ParseErrorKind::General,
                                });
                            }
                            if (signature.return_type.is_none() && signature.name != "constructor")
                                || signature.params.iter().any(|p| {
                                    p.name != "self" && !p.field_binding && p.type_ann.is_none()
                                })
                            {
                                self.errors.push(ParseError {
                                    message:
                                        "overload signatures require parameter and return types"
                                            .into(),
                                    span: signature.body.span,
                                    kind: crate::parser::ParseErrorKind::General,
                                });
                            }
                        }
                        function.overload = true;
                        function.overload_signatures = std::mem::take(&mut pending);
                    } else {
                        self.missing_overload_body(&pending);
                        pending.clear();
                    }
                }
            } else if !pending.is_empty() {
                self.missing_overload_body(&pending);
                pending.clear();
            }
            grouped.push(item);
        }
        self.missing_overload_body(&pending);
        *items = grouped;
    }

    fn missing_overload_body(&mut self, signatures: &[FunctionDecl]) {
        if let Some(signature) = signatures.first() {
            self.errors.push(ParseError {
                message: format!(
                    "overload signatures for `{}` require an adjacent implementation",
                    signature.name
                ),
                span: signature.body.span,
                kind: crate::parser::ParseErrorKind::General,
            });
        }
    }

    // ── Template literal lowering ─────────────────────────────────

    /// Parse a template literal source text (including backticks) into AST
    /// `TemplatePart`s, properly lowering interpolated expressions.
    #[allow(clippy::too_many_lines)]
    pub(super) fn lower_template_literal(
        &mut self,
        text: &str,
        template_token_start: usize,
        tagged: bool,
    ) -> Vec<TemplatePart> {
        let closed = text.len() >= 2
            && text.ends_with('`')
            && text[..text.len() - 1]
                .bytes()
                .rev()
                .take_while(|&b| b == b'\\')
                .count()
                % 2
                == 0;
        if !closed {
            let (line, column) = self.offset_to_line_col(template_token_start);
            self.errors.push(ParseError {
                message: "unterminated template literal".into(),
                span: Span::new(
                    template_token_start,
                    template_token_start + text.len(),
                    line,
                    column,
                ),
                kind: crate::parser::ParseErrorKind::General,
            });
        }
        let inner = &text[1..text.len() - usize::from(closed)];
        let inner_start_in_outer = template_token_start + 1;

        let mut parts = Vec::new();
        let mut current_raw = String::new();
        let bytes = inner.as_bytes();
        let mut i = 0;

        while i < bytes.len() {
            if bytes[i] == b'$' && i + 1 < bytes.len() && bytes[i + 1] == b'{' {
                // Save current raw segment
                if !current_raw.is_empty() {
                    parts.push(TemplatePart::Raw(std::mem::take(&mut current_raw)));
                }

                // Skip `${`
                i += 2;

                // Let the lexer skip strings, comments and arbitrarily nested
                // templates rather than duplicating their delimiter rules.
                use crate::lexer::{Lexer, token::TokenKind};
                let mut lexer = Lexer::new(&inner[i..]);
                let mut depth = 1;
                let interp_start = i;
                let mut tokens = Vec::new();
                loop {
                    let mut token = lexer.next_token_with_trivia();
                    match token.kind {
                        TokenKind::LeftBrace => depth += 1,
                        TokenKind::RightBrace => {
                            depth -= 1;
                            if depth == 0 {
                                i = interp_start + token.span.start;
                                token.kind = TokenKind::Eof;
                                token.span.end = token.span.start;
                                tokens.push(token);
                                break;
                            }
                        }
                        TokenKind::Eof => {
                            i = inner.len();
                            tokens.push(token);
                            break;
                        }
                        _ => {}
                    }
                    tokens.push(token);
                }
                let interp_end = i;
                if depth != 0 {
                    let start = inner_start_in_outer + interp_start;
                    let (line, column) = self.offset_to_line_col(start);
                    self.errors.push(ParseError {
                        message: "unterminated template interpolation".into(),
                        span: Span::new(start, inner_start_in_outer + interp_end, line, column),
                        kind: crate::parser::ParseErrorKind::General,
                    });
                }
                let interp_source = &inner[interp_start..interp_end.min(inner.len())];

                // Parse the interpolation as a Tangi expression. Pass the
                // absolute outer-file offset of the interpolation source so
                // lowered expressions carry spans in outer coordinates —
                // LSP's tightest-span walk depends on this.
                let interp_outer_start = inner_start_in_outer + interp_start;
                if let Some(expr) =
                    self.parse_interpolation_expr(interp_source, interp_outer_start, tokens)
                {
                    parts.push(TemplatePart::Expr(expr));
                }

                // Skip past the closing `}`
                if depth == 0 {
                    i += 1;
                }
            } else if bytes[i] == b'\\' && i + 1 < bytes.len() {
                if tagged {
                    let escaped = inner[i + 1..].chars().next().expect("escape character");
                    let end = i + 1 + escaped.len_utf8();
                    current_raw.push_str(&inner[i..end]);
                    i = end;
                    continue;
                }
                // Process escape sequences
                i += 1;
                match bytes[i] {
                    b'n' => current_raw.push('\n'),
                    b't' => current_raw.push('\t'),
                    b'r' => current_raw.push('\r'),
                    b'\\' => current_raw.push('\\'),
                    b'0' => current_raw.push('\0'),
                    b'`' => current_raw.push('`'),
                    b'$' => current_raw.push('$'),
                    b'u' => {
                        if let Some((ch, consumed)) =
                            Self::parse_unicode_escape_bytes(&inner[i + 1..])
                        {
                            current_raw.push(ch);
                            i += consumed;
                        } else {
                            current_raw.push('\\');
                            current_raw.push('u');
                        }
                    }
                    _ => {
                        current_raw.push('\\');
                        // Reprocess the full scalar at i, not just its first byte.
                        continue;
                    }
                }
                i += 1;
            } else if bytes[i] >= 0x80 {
                // UTF-8 multibyte: find the full character
                let ch_start = i;
                i += 1;
                while i < bytes.len() && bytes[i] >= 0x80 && bytes[i] < 0xC0 {
                    i += 1;
                }
                current_raw.push_str(&inner[ch_start..i]);
            } else {
                current_raw.push(bytes[i] as char);
                i += 1;
            }
        }

        // Save final raw segment
        if !current_raw.is_empty() {
            parts.push(TemplatePart::Raw(current_raw));
        }

        parts
    }

    /// Parse exactly one complete expression, preserving outer-file diagnostics.
    fn parse_interpolation_expr(
        &mut self,
        source: &str,
        outer_start: usize,
        tokens: Vec<crate::lexer::token::Token>,
    ) -> Option<Expr> {
        use crate::cst::CstParser;
        let cst_parse = CstParser::new(source, tokens).parse_expression();
        let mut errors: Vec<ParseError> = cst_parse
            .errors
            .iter()
            .map(|error| ParseError {
                message: error.message.clone(),
                span: error.span,
                kind: error.kind,
            })
            .collect();
        let mut lowerer = Lowerer {
            lines: LineNumbers::new(source),
            errors: Vec::new(),
            id_gen: self.id_gen,
        };
        let program = lowerer.lower_root(&cst_parse.syntax());
        errors.extend(lowerer.errors);
        let mut items = program.items.into_iter();
        let expr = if let Some(Item {
            kind: ItemKind::Expr(expr),
            ..
        }) = items.next()
            && items.next().is_none()
        {
            Some(expr)
        } else {
            if errors.is_empty() {
                errors.push(ParseError {
                    message: "template interpolation must contain exactly one expression".into(),
                    span: Span::new(0, source.len(), 1, 1),
                    kind: crate::parser::ParseErrorKind::General,
                });
            }
            None
        };
        for mut error in errors {
            self.shift_interpolation_span(&mut error.span, outer_start);
            self.errors.push(error);
        }
        expr.map(|mut expr| {
            crate::walk::walk_expr_mut(&mut expr, &mut |e: &mut Expr| {
                self.shift_interpolation_span(&mut e.span, outer_start);
            });
            expr
        })
    }

    fn shift_interpolation_span(&self, span: &mut Span, outer_start: usize) {
        span.start += outer_start;
        span.end += outer_start;
        (span.line, span.column) = self.offset_to_line_col(span.start);
    }

    // ── Utility helpers ─────────────────────────────────────────

    pub(super) fn node_span(&self, node: &SyntaxNode) -> Span {
        let range = node.text_range();
        let start = range.start().into();
        let end = range.end().into();

        // Compute line/column from byte offset
        let (line, column) = self.offset_to_line_col(start);
        Span::new(start, end, line, column)
    }

    pub(super) fn token_span(&self, token: &rowan::SyntaxToken<TangiLang>) -> Span {
        let range = token.text_range();
        let start: usize = range.start().into();
        let end: usize = range.end().into();
        let (line, column) = self.offset_to_line_col(start);
        Span::new(start, end, line, column)
    }

    fn offset_to_line_col(&self, offset: usize) -> (usize, usize) {
        let (line, column) = self.lines.line_and_column_number(offset as u32);
        (line as usize, column as usize)
    }

    pub(super) fn ident_text(text: &str) -> &str {
        text.strip_prefix("r#").unwrap_or(text)
    }

    /// Collect ident tokens that appear before the `=` sign.
    #[allow(clippy::unused_self)]
    pub(super) fn collect_idents_before_eq(&self, node: &SyntaxNode) -> Vec<String> {
        let mut idents = Vec::new();
        for token in node.children_with_tokens() {
            if let Some(token) = token.as_token() {
                if token.kind() == SyntaxKind::EQUAL {
                    break;
                }
                if token.kind() == SyntaxKind::IDENT {
                    idents.push(Self::ident_text(token.text()).to_string());
                }
            }
        }
        idents
    }

    /// Collect object destructure fields (with optional `: alias`) from tokens inside `{ }`.
    /// When `stop_at_equal` is true, stops before `=` (for const declarations).
    /// Tokens: `{ data: rows, error }` → [("data", Some("rows")), ("error", None)]
    #[allow(clippy::unused_self)]
    pub(super) fn collect_object_destructure_fields(
        &self,
        node: &SyntaxNode,
        stop_at_equal: bool,
    ) -> Vec<ObjectDestructureField> {
        let mut fields = Vec::new();
        let mut inside_braces = false;
        // Pending field name waiting to see if a `: alias` follows
        let mut pending_field: Option<ObjectDestructureField> = None;
        let mut expect_alias = false;

        for token in node.children_with_tokens() {
            let Some(token) = token.as_token() else {
                continue;
            };
            let kind = token.kind();

            if stop_at_equal && kind == SyntaxKind::EQUAL {
                break;
            }
            if kind == SyntaxKind::L_BRACE {
                inside_braces = true;
                continue;
            }
            if kind == SyntaxKind::R_BRACE {
                break;
            }
            if !inside_braces || kind.is_trivia() {
                continue;
            }

            match kind {
                SyntaxKind::IDENT if expect_alias => {
                    // This ident is the alias after `:`
                    if let Some(mut field) = pending_field.take() {
                        field.alias = Some(Self::ident_text(token.text()).to_owned());
                        field.binding_span = self.token_span(token);
                        fields.push(field);
                    }
                    expect_alias = false;
                }
                SyntaxKind::IDENT => {
                    // Flush any pending field without alias
                    if let Some(field) = pending_field.take() {
                        fields.push(field);
                    }
                    pending_field = Some(ObjectDestructureField {
                        field: Self::ident_text(token.text()).to_owned(),
                        alias: None,
                        binding_span: self.token_span(token),
                    });
                }
                SyntaxKind::COLON if pending_field.is_some() => {
                    expect_alias = true;
                }
                _ => {
                    // Comma or other — flush pending field without alias
                    if let Some(field) = pending_field.take() {
                        fields.push(field);
                    }
                    expect_alias = false;
                }
            }
        }

        // Flush trailing field (e.g. `{ error }` with no trailing comma)
        if let Some(field) = pending_field {
            fields.push(field);
        }

        fields
    }

    /// Check if a token kind appears before the `=` sign.
    #[allow(clippy::unused_self)]
    pub(super) fn has_token_before_eq(&self, node: &SyntaxNode, kind: SyntaxKind) -> bool {
        for token in node.children_with_tokens() {
            if let Some(token) = token.as_token() {
                if token.kind() == SyntaxKind::EQUAL {
                    return false;
                }
                if token.kind() == kind {
                    return true;
                }
            }
        }
        false
    }

    #[allow(clippy::unused_self)]
    pub(super) fn collect_idents(&self, node: &SyntaxNode) -> Vec<String> {
        let mut idents = Vec::new();
        for token in node.children_with_tokens() {
            if let Some(token) = token.as_token()
                && token.kind() == SyntaxKind::IDENT
            {
                idents.push(Self::ident_text(token.text()).to_string());
            }
        }
        idents
    }

    /// Collect only direct ident tokens (not from child nodes).
    #[allow(clippy::unused_self)]
    pub(super) fn collect_idents_direct(&self, node: &SyntaxNode) -> Vec<String> {
        let mut idents = Vec::new();
        for token in node.children_with_tokens() {
            if let Some(token) = token.as_token()
                && token.kind() == SyntaxKind::IDENT
            {
                idents.push(Self::ident_text(token.text()).to_string());
            }
        }
        idents
    }

    /// Collect function generic parameters, including bounds and defaults.
    pub(super) fn collect_type_params(&mut self, node: &SyntaxNode) -> Vec<TypeParam> {
        let mut params = Vec::new();
        let mut in_angle = false;
        let mut current: Option<TypeParam> = None;
        let mut after_colon = false;
        let mut after_equal = false;
        for element in node.children_with_tokens() {
            if let Some(token) = element.as_token() {
                match token.kind() {
                    SyntaxKind::LESS_THAN => in_angle = true,
                    SyntaxKind::GREATER_THAN if in_angle => {
                        if let Some(param) = current.take() {
                            params.push(param);
                        }
                        break;
                    }
                    SyntaxKind::COMMA if in_angle => {
                        if let Some(param) = current.take() {
                            params.push(param);
                        }
                        after_colon = false;
                        after_equal = false;
                    }
                    SyntaxKind::COLON if in_angle => after_colon = true,
                    SyntaxKind::EQUAL if in_angle => after_equal = true,
                    SyntaxKind::IDENT if in_angle && !after_equal => {
                        let name = Self::ident_text(token.text()).to_string();
                        if after_colon {
                            if let Some(param) = &mut current {
                                param.bounds.push(name);
                            }
                        } else {
                            current = Some(TypeParam {
                                name,
                                bounds: Vec::new(),
                                constraint: None,
                                default: None,
                            });
                        }
                    }
                    _ => {}
                }
            } else if in_angle
                && (after_equal || after_colon)
                && let Some(child) = element.as_node()
                && let Some(param) = &mut current
            {
                if after_equal {
                    param.default = child
                        .children()
                        .find(|node| node.kind() == SyntaxKind::TYPE_EXPR)
                        .and_then(|node| self.lower_type_expr(&node));
                } else {
                    param.constraint = self.lower_type_expr(child);
                    fn trait_names(ty: &TypeExpr, names: &mut Vec<String>) {
                        match &ty.kind {
                            TypeExprKind::Named {
                                name, type_args, ..
                            } if type_args.is_empty() => names.push(name.clone()),
                            TypeExprKind::Intersection(parts) => {
                                for part in parts {
                                    trait_names(part, names);
                                }
                            }
                            _ => {}
                        }
                    }
                    if let Some(constraint) = &param.constraint {
                        trait_names(constraint, &mut param.bounds);
                    }
                }
            }
        }
        params
    }

    /// Collect ident tokens that appear before the first `(` token.
    /// Used for CONSTRUCT_EXPR to handle qualified variants like `Route.Profile(...)`.
    #[allow(clippy::unused_self)]
    pub(super) fn collect_idents_before_lparen(&self, node: &SyntaxNode) -> Vec<String> {
        let mut idents = Vec::new();
        for token in node.children_with_tokens() {
            if let Some(token) = token.as_token() {
                if token.kind() == SyntaxKind::L_PAREN {
                    break;
                }
                if token.kind() == SyntaxKind::IDENT {
                    idents.push(Self::ident_text(token.text()).to_string());
                }
            }
        }
        idents
    }

    #[allow(clippy::unused_self)]
    pub(super) fn collect_numbers(&self, node: &SyntaxNode) -> Vec<String> {
        let mut numbers = Vec::new();
        for token in node.children_with_tokens() {
            if let Some(token) = token.as_token()
                && token.kind() == SyntaxKind::NUMBER
            {
                numbers.push(token.text().to_string());
            }
        }
        numbers
    }

    #[allow(clippy::unused_self)]
    pub(super) fn has_keyword(&self, node: &SyntaxNode, kind: SyntaxKind) -> bool {
        node.children_with_tokens()
            .any(|t| t.as_token().is_some_and(|t| t.kind() == kind))
    }

    #[allow(clippy::unused_self)]
    pub(super) fn has_token(&self, node: &SyntaxNode, kind: SyntaxKind) -> bool {
        node.children_with_tokens()
            .any(|t| t.as_token().is_some_and(|t| t.kind() == kind))
    }

    /// Check if a MATCH_EXPR node has no subject expression (used for pipe-into-match).
    /// A subjectless match has `match` keyword followed directly by `{`, with no
    /// expression child nodes before the first MATCH_ARM.
    #[allow(clippy::unused_self)]
    pub(super) fn is_subjectless_match(&self, node: &SyntaxNode) -> bool {
        // A subjectless match has no child expression nodes — only MATCH_ARM children
        for child in node.children() {
            if child.kind() == SyntaxKind::MATCH_ARM {
                continue;
            }
            // Any other child node means there's a subject expression
            return false;
        }
        // Also check: no token-level expressions (identifiers, numbers, etc.)
        // between `match` keyword and `{`
        let mut past_match_kw = false;
        for tok in node.children_with_tokens() {
            if let Some(token) = tok.as_token() {
                if token.kind() == SyntaxKind::KW_MATCH {
                    past_match_kw = true;
                    continue;
                }
                if past_match_kw && token.kind() == SyntaxKind::L_BRACE {
                    return true; // No expression between `match` and `{`
                }
                if past_match_kw && !token.kind().is_trivia() {
                    return false; // Found a token that could be a subject
                }
            }
        }
        true
    }

    #[allow(clippy::unused_self)]
    pub(super) fn unquote_string(&self, text: &str) -> String {
        // Remove surrounding quotes
        if text.len() >= 2 && text.starts_with('"') && text.ends_with('"') {
            let inner = &text[1..text.len() - 1];
            // Process escape sequences
            let mut result = String::new();
            let mut chars = inner.chars();
            while let Some(ch) = chars.next() {
                if ch == '\\' {
                    match chars.next() {
                        Some('n') => result.push('\n'),
                        Some('t') => result.push('\t'),
                        Some('r') => result.push('\r'),
                        Some('\\') | None => result.push('\\'),
                        Some('"') => result.push('"'),
                        Some('0') => result.push('\0'),
                        Some('u') => {
                            if let Some(ch) = Self::parse_unicode_escape(&mut chars) {
                                result.push(ch);
                            } else {
                                result.push('\\');
                                result.push('u');
                            }
                        }
                        Some(c) => {
                            result.push('\\');
                            result.push(c);
                        }
                    }
                } else {
                    result.push(ch);
                }
            }
            result
        } else {
            text.to_string()
        }
    }

    /// Parse a `\uXXXX` or `\u{XXXX}` unicode escape from a char iterator.
    /// The `\u` has already been consumed.
    fn parse_unicode_escape(chars: &mut std::str::Chars<'_>) -> Option<char> {
        let mut hex = String::new();
        if chars.as_str().starts_with('{') {
            chars.next(); // consume '{'
            for ch in chars.by_ref() {
                if ch == '}' {
                    break;
                }
                hex.push(ch);
            }
        } else {
            for _ in 0..4 {
                hex.push(chars.next()?);
            }
        }
        u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32)
    }

    /// Parse a `\uXXXX` or `\u{XXXX}` unicode escape from a byte slice.
    /// The `\u` has already been consumed; `rest` starts after the `u`.
    /// Returns the parsed char and the number of additional bytes consumed.
    fn parse_unicode_escape_bytes(rest: &str) -> Option<(char, usize)> {
        if rest.starts_with('{') {
            let end = rest.find('}')?;
            let hex = &rest[1..end];
            let ch = u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)?;
            Some((ch, end + 1)) // consume through '}'
        } else {
            let hex = rest.get(..4)?;
            let ch = u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)?;
            Some((ch, 4))
        }
    }

    #[allow(clippy::unused_self)]
    pub(super) fn find_binary_op(&self, node: &SyntaxNode) -> Option<BinOp> {
        let mut has_operand = false;
        for token in node.children_with_tokens() {
            if token.as_node().is_some() {
                has_operand = true;
            }
            if let Some(token) = token.as_token() {
                let op = match token.kind() {
                    SyntaxKind::PLUS => Some(BinOp::Add),
                    SyntaxKind::MINUS => Some(BinOp::Sub),
                    SyntaxKind::STAR => Some(BinOp::Mul),
                    SyntaxKind::SLASH => Some(BinOp::Div),
                    SyntaxKind::PERCENT => Some(BinOp::Mod),
                    SyntaxKind::EQUAL_EQUAL => Some(BinOp::Eq),
                    SyntaxKind::BANG_EQUAL => Some(BinOp::NotEq),
                    SyntaxKind::IDENT if has_operand && token.text() == "is" => Some(BinOp::Is),
                    SyntaxKind::LESS_THAN => Some(BinOp::Lt),
                    SyntaxKind::GREATER_THAN => Some(BinOp::Gt),
                    SyntaxKind::LESS_EQUAL => Some(BinOp::LtEq),
                    SyntaxKind::GREATER_EQUAL => Some(BinOp::GtEq),
                    SyntaxKind::AMP_AMP => Some(BinOp::And),
                    SyntaxKind::PIPE_PIPE => Some(BinOp::Or),
                    _ => None,
                };
                if op.is_some() {
                    return op;
                }
                has_operand |= matches!(
                    token.kind(),
                    SyntaxKind::IDENT
                        | SyntaxKind::NUMBER
                        | SyntaxKind::STRING
                        | SyntaxKind::BOOL
                        | SyntaxKind::NULL
                );
            }
        }
        None
    }

    #[allow(clippy::unused_self)]
    pub(super) fn find_unary_op(&self, node: &SyntaxNode) -> Option<UnaryOp> {
        for token in node.children_with_tokens() {
            if let Some(token) = token.as_token() {
                match token.kind() {
                    SyntaxKind::BANG => return Some(UnaryOp::Not),
                    SyntaxKind::MINUS => return Some(UnaryOp::Neg),
                    SyntaxKind::QUESTION => return Some(UnaryOp::Optional),
                    SyntaxKind::IDENT if token.text() == "readonly" => {
                        return Some(UnaryOp::Readonly);
                    }
                    SyntaxKind::IDENT if token.text() == "new" => return Some(UnaryOp::New),
                    _ => {}
                }
            }
        }
        None
    }

    pub(super) fn lower_expr_after_eq(&mut self, node: &SyntaxNode) -> Option<Expr> {
        let mut past_eq = false;
        for child_or_token in node.children_with_tokens() {
            match child_or_token {
                rowan::NodeOrToken::Token(token) => {
                    if token.kind() == SyntaxKind::EQUAL {
                        past_eq = true;
                        continue;
                    }
                    if past_eq && let Some(expr) = self.token_to_expr(&token) {
                        return Some(expr);
                    }
                }
                rowan::NodeOrToken::Node(child) => {
                    if past_eq {
                        return self.lower_expr_node(&child);
                    }
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use crate::cst::CstParser;
    use crate::lexer::Lexer;
    use crate::lower::lower_program;
    use crate::parser::ast::*;

    /// Helper: parse source through CST then lower to AST.
    fn lower(source: &str) -> Program {
        let tokens = Lexer::new(source).tokenize_with_trivia();
        let parse = CstParser::new(source, tokens).parse();
        assert!(parse.errors.is_empty(), "CST errors: {:?}", parse.errors);
        let root = parse.syntax();
        lower_program(&root, source).unwrap_or_else(|errs| {
            panic!(
                "lower failed:\n{}",
                errs.iter()
                    .map(|e| e.to_string())
                    .collect::<Vec<_>>()
                    .join("\n")
            )
        })
    }

    #[test]
    fn contracts_preserve_body_and_clause_order() {
        let ItemKind::Function(function) = first_item(
            "fn keep(x: boolean): boolean\nensures x implies result\nrequires x\ninvariant x\nensures result { x }",
        ) else {
            panic!("expected function")
        };
        assert_eq!(
            function
                .contracts
                .iter()
                .map(|clause| clause.kind)
                .collect::<Vec<_>>(),
            vec![
                ContractKind::Ensures,
                ContractKind::Requires,
                ContractKind::Invariant,
                ContractKind::Ensures
            ],
        );
        assert!(matches!(function.body.kind, ExprKind::Block(_)));
        assert!(matches!(
            function.contracts[0].condition.kind,
            ExprKind::Binary { op: BinOp::Or, .. }
        ));
    }

    #[test]
    fn implication_is_right_associative_and_below_disjunction() {
        let ExprKind::Binary {
            left,
            op: BinOp::Or,
            right,
        } = first_expr("a || b implies c implies d")
        else {
            panic!("expected lowered implication")
        };
        let ExprKind::Unary {
            op: UnaryOp::Not,
            operand,
        } = left.kind
        else {
            panic!("expected negated antecedent")
        };
        assert!(matches!(
            operand.kind,
            ExprKind::Binary { op: BinOp::Or, .. }
        ));
        assert!(matches!(right.kind, ExprKind::Binary { op: BinOp::Or, .. }));
        let ExprKind::Binary { left, right, .. } = first_expr("implies implies implies") else {
            panic!("expected implication with contextual names")
        };
        let ExprKind::Unary { operand, .. } = left.kind else {
            panic!("expected negated identifier")
        };
        assert!(matches!(&operand.kind, ExprKind::Identifier(name) if name == "implies"));
        assert!(matches!(&right.kind, ExprKind::Identifier(name) if name == "implies"));
    }

    #[test]
    fn properties_lower_typed_parameters_and_assertions() {
        let ItemKind::TestBlock(property) = first_item(
            "property \"identity\" (x: boolean, y: boolean,) { const once = x assert once implies y }",
        ) else {
            panic!("expected property")
        };
        assert_eq!(property.name, "identity");
        assert_eq!(
            property
                .params
                .iter()
                .map(|param| param.name.as_str())
                .collect::<Vec<_>>(),
            vec!["x", "y"]
        );
        assert!(property.params.iter().all(|param| param.type_ann.is_some()));
        assert!(matches!(
            property.body.as_slice(),
            [TestStatement::Let(..), TestStatement::Assert(_, _)]
        ));
        let ItemKind::TestBlock(test) = first_item("test \"ordinary\" { assert true }") else {
            panic!("expected test")
        };
        assert!(test.params.is_empty());
    }

    #[test]
    fn expression_columns_count_bytes_after_crlf_and_utf8() {
        let source = "const n = 1\r\nconst text = \"é\" + suffix\n";
        let mut position = None;
        crate::walk::walk_program(&lower(source), &mut |expr: &Expr| {
            if matches!(&expr.kind, ExprKind::Identifier(name) if name == "suffix") {
                position = Some((expr.span.line, expr.span.column));
            }
        });
        assert_eq!(position, Some((2, "const text = \"é\" + ".len() + 1)));
    }

    fn first_item(source: &str) -> ItemKind {
        lower(source).items.into_iter().next().unwrap().kind
    }

    fn first_expr(source: &str) -> ExprKind {
        match first_item(source) {
            ItemKind::Expr(e) => e.kind,
            other => panic!("expected Expr, got {other:?}"),
        }
    }

    // ── Expression ids are unique across the whole file (#1530) ───

    /// Collect every `ExprId` in a program, in walk order.
    ///
    /// The immutable `walk_program` reaches neither a parameter default
    /// nor a record field default, and desugar splices copies of both.
    /// The mutable walker does reach parameter defaults, so this runs it
    /// over a clone and adds the field defaults by hand.
    fn expr_ids(program: &Program) -> Vec<ExprId> {
        let mut ids = Vec::new();
        let mut clone = program.clone();
        crate::walk::walk_program_mut(&mut clone, &mut |e: &mut Expr| ids.push(e.id));
        for item in &program.items {
            if let ItemKind::TypeDecl(decl) = &item.kind {
                for field in decl.def.record_fields() {
                    if let Some(default) = &field.default {
                        crate::walk::walk_expr(default, &mut |e: &Expr| ids.push(e.id));
                    }
                }
            }
        }

        ids
    }

    /// The checker keys `ExprTypeMap` by `ExprId`, so two expressions with
    /// one id make `annotate_types` write one expression's type onto the
    /// other. A nested lowerer with its own counter restarts at 0 and does
    /// exactly that, which is what #1530 was.
    ///
    /// `ExprId::SYNTHETIC` is exempt. It is the sentinel for a node that
    /// no map holds an answer for, so many nodes may carry it.
    fn assert_program_ids_are_unique(program: &Program, source: &str) {
        let ids = expr_ids(program);
        let mut seen = std::collections::HashSet::new();
        let duplicates: Vec<_> = ids
            .iter()
            .filter(|id| **id != ExprId::SYNTHETIC && !seen.insert(**id))
            .collect();
        assert!(
            duplicates.is_empty(),
            "every expression needs its own id, found {} duplicate(s) among {} \
             expressions: {duplicates:?}\nsource:\n{source}",
            duplicates.len(),
            ids.len(),
        );
    }

    fn assert_ids_are_unique(source: &str) {
        assert_program_ids_are_unique(&lower(source), source);
    }

    /// Desugar clones a declared default into every call or constructor
    /// that leaves the slot out, so the same source expression can appear
    /// many times in one tree. Each copy has to be synthetic (#1533).
    fn assert_ids_are_unique_after_desugar(source: &str) {
        let mut program = lower(source);
        crate::desugar::desugar_program(&mut program, &std::collections::HashMap::new());
        assert_program_ids_are_unique(&program, source);
    }

    #[test]
    fn ids_are_unique_in_a_plain_file() {
        assert_ids_are_unique(
            r#"
enum Color { Red, Green }
export fn f(): Color { Red }
export fn g(a: number, b: number): number { a + b * 2 }
"#,
        );
    }

    #[test]
    fn ids_are_unique_across_a_template_interpolation() {
        assert_ids_are_unique(
            r#"
enum Color { Red, Green }
export fn f(): Color { Red }
export fn name(s: string): string { `hi ${s}` }
"#,
        );
    }

    #[test]
    fn ids_are_unique_across_several_interpolations_and_nesting() {
        assert_ids_are_unique(
            r#"
export fn a(x: number, y: number): string { `${x} and ${y}` }
export fn b(x: number): string { `outer ${`inner ${x + 1}`}` }
export fn c(x: number): string { `${x} ${x} ${x}` }
"#,
        );
    }

    #[test]
    fn ids_stay_unique_after_desugar_splices_a_record_default() {
        assert_ids_are_unique_after_desugar(
            r#"
struct Cfg { a: number = 111, b: number = 222 }
export fn g(): Cfg { Cfg { a: 9 } }
export fn h(): Cfg { Cfg { b: 9 } }
"#,
        );
    }

    #[test]
    fn ids_stay_unique_after_desugar_splices_a_parameter_default() {
        assert_ids_are_unique_after_desugar(
            r#"
export fn add(a: number, b: number = 222): number { a + b }
export fn g(): number { add(a: 9) }
export fn h(): number { add(a: 1) }
"#,
        );
    }

    #[test]
    fn ids_stay_unique_after_desugar_splices_a_nested_record_default() {
        assert_ids_are_unique_after_desugar(
            r#"
struct Inner { n: number = 1 }
struct Outer { inner: Inner = Inner { }, tag: string = "x" }
export fn g(): Outer { Outer { tag: "y" } }
"#,
        );
    }

    #[test]
    fn ids_stay_unique_after_desugar_rewrites_some_and_value() {
        assert_ids_are_unique_after_desugar(
            r#"
export fn f(x: number): Option<number> { Some(x) }
export fn g(): Option<number> { None }
"#,
        );
    }

    // ── Const declarations ────────────────────────────────────────

    #[test]
    fn const_simple() {
        let item = first_item("const x = 42");
        let ItemKind::Const(decl) = item else {
            panic!("expected Const")
        };
        assert_eq!(decl.binding, ConstBinding::Name("x".into()));
        assert!(!decl.exported);
        assert!(decl.type_ann.is_none());
    }

    #[test]
    fn const_typed() {
        let item = first_item("const x: number = 42");
        let ItemKind::Const(decl) = item else {
            panic!("expected Const")
        };
        assert!(decl.type_ann.is_some());
    }

    #[test]
    fn const_exported() {
        let item = first_item("export const x = 1");
        let ItemKind::Const(decl) = item else {
            panic!("expected Const")
        };
        assert!(decl.exported);
    }

    // ── Function declarations ─────────────────────────────────────

    #[test]
    fn function_basic() {
        let item = first_item("fn greet() { 1 }");
        let ItemKind::Function(decl) = item else {
            panic!("expected Function")
        };
        assert_eq!(decl.name, "greet");
        assert!(decl.params.is_empty());
        assert!(!decl.exported);
        assert!(!decl.async_fn);
    }

    #[test]
    fn function_with_params_and_return() {
        let item = first_item("fn add(a: number, b: number): number { a + b }");
        let ItemKind::Function(decl) = item else {
            panic!("expected Function")
        };
        assert_eq!(decl.params.len(), 2);
        assert_eq!(decl.params[0].name, "a");
        assert!(decl.return_type.is_some());
    }

    #[test]
    fn function_exported() {
        let item = first_item("export fn hello() { 1 }");
        let ItemKind::Function(decl) = item else {
            panic!("expected Function")
        };
        assert!(decl.exported);
    }

    #[test]
    fn function_param_default() {
        let item = first_item("fn greet(name: string = \"world\") { name }");
        let ItemKind::Function(decl) = item else {
            panic!("expected Function")
        };
        assert!(decl.params[0].default.is_some());
    }

    // ── Literals ──────────────────────────────────────────────────

    #[test]
    fn literal_number() {
        assert_eq!(first_expr("42"), ExprKind::Number("42".into()));
    }

    #[test]
    fn literal_string() {
        assert_eq!(first_expr("\"hello\""), ExprKind::String("hello".into()));
    }

    #[test]
    fn literal_bool() {
        assert_eq!(first_expr("true"), ExprKind::Bool(true));
        assert_eq!(first_expr("false"), ExprKind::Bool(false));
    }

    #[test]
    fn none_is_identifier() {
        assert_eq!(first_expr("None"), ExprKind::Identifier("None".to_string()));
    }

    #[test]
    fn literal_todo() {
        assert_eq!(first_expr("todo"), ExprKind::Todo);
    }

    // ── Binary / unary operations ─────────────────────────────────

    #[test]
    fn binary_add() {
        let ExprKind::Binary { op, .. } = first_expr("1 + 2") else {
            panic!("expected Binary")
        };
        assert_eq!(op, BinOp::Add);
    }

    #[test]
    fn binary_eq() {
        let ExprKind::Binary { op, .. } = first_expr("1 == 2") else {
            panic!("expected Binary")
        };
        assert_eq!(op, BinOp::Eq);
    }

    #[test]
    fn unary_not() {
        let ExprKind::Unary { op, .. } = first_expr("!flag") else {
            panic!("expected Unary")
        };
        assert_eq!(op, UnaryOp::Not);
    }

    #[test]
    fn unary_neg() {
        let ExprKind::Unary { op, .. } = first_expr("-42") else {
            panic!("expected Unary")
        };
        assert_eq!(op, UnaryOp::Neg);
    }

    // ── Function calls ────────────────────────────────────────────

    #[test]
    fn call_basic() {
        let ExprKind::Call { callee, args, .. } = first_expr("f(1, 2)") else {
            panic!("expected Call")
        };
        assert!(matches!(callee.kind, ExprKind::Identifier(ref n) if n == "f"));
        assert_eq!(args.len(), 2);
    }

    // ── Imports ───────────────────────────────────────────────────

    #[test]
    fn import_named() {
        let item = first_item("import { foo, bar } from \"./mod\"");
        let ItemKind::Import(decl) = item else {
            panic!("expected Import")
        };
        assert_eq!(decl.specifiers.len(), 2);
        assert_eq!(decl.specifiers[0].name, "foo");
        assert_eq!(decl.source, "./mod");
    }

    #[test]
    fn import_aliased() {
        // "as" is banned but contextually used; test that the specifier still lowers
        let tokens = Lexer::new("import { foo as f } from \"./mod\"").tokenize_with_trivia();
        let parse = CstParser::new("import { foo as f } from \"./mod\"", tokens).parse();
        let root = parse.syntax();
        // Even if there's a banned keyword error, lowering should extract specifiers
        let _ = lower_program(&root, "import { foo as f } from \"./mod\"");
    }

    // ── Type declarations ─────────────────────────────────────────

    #[test]
    fn type_record() {
        let item = first_item("struct User { name: string, age: number }");
        let ItemKind::TypeDecl(decl) = item else {
            panic!("expected TypeDecl")
        };
        assert_eq!(decl.name, "User");
        assert!(matches!(decl.def, TypeDef::Record(ref fields) if fields.len() == 2));
    }

    #[test]
    fn type_union() {
        let item = first_item("enum Color { Red, Green, Blue }");
        let ItemKind::TypeDecl(decl) = item else {
            panic!("expected TypeDecl")
        };
        assert!(matches!(decl.def, TypeDef::Union(ref variants) if variants.len() == 3));
    }

    #[test]
    fn type_alias() {
        let item = first_item("type Name = string");
        let ItemKind::TypeDecl(decl) = item else {
            panic!("expected TypeDecl")
        };
        assert!(matches!(decl.def, TypeDef::Alias(_)));
    }

    #[test]
    fn type_string_literal_union() {
        let item = first_item(r#"type HttpMethod = "GET" | "POST" | "PUT" | "DELETE""#);
        let ItemKind::TypeDecl(decl) = item else {
            panic!("expected TypeDecl")
        };
        match decl.def {
            TypeDef::StringLiteralUnion(ref variants) => {
                assert_eq!(variants, &["GET", "POST", "PUT", "DELETE"]);
            }
            other => panic!("expected StringLiteralUnion, got {other:?}"),
        }
    }

    // ── Match expressions ─────────────────────────────────────────

    #[test]
    fn match_basic() {
        let ExprKind::Match { arms, .. } = first_expr("match x { Ok(v) -> v, Err(e) -> e }") else {
            panic!("expected Match")
        };
        assert_eq!(arms.len(), 2);
    }

    #[test]
    fn match_wildcard() {
        let ExprKind::Match { arms, .. } = first_expr("match x { _ -> 0 }") else {
            panic!("expected Match")
        };
        assert!(matches!(arms[0].pattern.kind, PatternKind::Wildcard));
    }

    #[test]
    fn match_with_guard() {
        let ExprKind::Match { arms, .. } = first_expr("match x { n when n > 0 -> n, _ -> 0 }")
        else {
            panic!("expected Match")
        };
        assert!(arms[0].guard.is_some());
    }

    // ── Pipe expressions ──────────────────────────────────────────

    #[test]
    fn pipe_basic() {
        let prog = lower("1 |> f(_)");
        let ItemKind::Expr(ref expr) = prog.items[0].kind else {
            panic!("expected Expr")
        };
        assert!(matches!(expr.kind, ExprKind::Pipe { .. }));
    }

    // ── Lambda / arrow functions ──────────────────────────────────

    #[test]
    fn lambda_basic() {
        let ExprKind::Arrow { params, .. } = first_expr("(x) => x + 1") else {
            panic!("expected Arrow")
        };
        assert_eq!(params.len(), 1);
        assert_eq!(params[0].name, "x");
    }

    #[test]
    fn lambda_zero_arg() {
        let ExprKind::Arrow { params, .. } = first_expr("() => 42") else {
            panic!("expected Arrow")
        };
        assert!(params.is_empty());
    }

    // ── JSX ───────────────────────────────────────────────────────

    #[test]
    fn jsx_self_closing() {
        let ExprKind::Jsx(ref el) = first_expr("<Input />") else {
            panic!("expected Jsx")
        };
        match &el.kind {
            JsxElementKind::Element {
                name, self_closing, ..
            } => {
                assert_eq!(name, "Input");
                assert!(self_closing);
            }
            _ => panic!("expected Element"),
        }
    }

    #[test]
    fn jsx_with_children() {
        let ExprKind::Jsx(ref el) = first_expr("<div>hello</div>") else {
            panic!("expected Jsx")
        };
        match &el.kind {
            JsxElementKind::Element { children, .. } => {
                assert!(!children.is_empty());
            }
            _ => panic!("expected Element"),
        }
    }

    // ── Array, return, member ─────────────────────────────────────

    #[test]
    fn array_literal() {
        let ExprKind::Array(ref elts) = first_expr("[1, 2, 3]") else {
            panic!("expected Array")
        };
        assert_eq!(elts.len(), 3);
    }

    #[test]
    fn implicit_return_last_expr() {
        let item = first_item("fn f() { 42 }");
        let ItemKind::Function(decl) = item else {
            panic!("expected Function")
        };
        let ExprKind::Block(ref items) = decl.body.kind else {
            panic!("expected Block")
        };
        assert!(!items.is_empty());
    }

    #[test]
    fn member_access() {
        let ExprKind::Member { field, .. } = first_expr("user.name") else {
            panic!("expected Member")
        };
        assert_eq!(field, "name");
    }

    // ── Ok / Err / Some constructors ──────────────────────────────

    #[test]
    fn ok_constructor() {
        assert!(matches!(first_expr("Ok(42)"), ExprKind::Construct { .. }));
    }

    #[test]
    fn err_constructor() {
        assert!(matches!(
            first_expr("Err(\"fail\")"),
            ExprKind::Construct { .. }
        ));
    }

    #[test]
    fn some_constructor() {
        assert!(matches!(first_expr("Some(1)"), ExprKind::Construct { .. }));
    }

    // ── For blocks ────────────────────────────────────────────────

    #[test]
    fn for_block_basic() {
        let item = first_item("impl User { fn greet(self): string { self.name } }");
        let ItemKind::ForBlock(block) = item else {
            panic!("expected ForBlock")
        };
        assert_eq!(block.functions.len(), 1);
        assert_eq!(block.functions[0].name, "greet");
    }

    // ── Test blocks ───────────────────────────────────────────────

    #[test]
    fn test_block_basic() {
        let item = first_item("test \"adds\" { assert true }");
        let ItemKind::TestBlock(block) = item else {
            panic!("expected TestBlock")
        };
        assert_eq!(block.name, "adds");
        assert!(!block.body.is_empty());
    }

    // ── Empty program / multiple items ────────────────────────────

    #[test]
    fn empty_program() {
        let prog = lower("");
        assert!(prog.items.is_empty());
    }

    #[test]
    fn multiple_items() {
        let prog = lower("const x = 1\nconst y = 2");
        assert_eq!(prog.items.len(), 2);
    }

    // ── Use desugaring ────────────────────────────────────────────

    #[test]
    fn use_desugars_to_callback() {
        // `use x <- f(1)` followed by `x` should desugar to `f(1, fn(x) { x })`
        let prog = lower("fn _test(): number {\n    use x <- f(1)\n    x\n}");
        let ItemKind::Function(decl) = &prog.items[0].kind else {
            panic!("expected Function")
        };
        let ExprKind::Block(ref items) = decl.body.kind else {
            panic!("expected Block")
        };
        assert_eq!(
            items.len(),
            1,
            "use should desugar to a single call expression"
        );
        let ItemKind::Expr(ref expr) = items[0].kind else {
            panic!("expected Expr")
        };
        let ExprKind::Call { ref args, .. } = expr.kind else {
            panic!("expected Call, got {:?}", expr.kind)
        };
        assert_eq!(args.len(), 2, "call should have original arg + callback");
    }

    #[test]
    fn use_zero_binding() {
        // `use <- f()` followed by `g()` should desugar to `f(fn() { g() })`
        let prog = lower("fn _test(): () {\n    use <- f()\n    g()\n}");
        let ItemKind::Function(decl) = &prog.items[0].kind else {
            panic!("expected Function")
        };
        let ExprKind::Block(ref items) = decl.body.kind else {
            panic!("expected Block")
        };
        assert_eq!(items.len(), 1);
        let ItemKind::Expr(ref expr) = items[0].kind else {
            panic!("expected Expr")
        };
        let ExprKind::Call { ref args, .. } = expr.kind else {
            panic!("expected Call")
        };
        // The callback has zero params
        if let Arg::Positional(ref callback) = args[0]
            && let ExprKind::Arrow { ref params, .. } = callback.kind
        {
            assert_eq!(
                params.len(),
                0,
                "zero-binding use should produce zero-param callback"
            );
        }
    }

    #[test]
    fn use_chained() {
        // Two chained `use` statements should produce nested calls
        let prog = lower("fn _test(): () {\n    use x <- f()\n    use y <- g(x)\n    h(y)\n}");
        let ItemKind::Function(decl) = &prog.items[0].kind else {
            panic!("expected Function")
        };
        let ExprKind::Block(ref items) = decl.body.kind else {
            panic!("expected Block")
        };
        // Should be a single item: f(fn(x) { g(x, fn(y) { h(y) }) })
        assert_eq!(
            items.len(),
            1,
            "chained use should nest into a single expression"
        );
    }

    // ── Template literal interpolation spans ──────────────────────

    #[test]
    fn template_interpolation_span_is_in_outer_file_coordinates() {
        // Regression for #1227. The lowered expression inside `${...}` must
        // carry spans relative to the outer source, not the interpolation
        // substring. Otherwise LSP's tightest-span walk sees a `name` expr
        // claiming offsets (0, 4) and confuses it with an unrelated top-
        // level binding sitting at offsets (0, 4).
        let source =
            "const x = 42\n\nexport fn greet(name: string): string {\n    `Hello, ${name}!`\n}\n";
        let program = lower(source);

        // Walk every Expr and collect any with a span outside [0, source.len()).
        // Also check that the interpolation `name` identifier's span points
        // at its real position in the outer source.
        let mut interp_ident_spans: Vec<crate::lower::Span> = Vec::new();
        crate::walk::walk_program(&program, &mut |e: &Expr| {
            if let ExprKind::Identifier(n) = &e.kind
                && n == "name"
                && e.span.end <= source.len()
            {
                let slice = &source[e.span.start..e.span.end];
                if slice == "name" {
                    interp_ident_spans.push(e.span);
                }
            }
            assert!(
                e.span.end <= source.len(),
                "expr span {:?} extends past source length {}: kind={:?}",
                e.span,
                source.len(),
                e.kind
            );
        });

        let expected = source
            .match_indices("${name}")
            .next()
            .map(|(i, _)| i + 2)
            .expect("fixture must contain ${name}");
        assert!(
            interp_ident_spans
                .iter()
                .any(|s| s.start == expected && s.end == expected + 4),
            "interpolation `name` span should be (outer-file-offset) ({}, {}); got {:?}",
            expected,
            expected + 4,
            interp_ident_spans
        );
    }
}
