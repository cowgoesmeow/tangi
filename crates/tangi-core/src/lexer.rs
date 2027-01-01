pub mod span;
pub mod token;

use span::Span;
use token::{Token, TokenKind};

/// Bytes >= this value are non-ASCII (multi-byte UTF-8 lead or continuation bytes).
const UTF8_MULTIBYTE_FLAG: u8 = 0x80;
/// Minimum value for a UTF-8 lead byte (starts a new character).
const UTF8_LEAD_BYTE_MIN: u8 = 0xC0;

/// The Tangi lexer. Converts source text into a sequence of tokens.
pub struct Lexer<'src> {
    /// The full source text being lexed.
    source: &'src str,
    /// The remaining source bytes as a slice.
    bytes: &'src [u8],
    /// Current byte offset into the source.
    pos: usize,
    /// Current 1-based line number.
    line: usize,
    /// Current 1-based column number.
    column: usize,
    template_depth: usize,
}

impl<'src> Lexer<'src> {
    pub fn new(source: &'src str) -> Self {
        Self {
            source,
            bytes: source.as_bytes(),
            pos: 0,
            line: 1,
            column: 1,
            template_depth: 0,
        }
    }

    /// Tokenize the entire source, returning all tokens including Eof.
    /// Trivia (whitespace, comments) is skipped.
    pub fn tokenize(&mut self) -> Vec<Token> {
        let mut tokens = Vec::new();
        loop {
            let token = self.next_token();
            let is_eof = token.kind == TokenKind::Eof;
            tokens.push(token);
            if is_eof {
                break;
            }
        }
        tokens
    }

    /// Tokenize the entire source, including trivia tokens (whitespace, comments).
    pub fn tokenize_with_trivia(&mut self) -> Vec<Token> {
        let mut tokens = Vec::new();
        loop {
            let token = self.next_token_with_trivia();
            let is_eof = token.kind == TokenKind::Eof;
            tokens.push(token);
            if is_eof {
                break;
            }
        }
        tokens
    }

    /// Advance to the next token, emitting trivia tokens for whitespace/comments.
    pub fn next_token_with_trivia(&mut self) -> Token {
        if self.is_at_end() {
            return self.make_token(TokenKind::Eof, self.position());
        }

        // Check for trivia first
        match self.peek() {
            Some(b' ' | b'\t' | b'\r' | b'\n') => {
                let start = self.position();
                while !self.is_at_end() && matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n'))
                {
                    self.advance();
                }
                return self.make_token(TokenKind::Whitespace, start);
            }
            Some(b'/') if self.peek_at(1) == Some(b'/') => {
                let start = self.position();
                while !self.is_at_end() && self.peek() != Some(b'\n') {
                    self.advance();
                }
                return self.make_token(TokenKind::Comment, start);
            }
            Some(b'/') if self.peek_at(1) == Some(b'*') => {
                let start = self.position();
                self.consume_block_comment();
                return self.make_token(TokenKind::BlockComment, start);
            }
            _ => {}
        }

        // Non-trivia token — delegate to the core scanning logic
        self.scan_non_trivia_token()
    }

    /// Advance to the next token (skipping trivia).
    pub fn next_token(&mut self) -> Token {
        self.skip_whitespace_and_comments();

        if self.is_at_end() {
            return self.make_token(TokenKind::Eof, self.position());
        }

        self.scan_non_trivia_token()
    }

    /// Scan a non-trivia token. Assumes we are NOT at whitespace/comment/EOF.
    #[allow(clippy::too_many_lines)]
    fn scan_non_trivia_token(&mut self) -> Token {
        let start = self.position();
        let ch = self.advance();

        let kind = match ch {
            // Single-character tokens
            b'(' => TokenKind::LeftParen,
            b')' => TokenKind::RightParen,
            b'{' => TokenKind::LeftBrace,
            b'}' => TokenKind::RightBrace,
            b'#' if self.peek() == Some(b'[') => {
                self.advance();
                TokenKind::AttributeStart
            }
            b'[' => TokenKind::LeftBracket,
            b']' => TokenKind::RightBracket,
            b',' => TokenKind::Comma,
            b';' => TokenKind::Semicolon,
            b':' => TokenKind::Colon,
            b'?' => TokenKind::Question,
            b'+' => TokenKind::Plus,
            b'*' => TokenKind::Star,
            b'%' => TokenKind::Percent,

            // Dot, DotDot, or DotDotDot
            b'.' => {
                if self.peek() == Some(b'.') {
                    self.advance();
                    if self.peek() == Some(b'.') {
                        self.advance();
                        TokenKind::DotDotDot
                    } else {
                        TokenKind::DotDot
                    }
                } else {
                    TokenKind::Dot
                }
            }

            // Minus or ThinArrow
            b'-' => {
                if self.peek() == Some(b'>') {
                    self.advance();
                    TokenKind::ThinArrow
                } else {
                    TokenKind::Minus
                }
            }

            // Equal, FatArrow, or EqualEqual
            b'=' => {
                if self.peek() == Some(b'>') {
                    self.advance();
                    TokenKind::FatArrow
                } else if self.peek() == Some(b'=') {
                    self.advance();
                    TokenKind::EqualEqual
                } else {
                    TokenKind::Equal
                }
            }

            // Bang or BangEqual
            b'!' => {
                if self.peek() == Some(b'=') {
                    self.advance();
                    TokenKind::BangEqual
                } else {
                    TokenKind::Bang
                }
            }

            // LessThan, LessEqual, or LeftArrow
            b'<' => {
                if self.peek() == Some(b'=') {
                    self.advance();
                    TokenKind::LessEqual
                } else if self.peek() == Some(b'-') {
                    self.advance();
                    TokenKind::LeftArrow
                } else {
                    TokenKind::LessThan
                }
            }

            // GreaterThan or GreaterEqual
            b'>' => {
                if self.peek() == Some(b'=') {
                    self.advance();
                    TokenKind::GreaterEqual
                } else {
                    TokenKind::GreaterThan
                }
            }

            // Pipe (|>), PipeUnwrap (|>?), or PipePipe (||)
            b'|' => {
                if self.peek() == Some(b'>') {
                    self.advance();
                    if self.peek() == Some(b'?') {
                        self.advance();
                        TokenKind::PipeUnwrap
                    } else {
                        TokenKind::Pipe
                    }
                } else if self.peek() == Some(b'|') {
                    self.advance();
                    TokenKind::PipePipe
                } else {
                    // Bare `|` — used in type union declarations and lambda delimiters
                    TokenKind::VerticalBar
                }
            }

            // Amp (&) or AmpAmp (&&)
            b'&' => {
                if self.peek() == Some(b'&') {
                    self.advance();
                    TokenKind::AmpAmp
                } else {
                    TokenKind::Amp
                }
            }

            // Slash (division) — comments are already handled in skip_whitespace_and_comments
            b'/' => TokenKind::Slash,

            // String literals
            b'"' => self.scan_string(),

            // Template literals
            b'`' => {
                if self.template_depth == crate::cst::NESTING_LIMIT {
                    self.pos = self.source.len();
                    TokenKind::NestingLimit
                } else {
                    self.template_depth += 1;
                    let template = self.scan_template_literal();
                    self.template_depth -= 1;
                    template
                }
            }

            // Numbers
            b'0'..=b'9' => self.scan_number(start.start),

            // Raw identifiers retain their source spelling in the CST while
            // bypassing keyword recognition.
            b'r' if self.peek() == Some(b'#')
                && self.bytes.get(self.pos + 1).is_some_and(|c| {
                    c.is_ascii_alphabetic() || matches!(c, b'_' | b'$') || *c >= UTF8_MULTIBYTE_FLAG
                }) =>
            {
                self.advance();
                while !self.is_at_end()
                    && (self.bytes[self.pos] >= UTF8_MULTIBYTE_FLAG || self.peek_is_ident_char())
                {
                    self.advance();
                }
                TokenKind::Identifier(self.source[start.start..self.pos].to_string())
            }
            // Identifiers and keywords (including _ as standalone)
            b'_' if !self.peek_is_ident_char() => TokenKind::Underscore,
            b'a'..=b'z' | b'A'..=b'Z' | b'_' | b'$' => self.scan_identifier(start.start),

            // Non-ASCII — consume full UTF-8 character(s) as an identifier
            UTF8_MULTIBYTE_FLAG..=0xFF => self.scan_unicode_text(start.start),

            other => {
                // Unknown ASCII character — emit as identifier for error recovery
                TokenKind::Identifier(String::from(other as char))
            }
        };

        self.make_token(kind, start)
    }

    // -- Scanning helpers --

    fn scan_string(&mut self) -> TokenKind {
        let mut value = String::new();
        while !self.is_at_end() && self.peek() != Some(b'"') {
            let ch = self.advance();
            if ch == b'\\' && !self.is_at_end() {
                let escaped = self.advance();
                match self.process_escape(escaped) {
                    Some(c) => value.push(c),
                    // String-specific escape: \"
                    _ if escaped == b'"' => value.push('"'),
                    _ => {
                        value.push('\\');
                        value.push_str(self.consume_utf8_continuation_bytes(self.pos - 1));
                    }
                }
            } else if ch >= UTF8_MULTIBYTE_FLAG {
                let char_start = self.pos - 1;
                value.push_str(self.consume_utf8_continuation_bytes(char_start));
            } else {
                value.push(ch as char);
            }
        }
        if self.is_at_end() {
            return TokenKind::UnterminatedString;
        }
        self.advance();
        TokenKind::String(value)
    }

    fn scan_template_literal(&mut self) -> TokenKind {
        let mut parts = Vec::new();
        let mut current_raw = String::new();

        while !self.is_at_end() && self.peek() != Some(b'`') {
            if self.peek() == Some(b'$') && self.peek_at(1) == Some(b'{') {
                // Save current raw segment
                if !current_raw.is_empty() {
                    parts.push(token::TemplatePart::Raw(std::mem::take(&mut current_raw)));
                }

                // Skip `${`
                self.advance();
                self.advance();

                // Collect tokens until matching `}`
                let mut depth = 1;
                let mut interp_tokens = Vec::new();
                while !self.is_at_end() && depth > 0 {
                    let token = self.next_token();
                    match token.kind {
                        TokenKind::LeftBrace => depth += 1,
                        TokenKind::RightBrace => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        TokenKind::Eof => break,
                        _ => {}
                    }
                    if matches!(token.kind, TokenKind::NestingLimit) {
                        return TokenKind::NestingLimit;
                    }
                    interp_tokens.push(token);
                }
                parts.push(token::TemplatePart::Interpolation(interp_tokens));
            } else if self.peek() == Some(b'\\') {
                self.advance();
                if !self.is_at_end() {
                    let escaped = self.advance();
                    match self.process_escape(escaped) {
                        Some(c) => current_raw.push(c),
                        // Template-specific escapes: backtick and $
                        _ if escaped == b'`' => current_raw.push('`'),
                        _ if escaped == b'$' => current_raw.push('$'),
                        _ => {
                            current_raw.push('\\');
                            current_raw
                                .push_str(self.consume_utf8_continuation_bytes(self.pos - 1));
                        }
                    }
                }
            } else {
                let ch = self.advance();
                if ch >= UTF8_MULTIBYTE_FLAG {
                    let char_start = self.pos - 1;
                    current_raw.push_str(self.consume_utf8_continuation_bytes(char_start));
                } else {
                    current_raw.push(ch as char);
                }
            }
        }

        // Save final raw segment
        if !current_raw.is_empty() {
            parts.push(token::TemplatePart::Raw(current_raw));
        }

        // Consume the closing backtick
        if !self.is_at_end() {
            self.advance();
        }

        TokenKind::TemplateLiteral(parts)
    }

    fn scan_number(&mut self, start: usize) -> TokenKind {
        // Check for hex, binary, octal prefixes
        if self.source.as_bytes().get(start) == Some(&b'0') {
            match self.peek() {
                Some(b'x' | b'X') => {
                    self.advance();
                    while !self.is_at_end()
                        && matches!(
                            self.peek(),
                            Some(b'0'..=b'9' | b'a'..=b'f' | b'A'..=b'F' | b'_')
                        )
                    {
                        self.advance();
                    }
                    return TokenKind::Number(Self::strip_underscores(
                        &self.source[start..self.pos],
                    ));
                }
                Some(b'b' | b'B') => {
                    self.advance();
                    while !self.is_at_end() && matches!(self.peek(), Some(b'0' | b'1' | b'_')) {
                        self.advance();
                    }
                    return TokenKind::Number(Self::strip_underscores(
                        &self.source[start..self.pos],
                    ));
                }
                Some(b'o' | b'O') => {
                    self.advance();
                    while !self.is_at_end() && matches!(self.peek(), Some(b'0'..=b'7' | b'_')) {
                        self.advance();
                    }
                    return TokenKind::Number(Self::strip_underscores(
                        &self.source[start..self.pos],
                    ));
                }
                _ => {}
            }
        }

        // Decimal digits
        while !self.is_at_end() && matches!(self.peek(), Some(b'0'..=b'9' | b'_')) {
            self.advance();
        }

        // Fractional part
        if self.peek() == Some(b'.') && matches!(self.peek_at(1), Some(b'0'..=b'9')) {
            self.advance(); // consume `.`
            while !self.is_at_end() && matches!(self.peek(), Some(b'0'..=b'9' | b'_')) {
                self.advance();
            }
        }

        TokenKind::Number(Self::strip_underscores(&self.source[start..self.pos]))
    }

    /// Strip underscore separators from a number literal.
    /// `1_000` becomes `1000`, `0xFF_FF` becomes `0xFFFF`.
    fn strip_underscores(raw: &str) -> String {
        if raw.contains('_') {
            raw.chars().filter(|&c| c != '_').collect()
        } else {
            raw.to_string()
        }
    }

    fn scan_identifier(&mut self, start: usize) -> TokenKind {
        while !self.is_at_end() && self.peek_is_ident_char() {
            self.advance();
        }
        let word = &self.source[start..self.pos];
        token::lookup_keyword(word).unwrap_or_else(|| TokenKind::Identifier(word.to_string()))
    }

    /// An identifier starting with a Unicode character can have an ASCII suffix.
    /// This handles emoji, unicode symbols, and non-Latin text in JSX content.
    fn scan_unicode_text(&mut self, start: usize) -> TokenKind {
        while !self.is_at_end()
            && (self.bytes[self.pos] >= UTF8_MULTIBYTE_FLAG || self.peek_is_ident_char())
        {
            self.advance();
        }
        let text = &self.source[start..self.pos];
        TokenKind::Identifier(text.to_string())
    }

    // -- Extracted helpers --

    /// Consume a `/* ... */` block comment, supporting nesting.
    /// Assumes the lexer is positioned at the opening `/`.
    fn consume_block_comment(&mut self) {
        self.advance(); // /
        self.advance(); // *
        let mut depth = 1;
        while !self.is_at_end() && depth > 0 {
            if self.peek() == Some(b'*') && self.peek_at(1) == Some(b'/') {
                self.advance();
                self.advance();
                depth -= 1;
            } else if self.peek() == Some(b'/') && self.peek_at(1) == Some(b'*') {
                self.advance();
                self.advance();
                depth += 1;
            } else {
                self.advance();
            }
        }
    }

    /// Process a common escape sequence byte, returning the unescaped char.
    /// Returns `None` for context-specific escapes (e.g. `"`, `` ` ``, `$`),
    /// which must be handled at the call site.
    fn process_escape(&mut self, escaped: u8) -> Option<char> {
        match escaped {
            b'n' => Some('\n'),
            b't' => Some('\t'),
            b'r' => Some('\r'),
            b'\\' => Some('\\'),
            b'0' => Some('\0'),
            b'u' => self.process_unicode_escape(),
            _ => None,
        }
    }

    /// Process a `\uXXXX` or `\u{XXXX}` unicode escape sequence.
    /// The `u` has already been consumed. Returns `None` if the sequence is invalid.
    fn process_unicode_escape(&mut self) -> Option<char> {
        if self.peek() == Some(b'{') {
            // \u{XXXX} braced form — 1 to 6 hex digits
            self.advance(); // consume '{'
            let start = self.pos;
            while !self.is_at_end() && self.peek() != Some(b'}') {
                self.advance();
            }
            let hex = &self.source[start..self.pos];
            if !self.is_at_end() {
                self.advance(); // consume '}'
            }
            u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
        } else {
            // \uXXXX fixed 4-digit form
            let start = self.pos;
            for _ in 0..4 {
                if !self.peek()?.is_ascii_hexdigit() {
                    return None;
                }
                self.advance();
            }
            let hex = &self.source[start..self.pos];
            u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
        }
    }

    /// Consume UTF-8 continuation bytes starting from a position where the lead
    /// byte has already been advanced past. Returns the full character as a `&str`.
    fn consume_utf8_continuation_bytes(&mut self, start_pos: usize) -> &str {
        while !self.is_at_end()
            && self.bytes[self.pos] >= UTF8_MULTIBYTE_FLAG
            && self.bytes[self.pos] < UTF8_LEAD_BYTE_MIN
        {
            self.advance();
        }
        &self.source[start_pos..self.pos]
    }

    // -- Low-level helpers --

    fn skip_whitespace_and_comments(&mut self) {
        loop {
            match self.peek() {
                Some(b' ' | b'\t' | b'\r' | b'\n') => {
                    self.advance();
                }
                // Line comment
                Some(b'/') if self.peek_at(1) == Some(b'/') => {
                    while !self.is_at_end() && self.peek() != Some(b'\n') {
                        self.advance();
                    }
                }
                // Block comment
                Some(b'/') if self.peek_at(1) == Some(b'*') => {
                    self.consume_block_comment();
                }
                _ => break,
            }
        }
    }

    fn is_at_end(&self) -> bool {
        self.pos >= self.bytes.len()
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<u8> {
        self.bytes.get(self.pos + offset).copied()
    }

    fn peek_is_ident_char(&self) -> bool {
        matches!(
            self.peek(),
            Some(b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_' | b'$')
        )
    }

    fn advance(&mut self) -> u8 {
        let ch = self.bytes[self.pos];
        self.pos += 1;
        if ch == b'\n' {
            self.line += 1;
            self.column = 1;
        } else {
            self.column += 1;
        }
        ch
    }

    fn position(&self) -> Span {
        Span::new(self.pos, self.pos, self.line, self.column)
    }

    fn make_token(&self, kind: TokenKind, mut start: Span) -> Token {
        // Capture the position before scanning: multi-line tokens can finish
        // on a different line, and rescanning the prefix is quadratic.
        start.end = self.pos;
        Token::new(kind, start)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use token::{BannedKeyword, TemplatePart, TokenKind};

    fn lex(input: &str) -> Vec<TokenKind> {
        Lexer::new(input)
            .tokenize()
            .into_iter()
            .map(|t| t.kind)
            .collect()
    }

    #[test]
    fn raw_identifiers_bypass_keywords_and_contextual_syntax() {
        assert_eq!(
            lex("r#class r#use r#λ r#_"),
            vec![
                TokenKind::Identifier("r#class".into()),
                TokenKind::Identifier("r#use".into()),
                TokenKind::Identifier("r#λ".into()),
                TokenKind::Identifier("r#_".into()),
                TokenKind::Eof,
            ],
        );
    }

    #[test]
    fn attribute_start_requires_adjacent_delimiters() {
        assert_eq!(
            lex("#[x] # ["),
            vec![
                TokenKind::AttributeStart,
                TokenKind::Identifier("x".into()),
                TokenKind::RightBracket,
                TokenKind::Identifier("#".into()),
                TokenKind::LeftBracket,
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn token_spans_preserve_byte_columns_across_multiline_tokens() {
        let source = "  α /* a\n nested /* b */ c */\n`hello\nworld` 42\n";
        for tokens in [
            Lexer::new(source).tokenize(),
            Lexer::new(source).tokenize_with_trivia(),
        ] {
            for token in tokens {
                let prefix = &source[..token.span.start];
                let line = 1 + prefix.bytes().filter(|&b| b == b'\n').count();
                let column = prefix
                    .rfind('\n')
                    .map_or(prefix.len() + 1, |i| prefix.len() - i);
                assert_eq!(
                    token.span,
                    Span::new(token.span.start, token.span.end, line, column),
                    "{:?}",
                    token.kind
                );
            }
        }
    }

    #[test]
    fn empty_input() {
        assert_eq!(lex(""), vec![TokenKind::Eof]);
    }

    #[test]
    fn single_char_tokens() {
        assert_eq!(
            lex("( ) { } [ ] , ; : ?"),
            vec![
                TokenKind::LeftParen,
                TokenKind::RightParen,
                TokenKind::LeftBrace,
                TokenKind::RightBrace,
                TokenKind::LeftBracket,
                TokenKind::RightBracket,
                TokenKind::Comma,
                TokenKind::Semicolon,
                TokenKind::Colon,
                TokenKind::Question,
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn operators() {
        assert_eq!(
            lex("|> -> == != <= >= && || !"),
            vec![
                TokenKind::Pipe,
                TokenKind::ThinArrow,
                TokenKind::EqualEqual,
                TokenKind::BangEqual,
                TokenKind::LessEqual,
                TokenKind::GreaterEqual,
                TokenKind::AmpAmp,
                TokenKind::PipePipe,
                TokenKind::Bang,
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn arithmetic() {
        assert_eq!(
            lex("+ - * / %"),
            vec![
                TokenKind::Plus,
                TokenKind::Minus,
                TokenKind::Star,
                TokenKind::Slash,
                TokenKind::Percent,
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn dot_and_dotdot() {
        assert_eq!(
            lex(". .."),
            vec![TokenKind::Dot, TokenKind::DotDot, TokenKind::Eof]
        );
    }

    #[test]
    fn dot_dot_dot() {
        assert_eq!(lex("..."), vec![TokenKind::DotDotDot, TokenKind::Eof]);
        assert_eq!(
            lex(".. ."),
            vec![TokenKind::DotDot, TokenKind::Dot, TokenKind::Eof]
        );
    }

    #[test]
    fn underscore_standalone_vs_identifier() {
        assert_eq!(
            lex("_ _name"),
            vec![
                TokenKind::Underscore,
                TokenKind::Identifier("_name".to_string()),
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn keywords() {
        assert_eq!(
            lex("const let fn export import match type struct enum opaque"),
            vec![
                TokenKind::Const,
                TokenKind::Let,
                TokenKind::Fn,
                TokenKind::Export,
                TokenKind::Import,
                TokenKind::Match,
                TokenKind::Type,
                TokenKind::Struct,
                TokenKind::Enum,
                TokenKind::Opaque,
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn builtins() {
        assert_eq!(
            lex("Ok Err Some None true false null"),
            vec![
                TokenKind::Identifier("Ok".to_string()),
                TokenKind::Identifier("Err".to_string()),
                TokenKind::Identifier("Some".to_string()),
                TokenKind::Identifier("None".to_string()),
                TokenKind::Bool(true),
                TokenKind::Bool(false),
                TokenKind::Null,
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn todo_and_unreachable() {
        assert_eq!(
            lex("todo unreachable"),
            vec![TokenKind::Todo, TokenKind::Unreachable, TokenKind::Eof,]
        );
    }

    #[test]
    fn banned_keywords() {
        let tokens = lex("class throw undefined any as function return");
        assert_eq!(
            tokens,
            vec![
                TokenKind::Banned(BannedKeyword::Class),
                TokenKind::Throw,
                TokenKind::Banned(BannedKeyword::Undefined),
                TokenKind::Banned(BannedKeyword::Any),
                TokenKind::Banned(BannedKeyword::As),
                TokenKind::Banned(BannedKeyword::Function),
                TokenKind::Banned(BannedKeyword::Return),
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn vertical_bar() {
        assert_eq!(
            lex("| || |>"),
            vec![
                TokenKind::VerticalBar,
                TokenKind::PipePipe,
                TokenKind::Pipe,
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn numbers() {
        assert_eq!(
            lex("42 3.14 0xFF 0b1010 0o77 1_000"),
            vec![
                TokenKind::Number("42".to_string()),
                TokenKind::Number("3.14".to_string()),
                TokenKind::Number("0xFF".to_string()),
                TokenKind::Number("0b1010".to_string()),
                TokenKind::Number("0o77".to_string()),
                TokenKind::Number("1000".to_string()),
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn number_underscore_separators() {
        // Underscores are stripped from the token value
        assert_eq!(
            lex("1_000_000 3.141_592 0xFF_FF 0b1010_0101 0o77_77"),
            vec![
                TokenKind::Number("1000000".to_string()),
                TokenKind::Number("3.141592".to_string()),
                TokenKind::Number("0xFFFF".to_string()),
                TokenKind::Number("0b10100101".to_string()),
                TokenKind::Number("0o7777".to_string()),
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn number_without_underscores_unchanged() {
        assert_eq!(
            lex("42"),
            vec![TokenKind::Number("42".to_string()), TokenKind::Eof]
        );
    }

    #[test]
    fn string_literal() {
        assert_eq!(
            lex(r#""hello world""#),
            vec![TokenKind::String("hello world".to_string()), TokenKind::Eof,]
        );
    }

    #[test]
    fn string_escape_sequences() {
        assert_eq!(
            lex(r#""hello\nworld""#),
            vec![
                TokenKind::String("hello\nworld".to_string()),
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn invalid_escape_cannot_split_a_utf8_scalar() {
        let tokens = lex(r#""\u123λ" 42"#);
        assert_eq!(tokens[1], TokenKind::Number("42".into()));
    }

    #[test]
    fn template_literal_no_interpolation() {
        let tokens = lex("`hello world`");
        assert_eq!(
            tokens,
            vec![
                TokenKind::TemplateLiteral(vec![TemplatePart::Raw("hello world".to_string())]),
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn template_literal_with_interpolation() {
        let tokens = lex("`hello ${name}`");
        assert_eq!(tokens.len(), 2); // TemplateLiteral + Eof
        match &tokens[0] {
            TokenKind::TemplateLiteral(parts) => {
                assert_eq!(parts.len(), 2);
                assert_eq!(parts[0], TemplatePart::Raw("hello ".to_string()));
                match &parts[1] {
                    TemplatePart::Interpolation(toks) => {
                        assert_eq!(toks.len(), 1);
                        assert_eq!(toks[0].kind, TokenKind::Identifier("name".to_string()));
                    }
                    _ => panic!("expected interpolation"),
                }
            }
            _ => panic!("expected template literal"),
        }
    }

    #[test]
    fn line_comments_skipped() {
        assert_eq!(
            lex("let // this is a comment\nx"),
            vec![
                TokenKind::Let,
                TokenKind::Identifier("x".to_string()),
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn block_comments_skipped() {
        assert_eq!(
            lex("let /* block */ x"),
            vec![
                TokenKind::Let,
                TokenKind::Identifier("x".to_string()),
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn nested_block_comments() {
        assert_eq!(
            lex("let /* outer /* inner */ still comment */ x"),
            vec![
                TokenKind::Let,
                TokenKind::Identifier("x".to_string()),
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn span_tracking() {
        let tokens = Lexer::new("const x = 42").tokenize();
        // "const" starts at line 1, column 1
        assert_eq!(tokens[0].span.line, 1);
        assert_eq!(tokens[0].span.column, 1);
        assert_eq!(tokens[0].span.start, 0);
        assert_eq!(tokens[0].span.end, 5);
    }

    #[test]
    fn multiline_span_tracking() {
        let tokens = Lexer::new("const x\nconst y").tokenize();
        // Second "const" should be line 2, column 1
        assert_eq!(tokens[2].span.line, 2);
        assert_eq!(tokens[2].span.column, 1);
    }

    #[test]
    fn pipe_expression() {
        assert_eq!(
            lex("x |> f(y, _)"),
            vec![
                TokenKind::Identifier("x".to_string()),
                TokenKind::Pipe,
                TokenKind::Identifier("f".to_string()),
                TokenKind::LeftParen,
                TokenKind::Identifier("y".to_string()),
                TokenKind::Comma,
                TokenKind::Underscore,
                TokenKind::RightParen,
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn match_expression_tokens() {
        assert_eq!(
            lex("match x { Ok(v) -> v }"),
            vec![
                TokenKind::Match,
                TokenKind::Identifier("x".to_string()),
                TokenKind::LeftBrace,
                TokenKind::Identifier("Ok".to_string()),
                TokenKind::LeftParen,
                TokenKind::Identifier("v".to_string()),
                TokenKind::RightParen,
                TokenKind::ThinArrow,
                TokenKind::Identifier("v".to_string()),
                TokenKind::RightBrace,
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn question_operator() {
        assert_eq!(
            lex("fetchUser(id)?"),
            vec![
                TokenKind::Identifier("fetchUser".to_string()),
                TokenKind::LeftParen,
                TokenKind::Identifier("id".to_string()),
                TokenKind::RightParen,
                TokenKind::Question,
                TokenKind::Eof,
            ]
        );
    }
}
