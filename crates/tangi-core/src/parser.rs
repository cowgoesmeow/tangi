pub mod ast;

#[cfg(test)]
mod tests;

use crate::cst::{CstError, CstParser, Parse as CstParse};
use crate::lexer::Lexer;
use crate::lexer::span::Span;
use crate::lower::lower_program_lossy;
use crate::parse::ModuleExtra;
use ast::Program;
#[cfg(test)]
#[allow(clippy::wildcard_imports)]
use ast::*;

pub use crate::cst::CstErrorKind as ParseErrorKind;

/// A parse error with location and message.
#[derive(Debug, Clone, PartialEq)]
pub struct ParseError {
    pub message: String,
    pub span: Span,
    pub kind: ParseErrorKind,
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}:{}: {}",
            self.span.line, self.span.column, self.message
        )
    }
}

/// The Tangi parser. Parses source code into an AST via the CST pipeline.
///
/// This is a thin wrapper around the CST parser + lowerer. All parsing goes
/// through the lossless CST and is then lowered to the typed AST.
pub struct Parser;

impl Parser {
    /// Create a parser handle. This is a convenience method that mirrors the
    /// old API: `Parser::new(source).parse_program()`.
    #[allow(clippy::new_ret_no_self)]
    pub fn new(source: &str) -> ParserHandle<'_> {
        ParserHandle { source }
    }

    /// Parse a complete program using the CST pipeline (lexer -> CST -> lower -> AST).
    pub fn parse(source: &str) -> Result<Program, Vec<ParseError>> {
        let _parse = crate::timings::PARSE.start();
        let (program, errors) = Self::parse_lossy(source);
        if errors.is_empty() {
            Ok(program)
        } else {
            Err(errors)
        }
    }

    /// Parse a complete module, returning the AST alongside the parse-time
    /// side channel ([`ModuleExtra`]) that records comments, doc comments, and
    /// empty line positions. Consumers that don't need the side channel can
    /// use [`Parser::parse`] instead — it skips the `ModuleExtra` construction
    /// pass, which matters for compiler hot paths that discard the extras.
    pub fn parse_module(source: &str) -> Result<(Program, ModuleExtra), Vec<ParseError>> {
        let (program, extra, errors) = Self::parse_lossy_module(source);
        if errors.is_empty() {
            Ok((program, extra))
        } else {
            Err(errors)
        }
    }

    /// Keep a recovery tree for editor queries, reporting both CST diagnostics
    /// and independent diagnostics from syntax parsed during lowering.
    pub fn parse_lossy(source: &str) -> (Program, Vec<ParseError>) {
        let cst_parse = lex_and_cst(source);
        lower_cst(cst_parse, source)
    }

    /// Best-effort parse that also returns the [`ModuleExtra`] side channel.
    pub fn parse_lossy_module(source: &str) -> (Program, ModuleExtra, Vec<ParseError>) {
        let (cst_parse, extra) = lex_and_cst_with_extra(source);
        let (program, errors) = lower_cst(cst_parse, source);
        (program, extra, errors)
    }
}

fn lower_cst(cst_parse: CstParse, source: &str) -> (Program, Vec<ParseError>) {
    let (program, lower_errors) = lower_program_lossy(&cst_parse.syntax(), source);
    let mut errors = classify_cst_errors(cst_parse.errors);
    errors.extend(lower_errors);
    errors.sort_by_key(|error| error.span.start);
    (program, errors)
}

fn lex_and_cst(source: &str) -> CstParse {
    let tokens = Lexer::new(source).tokenize_with_trivia();
    CstParser::new(source, tokens).parse()
}

fn lex_and_cst_with_extra(source: &str) -> (CstParse, ModuleExtra) {
    let tokens = Lexer::new(source).tokenize_with_trivia();
    let extra = ModuleExtra::from_tokens(source, &tokens);
    let parse = CstParser::new(source, tokens).parse();
    (parse, extra)
}

fn classify_cst_errors(errors: Vec<CstError>) -> Vec<ParseError> {
    errors
        .into_iter()
        .map(|e| ParseError {
            kind: e.kind,
            message: e.message,
            span: e.span,
        })
        .collect()
}

#[cfg(test)]
mod recovery_tests {
    use super::*;

    #[test]
    fn unfinished_mock_arguments_terminate() {
        for source in ["const x = mock<User>(", "const x = mock<User>(]"] {
            let errors = Parser::parse(source).unwrap_err();
            assert!(
                errors
                    .iter()
                    .any(|error| error.message.contains("RightParen")),
                "{errors:?}"
            );
            for (index, error) in errors.iter().enumerate() {
                assert!(
                    !errors[..index].contains(error),
                    "duplicate diagnostic: {errors:?}"
                );
            }
            assert_eq!(Parser::parse_lossy_module(source).2, errors);
        }
    }

    #[test]
    fn interpolation_and_independent_statement_both_report_errors() {
        let source = "const text = `${1 +}`\nconst broken = (1 +)";
        let errors = Parser::parse(source).unwrap_err();
        assert_eq!(errors.len(), 2, "{errors:?}");
        assert!(
            errors
                .iter()
                .all(|error| error.message.contains("expected expression"))
        );
        assert_eq!(errors[0].span.start, source.find('}').unwrap());
        assert_eq!(errors[1].span.start, source.rfind(')').unwrap());
        assert_eq!(Parser::parse_lossy(source).1, errors);
        assert_eq!(Parser::parse_module(source).unwrap_err(), errors);
        assert_eq!(Parser::parse_lossy_module(source).2, errors);
    }

    #[test]
    fn unowned_delimiter_is_reported_once() {
        let source = "const x = 1 +)\nconst intact = 2";
        let errors = Parser::parse(source).unwrap_err();
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert_eq!(errors[0].span.start, source.find(')').unwrap());
        assert_eq!(Parser::parse_lossy_module(source).2, errors);
    }

    #[test]
    fn nested_recovery_consumes_trivia_after_unowned_delimiter() {
        for prefix in ["fn f()", "test \"broken\""] {
            for trivia in [" ", "\n", " /* comment */ "] {
                let source = format!("{prefix} {{ 1 +){trivia}}}\nconst intact = 2");
                let errors = Parser::parse(&source).unwrap_err();
                assert_eq!(errors.len(), 1, "{source}: {errors:?}");
                assert!(errors[0].message.contains("expected expression"));
                assert_eq!(errors[0].span.start, source.rfind(')').unwrap());
                assert_eq!(Parser::parse_lossy_module(&source).2, errors);
            }
        }
    }

    #[test]
    fn missing_match_arrow_does_not_consume_the_closing_brace() {
        let source = "const broken = match true { true }\nconst intact = 2";
        let errors = Parser::parse(source).unwrap_err();
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].message.contains("pattern -> expression"));
        assert_eq!(errors[0].span.start, source.find('}').unwrap());
        assert_eq!(Parser::parse_lossy_module(source).2, errors);
    }

    #[test]
    fn missing_operands_preserve_delimiters_and_following_declarations() {
        for source in [
            "const broken = 1 +",
            "const broken = (1 +)\nconst intact = 2",
            "const broken = [1 +]\nconst intact = 2",
            "fn broken(): number { 1 + }\nconst intact = 2",
            "const broken = 1 +\nconst intact = 2",
            "const broken = match true { true -> , false -> 2 }\nconst intact = 2",
        ] {
            let errors = Parser::parse(source).unwrap_err();
            assert_eq!(errors.len(), 1, "{source}: {errors:?}");
            assert!(errors[0].message.contains("expected expression"));
            let (program, lossy_errors) = Parser::parse_lossy(source);
            assert_eq!(lossy_errors, errors);
            let (_, _, module_errors) = Parser::parse_lossy_module(source);
            assert_eq!(module_errors, errors);
            if source.contains("const intact") {
                assert!(program.items.iter().any(|item| matches!(
                    &item.kind,
                    ast::ItemKind::Const(decl)
                        if matches!(&decl.binding, ast::ConstBinding::Name(name) if name == "intact")
                )), "{source}: {program:?}");
            }
        }
    }
}

/// Handle returned by `Parser::new(source)` that allows calling `parse_program()`.
/// This preserves the old `Parser::new(source).parse_program()` API.
pub struct ParserHandle<'a> {
    source: &'a str,
}

impl ParserHandle<'_> {
    /// Parse a complete program using the CST pipeline.
    pub fn parse_program(&self) -> Result<Program, Vec<ParseError>> {
        Parser::parse(self.source)
    }
}
