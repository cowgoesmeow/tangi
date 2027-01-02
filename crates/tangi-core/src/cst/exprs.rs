use super::{CstParser, SyntaxKind, TokenKind};

impl<'src> CstParser<'src> {
    // ── Expressions ─────────────────────────────────────────────

    pub(super) fn parse_expr(&mut self) {
        self.nested(Self::parse_implies_expr);
    }

    fn parse_implies_expr(&mut self) {
        let checkpoint = self.builder.checkpoint();
        self.parse_or_expr();
        if self.at_identifier("implies") {
            self.builder
                .start_node_at(checkpoint, SyntaxKind::IMPLIES_EXPR.into());
            self.bump();
            self.eat_trivia();
            self.nested(Self::parse_implies_expr);
            self.builder.finish_node();
        }
    }

    /// Generic left-associative binary parser. Parses `next (op next)*`,
    /// wrapping each successful op + rhs into a `BINARY_EXPR` rooted at the
    /// pre-call checkpoint (so the resulting tree is `((a op b) op c) ...`).
    /// Used by every flat binary precedence level — pipe and comparison opt
    /// out because they need extra rules (match-into-pipe, newline guard).
    fn parse_left_assoc(&mut self, ops: &[TokenKind], next: fn(&mut Self)) {
        let checkpoint = self.builder.checkpoint();
        next(self);
        while self.at_any(ops) {
            self.builder
                .start_node_at(checkpoint, SyntaxKind::BINARY_EXPR.into());
            self.bump();
            self.eat_trivia();
            self.branch(next);
            self.builder.finish_node();
            self.extend_chain();
        }
    }

    fn parse_or_expr(&mut self) {
        self.parse_left_assoc(&[TokenKind::PipePipe], Self::parse_and_expr);
    }

    fn parse_and_expr(&mut self) {
        self.parse_left_assoc(&[TokenKind::AmpAmp], Self::parse_equality_expr);
    }

    fn parse_equality_expr(&mut self) {
        self.parse_left_assoc(
            &[TokenKind::EqualEqual, TokenKind::BangEqual],
            Self::parse_pipe_expr,
        );
    }

    fn parse_pipe_expr(&mut self) {
        let checkpoint = self.builder.checkpoint();
        self.parse_comparison_expr();

        while self.at_any(&[TokenKind::Pipe, TokenKind::PipeUnwrap]) {
            self.builder
                .start_node_at(checkpoint, SyntaxKind::PIPE_EXPR.into());
            self.bump(); // |> or |>?
            self.eat_trivia();

            // Pipe into match: `x |> match { ... }`
            if self.at(&TokenKind::Match) {
                self.branch(Self::parse_subjectless_match_expr);
            } else {
                self.branch(Self::parse_comparison_expr);
            }

            self.builder.finish_node();
            self.extend_chain();
        }
    }

    fn parse_comparison_expr(&mut self) {
        // Comparison can't span a newline, otherwise `<` / `>` collide with
        // JSX. Stays out of `parse_left_assoc` because of this guard.
        const COMPARISON_OPS: &[TokenKind] = &[
            TokenKind::LessThan,
            TokenKind::GreaterThan,
            TokenKind::LessEqual,
            TokenKind::GreaterEqual,
        ];
        let checkpoint = self.builder.checkpoint();
        self.parse_additive_expr();

        while (self.at_any(COMPARISON_OPS) || self.at_identifier("is"))
            && !self.preceded_by_newline()
        {
            self.builder
                .start_node_at(checkpoint, SyntaxKind::BINARY_EXPR.into());
            let runtime_test = self.at_identifier("is");
            self.bump();
            self.eat_trivia();
            if runtime_test {
                self.branch(Self::parse_type_expr);
            } else {
                self.branch(Self::parse_additive_expr);
            }
            self.builder.finish_node();
            self.extend_chain();
        }
    }

    fn parse_additive_expr(&mut self) {
        self.parse_left_assoc(
            &[TokenKind::Plus, TokenKind::Minus],
            Self::parse_multiplicative_expr,
        );
    }

    fn parse_multiplicative_expr(&mut self) {
        self.parse_left_assoc(
            &[TokenKind::Star, TokenKind::Slash, TokenKind::Percent],
            Self::parse_unary_expr,
        );
    }

    fn parse_unary_expr(&mut self) {
        if self.at_identifier("readonly") {
            self.builder.start_node(SyntaxKind::UNARY_EXPR.into());
            self.bump();
            self.eat_trivia();
            self.nested(Self::parse_unary_expr);
            self.builder.finish_node();
            return;
        }
        match self.current_kind() {
            Some(TokenKind::Bang | TokenKind::Minus) => {
                self.builder.start_node(SyntaxKind::UNARY_EXPR.into());
                self.bump();
                self.eat_trivia();
                self.nested(Self::parse_unary_expr);
                self.builder.finish_node();
            }
            _ => self.parse_postfix_expr(),
        }
    }

    fn parse_postfix_expr(&mut self) {
        let checkpoint = self.builder.checkpoint();
        self.parse_primary_expr();

        loop {
            self.eat_trivia();
            match self.current_kind() {
                Some(TokenKind::Question) if self.peek_is(&TokenKind::Dot) => {
                    self.builder
                        .start_node_at(checkpoint, SyntaxKind::UNARY_EXPR.into());
                    self.bump();
                    self.eat_trivia();
                    self.expect(&TokenKind::Dot);
                    self.builder.finish_node();
                    self.eat_trivia();
                    if !self.at_any(&[
                        TokenKind::LeftParen,
                        TokenKind::LeftBracket,
                        TokenKind::LessThan,
                    ]) {
                        self.builder
                            .start_node_at(checkpoint, SyntaxKind::MEMBER_EXPR.into());
                        if self.at_member_name() {
                            self.bump();
                        } else {
                            self.expect_ident();
                        }
                        self.builder.finish_node();
                    }
                }
                Some(TokenKind::Question) => {
                    self.builder
                        .start_node_at(checkpoint, SyntaxKind::UNWRAP_EXPR.into());
                    self.bump();
                    self.builder.finish_node();
                }
                Some(TokenKind::Dot) => self.parse_member_expr_postfix(checkpoint),
                Some(TokenKind::LeftBracket) => {
                    self.builder
                        .start_node_at(checkpoint, SyntaxKind::INDEX_EXPR.into());
                    self.bump();
                    self.eat_trivia();
                    self.parse_expr();
                    self.eat_trivia();
                    self.expect(&TokenKind::RightBracket);
                    self.builder.finish_node();
                }
                Some(TokenKind::LessThan) if self.is_generic_call() => {
                    self.parse_generic_call_expr_postfix(checkpoint);
                }
                Some(TokenKind::LeftParen) => {
                    if self.preceded_by_newline() {
                        break;
                    }
                    if self.is_uppercase_ident_at_checkpoint() {
                        break;
                    }
                    self.builder
                        .start_node_at(checkpoint, SyntaxKind::CALL_EXPR.into());
                    self.bump();
                    self.eat_trivia();
                    self.parse_comma_separated(Self::parse_call_arg, &TokenKind::RightParen);
                    self.expect(&TokenKind::RightParen);
                    self.builder.finish_node();
                }
                Some(TokenKind::TemplateLiteral(_)) => {
                    if self.preceded_by_newline() {
                        break;
                    }
                    self.builder
                        .start_node_at(checkpoint, SyntaxKind::TAGGED_TEMPLATE_EXPR.into());
                    self.bump();
                    self.builder.finish_node();
                }
                _ => break,
            }
            self.extend_chain();
        }
    }

    fn parse_member_expr_postfix(&mut self, checkpoint: rowan::Checkpoint) {
        self.builder
            .start_node_at(checkpoint, SyntaxKind::MEMBER_EXPR.into());
        self.bump();
        self.eat_trivia();
        // A member name after `.` is never ambiguous, so any word stands
        // here, and so does a number for tuple element access (`pair.0`).
        if self.at_member_name() {
            self.bump();
        } else {
            self.expect_ident();
        }
        self.builder.finish_node();
    }

    fn parse_generic_call_expr_postfix(&mut self, checkpoint: rowan::Checkpoint) {
        self.builder
            .start_node_at(checkpoint, SyntaxKind::CALL_EXPR.into());
        self.bump(); // <
        self.eat_trivia();
        self.parse_comma_separated(Self::parse_type_expr, &TokenKind::GreaterThan);
        self.expect(&TokenKind::GreaterThan);
        self.eat_trivia();
        self.expect(&TokenKind::LeftParen);
        self.eat_trivia();
        self.parse_comma_separated(Self::parse_call_arg, &TokenKind::RightParen);
        self.expect(&TokenKind::RightParen);
        self.builder.finish_node();
    }

    fn parse_try_expr(&mut self) {
        self.builder.start_node(SyntaxKind::TRY_EXPR.into());
        self.bump();
        self.eat_trivia();
        self.parse_block_expr();
        self.eat_trivia();
        let mut handled = false;
        while self.at(&TokenKind::Catch) {
            handled = true;
            self.builder.start_node(SyntaxKind::CATCH_CLAUSE.into());
            self.bump();
            self.eat_trivia();
            if self.at(&TokenKind::LeftParen) {
                self.bump();
                self.eat_trivia();
                self.expect_ident();
                self.eat_trivia();
                if self.at(&TokenKind::Colon) {
                    self.bump();
                    self.eat_trivia();
                    self.parse_type_expr();
                    self.eat_trivia();
                }
                self.expect(&TokenKind::RightParen);
                self.eat_trivia();
            } else if !self.at(&TokenKind::LeftBrace) {
                self.expect_ident();
                self.eat_trivia();
            }
            self.parse_block_expr();
            self.builder.finish_node();
            self.eat_trivia();
        }
        if self.at(&TokenKind::Finally) {
            handled = true;
            self.builder.start_node(SyntaxKind::FINALLY_CLAUSE.into());
            self.bump();
            self.eat_trivia();
            self.parse_block_expr();
            self.builder.finish_node();
        }
        if !handled {
            self.error("`try` requires `catch` or `finally`");
        }
        self.builder.finish_node();
    }

    #[allow(clippy::too_many_lines)]
    fn parse_primary_expr(&mut self) {
        match self.current_kind() {
            Some(TokenKind::For) => self.parse_for_expr(),
            Some(TokenKind::While) => self.parse_while_expr(),
            Some(TokenKind::Loop) => self.parse_loop_expr(),
            Some(TokenKind::Break) => self.parse_break_expr(),
            Some(TokenKind::Continue) => {
                self.builder.start_node(SyntaxKind::CONTINUE_EXPR.into());
                self.bump();
                self.builder.finish_node();
            }
            Some(TokenKind::Throw) => {
                self.builder.start_node(SyntaxKind::THROW_EXPR.into());
                self.bump();
                self.eat_trivia();
                self.parse_expr();
                self.builder.finish_node();
            }
            Some(TokenKind::Try) => self.parse_try_expr(),
            Some(
                TokenKind::Number(_)
                | TokenKind::String(_)
                | TokenKind::TemplateLiteral(_)
                | TokenKind::Bool(_)
                | TokenKind::Null
                | TokenKind::Underscore
                | TokenKind::Clear
                | TokenKind::Unchanged
                | TokenKind::Todo
                | TokenKind::Unreachable,
            ) => self.bump(),

            Some(TokenKind::Value) => {
                self.builder.start_node(SyntaxKind::VALUE_EXPR.into());
                self.bump();
                self.eat_trivia();
                self.expect(&TokenKind::LeftParen);
                self.eat_trivia();
                self.parse_expr();
                self.eat_trivia();
                self.expect(&TokenKind::RightParen);
                self.builder.finish_node();
            }

            Some(TokenKind::Parse) if self.peek_is(&TokenKind::LessThan) => {
                self.builder.start_node(SyntaxKind::PARSE_EXPR.into());
                self.bump(); // parse
                self.eat_trivia();
                // parse<T> — type argument
                self.expect(&TokenKind::LessThan);
                self.eat_trivia();
                self.parse_type_expr();
                self.eat_trivia();
                self.expect(&TokenKind::GreaterThan);
                self.eat_trivia();
                // Optional (value) — may be absent in pipe context
                if self.current_kind() == Some(TokenKind::LeftParen) {
                    self.bump();
                    self.eat_trivia();
                    self.parse_expr();
                    self.eat_trivia();
                    self.expect(&TokenKind::RightParen);
                }
                self.builder.finish_node();
            }
            Some(TokenKind::Mock) if self.peek_is(&TokenKind::LessThan) => {
                self.builder.start_node(SyntaxKind::MOCK_EXPR.into());
                self.bump(); // mock
                self.eat_trivia();
                // mock<T> — type argument
                self.expect(&TokenKind::LessThan);
                self.eat_trivia();
                self.parse_type_expr();
                self.eat_trivia();
                self.expect(&TokenKind::GreaterThan);
                self.eat_trivia();
                // Optional (overrides) — named args for field overrides
                if self.current_kind() == Some(TokenKind::LeftParen) {
                    self.bump();
                    self.eat_trivia();
                    while !self.at(&TokenKind::RightParen) && !self.at_end() {
                        let previous = self.pos;
                        self.parse_call_arg();
                        self.eat_trivia();
                        if self.current_kind() == Some(TokenKind::Comma) {
                            self.bump();
                            self.eat_trivia();
                        }
                        if self.pos == previous {
                            break;
                        }
                    }
                    self.expect(&TokenKind::RightParen);
                }
                self.builder.finish_node();
            }

            Some(TokenKind::Match) => self.parse_match_expr(),
            Some(TokenKind::If) => self.parse_if_expr(),
            Some(TokenKind::Else) => {
                self.error("unexpected `else` without a matching `if`");
                self.bump();
            }
            Some(TokenKind::Collect) if self.peek_is(&TokenKind::LeftBrace) => {
                self.builder.start_node(SyntaxKind::COLLECT_EXPR.into());
                self.bump(); // collect
                self.eat_trivia();
                self.parse_block_expr();
                self.builder.finish_node();
            }
            Some(TokenKind::LeftBrace) => {
                if self.is_object_literal() {
                    self.parse_object_literal();
                } else {
                    self.parse_block_expr();
                }
            }

            Some(TokenKind::LeftBracket) => {
                self.builder.start_node(SyntaxKind::ARRAY_EXPR.into());
                self.bump();
                self.eat_trivia();
                self.parse_comma_separated(Self::parse_array_element, &TokenKind::RightBracket);
                self.expect(&TokenKind::RightBracket);
                self.builder.finish_node();
            }

            Some(TokenKind::LeftParen) => {
                if self.is_arrow_expr() {
                    // Arrow closure: `(params) => body`
                    self.parse_arrow_closure();
                } else if self.peek_is(&TokenKind::RightParen) {
                    // Unit value: ()
                    self.builder.start_node(SyntaxKind::TUPLE_EXPR.into());
                    self.bump(); // (
                    self.eat_trivia();
                    self.bump(); // )
                    self.builder.finish_node();
                } else {
                    // Parse the first expression before deciding whether this is
                    // a group or tuple. Token lookahead cannot distinguish commas
                    // and delimiters in JSX text from expression punctuation.
                    let checkpoint = self.builder.checkpoint();
                    self.bump(); // (
                    self.eat_trivia();
                    self.parse_expr();
                    self.eat_trivia();
                    let tuple = self.at(&TokenKind::Comma);
                    let kind = if tuple {
                        SyntaxKind::TUPLE_EXPR
                    } else {
                        SyntaxKind::GROUPED_EXPR
                    };
                    self.builder.start_node_at(checkpoint, kind.into());
                    if tuple {
                        self.bump(); // ,
                        self.eat_trivia();
                        self.parse_comma_separated(Self::parse_expr, &TokenKind::RightParen);
                    }
                    self.expect(&TokenKind::RightParen);
                    self.builder.finish_node();
                }
            }

            Some(TokenKind::LessThan) => self.parse_jsx_element(),

            Some(TokenKind::Dot) => {
                self.parse_dot_shorthand();
            }

            Some(TokenKind::Fn) if self.peek_is(&TokenKind::LeftParen) => {
                // `fn(params) expr` is the old syntax — emit error pointing to =>
                self.builder.start_node(SyntaxKind::ERROR.into());
                self.error("anonymous functions use `(params) => body`, not `fn(params) body`");
                self.bump(); // fn
                self.builder.finish_node();
            }

            // `self` keyword — treat as identifier in expression context
            Some(TokenKind::SelfKw) => {
                self.bump();
            }

            // These are keywords only at item-declaration positions; in
            // expression position they're plain identifier reads.
            Some(
                TokenKind::Parse
                | TokenKind::Mock
                | TokenKind::Collect
                | TokenKind::Type
                | TokenKind::Opaque,
            ) => self.bump_remap(SyntaxKind::IDENT),

            Some(TokenKind::Identifier(name)) => {
                if name == "new"
                    && matches!(
                        self.peek_nth_non_trivia_kind(1),
                        Some(TokenKind::Identifier(_))
                    )
                {
                    self.parse_new_expr();
                    return;
                }
                let name = name.clone();

                // Uppercase + ( → constructor
                if name.starts_with(char::is_uppercase) && self.peek_is(&TokenKind::LeftParen) {
                    self.parse_construct_expr();
                    return;
                }

                // Uppercase + { → brace-form record construction
                // (suppressed in match subjects so `match Foo { arm -> ... }`
                // still parses as a match block, not a struct literal head.)
                if name.starts_with(char::is_uppercase)
                    && !self.no_struct_literal
                    && self.peek_is(&TokenKind::LeftBrace)
                {
                    self.parse_brace_construct_expr();
                    return;
                }

                // Qualified variant: `Filter.All` or `Route.Profile(id: "123")`
                if name.starts_with(char::is_uppercase)
                    && name != "Std"
                    && self.peek_is(&TokenKind::Dot)
                    && let Some(TokenKind::Identifier(variant_name)) =
                        self.peek_nth_non_trivia_kind(2)
                    && variant_name.starts_with(char::is_uppercase)
                    && !matches!(self.peek_nth_non_trivia_kind(3), Some(TokenKind::Dot))
                {
                    // Check if there's a `(` after the variant name (3rd non-trivia)
                    let has_args =
                        matches!(self.peek_nth_non_trivia_kind(3), Some(TokenKind::LeftParen));

                    // Emit as CONSTRUCT_EXPR for both unit and parameterized variants
                    self.builder.start_node(SyntaxKind::CONSTRUCT_EXPR.into());
                    self.bump(); // type name (Filter/Route)
                    self.eat_trivia();
                    self.bump(); // .
                    self.eat_trivia();
                    self.bump(); // variant name
                    self.eat_trivia();

                    if has_args {
                        self.expect(&TokenKind::LeftParen);
                        self.eat_trivia();
                        self.parse_constructor_args();
                        self.expect(&TokenKind::RightParen);
                    }

                    self.builder.finish_node();
                    return;
                }

                self.bump();
            }

            Some(TokenKind::Banned(_)) => {
                self.builder.start_node(SyntaxKind::ERROR.into());
                let kind = self.current_kind().unwrap();
                if let TokenKind::Banned(banned) = kind {
                    self.error_kind(
                        &format!(
                            "banned keyword '{}': {}",
                            banned.as_str(),
                            banned.help_message()
                        ),
                        super::CstErrorKind::BannedKeyword,
                    );
                }
                self.bump();
                self.builder.finish_node();
            }

            _ => {
                self.builder.start_node(SyntaxKind::ERROR.into());
                // Leave enclosing delimiters and the next declaration to their
                // callers so a missing operand does not swallow valid syntax.
                let missing_expression = self.at_end()
                    || matches!(
                        self.current_kind(),
                        None | Some(
                            TokenKind::RightParen
                                | TokenKind::RightBracket
                                | TokenKind::RightBrace
                                | TokenKind::Comma
                                | TokenKind::Const
                                | TokenKind::Fn
                        )
                    );
                if missing_expression {
                    self.error("expected expression; add a value or expression here");
                } else if let Some(kind) = self.current_kind() {
                    self.error(&format!("unexpected token: {kind:?}"));
                    self.bump();
                }
                self.builder.finish_node();
            }
        }
    }

    // ── Constructors ─────────────────────────────────────────────

    fn parse_array_element(&mut self) {
        if self.at(&TokenKind::DotDotDot) {
            self.parse_value_spread();
        } else {
            self.parse_expr();
        }
    }

    fn parse_new_expr(&mut self) {
        self.builder.start_node(SyntaxKind::UNARY_EXPR.into());
        self.bump(); // new
        self.eat_trivia();
        let checkpoint = self.builder.checkpoint();
        self.expect_ident();
        self.eat_trivia();
        while self.at(&TokenKind::Dot) {
            self.parse_member_expr_postfix(checkpoint);
            self.eat_trivia();
        }
        if self.at(&TokenKind::LessThan) {
            self.parse_generic_call_expr_postfix(checkpoint);
        } else {
            self.builder
                .start_node_at(checkpoint, SyntaxKind::CALL_EXPR.into());
            self.expect(&TokenKind::LeftParen);
            self.eat_trivia();
            self.parse_comma_separated(Self::parse_call_arg, &TokenKind::RightParen);
            self.expect(&TokenKind::RightParen);
            self.builder.finish_node();
        }
        self.builder.finish_node();
    }

    fn parse_construct_expr(&mut self) {
        self.builder.start_node(SyntaxKind::CONSTRUCT_EXPR.into());
        self.bump(); // TypeName
        self.eat_trivia();
        self.expect(&TokenKind::LeftParen);
        self.eat_trivia();

        self.parse_constructor_args();

        self.expect(&TokenKind::RightParen);
        self.builder.finish_node();
    }

    /// Parse ordered record fields and value spreads.
    fn parse_brace_construct_expr(&mut self) {
        self.builder
            .start_node(SyntaxKind::BRACE_CONSTRUCT_EXPR.into());
        self.bump(); // TypeName
        self.eat_trivia();
        self.expect(&TokenKind::LeftBrace);
        self.eat_trivia();

        while !self.at(&TokenKind::RightBrace) && !self.at_end() {
            if self.at(&TokenKind::DotDotDot) || self.at(&TokenKind::DotDot) {
                self.parse_value_spread();
            } else {
                self.parse_brace_construct_field();
            }
            self.eat_trivia();
            if self.at(&TokenKind::Comma) {
                self.bump();
                self.eat_trivia();
            } else {
                break;
            }
        }

        self.expect(&TokenKind::RightBrace);
        self.builder.finish_node();
    }

    /// Parse a single field inside `Foo { ... }`. Three forms: `name: expr`
    /// (explicit value), `name:` (call-style punning, no value after the
    /// colon), and `name` (bare-shorthand punning). Both punning forms
    /// desugar to `name: name` in the lowering layer.
    fn parse_brace_construct_field(&mut self) {
        self.builder
            .start_node(SyntaxKind::BRACE_CONSTRUCT_FIELD.into());

        if self.at_property_name() && self.peek_is(&TokenKind::Colon) {
            let pun_word = self.word_that_cannot_bind();
            self.expect_property_name();
            self.eat_trivia();
            self.bump(); // :

            // Punning: `name:` followed by `,` or `}` reads back as `name: name`.
            let next = self.next_non_trivia_kind();
            let is_pun = matches!(next, Some(TokenKind::RightBrace | TokenKind::Comma) | None);
            if is_pun {
                if let Some((word, why)) = pun_word {
                    self.error_reserved_pun(word, why);
                }
            } else {
                self.eat_trivia();
                self.parse_expr();
            }
        } else if self.at_property_name() {
            // Bare shorthand `{ name }` reads a value of that name.
            self.expect_shorthand_name();
        } else {
            self.error("expected a field name in record construction");
            self.bump();
        }

        self.builder.finish_node();
    }

    /// Parse constructor arguments, retaining source order.
    fn parse_constructor_args(&mut self) {
        while !self.at(&TokenKind::RightParen) && !self.at_end() {
            if self.at(&TokenKind::DotDotDot) || self.at(&TokenKind::DotDot) {
                self.parse_value_spread();
            } else {
                self.parse_call_arg();
            }
            self.eat_trivia();
            if self.at(&TokenKind::Comma) {
                self.bump();
                self.eat_trivia();
            } else {
                break;
            }
        }
    }

    fn parse_value_spread(&mut self) {
        self.builder.start_node(SyntaxKind::SPREAD_EXPR.into());
        if self.at(&TokenKind::DotDot) {
            self.error("legacy `..` record updates were removed; use `...` spreads in source order (put the base first to preserve explicit overrides)");
        }
        self.bump();
        self.eat_trivia();
        self.parse_expr();
        self.builder.finish_node();
    }

    // ── Call Arguments ───────────────────────────────────────────

    pub(super) fn parse_call_arg(&mut self) {
        self.builder.start_node(SyntaxKind::ARG.into());

        // Named arg: `label: expr` or punned `label:`.
        if self.at_property_name() && self.peek_is(&TokenKind::Colon) {
            let pun_word = self.word_that_cannot_bind();
            self.expect_property_name();
            self.eat_trivia();
            self.bump(); // :

            // Punning: `label:` without a value — next non-trivia is `)` or `,`
            let next = self.next_non_trivia_kind();
            let is_pun = matches!(next, Some(TokenKind::RightParen | TokenKind::Comma) | None);
            if is_pun {
                if let Some((word, why)) = pun_word {
                    self.error_reserved_pun(word, why);
                }
            } else {
                self.eat_trivia();
                self.parse_expr();
            }
        } else if self.at(&TokenKind::DotDotDot) {
            self.parse_value_spread();
        } else {
            self.parse_expr();
        }

        self.builder.finish_node();
    }

    // ── Dot Shorthand ────────────────────────────────────────────

    /// Parse `.field` or `.field op expr` dot shorthand expression.
    fn parse_dot_shorthand(&mut self) {
        self.builder.start_node(SyntaxKind::DOT_SHORTHAND.into());
        self.expect(&TokenKind::Dot);
        self.eat_trivia();
        // `.for` names a property, exactly like `row.for`.
        self.expect_property_name();
        self.eat_trivia();

        // Optional binary-operator predicate following `.field` —
        // `.field == 1`, `.field > x`, etc. Any infix operator that
        // returns a boolean or a refined value is allowed.
        const DOT_PREDICATE_OPS: &[TokenKind] = &[
            TokenKind::EqualEqual,
            TokenKind::BangEqual,
            TokenKind::LessThan,
            TokenKind::GreaterThan,
            TokenKind::LessEqual,
            TokenKind::GreaterEqual,
            TokenKind::AmpAmp,
            TokenKind::PipePipe,
            TokenKind::Plus,
            TokenKind::Minus,
            TokenKind::Star,
            TokenKind::Slash,
            TokenKind::Percent,
        ];
        if self.at_any(DOT_PREDICATE_OPS) {
            self.bump(); // operator
            self.eat_trivia();
            self.nested(Self::parse_postfix_expr);
        }

        self.builder.finish_node();
    }

    // ── Fn Lambda ────────────────────────────────────────────────

    /// Parse `(params) => body` anonymous lambda.
    fn parse_arrow_closure(&mut self) {
        self.builder.start_node(SyntaxKind::ARROW_EXPR.into());

        self.expect(&TokenKind::LeftParen);
        self.eat_trivia();
        self.parse_comma_separated(Self::parse_arrow_param, &TokenKind::RightParen);
        self.expect(&TokenKind::RightParen);
        self.eat_trivia();
        if self.at(&TokenKind::ThinArrow) {
            self.error("anonymous functions use `(params) => body`, not `(params) -> body`");
            self.bump();
        } else {
            self.expect(&TokenKind::FatArrow);
        }
        self.eat_trivia();
        self.parse_expr();

        self.builder.finish_node();
    }

    fn parse_arrow_param(&mut self) {
        if !self.at(&TokenKind::DotDotDot) {
            self.parse_param();
            return;
        }
        self.builder.start_node(SyntaxKind::PARAM.into());
        self.bump();
        self.eat_trivia();
        self.expect_binding_name();
        self.eat_trivia();
        if self.at(&TokenKind::Colon) {
            self.bump();
            self.eat_trivia();
            self.parse_type_expr();
            self.eat_trivia();
        }
        if !self.at(&TokenKind::RightParen)
            && !(self.at(&TokenKind::Comma) && self.peek_is(&TokenKind::RightParen))
        {
            self.error("a rest parameter must be last and cannot have a default");
        }
        self.builder.finish_node();
    }

    fn parse_if_expr(&mut self) {
        self.builder.start_node(SyntaxKind::IF_EXPR.into());
        self.bump();
        self.eat_trivia();
        if self.at(&TokenKind::LeftBrace) || self.at_end() {
            self.error("expected a condition after `if`");
        } else {
            self.parse_before_block();
        }
        if self.at(&TokenKind::LeftBrace) {
            self.parse_block_expr();
            self.eat_trivia();
        } else {
            self.error("expected `{` after the `if` condition");
        }
        if self.at(&TokenKind::Else) {
            self.bump();
            self.eat_trivia();
            match self.current_kind() {
                Some(TokenKind::If) => self.nested(Self::parse_if_expr),
                Some(TokenKind::LeftBrace) => self.parse_block_expr(),
                _ => self.error("expected `if` or `{` after `else`"),
            }
        } else {
            self.error("expected `else` after the `if` branch");
        }
        self.builder.finish_node();
    }

    // The following brace starts the branch, not a record constructor.
    fn parse_before_block(&mut self) {
        let prev = self.no_struct_literal;
        self.no_struct_literal = true;
        self.parse_expr();
        self.no_struct_literal = prev;
        self.eat_trivia();
    }

    // ── Match Expression ─────────────────────────────────────────

    fn parse_match_expr(&mut self) {
        self.builder.start_node(SyntaxKind::MATCH_EXPR.into());
        self.expect(&TokenKind::Match);
        self.eat_trivia();
        self.parse_before_block();
        self.expect(&TokenKind::LeftBrace);
        self.eat_trivia();

        while !self.at(&TokenKind::RightBrace) && !self.at_end() {
            let prev_pos = self.pos;
            self.parse_match_arm();
            self.eat_trivia();
            if self.at(&TokenKind::Comma) {
                self.bump();
                self.eat_trivia();
            }
            if self.pos == prev_pos && !self.at_end() {
                self.bump();
                self.eat_trivia();
            }
        }

        self.expect(&TokenKind::RightBrace);
        self.builder.finish_node();
    }

    /// Parse `match { arms }` without a subject — used for `x |> match { ... }`.
    fn parse_subjectless_match_expr(&mut self) {
        self.builder.start_node(SyntaxKind::MATCH_EXPR.into());
        self.expect(&TokenKind::Match);
        self.eat_trivia();
        self.expect(&TokenKind::LeftBrace);
        self.eat_trivia();

        while !self.at(&TokenKind::RightBrace) && !self.at_end() {
            let prev_pos = self.pos;
            self.parse_match_arm();
            self.eat_trivia();
            if self.at(&TokenKind::Comma) {
                self.bump();
                self.eat_trivia();
            }
            if self.pos == prev_pos && !self.at_end() {
                self.bump();
                self.eat_trivia();
            }
        }

        self.expect(&TokenKind::RightBrace);
        self.builder.finish_node();
    }

    fn parse_match_arm(&mut self) {
        self.builder.start_node(SyntaxKind::MATCH_ARM.into());
        self.parse_pattern();
        self.eat_trivia();

        while self.at(&TokenKind::VerticalBar) {
            self.bump();
            self.eat_trivia();
            self.parse_pattern();
            self.eat_trivia();
        }

        // Optional guard: `when expr`
        if self.at(&TokenKind::When) {
            self.builder.start_node(SyntaxKind::MATCH_GUARD.into());
            self.bump(); // consume `when`
            self.eat_trivia();
            self.parse_expr();
            self.builder.finish_node();
            self.eat_trivia();
        }

        if self.at(&TokenKind::ThinArrow) {
            self.bump();
        } else {
            self.error_kind(
                "expected `->` after match pattern; write `pattern -> expression`",
                super::CstErrorKind::UnexpectedToken,
            );
            if self.at_end() || self.at(&TokenKind::RightBrace) || self.at(&TokenKind::Comma) {
                self.builder.finish_node();
                return;
            }
        }
        self.eat_trivia();
        self.parse_expr();
        self.builder.finish_node();
    }

    // ── Pattern ─────────────────────────────────────────────────

    fn parse_pattern(&mut self) {
        self.nested(Self::parse_pattern_inner);
    }

    #[allow(clippy::too_many_lines)]
    fn parse_pattern_inner(&mut self) {
        self.builder.start_node(SyntaxKind::PATTERN.into());
        if self.at_identifier("is") {
            self.bump();
            self.eat_trivia();
            self.parse_type_expr();
            self.builder.finish_node();
            return;
        }

        match self.current_kind() {
            Some(
                TokenKind::Underscore | TokenKind::Bool(_) | TokenKind::String(_) | TokenKind::Null,
            ) => {
                self.bump();
            }
            Some(TokenKind::Minus) => {
                // Negative number pattern: `-1`, `-3.14`
                self.bump(); // -
                self.eat_trivia();
                if matches!(self.current_kind(), Some(TokenKind::Number(_))) {
                    self.bump();
                } else {
                    self.error("expected number after '-' in pattern");
                }
            }
            Some(TokenKind::Number(_)) => {
                self.bump();
                self.eat_trivia();
                if self.at(&TokenKind::DotDot) {
                    self.bump();
                    self.eat_trivia();
                    // Expect number after ..
                    if matches!(self.current_kind(), Some(TokenKind::Number(_))) {
                        self.bump();
                    } else {
                        self.error("expected number after '..' in range pattern");
                    }
                }
            }
            Some(TokenKind::LeftBrace) => {
                self.bump(); // {
                self.eat_trivia();
                self.parse_comma_separated(
                    Self::parse_named_variant_pattern_field,
                    &TokenKind::RightBrace,
                );
                self.expect(&TokenKind::RightBrace);
            }
            Some(TokenKind::LeftBracket) => {
                // Array pattern: [], [a, b], [first, ..rest]
                self.bump(); // [
                self.eat_trivia();
                // Parse elements and optional rest pattern
                while !self.at(&TokenKind::RightBracket) && !self.at_end() {
                    // Check for rest pattern: ..name
                    if self.at(&TokenKind::DotDot) {
                        self.bump(); // ..
                        self.eat_trivia();
                        // Expect identifier or _ after ..
                        if matches!(
                            self.current_kind(),
                            Some(TokenKind::Identifier(_) | TokenKind::Underscore)
                        ) {
                            self.bump();
                        } else {
                            self.error("expected identifier after '..' in array pattern");
                        }
                        self.eat_trivia();
                        if self.at(&TokenKind::Comma) {
                            self.bump();
                            self.eat_trivia();
                        }
                        break;
                    }
                    self.parse_pattern();
                    self.eat_trivia();
                    if self.at(&TokenKind::Comma) {
                        self.bump();
                        self.eat_trivia();
                    } else {
                        break;
                    }
                }
                self.expect(&TokenKind::RightBracket);
            }
            Some(TokenKind::LeftParen) => {
                // Tuple pattern: (x, y)
                self.bump(); // (
                self.eat_trivia();
                self.parse_comma_separated(Self::parse_pattern, &TokenKind::RightParen);
                self.expect(&TokenKind::RightParen);
            }
            // Implicit variant pattern: .Variant or .Variant(args)
            Some(TokenKind::Dot) if matches!(self.peek_nth_non_trivia_kind(1), Some(TokenKind::Identifier(n)) if n.starts_with(char::is_uppercase)) =>
            {
                self.bump(); // .
                self.eat_trivia();
                self.bump(); // Variant name
                self.eat_trivia();
                if self.at(&TokenKind::LeftParen) {
                    self.bump();
                    self.eat_trivia();
                    self.parse_comma_separated(Self::parse_pattern, &TokenKind::RightParen);
                    self.expect(&TokenKind::RightParen);
                }
            }
            Some(TokenKind::Identifier(name)) => {
                let name = name.clone();
                if name.starts_with(char::is_uppercase) {
                    self.bump();
                    self.eat_trivia();
                    // Qualified variant pattern: `Type.Variant` or `Type.Variant(...)`
                    if self.at(&TokenKind::Dot) {
                        self.bump(); // .
                        self.eat_trivia();
                        // Accept identifiers after dot
                        if self.is_ident() {
                            self.bump();
                        } else {
                            self.expect_ident();
                        }
                        self.eat_trivia();
                    }
                    if self.at(&TokenKind::LeftParen) {
                        self.bump();
                        self.eat_trivia();
                        self.parse_comma_separated(Self::parse_pattern, &TokenKind::RightParen);
                        self.expect(&TokenKind::RightParen);
                    } else if self.at(&TokenKind::LeftBrace) {
                        // Named-field variant pattern: `Rectangle { width, height: h }`
                        self.bump(); // {
                        self.eat_trivia();
                        self.parse_comma_separated(
                            Self::parse_named_variant_pattern_field,
                            &TokenKind::RightBrace,
                        );
                        self.expect(&TokenKind::RightBrace);
                    }
                } else {
                    self.bump();
                }
            }
            _ => {
                self.error(&format!(
                    "unexpected token in pattern: {:?}",
                    self.current_kind()
                ));
                if !self.at_end() {
                    self.bump();
                }
            }
        }

        self.builder.finish_node();
    }

    /// Parse a named-field entry inside a brace-form variant pattern:
    /// `width` (shorthand binding) or `width: h` (rename) or `width: 0` (nested).
    fn parse_named_variant_pattern_field(&mut self) {
        self.builder
            .start_node(SyntaxKind::VARIANT_FIELD_PATTERN.into());
        if self.peek_is(&TokenKind::Colon) {
            self.expect_property_name();
            self.eat_trivia();
            self.bump(); // :
            self.eat_trivia();
            self.parse_pattern();
        } else {
            self.expect_shorthand_name();
        }
        self.builder.finish_node();
    }

    // ── Object Literal ───────────────────────────────────────────

    /// Check if the current `{` starts an object literal rather than a block.
    /// An object literal has the form `{ ident: expr, ... }` or `{ ident, ... }` (shorthand).
    fn is_object_literal(&self) -> bool {
        // Look ahead past trivia after `{`
        let mut i = self.pos + 1;
        while i < self.tokens.len() && self.tokens[i].kind.is_trivia() {
            i += 1;
        }
        if i >= self.tokens.len() {
            return false;
        }
        let first = &self.tokens[i].kind;
        if matches!(first, TokenKind::DotDotDot | TokenKind::RightBrace) {
            return true;
        }
        if !first.can_name_property() && !matches!(first, TokenKind::String(_)) {
            return false;
        }
        // Next non-trivia token after the name must be `:` (key: value) or
        // `,` or `}` (shorthand)
        i += 1;
        while i < self.tokens.len() && self.tokens[i].kind.is_trivia() {
            i += 1;
        }
        if i >= self.tokens.len() {
            return false;
        }
        match self.tokens[i].kind {
            TokenKind::Colon => true,
            // A shorthand also reads a value of that name, so it is narrower
            // than the `name: value` form. See `starts_shorthand_field`.
            TokenKind::Comma | TokenKind::RightBrace => first.starts_shorthand_field(),
            _ => false,
        }
    }

    fn parse_object_literal(&mut self) {
        self.builder.start_node(SyntaxKind::OBJECT_EXPR.into());
        self.expect(&TokenKind::LeftBrace);
        self.eat_trivia();
        self.parse_comma_separated(Self::parse_object_field, &TokenKind::RightBrace);
        self.expect(&TokenKind::RightBrace);
        self.builder.finish_node();
    }

    fn parse_object_field(&mut self) {
        if self.at(&TokenKind::DotDotDot) {
            self.parse_value_spread();
            return;
        }
        self.builder.start_node(SyntaxKind::OBJECT_FIELD.into());
        if self.peek_is(&TokenKind::Colon) {
            if matches!(self.current_kind(), Some(TokenKind::String(_))) {
                self.bump();
            } else {
                self.expect_property_name();
            }
            self.eat_trivia();
            self.bump(); // :
            self.eat_trivia();
            self.parse_expr();
        } else {
            // Shorthand: `{ name }` means `{ name: name }`, so it reads a
            // value of that name.
            self.expect_shorthand_name();
        }
        self.builder.finish_node();
    }

    // ── Block Expression ─────────────────────────────────────────
    fn parse_while_expr(&mut self) {
        self.builder.start_node(SyntaxKind::WHILE_EXPR.into());
        self.bump();
        self.eat_trivia();
        self.builder.start_node(SyntaxKind::GROUPED_EXPR.into());
        self.parse_expr();
        self.builder.finish_node();
        self.eat_trivia();
        self.parse_block_expr();
        self.builder.finish_node();
    }

    fn parse_loop_expr(&mut self) {
        self.builder.start_node(SyntaxKind::LOOP_EXPR.into());
        self.bump();
        self.eat_trivia();
        self.parse_block_expr();
        self.builder.finish_node();
    }

    fn parse_break_expr(&mut self) {
        self.builder.start_node(SyntaxKind::BREAK_EXPR.into());
        self.bump();
        self.eat_trivia();
        if !self.preceded_by_newline()
            && !self.at_end()
            && !self.at_any(&[
                TokenKind::RightBrace,
                TokenKind::RightParen,
                TokenKind::Comma,
                TokenKind::Semicolon,
            ])
        {
            self.parse_expr();
        }
        self.builder.finish_node();
    }

    fn parse_for_expr(&mut self) {
        self.builder.start_node(SyntaxKind::FOR_EXPR.into());
        self.bump();
        self.eat_trivia();
        if self.at_identifier("await") {
            self.bump();
            self.eat_trivia();
        }
        let pair = self.at(&TokenKind::LeftParen);
        if pair {
            self.bump();
            self.eat_trivia();
        }
        self.expect_binding_name();
        self.eat_trivia();
        if pair {
            self.expect(&TokenKind::Comma);
            self.eat_trivia();
            self.expect_binding_name();
            self.eat_trivia();
            self.expect(&TokenKind::RightParen);
            self.eat_trivia();
        }
        if self.at_identifier("in") {
            self.bump();
        } else {
            self.error("expected `in` after iteration binding");
        }
        self.eat_trivia();
        self.builder.start_node(SyntaxKind::GROUPED_EXPR.into());
        self.parse_expr();
        self.builder.finish_node();
        self.eat_trivia();
        self.parse_block_expr();
        self.builder.finish_node();
    }

    pub(super) fn parse_block_expr(&mut self) {
        self.builder.start_node(SyntaxKind::BLOCK_EXPR.into());
        self.expect(&TokenKind::LeftBrace);
        self.eat_trivia();

        while !self.at(&TokenKind::RightBrace) && !self.at_end() {
            let prev_pos = self.pos;
            if self
                .current_kind()
                .as_ref()
                .is_some_and(TokenKind::can_bind)
                && self.peek_is(&TokenKind::Equal)
            {
                self.builder.start_node(SyntaxKind::ITEM.into());
                self.builder.start_node(SyntaxKind::ASSIGNMENT.into());
                self.expect_binding_name();
                self.eat_trivia();
                self.bump(); // =
                self.eat_trivia();
                self.parse_expr();
                self.builder.finish_node();
                self.builder.finish_node();
            } else {
                self.nested(Self::parse_item);
            }
            self.eat_trivia();
            if self.pos == prev_pos && !self.at_end() {
                self.bump();
                self.eat_trivia();
            }
        }

        self.expect(&TokenKind::RightBrace);
        self.builder.finish_node();
    }
}
