use std::path::Path;

use anyhow::{Context, Result, bail};
use floe_core::lexer::{
    Lexer,
    token::{Token, TokenKind as K},
};
use floe_core::parser::Parser;

use crate::{ensure_fl_files_found, fixes, read_fl_file};

pub(super) fn run(path: &Path, dry_run: bool) -> Result<()> {
    // Parse the entire selection before replacing even the first file.
    let mut plans = Vec::new();
    for file in ensure_fl_files_found(path, false)? {
        let source = read_fl_file(&file)?;
        let upgraded = convert(&source).with_context(|| file.display().to_string())?;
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

// Work on token spans, not text matches: strings, comments, field names,
// trait implementations and extension imports must survive byte-for-byte.
fn convert(source: &str) -> Result<String> {
    let tokens = Lexer::new(source).tokenize();
    let mut edits = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        let token = &tokens[i];
        let next = tokens.get(i + 1).map(|t| &t.kind);
        match &token.kind {
            K::LeftBrace | K::LeftParen | K::LeftBracket => {
                i = after_group(&tokens, i)?;
                continue;
            }
            K::Struct | K::Enum if matches!(next, Some(K::Identifier(_))) => {
                bail!("found a new declaration; only pass unmodified 0.35 sources to --from-035");
            }
            K::For
                if !matches!(i.checked_sub(2).map(|n| &tokens[n].kind), Some(K::Impl))
                    && !matches!(i.checked_sub(1).map(|n| &tokens[n].kind), Some(K::Dot)) =>
            {
                edits.push((token.span.start, token.span.end, "impl"));
            }
            K::Identifier(word)
                if word == "typealias" && matches!(next, Some(K::Identifier(_))) =>
            {
                edits.push((token.span.start, token.span.end, "type"));
            }
            K::Type if matches!(next, Some(K::Identifier(_))) => {
                i = convert_type(source, &tokens, i, &mut edits)?;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    let mut result = String::with_capacity(source.len());
    let mut cursor = 0;
    for (start, end, text) in edits {
        result.push_str(&source[cursor..start]);
        result.push_str(text);
        cursor = end;
    }
    result.push_str(&source[cursor..]);
    if let Err(errors) = Parser::new(&result).parse_program() {
        for error in errors {
            eprintln!("{error}");
        }
        bail!("migration did not parse; no files changed");
    }
    Ok(result)
}

type Edit = (usize, usize, &'static str);

fn convert_type(source: &str, tokens: &[Token], i: usize, edits: &mut Vec<Edit>) -> Result<usize> {
    let token = &tokens[i];
    let mut eq = i + 2;
    if matches!(tokens.get(eq).map(|t| &t.kind), Some(K::LessThan)) {
        while eq < tokens.len() && tokens[eq].kind != K::GreaterThan {
            eq += 1;
        }
        eq += 1;
    }
    if !matches!(tokens.get(eq).map(|t| &t.kind), Some(K::Equal)) {
        return Ok(i + 1);
    }
    let equal = tokens[eq].span;
    let rhs = eq + 1;
    if tokens[rhs].kind == K::LeftBrace {
        edits.push((token.span.start, token.span.end, "struct"));
        let end = if source[equal.end..].starts_with(' ') {
            equal.end + 1
        } else {
            equal.end
        };
        edits.push((equal.start, end, ""));
        return after_group(tokens, rhs);
    }
    let is_variant = tokens[rhs].kind.can_bind()
        && match tokens.get(rhs + 1).map(|t| &t.kind) {
            Some(K::VerticalBar) => !matches!(tokens.get(rhs + 2).map(|t| &t.kind), Some(K::Null)),
            Some(K::LeftParen | K::LeftBrace) => true,
            _ => false,
        };
    if tokens[rhs].kind != K::VerticalBar && !is_variant {
        return Ok(rhs);
    }
    edits.push((token.span.start, token.span.end, "enum"));
    edits.push((equal.start, equal.end, "{"));
    let mut i = rhs;
    loop {
        if tokens[i].kind == K::VerticalBar {
            let bar = tokens[i].span;
            let end = bar.end + usize::from(source[bar.end..].starts_with(' '));
            edits.push((bar.start, end, ""));
            i += 1;
        }
        if !tokens[i].kind.can_bind() {
            bail!("expected a variant at line {}", tokens[i].span.line);
        }
        i += 1;
        if matches!(tokens[i].kind, K::LeftParen | K::LeftBrace) {
            i = after_group(&tokens, i)?;
        }
        let end = tokens[i - 1].span.end;
        if tokens[i].kind != K::VerticalBar {
            edits.push((end, end, " }"));
            return Ok(i);
        }
        edits.push((end, end, ","));
    }
}

fn after_group(tokens: &[Token], start: usize) -> Result<usize> {
    let mut depth = 0;
    for (index, token) in tokens.iter().enumerate().skip(start) {
        match token.kind {
            K::LeftParen | K::LeftBrace | K::LeftBracket => depth += 1,
            K::RightParen | K::RightBrace | K::RightBracket => {
                depth -= 1;
                if depth == 0 {
                    return Ok(index + 1);
                }
            }
            _ => {}
        }
    }
    bail!("unclosed delimiter on line {}", tokens[start].span.line)
}

#[cfg(test)]
mod tests {
    use super::{convert, run};

    #[test]
    fn preserves_payloads_comments_imports_and_trait_implementations() {
        let source = r#"import { for User } from "./ext"
typealias Input = { name: string }
export type User = { name: string }
opaque type Id = Id(string)
type Event<T> = | First(T) // note
    | Last { value: number | null }
for User { fn text(self): string { "for User" } }
impl Display for User"#;
        assert_eq!(
            convert(source).unwrap(),
            r#"import { for User } from "./ext"
type Input = { name: string }
export struct User { name: string }
opaque enum Id { Id(string) }
enum Event<T> { First(T), // note
    Last { value: number | null } }
impl User { fn text(self): string { "for User" } }
impl Display for User"#
        );
    }

    #[test]
    fn preview_and_invalid_batches_do_not_write() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.fl");
        let src = "type Row = { id: number }";
        std::fs::write(&file, src).unwrap();
        run(dir.path(), true).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), src);
        std::fs::write(dir.path().join("b.fl"), "type Bad = | Broken(").unwrap();
        assert!(run(dir.path(), false).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), src);
        run(&file, false).unwrap();
        assert_eq!(
            std::fs::read_to_string(file).unwrap(),
            "struct Row { id: number }"
        );
    }
}
