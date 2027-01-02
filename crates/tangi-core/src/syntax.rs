use crate::lexer::token::{TokenKind, lookup_keyword};

/// All syntax kinds for the Tangi CST.
///
/// Token kinds (from the lexer) and composite node kinds (grammar productions)
/// share the same enum so rowan can use a single `u16` tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u16)]
#[allow(non_camel_case_types)]
pub enum SyntaxKind {
    // ── Tokens (1:1 with TokenKind) ─────────────────────────────

    // Literals
    NUMBER = 0,
    STRING,
    TEMPLATE_LITERAL,
    BOOL,
    NULL,

    // Identifiers & keywords
    IDENT,
    KW_CONST,
    KW_LET,
    KW_FN,
    KW_EXPORT,
    KW_INTERNAL,
    KW_IMPORT,
    KW_FROM,
    KW_RETURN,
    KW_MATCH,
    KW_IF,
    KW_ELSE,
    KW_THROW,
    KW_TRY,
    KW_CATCH,
    KW_FINALLY,
    KW_TYPE,
    KW_BRAND,
    KW_STRUCT,
    KW_ENUM,
    KW_OPAQUE,
    KW_FOR,
    KW_WHILE,
    KW_LOOP,
    KW_BREAK,
    KW_CONTINUE,
    KW_IMPL,
    KW_SELF,
    KW_TRAIT,
    KW_ASSERT,
    KW_WHEN,
    KW_COLLECT,
    KW_USE,
    KW_TYPEOF,
    KW_ASYNC,
    /// Contextual — remapped in the parser from the `default` identifier in
    /// `export default <name>`. Not a lexer keyword.
    KW_DEFAULT,

    // Built-in constructors
    KW_VALUE,
    KW_CLEAR,
    KW_UNCHANGED,

    // Built-in expressions
    KW_PARSE,
    KW_MOCK,
    KW_TODO,
    KW_UNREACHABLE,

    // Operators
    PIPE,          // |>
    PIPE_UNWRAP,   // |>?
    THIN_ARROW,    // ->
    LEFT_ARROW,    // <-
    FAT_ARROW,     // =>
    VERT_BAR,      // |
    QUESTION,      // ?
    UNDERSCORE,    // _
    DOT_DOT,       // ..
    DOT_DOT_DOT,   // ...
    PLUS,          // +
    MINUS,         // -
    STAR,          // *
    SLASH,         // /
    PERCENT,       // %
    EQUAL_EQUAL,   // ==
    BANG_EQUAL,    // !=
    LESS_THAN,     // <
    GREATER_THAN,  // >
    LESS_EQUAL,    // <=
    GREATER_EQUAL, // >=
    AMP,           // &
    AMP_AMP,       // &&
    PIPE_PIPE,     // ||
    BANG,          // !
    EQUAL,         // =

    // Delimiters
    L_PAREN,   // (
    R_PAREN,   // )
    L_BRACE,   // {
    R_BRACE,   // }
    L_BRACKET, // [
    R_BRACKET, // ]

    ATTRIBUTE_START, // #[

    // Punctuation
    COMMA,     // ,
    DOT,       // .
    COLON,     // :
    SEMICOLON, // ;

    // Special tokens
    EOF,
    BANNED,

    // Trivia
    WHITESPACE,
    COMMENT,
    BLOCK_COMMENT,

    // ── Composite nodes (grammar productions) ───────────────────
    PROGRAM,
    ATTRIBUTE,
    IMPORT_DECL,
    IMPORT_SPECIFIER,
    IMPORT_FOR_SPECIFIER,
    CONST_DECL,
    ASSIGNMENT,
    FUNCTION_DECL,
    CONTRACT_CLAUSE,
    TYPE_DECL,
    TYPE_DEF_RECORD,
    TYPE_DEF_UNION,
    TYPE_DEF_ALIAS,
    TYPE_DEF_STRING_UNION,
    IMPL_BLOCK,
    TRAIT_DECL,
    USE_DECL,
    REEXPORT_DECL,
    REEXPORT_SPECIFIER,
    /// `export default foo` — promote a binding to the module's default export.
    DEFAULT_EXPORT_DECL,
    TEST_BLOCK,
    PROPERTY_BLOCK,
    ASSERT_EXPR,
    RECORD_FIELD,
    RECORD_SPREAD,
    VARIANT,
    VARIANT_FIELD,
    /// Field pattern inside a brace-form variant pattern:
    /// `Rectangle { width, height: h }` → one `VARIANT_FIELD_PATTERN` per
    /// field, each wrapping an `IDENT` and an optional `COLON PATTERN`.
    VARIANT_FIELD_PATTERN,
    TYPE_EXPR,
    TYPE_PARAM_DEFAULT,
    TYPE_EXPR_FUNCTION,
    TYPE_EXPR_RECORD,
    TYPE_EXPR_TUPLE,
    /// Single parameter inside a function type, e.g. `cmd: Cmd` in
    /// `(cmd: Cmd) -> Result<...>`. Wraps an optional `IDENT COLON`
    /// label followed by a `TYPE_EXPR`.
    FN_TYPE_PARAM,
    PARAM,
    PARAM_LIST,
    ARG_LIST,
    ARG,

    // Expressions
    BINARY_EXPR,
    IMPLIES_EXPR,
    UNARY_EXPR,
    PIPE_EXPR,
    CALL_EXPR,
    TAGGED_TEMPLATE_EXPR,
    CONSTRUCT_EXPR,
    /// Brace-form record construction: `Foo { ...base, field: expr }`.
    /// Resolves the type name via the type namespace only; the value
    /// namespace is reserved for `Foo(...)` calls.
    BRACE_CONSTRUCT_EXPR,
    BRACE_CONSTRUCT_FIELD,
    MEMBER_EXPR,
    INDEX_EXPR,
    ARROW_EXPR,
    MATCH_EXPR,
    IF_EXPR,
    THROW_EXPR,
    TRY_EXPR,
    CATCH_CLAUSE,
    FINALLY_CLAUSE,
    MATCH_ARM,
    MATCH_GUARD,
    PATTERN,
    BLOCK_EXPR,
    FOR_EXPR,
    WHILE_EXPR,
    LOOP_EXPR,
    BREAK_EXPR,
    CONTINUE_EXPR,
    RETURN_EXPR,
    UNWRAP_EXPR,
    GROUPED_EXPR,
    ARRAY_EXPR,
    SPREAD_EXPR,
    COLLECT_EXPR,
    TUPLE_EXPR,
    DOT_SHORTHAND,
    VALUE_EXPR,
    PARSE_EXPR,
    MOCK_EXPR,
    OBJECT_EXPR,
    OBJECT_FIELD,
    TODO_EXPR,
    UNREACHABLE_EXPR,

    // JSX
    JSX_ELEMENT,
    JSX_FRAGMENT,
    JSX_OPENING_TAG,
    JSX_CLOSING_TAG,
    JSX_SELF_CLOSING_TAG,
    JSX_PROP,
    JSX_SPREAD_PROP,
    JSX_EXPR_CHILD,
    JSX_TEXT,

    // Item wrapper
    ITEM,
    EXPR_ITEM,

    // Error recovery
    ERROR,
}

impl SyntaxKind {
    pub fn is_trivia(self) -> bool {
        matches!(self, Self::WHITESPACE | Self::COMMENT | Self::BLOCK_COMMENT)
    }
}

/// Whether a CST token may name a member after `.` (`Date.from`, `pair.0`,
/// `form.for`), or name a JSX attribute part.
///
/// This derives from the one table in `lexer::token`. The parser wrote this
/// token, so the text tells us which word it is and `can_name_member` tells
/// us what that word may do. A new keyword needs no edit here.
///
/// The derivation re-lexes the text, so it answers for the word the user
/// wrote, not for the `SyntaxKind` the parser stored. A token the parser
/// created with `bump_remap` does not round-trip: `KW_USE` and `KW_DEFAULT`
/// both come from an `Identifier`, so `lookup_keyword` returns `None` and
/// this function answers `false` for them. Neither kind reaches the three
/// nodes that call this, so neither is a live bug today. A future contextual
/// keyword built the same way would get the wrong answer silently, so remap
/// such a token to `IDENT` rather than to a `KW_*` kind, or give this
/// function the token role directly.
pub fn token_names_member(kind: SyntaxKind, text: &str) -> bool {
    if matches!(kind, SyntaxKind::IDENT | SyntaxKind::NUMBER) {
        return true;
    }

    lookup_keyword(text).is_some_and(|word| word.can_name_member())
}

impl From<SyntaxKind> for rowan::SyntaxKind {
    fn from(kind: SyntaxKind) -> Self {
        Self(kind as u16)
    }
}

/// The language tag for Tangi's CST.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TangiLang {}

impl rowan::Language for TangiLang {
    type Kind = SyntaxKind;

    fn kind_from_raw(raw: rowan::SyntaxKind) -> Self::Kind {
        assert!(raw.0 <= SyntaxKind::ERROR as u16);
        // SAFETY: SyntaxKind is repr(u16) and we checked bounds
        unsafe { std::mem::transmute::<u16, SyntaxKind>(raw.0) }
    }

    fn kind_to_raw(kind: Self::Kind) -> rowan::SyntaxKind {
        kind.into()
    }
}

/// Convenience type aliases.
pub type SyntaxNode = rowan::SyntaxNode<TangiLang>;
pub type SyntaxToken = rowan::SyntaxToken<TangiLang>;

/// Extract the full JSX tag name from a JSX_ELEMENT CST node, including member
/// expressions (e.g., `Select.Trigger`). Returns `None` for fragments.
///
/// This walks tokens rather than the tag-name node, so on an element that
/// already failed to parse it folds a rejected word into the name:
/// `<label 1abc />` yields `"label1abc"`. That is error-recovery output on a
/// tree that already carries a diagnostic, so it never reaches a user as a
/// tag name. A real fix reads the tag-name node instead of the token run.
pub fn jsx_tag_name_from_node(node: &SyntaxNode) -> Option<String> {
    let mut name = String::new();
    let mut past_lt = false;
    for child in node.children_with_tokens() {
        if let Some(tok) = child.as_token() {
            let kind = tok.kind();
            if kind == SyntaxKind::LESS_THAN {
                past_lt = true;
                continue;
            }
            if !past_lt {
                continue;
            }
            if kind.is_trivia() {
                continue;
            }
            if token_names_member(kind, tok.text()) {
                name.push_str(tok.text());
            } else if kind == SyntaxKind::DOT && !name.is_empty() {
                name.push('.');
            } else {
                break;
            }
        }
    }
    if name.is_empty() { None } else { Some(name) }
}

/// Convert a lexer `TokenKind` to a `SyntaxKind`.
pub fn token_kind_to_syntax(kind: &TokenKind) -> SyntaxKind {
    match kind {
        TokenKind::Number(_) => SyntaxKind::NUMBER,
        TokenKind::String(_) => SyntaxKind::STRING,
        TokenKind::TemplateLiteral(_) => SyntaxKind::TEMPLATE_LITERAL,
        TokenKind::NestingLimit | TokenKind::UnterminatedString => SyntaxKind::ERROR,
        TokenKind::Bool(_) => SyntaxKind::BOOL,
        TokenKind::Null => SyntaxKind::NULL,
        TokenKind::Identifier(_) => SyntaxKind::IDENT,
        TokenKind::Const => SyntaxKind::KW_CONST,
        TokenKind::Let => SyntaxKind::KW_LET,
        TokenKind::Fn => SyntaxKind::KW_FN,
        TokenKind::Export => SyntaxKind::KW_EXPORT,
        TokenKind::Import => SyntaxKind::KW_IMPORT,
        TokenKind::From => SyntaxKind::KW_FROM,
        TokenKind::Match => SyntaxKind::KW_MATCH,
        TokenKind::If => SyntaxKind::KW_IF,
        TokenKind::Else => SyntaxKind::KW_ELSE,
        TokenKind::Throw => SyntaxKind::KW_THROW,
        TokenKind::Try => SyntaxKind::KW_TRY,
        TokenKind::Catch => SyntaxKind::KW_CATCH,
        TokenKind::Finally => SyntaxKind::KW_FINALLY,
        TokenKind::Type => SyntaxKind::KW_TYPE,
        TokenKind::Struct => SyntaxKind::KW_STRUCT,
        TokenKind::Enum => SyntaxKind::KW_ENUM,
        TokenKind::Opaque => SyntaxKind::KW_OPAQUE,
        TokenKind::For => SyntaxKind::KW_FOR,
        TokenKind::While => SyntaxKind::KW_WHILE,
        TokenKind::Loop => SyntaxKind::KW_LOOP,
        TokenKind::Break => SyntaxKind::KW_BREAK,
        TokenKind::Continue => SyntaxKind::KW_CONTINUE,
        TokenKind::Impl => SyntaxKind::KW_IMPL,
        TokenKind::SelfKw => SyntaxKind::KW_SELF,
        TokenKind::Trait => SyntaxKind::KW_TRAIT,
        TokenKind::Assert => SyntaxKind::KW_ASSERT,
        TokenKind::When => SyntaxKind::KW_WHEN,
        TokenKind::Collect => SyntaxKind::KW_COLLECT,
        TokenKind::Typeof => SyntaxKind::KW_TYPEOF,
        TokenKind::Async => SyntaxKind::KW_ASYNC,
        TokenKind::Value => SyntaxKind::KW_VALUE,
        TokenKind::Clear => SyntaxKind::KW_CLEAR,
        TokenKind::Unchanged => SyntaxKind::KW_UNCHANGED,
        TokenKind::Parse => SyntaxKind::KW_PARSE,
        TokenKind::Mock => SyntaxKind::KW_MOCK,
        TokenKind::Todo => SyntaxKind::KW_TODO,
        TokenKind::Unreachable => SyntaxKind::KW_UNREACHABLE,
        TokenKind::Pipe => SyntaxKind::PIPE,
        TokenKind::PipeUnwrap => SyntaxKind::PIPE_UNWRAP,
        TokenKind::ThinArrow => SyntaxKind::THIN_ARROW,
        TokenKind::LeftArrow => SyntaxKind::LEFT_ARROW,
        TokenKind::FatArrow => SyntaxKind::FAT_ARROW,
        TokenKind::VerticalBar => SyntaxKind::VERT_BAR,
        TokenKind::Question => SyntaxKind::QUESTION,
        TokenKind::Underscore => SyntaxKind::UNDERSCORE,
        TokenKind::DotDot => SyntaxKind::DOT_DOT,
        TokenKind::DotDotDot => SyntaxKind::DOT_DOT_DOT,
        TokenKind::Plus => SyntaxKind::PLUS,
        TokenKind::Minus => SyntaxKind::MINUS,
        TokenKind::Star => SyntaxKind::STAR,
        TokenKind::Slash => SyntaxKind::SLASH,
        TokenKind::Percent => SyntaxKind::PERCENT,
        TokenKind::EqualEqual => SyntaxKind::EQUAL_EQUAL,
        TokenKind::BangEqual => SyntaxKind::BANG_EQUAL,
        TokenKind::LessThan => SyntaxKind::LESS_THAN,
        TokenKind::GreaterThan => SyntaxKind::GREATER_THAN,
        TokenKind::LessEqual => SyntaxKind::LESS_EQUAL,
        TokenKind::GreaterEqual => SyntaxKind::GREATER_EQUAL,
        TokenKind::Amp => SyntaxKind::AMP,
        TokenKind::AmpAmp => SyntaxKind::AMP_AMP,
        TokenKind::PipePipe => SyntaxKind::PIPE_PIPE,
        TokenKind::Bang => SyntaxKind::BANG,
        TokenKind::Equal => SyntaxKind::EQUAL,
        TokenKind::LeftParen => SyntaxKind::L_PAREN,
        TokenKind::RightParen => SyntaxKind::R_PAREN,
        TokenKind::LeftBrace => SyntaxKind::L_BRACE,
        TokenKind::RightBrace => SyntaxKind::R_BRACE,
        TokenKind::AttributeStart => SyntaxKind::ATTRIBUTE_START,
        TokenKind::LeftBracket => SyntaxKind::L_BRACKET,
        TokenKind::RightBracket => SyntaxKind::R_BRACKET,
        TokenKind::Comma => SyntaxKind::COMMA,
        TokenKind::Dot => SyntaxKind::DOT,
        TokenKind::Colon => SyntaxKind::COLON,
        TokenKind::Semicolon => SyntaxKind::SEMICOLON,
        TokenKind::Eof => SyntaxKind::EOF,
        TokenKind::Banned(_) => SyntaxKind::BANNED,
        TokenKind::Whitespace => SyntaxKind::WHITESPACE,
        TokenKind::Comment => SyntaxKind::COMMENT,
        TokenKind::BlockComment => SyntaxKind::BLOCK_COMMENT,
    }
}
