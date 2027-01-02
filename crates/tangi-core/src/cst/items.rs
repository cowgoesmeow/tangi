use super::{CstParser, SyntaxKind, TokenKind};
use crate::lexer::token::BannedKeyword;

impl<'src> CstParser<'src> {
    // ── Items ────────────────────────────────────────────────────

    #[allow(clippy::too_many_lines)]
    pub(super) fn parse_item(&mut self) {
        let checkpoint = self.builder.checkpoint();
        let attributed = self.at(&TokenKind::AttributeStart);
        if attributed {
            self.parse_attributes();
        }

        // Contextual so existing bindings and property names remain valid.
        let exported = self.at(&TokenKind::Export);
        if exported {
            self.bump();
            self.eat_trivia();
        } else if self.at_identifier("internal")
            && (matches!(
                self.peek_nth_non_trivia_kind(1),
                Some(
                    TokenKind::Const
                        | TokenKind::Let
                        | TokenKind::Fn
                        | TokenKind::Async
                        | TokenKind::Opaque
                        | TokenKind::Type
                        | TokenKind::Struct
                        | TokenKind::Enum
                        | TokenKind::Impl
                        | TokenKind::Trait
                )
            ) || matches!(self.peek_nth_non_trivia_kind(1), Some(TokenKind::Identifier(name)) if name == "brand"))
        {
            self.bump_remap(SyntaxKind::KW_INTERNAL);
            self.eat_trivia();
        }

        let brand = self.at_identifier("brand") && self.peek_is_ident();
        if attributed
            && !self.at(&TokenKind::Const)
            && !brand
            && !self.at_any(&[
                TokenKind::Struct,
                TokenKind::Enum,
                TokenKind::Fn,
                TokenKind::Async,
            ])
        {
            self.error("expected a brand, struct, enum, const or function after attributes");
        }
        match self.current_kind() {
            Some(TokenKind::Import) if !exported => {
                self.builder
                    .start_node_at(checkpoint, SyntaxKind::ITEM.into());
                self.parse_import();
                self.builder.finish_node();
            }
            Some(TokenKind::Import) => {
                self.builder
                    .start_node_at(checkpoint, SyntaxKind::ERROR.into());
                self.error("cannot export an import statement");
                self.bump();
                self.builder.finish_node();
            }
            Some(TokenKind::LeftBrace) if exported => {
                // `export { X, Y } from "module"` — re-export
                self.builder
                    .start_node_at(checkpoint, SyntaxKind::ITEM.into());
                self.parse_reexport();
                self.builder.finish_node();
            }
            // `default` arrives as an Identifier (not a lexer keyword); the
            // bare-identifier form is allowed, anything else is rejected so
            // the TS anonymous-default foot-guns (`export default <expr>`,
            // `export default { ... }`) can never stick.
            _ if exported && self.at_identifier("default") && self.peek_is_ident() => {
                self.builder
                    .start_node_at(checkpoint, SyntaxKind::ITEM.into());
                self.parse_default_export();
                self.builder.finish_node();
            }
            _ if exported && self.at_identifier("default") => {
                self.builder
                    .start_node_at(checkpoint, SyntaxKind::ERROR.into());
                self.error(
                    "`export default` must be followed by a named binding; \
                     bind the value first with `const name = ...` and write `export default name`",
                );
                self.bump();
                while !self.at_end() && !self.preceded_by_newline() {
                    self.bump();
                }
                self.builder.finish_node();
            }
            // Give a specific diagnostic for `export function` / `export class`
            // instead of the generic "expected declaration after 'export'".
            _ if exported
                && matches!(
                    self.current_kind(),
                    Some(TokenKind::Banned(
                        BannedKeyword::Function | BannedKeyword::Class
                    ))
                ) =>
            {
                self.builder
                    .start_node_at(checkpoint, SyntaxKind::ERROR.into());
                self.error(
                    "`export function` and `export class` are not supported; \
                     use `fn name(params) { ... }` or `const name = ...`",
                );
                self.bump();
                self.builder.finish_node();
            }
            Some(TokenKind::Const | TokenKind::Let) => {
                self.builder
                    .start_node_at(checkpoint, SyntaxKind::ITEM.into());
                self.parse_const_decl();
                self.builder.finish_node();
            }
            Some(TokenKind::Fn | TokenKind::Async) => {
                self.builder
                    .start_node_at(checkpoint, SyntaxKind::ITEM.into());
                self.parse_function_decl(false);
                self.builder.finish_node();
            }
            _ if brand
                || self.at_any(&[TokenKind::Type, TokenKind::Struct, TokenKind::Enum])
                || (self.at(&TokenKind::Opaque)
                    && matches!(
                        self.peek_nth_non_trivia_kind(1),
                        Some(TokenKind::Type | TokenKind::Struct | TokenKind::Enum)
                    )) =>
            {
                self.builder
                    .start_node_at(checkpoint, SyntaxKind::ITEM.into());
                self.parse_type_decl();
                self.builder.finish_node();
            }
            _ if self.at_identifier("typealias") && self.peek_is_ident() => {
                self.error("use `type Name = ...` for structural aliases");
                self.builder
                    .start_node_at(checkpoint, SyntaxKind::ERROR.into());
                self.bump();
                self.builder.finish_node();
            }
            Some(TokenKind::Impl) => {
                self.builder
                    .start_node_at(checkpoint, SyntaxKind::ITEM.into());
                self.parse_impl_block();
                self.builder.finish_node();
            }
            Some(TokenKind::Trait) => {
                self.builder
                    .start_node_at(checkpoint, SyntaxKind::ITEM.into());
                self.parse_trait_decl();
                self.builder.finish_node();
            }
            _ if !exported && self.is_use_bind_start() => {
                self.builder
                    .start_node_at(checkpoint, SyntaxKind::ITEM.into());
                self.parse_use_decl();
                self.builder.finish_node();
            }
            _ if !exported
                && (self.at_identifier("test") || self.at_identifier("property"))
                && self.peek_is_string() =>
            {
                self.builder
                    .start_node_at(checkpoint, SyntaxKind::ITEM.into());
                self.parse_test_block();
                self.builder.finish_node();
            }
            _ if exported => {
                self.builder
                    .start_node_at(checkpoint, SyntaxKind::ERROR.into());
                self.error("expected declaration after 'export'");
                self.builder.finish_node();
            }
            _ => {
                self.builder
                    .start_node_at(checkpoint, SyntaxKind::EXPR_ITEM.into());
                let expression = self.builder.checkpoint();
                self.parse_expr();
                self.eat_trivia();
                if self.at(&TokenKind::Equal) {
                    self.builder
                        .start_node_at(expression, SyntaxKind::ASSIGNMENT.into());
                    self.bump();
                    self.eat_trivia();
                    self.parse_expr();
                    self.builder.finish_node();
                }
                self.builder.finish_node();
            }
        }
    }

    fn parse_attributes(&mut self) {
        while self.at(&TokenKind::AttributeStart) {
            self.builder.start_node(SyntaxKind::ATTRIBUTE.into());
            self.bump();
            self.eat_trivia();
            let type_contract = self.current_text() == "satisfies";
            if self.at_property_name() {
                if !matches!(
                    self.current_text(),
                    "opaque"
                        | "validate"
                        | "derive"
                        | "patch"
                        | "sensitive"
                        | "inline"
                        | "class"
                        | "satisfies"
                ) {
                    self.error(&format!("unsupported attribute `{}`", self.current_text()));
                }
                self.bump_remap(SyntaxKind::IDENT);
            } else {
                self.error("expected an attribute name after `#[`");
            }
            self.eat_trivia();
            if self.at(&TokenKind::LeftParen) {
                self.bump();
                self.eat_trivia();
                if type_contract {
                    self.parse_comma_separated(Self::parse_type_expr, &TokenKind::RightParen);
                } else {
                    self.parse_comma_separated(Self::parse_call_arg, &TokenKind::RightParen);
                }
                self.expect(&TokenKind::RightParen);
                self.eat_trivia();
            }
            self.expect(&TokenKind::RightBracket);
            self.builder.finish_node();
            self.eat_trivia();
        }
    }

    // ── Import ────────────────────────────────────────────────────

    fn parse_import(&mut self) {
        self.builder.start_node(SyntaxKind::IMPORT_DECL.into());
        self.expect(&TokenKind::Import);
        self.eat_trivia();

        if self.at(&TokenKind::LeftBrace) {
            self.bump(); // {
            self.eat_trivia();
            self.parse_comma_separated(Self::parse_import_specifier_or_for, &TokenKind::RightBrace);
            self.expect(&TokenKind::RightBrace);
            self.eat_trivia();
        } else if matches!(self.current_kind(), Some(TokenKind::Identifier(_)))
            && !self.at(&TokenKind::From)
        {
            // Default import: `import Ident from "..."`
            self.builder.start_node(SyntaxKind::IMPORT_SPECIFIER.into());
            self.bump(); // ident
            self.builder.finish_node();
            self.eat_trivia();
        }

        // `from` is required with specifiers, optional for bare imports
        if self.at(&TokenKind::From) {
            self.bump();
            self.eat_trivia();
        }
        self.expect(&TokenKind::String(String::new()));

        self.builder.finish_node();
    }

    // ── Re-export ─────────────────────────────────────────────────

    fn parse_reexport(&mut self) {
        self.builder.start_node(SyntaxKind::REEXPORT_DECL.into());
        self.expect(&TokenKind::LeftBrace);
        self.eat_trivia();
        self.parse_comma_separated(Self::parse_reexport_specifier, &TokenKind::RightBrace);
        self.expect(&TokenKind::RightBrace);
        self.eat_trivia();

        self.expect(&TokenKind::From);
        self.eat_trivia();
        self.expect(&TokenKind::String(String::new()));

        self.builder.finish_node();
    }

    // ── Default Export ────────────────────────────────────────────

    /// Parse the body of `export default <ident>` (the `export` keyword is
    /// already consumed). `default` is remapped to `KW_DEFAULT` so the
    /// lowerer can distinguish it from the binding identifier that follows.
    fn parse_default_export(&mut self) {
        self.builder
            .start_node(SyntaxKind::DEFAULT_EXPORT_DECL.into());

        self.bump_remap(SyntaxKind::KW_DEFAULT);
        self.eat_trivia();
        self.expect_binding_name();

        self.builder.finish_node();
    }

    fn parse_reexport_specifier(&mut self) {
        self.builder
            .start_node(SyntaxKind::REEXPORT_SPECIFIER.into());
        self.expect_ident();
        self.eat_trivia();

        // Check for `as alias`
        if self.at_identifier("as")
            || self.at(&TokenKind::Banned(crate::lexer::token::BannedKeyword::As))
        {
            self.bump();
            self.eat_trivia();
            self.expect_ident();
        }

        self.builder.finish_node();
    }

    /// Parse an import specifier. Two forms:
    /// - `{ Name }` or `{ Name as Alias }` — import the named value/type/trait
    /// - `{ for Type }` — import the for-block extension methods for Type
    ///   (needed for foreign-type inherent like `for Array<T>` or `for string`)
    fn parse_import_specifier_or_for(&mut self) {
        if self.at(&TokenKind::For)
            && self.peek_nth_non_trivia_kind(1)
                != Some(TokenKind::Banned(crate::lexer::token::BannedKeyword::As))
        {
            self.builder
                .start_node(SyntaxKind::IMPORT_FOR_SPECIFIER.into());
            self.bump(); // `for`
            self.eat_trivia();
            self.expect_ident(); // type name
            self.builder.finish_node();
        } else {
            self.parse_import_specifier();
        }
    }

    fn parse_import_specifier(&mut self) {
        self.builder.start_node(SyntaxKind::IMPORT_SPECIFIER.into());
        // The exported name is a property; only the local binding must be legal.
        // Remap it to IDENT so lowering, formatting and symbol indexing retain it.
        if self.peek_nth_non_trivia_kind(1)
            == Some(TokenKind::Banned(crate::lexer::token::BannedKeyword::As))
            && self
                .current_kind()
                .is_some_and(|kind| kind.can_name_property() || matches!(kind, TokenKind::Bool(_)))
        {
            self.bump_remap(SyntaxKind::IDENT);
        } else {
            self.expect_import_binding_name();
        }
        self.eat_trivia();

        // Check for `as alias` — "as" is a banned keyword but used contextually here
        if self.at_identifier("as")
            || self.at(&TokenKind::Banned(crate::lexer::token::BannedKeyword::As))
        {
            self.bump();
            self.eat_trivia();
            self.expect_import_binding_name();
        }

        self.builder.finish_node();
    }

    fn expect_import_binding_name(&mut self) {
        // These words remain lexer identifiers for contextual Tangi syntax.
        if matches!(
            self.current_text(),
            "default"
                | "break"
                | "case"
                | "catch"
                | "continue"
                | "debugger"
                | "delete"
                | "do"
                | "extends"
                | "finally"
                | "in"
                | "instanceof"
                | "new"
                | "super"
                | "switch"
                | "this"
                | "try"
                | "var"
                | "while"
                | "with"
                | "yield"
                | "await"
                | "implements"
                | "interface"
                | "package"
                | "private"
                | "protected"
                | "public"
                | "static"
                | "true"
                | "false"
        ) {
            self.error_kind(
                &format!(
                    "`{}` is reserved in JavaScript and cannot be an import binding; use a legal alias",
                    self.current_text()
                ),
                crate::cst::CstErrorKind::ReservedWord,
            );
            self.bump();
        } else {
            self.expect_binding_name();
        }
    }

    // ── Const Declaration ────────────────────────────────────────

    fn parse_const_decl(&mut self) {
        self.builder.start_node(SyntaxKind::CONST_DECL.into());
        self.bump(); // const or let
        self.eat_trivia();
        if self.looks_like_named_function() {
            self.error(
                "named functions use `fn name(params): Type { ... }`, not a value-binding keyword",
            );
        }
        if self.at(&TokenKind::LeftBracket) {
            // Array destructure `[a, b]` is not a valid const binding: on
            // arrays the runtime length isn't in the type, and on tuples it
            // hides the real shape. Use `(a, b)` for tuples or `Array.get` /
            // `match` for arrays.
            self.error("expected identifier, `{`, or `(`");
            self.bump();
            self.eat_trivia();
            self.parse_comma_separated(Self::expect_binding_name_item, &TokenKind::RightBracket);
            self.expect(&TokenKind::RightBracket);
        } else if self.at(&TokenKind::LeftBrace) {
            self.bump();
            self.eat_trivia();
            self.parse_comma_separated(Self::parse_destructure_field, &TokenKind::RightBrace);
            self.expect(&TokenKind::RightBrace);
        } else if self.at(&TokenKind::LeftParen) && self.is_const_tuple_destructuring() {
            self.bump();
            self.eat_trivia();
            self.parse_comma_separated(Self::expect_binding_name_item, &TokenKind::RightParen);
            self.expect(&TokenKind::RightParen);
        } else {
            self.expect_binding_name();
        }
        self.eat_trivia();

        if self.at(&TokenKind::Colon) {
            self.bump();
            self.eat_trivia();
            self.parse_type_expr();
            self.eat_trivia();
        }

        self.expect(&TokenKind::Equal);
        self.eat_trivia();
        self.parse_expr();

        self.builder.finish_node();
    }

    /// Recognize a declaration-shaped name for an actionable legacy diagnostic.
    fn looks_like_named_function(&self) -> bool {
        if !self.at_property_name() {
            return false;
        }
        let mut i = self.pos + 1;
        while i < self.tokens.len() && self.tokens[i].kind.is_trivia() {
            i += 1;
        }
        // Optional `<generics>` directly after the name
        if matches!(
            self.tokens.get(i).map(|t| &t.kind),
            Some(TokenKind::LessThan)
        ) {
            i = self.skip_balanced(i + 1, |k| match k {
                TokenKind::LessThan => 1,
                TokenKind::GreaterThan => -1,
                _ => 0,
            });
            while i < self.tokens.len() && self.tokens[i].kind.is_trivia() {
                i += 1;
            }
        }
        // Def-form requires `(` immediately after name (or after generics)
        matches!(
            self.tokens.get(i).map(|t| &t.kind),
            Some(TokenKind::LeftParen)
        )
    }

    fn parse_function_decl(&mut self, signature_only: bool) {
        self.builder.start_node(SyntaxKind::FUNCTION_DECL.into());
        if self.at(&TokenKind::Async) {
            self.bump();
            self.eat_trivia();
        }
        self.expect(&TokenKind::Fn);
        self.eat_trivia();
        self.expect_binding_name();
        self.eat_trivia();
        // Optional `<generics>`.
        if self.at(&TokenKind::LessThan) {
            self.bump(); // <
            self.eat_trivia();
            self.parse_comma_separated(Self::parse_type_param, &TokenKind::GreaterThan);
            self.expect(&TokenKind::GreaterThan);
            self.eat_trivia();
        }

        self.expect(&TokenKind::LeftParen);
        self.eat_trivia();
        self.parse_comma_separated(Self::parse_param, &TokenKind::RightParen);
        self.expect(&TokenKind::RightParen);
        self.eat_trivia();

        if self.at(&TokenKind::ThinArrow) {
            self.error("function return annotations use `: Type`, not `-> Type`");
            self.bump();
            self.eat_trivia();
            self.parse_type_expr();
            self.eat_trivia();
        } else if self.at(&TokenKind::Colon) {
            self.bump();
            self.eat_trivia();
            self.parse_type_expr();
            self.eat_trivia();
        }

        while self.at_identifier("requires")
            || self.at_identifier("ensures")
            || self.at_identifier("invariant")
        {
            if signature_only {
                self.error("put contracts on the implementing function, not a trait signature");
            }
            self.builder.start_node(SyntaxKind::CONTRACT_CLAUSE.into());
            self.bump();
            self.eat_trivia();
            let previous = self.no_struct_literal;
            self.no_struct_literal = true;
            if self.at(&TokenKind::LeftBrace) {
                self.error("expected a contract condition before the function body");
            } else {
                self.builder.start_node(SyntaxKind::EXPR_ITEM.into());
                self.parse_expr();
                self.builder.finish_node();
            }
            self.no_struct_literal = previous;
            self.builder.finish_node();
            self.eat_trivia();
        }

        let legacy_body = self.at(&TokenKind::Equal);
        if legacy_body {
            self.error("function bodies follow the signature directly: `fn name(params) { ... }`");
            self.bump();
            self.eat_trivia();
        }
        if self.at(&TokenKind::LeftBrace) {
            self.parse_block_expr();
        } else if self.at(&TokenKind::Semicolon) {
            self.bump();
        } else if legacy_body {
            // Retain the expression boundary so check --fix can insert braces.
            self.builder.start_node(SyntaxKind::EXPR_ITEM.into());
            self.parse_expr();
            self.builder.finish_node();
        } else if !signature_only {
            self.error("expected a braced function body: `fn name(params) { ... }`");
        }
        self.builder.finish_node();
    }

    // ── Use Declaration ─────────────────────────────────────────

    fn parse_use_decl(&mut self) {
        self.builder.start_node(SyntaxKind::USE_DECL.into());
        self.bump_remap(SyntaxKind::KW_USE);
        self.eat_trivia();

        if !self.at(&TokenKind::LeftArrow) {
            if self.at(&TokenKind::LeftParen) {
                self.bump();
                self.eat_trivia();
                self.parse_comma_separated(Self::expect_binding_name_item, &TokenKind::RightParen);
                self.expect(&TokenKind::RightParen);
            } else if self.at(&TokenKind::LeftBrace) {
                self.bump();
                self.eat_trivia();
                self.parse_comma_separated(Self::parse_destructure_field, &TokenKind::RightBrace);
                self.expect(&TokenKind::RightBrace);
            } else {
                self.expect_binding_name();
            }
            self.eat_trivia();
        }

        self.expect(&TokenKind::LeftArrow);
        self.eat_trivia();
        self.parse_expr();

        self.builder.finish_node();
    }

    pub(super) fn parse_param(&mut self) {
        self.builder.start_node(SyntaxKind::PARAM.into());

        if self.at(&TokenKind::LeftBrace) {
            // Destructured param: { name, age } or { name: n, age: a }
            self.bump(); // {
            self.eat_trivia();
            self.parse_comma_separated(Self::parse_destructure_field, &TokenKind::RightBrace);
            self.expect(&TokenKind::RightBrace);
            self.eat_trivia();
        } else if self.at(&TokenKind::LeftParen) {
            // Tuple destructured param: (a, b)
            self.bump(); // (
            self.eat_trivia();
            self.parse_comma_separated(Self::expect_binding_name_item, &TokenKind::RightParen);
            self.expect(&TokenKind::RightParen);
            self.eat_trivia();
        } else if self.at(&TokenKind::SelfKw) {
            self.bump(); // self
            self.eat_trivia();
            if self.at(&TokenKind::Dot) {
                self.bump();
                self.eat_trivia();
                self.expect_binding_name();
                self.eat_trivia();
            }
        } else if self.at(&TokenKind::Underscore) {
            self.bump(); // _
            self.eat_trivia();
        } else {
            self.expect_binding_name();
            self.eat_trivia();
        }

        if self.at(&TokenKind::Colon) {
            self.bump();
            self.eat_trivia();
            self.parse_type_expr();
            self.eat_trivia();
        }

        if self.at(&TokenKind::Equal) {
            self.bump();
            self.eat_trivia();
            self.parse_expr();
        }

        self.builder.finish_node();
    }

    // ── Type Declaration ────────────────────────────────────────

    fn parse_type_decl(&mut self) {
        self.builder.start_node(SyntaxKind::TYPE_DECL.into());

        if self.at(&TokenKind::Opaque) {
            self.error("replace `opaque type` with `#[opaque] brand`, or put `#[opaque]` before the struct or enum declaration");
            self.bump();
            self.eat_trivia();
        }

        let is_struct = self.at(&TokenKind::Struct);
        let is_enum = self.at(&TokenKind::Enum);
        let brand = self.at_identifier("brand");
        if brand {
            self.bump_remap(SyntaxKind::KW_BRAND);
        } else if is_struct || is_enum {
            self.bump();
        } else {
            self.expect(&TokenKind::Type);
        }
        self.eat_trivia();
        self.expect_ident();
        self.eat_trivia();

        // Optional type parameters: <T, U>
        if self.at(&TokenKind::LessThan) {
            self.bump();
            self.eat_trivia();
            self.parse_comma_separated(Self::expect_ident_item, &TokenKind::GreaterThan);
            self.expect(&TokenKind::GreaterThan);
            self.eat_trivia();
        }

        if is_struct {
            self.builder.start_node(SyntaxKind::TYPE_DEF_RECORD.into());
            self.parse_record_fields();
            self.builder.finish_node();
        } else if is_enum {
            self.builder.start_node(SyntaxKind::TYPE_DEF_UNION.into());
            self.expect(&TokenKind::LeftBrace);
            self.eat_trivia();
            if self.at(&TokenKind::RightBrace) {
                self.error("an enum needs at least one variant");
            }
            self.parse_comma_separated(Self::parse_variant, &TokenKind::RightBrace);
            self.expect(&TokenKind::RightBrace);
            self.builder.finish_node();
        } else {
            self.expect(&TokenKind::Equal);
            self.eat_trivia();
            if brand {
                self.builder.start_node(SyntaxKind::TYPE_DEF_ALIAS.into());
                self.parse_type_expr();
                self.builder.finish_node();
            } else {
                self.parse_alias_body();
            }
        }

        self.builder.finish_node();
    }

    fn parse_alias_body(&mut self) {
        let nullable_record = if self.at(&TokenKind::LeftBrace) {
            let after = self.skip_balanced(self.pos + 1, |kind| match kind {
                TokenKind::LeftBrace => 1,
                TokenKind::RightBrace => -1,
                _ => 0,
            });
            self.tokens[after..]
                .iter()
                .find(|token| !token.kind.is_trivia())
                .is_some_and(|token| matches!(token.kind, TokenKind::VerticalBar | TokenKind::Amp))
        } else {
            false
        };
        if self.at(&TokenKind::LeftBrace) && !nullable_record {
            self.builder.start_node(SyntaxKind::TYPE_DEF_RECORD.into());
            self.parse_record_fields();
            self.builder.finish_node();
        } else if self.at_string_literal_union() {
            self.parse_string_literal_union();
        } else {
            if self.at(&TokenKind::VerticalBar)
                || self.is_ident()
                    && (self.peek_is(&TokenKind::LeftParen) || self.peek_is(&TokenKind::LeftBrace))
            {
                self.error("declare tagged variants with `enum Name { A, B(value) }`");
            }
            self.builder.start_node(SyntaxKind::TYPE_DEF_ALIAS.into());
            self.parse_type_expr();
            self.builder.finish_node();
        }
    }

    fn reject_variant_attributes(&mut self) {
        if self.at(&TokenKind::AttributeStart) {
            self.error("attributes are not supported on enum variants or their payloads");
            self.parse_attributes();
        }
    }

    fn parse_variant(&mut self) {
        self.builder.start_node(SyntaxKind::VARIANT.into());
        self.reject_variant_attributes();
        self.expect_ident();
        self.eat_trivia();

        // Variant fields: `{ name: Type, ... }` (named) or `(Type, ...)` (positional).
        // Each bracket style accepts exactly one field form — mixing them is a
        // parse error so there is a single canonical way to write each variant.
        if self.at(&TokenKind::LeftBrace) {
            self.bump(); // {
            self.eat_trivia();
            self.parse_comma_separated(Self::parse_named_variant_field, &TokenKind::RightBrace);
            self.expect(&TokenKind::RightBrace);
            self.eat_trivia();
        } else if self.at(&TokenKind::LeftParen) {
            self.bump(); // (
            self.eat_trivia();
            self.parse_comma_separated(
                Self::parse_positional_variant_field,
                &TokenKind::RightParen,
            );
            self.expect(&TokenKind::RightParen);
            self.eat_trivia();
        }
        self.builder.finish_node();
    }

    fn parse_string_literal_union(&mut self) {
        self.builder
            .start_node(SyntaxKind::TYPE_DEF_STRING_UNION.into());

        // First string literal
        self.bump(); // string
        self.eat_trivia();

        // Parse remaining `| "string"` pairs
        while self.at(&TokenKind::VerticalBar) {
            self.bump(); // |
            self.eat_trivia();
            if self.at(&TokenKind::String(String::new())) {
                self.bump(); // string
                self.eat_trivia();
            } else {
                self.error("expected string literal after `|` in string literal union");
                break;
            }
        }

        self.builder.finish_node();
    }

    /// Parse a positional variant field: a type with no name. Used inside
    /// `(...)` variant declarations. If a `name:` prefix is present the user
    /// meant a named variant, so emit a targeted error but still consume the
    /// tokens so downstream lowering stays valid.
    fn parse_positional_variant_field(&mut self) {
        self.builder.start_node(SyntaxKind::VARIANT_FIELD.into());
        self.reject_variant_attributes();

        if self.at_property_name() && self.peek_is(&TokenKind::Colon) {
            self.error(
                "named fields are not allowed in `(...)` variants; \
                 use `(Type)` for positional fields or `{ name: Type }` for named fields",
            );
            self.bump(); // name
            self.eat_trivia();
            self.bump(); // :
            self.eat_trivia();
        }
        self.parse_type_expr();

        self.builder.finish_node();
    }

    /// Parse a named variant field: `name: Type`. Used inside `{...}` variant
    /// declarations. If the `name:` prefix is missing the user meant a
    /// positional variant, so emit a targeted error.
    fn parse_named_variant_field(&mut self) {
        self.builder.start_node(SyntaxKind::VARIANT_FIELD.into());
        self.reject_variant_attributes();

        if self.at_property_name() && self.peek_is(&TokenKind::Colon) {
            self.expect_property_name();
            self.eat_trivia();
            self.bump(); // :
            self.eat_trivia();
        } else {
            self.error(
                "`{...}` variants require named fields; \
                 use `{ name: Type, ... }` or switch to `(Type, ...)` for positional fields",
            );
        }
        self.parse_type_expr();

        self.builder.finish_node();
    }

    pub(super) fn parse_record_fields(&mut self) {
        self.expect(&TokenKind::LeftBrace);
        self.eat_trivia();
        self.parse_comma_separated(Self::parse_record_entry, &TokenKind::RightBrace);
        self.expect(&TokenKind::RightBrace);
    }

    fn parse_record_entry(&mut self) {
        // Check for spread: `...TypeName` or `...Generic<T>`
        if self.at(&TokenKind::DotDotDot) {
            self.builder.start_node(SyntaxKind::RECORD_SPREAD.into());
            self.bump(); // consume `...`
            self.eat_trivia();
            let operand_start = self.pos;
            self.parse_type_expr();
            if !self.record_spread_operand_is_named(operand_start, self.pos) {
                self.error("record spreads require a named type or `typeof` value; use a named alias for compound types");
            }
            self.builder.finish_node();
            return;
        }

        self.parse_record_field();
    }

    fn record_spread_operand_is_named(&self, mut start: usize, mut end: usize) -> bool {
        // Parenthesized names lower to the same named type. Strip only parens
        // around the whole operand, not function parameters or tuple elements.
        loop {
            while start < end && self.tokens[start].kind.is_trivia() {
                start += 1;
            }
            while start < end && self.tokens[end - 1].kind.is_trivia() {
                end -= 1;
            }
            if start == end {
                return false;
            }
            if self.tokens[start].kind != TokenKind::LeftParen
                || self.skip_balanced(start + 1, |kind| match kind {
                    TokenKind::LeftParen => 1,
                    TokenKind::RightParen => -1,
                    _ => 0,
                }) != end
            {
                break;
            }
            start += 1;
            end -= 1;
        }
        let first = &self.tokens[start].kind;
        if !first.can_bind() && *first != TokenKind::Typeof {
            return false;
        }
        let mut depth = 0;
        for token in &self.tokens[start..end] {
            match token.kind {
                TokenKind::LeftParen
                | TokenKind::LeftBracket
                | TokenKind::LeftBrace
                | TokenKind::LessThan => depth += 1,
                TokenKind::RightParen
                | TokenKind::RightBracket
                | TokenKind::RightBrace
                | TokenKind::GreaterThan => depth -= 1,
                TokenKind::Amp | TokenKind::VerticalBar | TokenKind::Comma if depth == 0 => {
                    return false;
                }
                _ => {}
            }
        }
        true
    }

    fn parse_record_field(&mut self) {
        self.builder.start_node(SyntaxKind::RECORD_FIELD.into());
        self.parse_attributes();
        while (self.at_identifier("readonly") || self.at_identifier("private"))
            && !self.peek_is(&TokenKind::Colon)
        {
            self.bump();
            self.eat_trivia();
        }
        self.expect_property_name();
        self.eat_trivia();
        self.expect(&TokenKind::Colon);
        self.eat_trivia();
        self.parse_type_expr();
        self.eat_trivia();

        if self.at(&TokenKind::Equal) {
            self.bump();
            self.eat_trivia();
            self.parse_expr();
        }

        self.builder.finish_node();
    }

    // Only trait implementations have a bare trait name followed by `for`.
    fn parse_impl_block(&mut self) {
        let has_trait = matches!(self.peek_nth_non_trivia_kind(2), Some(TokenKind::For));
        self.builder.start_node(SyntaxKind::IMPL_BLOCK.into());
        self.expect(&TokenKind::Impl);
        self.eat_trivia();
        if has_trait {
            self.expect_ident();
            self.eat_trivia();
            self.expect(&TokenKind::For);
            self.eat_trivia();
        }
        self.parse_type_expr();
        self.eat_trivia();

        // A bodyless trait implementation opts into all defaults.
        if !has_trait || self.at(&TokenKind::LeftBrace) {
            self.expect(&TokenKind::LeftBrace);
            self.eat_trivia();

            while !self.at(&TokenKind::RightBrace) && !self.at_end() {
                if self.at_identifier("internal") || self.at(&TokenKind::Export) {
                    if has_trait {
                        self.error("trait methods inherit visibility from the trait");
                    }
                    if self.at_identifier("internal") {
                        self.bump_remap(SyntaxKind::KW_INTERNAL);
                    } else {
                        self.bump();
                    }
                    self.eat_trivia();
                }
                if self.at(&TokenKind::Fn) || self.at(&TokenKind::Async) {
                    self.parse_function_decl(false);
                    self.eat_trivia();
                } else {
                    self.error("expected `fn name(params) { ... }` inside impl block");
                    self.bump();
                    self.eat_trivia();
                }
            }

            self.expect(&TokenKind::RightBrace);
        }

        self.builder.finish_node();
    }

    // ── Trait Declarations ────────────────────────────────────────

    fn parse_trait_decl(&mut self) {
        self.builder.start_node(SyntaxKind::TRAIT_DECL.into());

        self.expect(&TokenKind::Trait);
        self.eat_trivia();

        self.expect_ident(); // trait name
        self.eat_trivia();

        self.expect(&TokenKind::LeftBrace);
        self.eat_trivia();

        // Parse method declarations inside the trait
        while !self.at(&TokenKind::RightBrace) && !self.at_end() {
            if self.at(&TokenKind::Fn) || self.at(&TokenKind::Async) {
                self.parse_function_decl(true);
                self.eat_trivia();
            } else {
                self.error("expected `fn name(params): Type` inside trait");
                self.bump();
                self.eat_trivia();
            }
        }

        self.expect(&TokenKind::RightBrace);

        self.builder.finish_node();
    }

    // ── Test Blocks ──────────────────────────────────────────────

    fn parse_test_block(&mut self) {
        let property = self.at_identifier("property");
        self.builder.start_node(if property {
            SyntaxKind::PROPERTY_BLOCK.into()
        } else {
            SyntaxKind::TEST_BLOCK.into()
        });

        // `test` is a contextual keyword (an identifier)
        self.bump(); // consume "test" identifier
        self.eat_trivia();

        // Test name (string literal)
        self.expect(&TokenKind::String(String::new()));
        self.eat_trivia();

        if property {
            self.expect(&TokenKind::LeftParen);
            self.eat_trivia();
            if self.at(&TokenKind::RightParen) {
                self.error(
                    "a property needs at least one typed input; use test for fixed examples",
                );
            }
            self.parse_comma_separated(Self::parse_property_param, &TokenKind::RightParen);
            self.expect(&TokenKind::RightParen);
            self.eat_trivia();
        }

        self.expect(&TokenKind::LeftBrace);
        self.eat_trivia();

        // Parse test body: let bindings, assert statements, and expressions
        while !self.at(&TokenKind::RightBrace) && !self.at_end() {
            let prev_pos = self.pos;
            if self.at(&TokenKind::Const) || self.at(&TokenKind::Let) {
                let checkpoint = self.builder.checkpoint();
                self.builder
                    .start_node_at(checkpoint, SyntaxKind::ITEM.into());
                self.parse_const_decl();
                self.builder.finish_node();
            } else if self.at(&TokenKind::Assert) {
                self.parse_assert_stmt();
            } else {
                self.parse_expr();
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

    fn parse_property_param(&mut self) {
        self.builder.start_node(SyntaxKind::PARAM.into());
        self.expect_binding_name();
        self.eat_trivia();
        self.expect(&TokenKind::Colon);
        self.eat_trivia();
        self.parse_type_expr();
        self.builder.finish_node();
    }

    fn parse_assert_stmt(&mut self) {
        self.builder.start_node(SyntaxKind::ASSERT_EXPR.into());

        self.expect(&TokenKind::Assert);
        self.eat_trivia();
        self.parse_expr();

        self.builder.finish_node();
    }
}
