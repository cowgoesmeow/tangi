use super::{CstParser, SyntaxKind, TokenKind};

impl<'src> CstParser<'src> {
    // ── Type Expressions ────────────────────────────────────────

    pub(super) fn parse_type_expr(&mut self) {
        self.nested(Self::parse_type_expr_inner);
    }

    fn parse_type_expr_inner(&mut self) {
        let checkpoint = self.builder.checkpoint();
        self.parse_type_intersection();
        self.eat_trivia();
        if self.at_identifier("is") {
            self.builder
                .start_node_at(checkpoint, SyntaxKind::TYPE_EXPR.into());
            self.bump();
            self.eat_trivia();
            self.parse_type_expr();
            self.builder.finish_node();
            return;
        }
        if self.at(&TokenKind::VerticalBar) {
            self.builder
                .start_node_at(checkpoint, SyntaxKind::TYPE_EXPR.into());
            while self.at(&TokenKind::VerticalBar) {
                self.bump();
                self.eat_trivia();
                self.parse_type_intersection();
                self.eat_trivia();
            }
            self.builder.finish_node();
        }
    }

    fn parse_type_intersection(&mut self) {
        let checkpoint = self.builder.checkpoint();
        self.parse_type_postfix();
        self.eat_trivia();
        if self.at(&TokenKind::Amp) {
            self.builder
                .start_node_at(checkpoint, SyntaxKind::TYPE_EXPR.into());
            while self.at(&TokenKind::Amp) {
                self.bump();
                self.eat_trivia();
                self.parse_type_postfix();
                self.eat_trivia();
            }
            self.builder.finish_node();
        }
    }

    fn parse_type_postfix(&mut self) {
        let checkpoint = self.builder.checkpoint();
        self.parse_type_atom();
        self.eat_trivia();
        while self.at(&TokenKind::LeftBracket) {
            self.builder
                .start_node_at(checkpoint, SyntaxKind::TYPE_EXPR.into());
            self.bump();
            self.eat_trivia();
            self.parse_type_expr();
            self.expect(&TokenKind::RightBracket);
            self.builder.finish_node();
            self.eat_trivia();
        }
    }

    fn parse_type_atom(&mut self) {
        self.builder.start_node(SyntaxKind::TYPE_EXPR.into());

        // Function type: (params) -> ReturnType or () -> ReturnType
        if self.at(&TokenKind::LessThan)
            || (self.at(&TokenKind::LeftParen) && self.is_paren_function_type())
        {
            self.parse_function_type();
        }
        // Unit type: ()
        else if self.at(&TokenKind::LeftParen) && self.peek_is(&TokenKind::RightParen) {
            self.bump(); // (
            self.eat_trivia();
            self.bump(); // )
        }
        // Function type: fn(params) -> ReturnType (old syntax — error)
        else if self.at(&TokenKind::Fn) && self.peek_is(&TokenKind::LeftParen) {
            self.builder.start_node(SyntaxKind::ERROR.into());
            self.error("function types use arrow syntax: `(T) -> U` instead of `fn(T) -> U`");
            self.bump(); // fn
            self.builder.finish_node();
        }
        // Tuple type: (T, U) — paren with comma, no `->` after `)`
        else if self.at(&TokenKind::LeftParen) && self.is_paren_tuple_type() {
            self.bump(); // (
            self.eat_trivia();
            self.parse_comma_separated(Self::parse_type_expr, &TokenKind::RightParen);
            self.expect(&TokenKind::RightParen);
        }
        // Grouped type, including nullable function and record payloads.
        else if self.at(&TokenKind::LeftParen) {
            self.bump();
            self.eat_trivia();
            self.parse_type_expr();
            self.expect(&TokenKind::RightParen);
        }
        // Tuple: [T, U]
        else if self.at(&TokenKind::LeftBracket) {
            self.bump();
            self.eat_trivia();
            self.parse_comma_separated(Self::parse_type_expr, &TokenKind::RightBracket);
            self.expect(&TokenKind::RightBracket);
        }
        // Record type: { ... }
        else if self.at(&TokenKind::LeftBrace) {
            self.parse_record_fields();
        }
        // String literal type (e.g. ComponentProps<"div">)
        else if self.at(&TokenKind::String(String::new()))
            || self.at(&TokenKind::Number(String::new()))
            || self.at(&TokenKind::Bool(false))
            || self.at(&TokenKind::Null)
        {
            self.bump();
        } else if self.at(&TokenKind::Minus) {
            self.bump();
            self.eat_trivia();
            self.expect(&TokenKind::Number(String::new()));
        }
        // typeof <ident> or typeof Module.value
        else if self.at(&TokenKind::Typeof) {
            self.bump();
            self.eat_trivia();
            self.expect_ident();
            self.eat_trivia();
            while self.at(&TokenKind::Dot) {
                self.bump();
                self.eat_trivia();
                self.expect_property_name();
                self.eat_trivia();
            }
        }
        // Named type
        else {
            self.expect_ident();
            self.eat_trivia();

            // Dotted names (e.g. JSX.Element)
            while self.at(&TokenKind::Dot) {
                self.bump();
                self.eat_trivia();
                self.expect_property_name();
                self.eat_trivia();
            }

            // Type arguments: <T, U>
            if self.at(&TokenKind::LessThan) {
                self.bump();
                self.eat_trivia();
                self.parse_comma_separated(Self::parse_type_expr, &TokenKind::GreaterThan);
                self.expect(&TokenKind::GreaterThan);
                self.eat_trivia();
            }
        }

        self.builder.finish_node();
    }

    fn parse_function_type(&mut self) {
        if self.at(&TokenKind::LessThan) {
            self.bump();
            self.eat_trivia();
            self.parse_comma_separated(Self::parse_type_param, &TokenKind::GreaterThan);
            self.expect(&TokenKind::GreaterThan);
            self.eat_trivia();
        }
        self.expect(&TokenKind::LeftParen);
        self.eat_trivia();
        self.parse_comma_separated(Self::parse_fn_type_param, &TokenKind::RightParen);
        self.expect(&TokenKind::RightParen);
        self.eat_trivia();
        self.expect(&TokenKind::ThinArrow);
        self.eat_trivia();
        self.parse_type_expr();
    }

    /// Parse a single parameter in a function type:
    ///   `IDENT ':' TYPE_EXPR` (labelled) or `TYPE_EXPR` (bare).
    fn parse_fn_type_param(&mut self) {
        self.builder.start_node(SyntaxKind::FN_TYPE_PARAM.into());
        if self.at(&TokenKind::DotDotDot) {
            self.bump();
            self.eat_trivia();
        }
        if self.at_property_name() && self.peek_is(&TokenKind::Colon) {
            self.expect_property_name();
            self.eat_trivia();
            self.bump(); // :
            self.eat_trivia();
        }
        self.parse_type_expr();
        self.eat_trivia();
        if self.at(&TokenKind::Equal) {
            self.bump();
            self.eat_trivia();
            if self.at_identifier("None") {
                self.bump();
            } else {
                self.error("callable parameter omission is written `= None`");
            }
        }
        self.builder.finish_node();
    }
}
