use std::path::Path;

use anyhow::{Context, Result, bail};
use tangi_core::lexer::{
    Lexer,
    token::{TemplatePart, Token, TokenKind as K},
};
use tangi_core::parser::Parser;

use crate::{ensure_fl_files_found, fixes, read_fl_file};

pub(super) fn run(path: &Path, dry_run: bool, accept_identity_equality: bool) -> Result<()> {
    // Validate the entire selection before publishing any replacements.
    let mut plans = Vec::new();
    for file in ensure_fl_files_found(path, false)? {
        let source = read_fl_file(&file)?;
        let upgraded = convert_reviewed(&source, accept_identity_equality)
            .with_context(|| file.display().to_string())?;
        if source != upgraded {
            plans.push((file, source, upgraded));
        }
    }
    for (file, source, upgraded) in plans {
        if dry_run {
            println!("--- {}\n{upgraded}", file.display());
        } else {
            fixes::replace(&file, &source, &upgraded)?;
            println!("Migrated {}", file.display());
        }
    }
    Ok(())
}

#[cfg(test)]
fn convert(source: &str) -> Result<String> {
    convert_reviewed(source, false)
}

// Interpolation tokens retain source spans; visit each expression separately so
// delimiters cannot pair across template boundaries and raw text stays opaque.
fn visit_token_streams<'a>(
    tokens: &'a [Token],
    visit: &mut impl FnMut(&'a [Token]) -> Result<()>,
) -> Result<()> {
    visit(tokens)?;
    for token in tokens {
        if let K::TemplateLiteral(parts) = &token.kind {
            for part in parts {
                if let TemplatePart::Interpolation(tokens) = part {
                    visit_token_streams(tokens, visit)?;
                }
            }
        }
    }
    Ok(())
}

pub(super) fn convert_reviewed(source: &str, accept_identity_equality: bool) -> Result<String> {
    let tokens = Lexer::new(source).tokenize();
    let mut edits = Vec::new();
    visit_token_streams(&tokens, &mut |tokens| {
        for (i, token) in tokens.iter().enumerate() {
            if !accept_identity_equality && matches!(token.kind, K::EqualEqual | K::BangEqual) {
                bail!(
                    "equality on line {} requires review before migration: 0.50 uses identity for objects and arrays; preserve structural comparisons with explicit Eq/.eq(...), Array.eq, Map.eq or Set.eq, including runtime checks and properties; after reviewing all comparisons, pass --accept-identity-equality; no files changed",
                    token.span.line
                );
            }
            if token.kind != K::Opaque {
                continue;
            }
            let mut declaration = i + 1;
            if tokens.get(declaration).is_some_and(|t| t.kind == K::Export) {
                declaration += 1;
            }
            let Some(kind) = tokens.get(declaration) else {
                continue;
            };
            if !matches!(kind.kind, K::Type | K::Struct | K::Enum) {
                continue;
            }
            let insertion = if i > 0 && tokens[i - 1].kind == K::Export {
                tokens[i - 1].span.start
            } else {
                token.span.start
            };
            edits.push((insertion, insertion, "#[opaque] ".to_string()));
            // Remove only the keyword, retaining intervening comments and trivia.
            let end = token.span.end + usize::from(source[token.span.end..].starts_with(' '));
            edits.push((token.span.start, end, String::new()));
            if kind.kind == K::Type {
                edits.push((kind.span.start, kind.span.end, "brand".to_string()));
            }
        }
        Ok(())
    })?;
    edits.sort_by_key(|edit| (edit.0, edit.1));
    let mut result = source.to_string();
    for (start, end, text) in edits.into_iter().rev() {
        result.replace_range(start..end, &text);
    }
    migrate_spreads(&mut result)?;
    Parser::new(&result).parse_program().map_err(|errors| {
        anyhow::anyhow!("migration did not parse; no files changed: {errors:?}")
    })?;
    Ok(result)
}

fn migrate_spreads(source: &mut String) -> Result<()> {
    // Innermost updates first, so nested replacements never invalidate spans.
    loop {
        let tokens = Lexer::new(source).tokenize();
        let mut update = None;
        visit_token_streams(&tokens, &mut |tokens| {
            let mut stack = Vec::new();
            for (i, token) in tokens.iter().enumerate() {
                match token.kind {
                    K::LeftBrace | K::LeftParen | K::LeftBracket => stack.push(i),
                    K::RightBrace | K::RightParen | K::RightBracket => {
                        stack.pop();
                    }
                    // Array rest patterns and range bounds keep their two dots.
                    K::DotDot
                        if i > 0
                            && matches!(
                                tokens[i - 1].kind,
                                K::Comma | K::LeftBrace | K::LeftParen
                            ) =>
                    {
                        if let Some(&open) = stack.last()
                            && matches!(tokens[open].kind, K::LeftBrace | K::LeftParen)
                        {
                            update = Some((tokens, open, i));
                        }
                    }
                    _ => {}
                }
            }
            Ok(())
        })?;
        let Some((tokens, open, dot)) = update else {
            return Ok(());
        };
        let mut depth = 0;
        let mut close = None;
        let mut separator = None;
        for (i, token) in tokens.iter().enumerate().skip(open + 1) {
            match token.kind {
                K::LeftBrace | K::LeftParen | K::LeftBracket => depth += 1,
                K::RightBrace | K::RightParen | K::RightBracket if depth > 0 => depth -= 1,
                K::RightBrace | K::RightParen if depth == 0 => {
                    close = Some(i);
                    break;
                }
                K::Comma if depth == 0 && i < dot => separator = Some(i),
                K::Comma
                    if depth == 0
                        && i > dot
                        && tokens
                            .get(i + 1)
                            .is_some_and(|t| !matches!(t.kind, K::RightBrace | K::RightParen)) =>
                {
                    bail!(
                        "legacy spread must be last on line {}; no files changed",
                        tokens[dot].span.line
                    );
                }
                _ => {}
            }
        }
        let close = close.context("unclosed legacy record update; no files changed")?;
        let start = tokens[open].span.end;
        let end = tokens[close].span.start;
        let trailing_comma = tokens[close - 1].kind == K::Comma;
        let base_end = if trailing_comma {
            tokens[close - 1].span.start
        } else {
            end
        };
        let base = &source[tokens[dot].span.end..base_end];
        let trailing = if trailing_comma {
            &source[tokens[close - 1].span.end..end]
        } else {
            ""
        };
        let trivia_start = separator.map_or(start, |i| tokens[i].span.end);
        let trivia = &source[trivia_start..tokens[dot].span.start];
        let replacement = if let Some(separator) = separator {
            // Legacy code evaluated the base first, then explicit overrides.
            let fields = &source[start..tokens[separator].span.start];
            format!("{trivia}...{base}\n, {fields} {trailing}")
        } else {
            format!("{trivia}...{base} {trailing}")
        };
        source.replace_range(start..end, &replacement);
        if tokens[open].kind == K::LeftParen {
            source.replace_range(tokens[open].span.start..tokens[open].span.end, "{");
            let close = start + replacement.len();
            source.replace_range(close..close + 1, "}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{convert, run};
    use tangi_core::lexer::{Lexer, token::TokenKind as K};

    #[test]
    fn migrating_updates_preserves_array_rest_and_range_patterns() {
        let source = "struct Row { n: number }\nfn set(r: Row): Row { Row { n: 1, ..r } }\nfn head(xs: Array<number>): number { match xs { [first, ..rest] -> first, [] -> 0 } }\nfn within(n: number): boolean { match n { 1..10 -> true, _ -> false } }";
        let result = convert(source).unwrap();
        assert!(result.contains("...r"));
        assert!(result.contains("[first, ..rest]") && result.contains("1..10"));
    }

    #[test]
    fn explicitly_reviewed_comparisons_are_preserved() {
        let source = "opaque type Id = string\nfn same(a: number, b: number): bool { a == b }";
        let result = super::convert_reviewed(source, true).unwrap();
        assert!(result.starts_with("#[opaque] brand Id"));
        assert!(result.ends_with("{ a == b }"));
    }

    #[test]
    fn parenthesized_updates_become_braces_and_keep_trailing_comments() {
        let result = convert("struct Row { value: number }\nfn change(row: Row): Row { Row(value: 2, ..row, /* keep */) }").unwrap();
        assert!(result.contains("Row{ ...row"));
        assert!(result.contains("/* keep */"));
        assert!(result.find("...row").unwrap() < result.find("value: 2").unwrap());
    }

    #[test]
    fn opacity_precedes_visibility_and_preserves_comments_and_strings() {
        let source = "export opaque type Id = string\nopaque export struct Row { id: Id }\nopaque enum State { Ready }\nconst text = \"opaque type .. ==\"\n// opaque type X = number";
        let result = convert(source).unwrap();
        assert!(
            result.starts_with("#[opaque] export brand Id = string\n#[opaque] export struct Row")
        );
        assert!(result.contains("#[opaque] enum State"));
        assert!(result.contains("\"opaque type .. ==\""));
        assert!(result.ends_with("// opaque type X = number"));
    }

    #[test]
    fn nested_updates_evaluate_bases_before_explicit_overrides() {
        let source = "struct Row { value: number }\nfn change(row: Row): Row { Row { value: side(), ..Row { value: inner(), ..row } } }";
        let result = convert(source).unwrap();
        assert!(
            !Lexer::new(&result)
                .tokenize()
                .iter()
                .any(|token| token.kind == K::DotDot)
        );
        assert!(result.find("...row").unwrap() < result.find("value: inner()").unwrap());
        assert!(result.find("...Row").unwrap() < result.find("value: side()").unwrap());
        assert_eq!(convert(&result).unwrap(), result);
    }

    #[test]
    fn equality_review_is_required_in_properties_and_runtime_checks() {
        for source in [
            "fn same(a: number, b: number): bool { a == b }",
            "property \"same\" { [1] != [2] }",
        ] {
            let error = convert(source).unwrap_err().to_string();
            assert!(error.contains("requires review"));
            assert!(error.contains(".eq(...)"));
        }
    }

    #[test]
    fn template_comparisons_require_review_at_every_depth() {
        for expression in [
            "`same: ${a == b}`",
            "`same: ${a != b}`",
            "`outer: ${`same: ${a == b}`}`",
            "`outer: ${`same: ${a != b}`}`",
        ] {
            let source = format!("fn same(a: number, b: number): string {{ {expression} }}");
            let error = convert(&source).unwrap_err().to_string();
            assert!(error.contains("requires review"), "{error}");
            assert_eq!(super::convert_reviewed(&source, true).unwrap(), source);
        }
    }

    #[test]
    fn template_update_migration_preserves_literal_text_and_nested_expressions() {
        let source = "struct Row { value: number }\nfn show(row: Row): string { `literal == != .. opaque type ${Row(value: 2, ..row, /* keep */)} nested ${`raw .. ${Row { value: 3, ..Row { value: 4, ..row } }}`} end` }";
        let result = convert(source).unwrap();
        assert!(result.contains("`literal == != .. opaque type ${Row{ ...row"));
        assert!(result.contains("/* keep */"));
        assert!(result.contains("nested ${`raw .. ${Row {"));
        assert!(result.ends_with("}`} end` }"));
        assert!(result.find("...row").unwrap() < result.find("value: 2").unwrap());
        let nested = &result[result.find("nested ${").unwrap()..];
        assert!(nested.find("...row").unwrap() < nested.find("value: 4").unwrap());
        assert!(nested.find("value: 4").unwrap() < nested.find("value: 3").unwrap());
        assert_eq!(convert(&result).unwrap(), result);
    }

    #[test]
    fn template_literal_segments_are_not_migrated() {
        let source = r#"const text = `same: == != Row(value: 1, ..row) opaque type \${a == b} ${"== != .."} ${`literal == != ..`}`"#;
        assert_eq!(convert(source).unwrap(), source);
    }

    #[test]
    fn template_updates_still_require_the_legacy_base_last() {
        for expression in [
            "`${Row { ..row, value: 2 }}`",
            "`${`nested ${Row { ..row, value: 2 }}`}`",
        ] {
            let source = format!(
                "struct Row {{ value: number }}\nfn show(row: Row): string {{ {expression} }}"
            );
            let error = convert(&source).unwrap_err().to_string();
            assert!(
                error.contains("legacy spread must be last on line 2"),
                "{error}"
            );
        }
    }

    #[test]
    fn unsafe_batch_and_preview_never_change_files() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("a.tg");
        let source = "opaque type Id = string";
        std::fs::write(&first, source).unwrap();
        run(&first, true, false).unwrap();
        assert_eq!(std::fs::read_to_string(&first).unwrap(), source);
        std::fs::write(dir.path().join("b.tg"), "fn same(): bool { [1] == [1] }").unwrap();
        assert!(run(dir.path(), false, false).is_err());
        assert_eq!(std::fs::read_to_string(&first).unwrap(), source);
        run(dir.path(), false, true).unwrap();
        assert_eq!(
            std::fs::read_to_string(&first).unwrap(),
            "#[opaque] brand Id = string"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("b.tg")).unwrap(),
            "fn same(): bool { [1] == [1] }"
        );
    }
}
