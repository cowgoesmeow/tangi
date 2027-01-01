//! Conservative source corrections shared by the CLI and editor.
use crate::lexer::span::Span;
use crate::parser::ast::{ConstBinding, ItemKind, Program};

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Edit {
    pub start: usize,
    pub end: usize,
    pub expected: String,
    pub replacement: String,
}

#[derive(Debug, Clone)]
pub struct Suggestion {
    pub title: String,
    pub edit: Option<Edit>,
    pub reason: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Spelling {
    Absent,
    Unique(String),
    Ambiguous,
}

/// Require a single-character edit or adjacent transposition; never rank ties.
pub fn spelling<'a>(name: &str, names: impl Iterator<Item = &'a str>) -> Spelling {
    let mut candidate = None;
    for other in names {
        if spelling_candidate(name, other) {
            if candidate
                .as_deref()
                .is_some_and(|previous| previous != other)
            {
                return Spelling::Ambiguous;
            }
            candidate = Some(other.to_owned());
        }
    }
    candidate.map_or(Spelling::Absent, Spelling::Unique)
}

/// Check one candidate without allocating a correction or deciding a tie.
pub(crate) fn spelling_candidate(name: &str, other: &str) -> bool {
    name.chars().nth(2).is_some() && one_edit(name, other)
}

fn one_edit(a: &str, b: &str) -> bool {
    let mut a = a.chars().peekable();
    let mut b = b.chars().peekable();
    while a.peek().is_some() && a.peek() == b.peek() {
        a.next();
        b.next();
    }
    if a.peek().is_none() && b.peek().is_none() {
        return false;
    }
    let left = a.clone().count();
    let right = b.clone().count();
    match left.cmp(&right) {
        std::cmp::Ordering::Equal => {
            let first_a = a.next();
            let first_b = b.next();
            if a.clone().eq(b.clone()) {
                return true;
            }
            return first_a == b.next() && first_b == a.next() && a.eq(b);
        }
        std::cmp::Ordering::Greater => {
            a.next();
        }
        std::cmp::Ordering::Less => {
            b.next();
        }
    }
    a.eq(b)
}

/// Names that can be imported as runtime values, excluding type-only exports.
pub fn value_exports<T>(
    program: &Program<T>,
    imports: &std::collections::HashMap<String, crate::resolve::ResolvedImports>,
) -> Vec<String> {
    let mut names = Vec::new();
    for item in &program.items {
        match &item.kind {
            ItemKind::Function(decl) if decl.exported => names.push(decl.name.clone()),
            ItemKind::Const(decl) if decl.exported => match &decl.binding {
                ConstBinding::Name(name) => names.push(name.clone()),
                ConstBinding::Tuple(fields) => names.extend(fields.iter().cloned()),
                ConstBinding::Object(fields) => {
                    names.extend(fields.iter().map(|f| f.bound_name().to_owned()))
                }
            },
            ItemKind::ReExport(decl) => {
                if let Some(module) = imports.get(&decl.source) {
                    names.extend(
                        decl.specifiers
                            .iter()
                            .filter(|spec| {
                                module
                                    .function_decls
                                    .iter()
                                    .any(|function| function.name == spec.name)
                            })
                            .map(|spec| spec.alias.as_ref().unwrap_or(&spec.name).clone()),
                    );
                }
            }
            _ => {}
        }
    }
    names
}

/// Environment selection decorates the message, not the underlying diagnostic.
/// Preserve the original message for display and identity; normalize only routing.
pub fn diagnostic_message(message: &str) -> &str {
    message
        .strip_prefix('[')
        .and_then(|rest| rest.split_once("] "))
        .map_or(message, |(_, message)| message)
}

pub fn undefined_name<'a>(source: &'a str, span: Span, message: &str) -> Option<&'a str> {
    let name = source.get(span.start..span.end)?;
    let reported = diagnostic_message(message)
        .lines()
        .next()?
        .strip_prefix('`')?
        .strip_suffix("` is not defined")?;
    (reported == name).then_some(name)
}

/// A spelling alternative makes a module-wide import an explicit semantic choice.
pub fn has_spelling_choice(message: &str) -> bool {
    diagnostic_message(message).lines().any(|line| {
        let help = line.strip_prefix("help: ").unwrap_or(line);
        help.starts_with("did you mean `")
            || help == "multiple similarly spelled bindings are in scope; choose the intended value or import explicitly"
    })
}

pub(crate) fn required_contract_field_help(
    name: &str,
    ty: &crate::checker::Type,
) -> Option<String> {
    if crate::checker::type_any_nested(ty, &mut |ty| {
        matches!(
            ty,
            crate::checker::Type::Unknown
                | crate::checker::Type::Error
                | crate::checker::Type::Var(_)
        )
    }) {
        return None;
    }
    let annotation = ty.to_string();
    crate::parser::Parser::new(&format!("struct ContractField {{ {name}: {annotation} }}"))
        .parse_program()
        .ok()?;
    Some(format!("add required field `{name}: {annotation}`"))
}

fn missing_contract_field(source: &str, span: Span, message: &str) -> Option<Suggestion> {
    let field = diagnostic_message(message).lines().find_map(|line| {
        line.strip_prefix("help: add required field `")?
            .strip_suffix('`')
    })?;
    let (name, _) = field.split_once(": ")?;
    let program = crate::parser::Parser::new(source).parse_program().ok()?;
    let item = program
        .items
        .iter()
        .find(|item| item.span.start == span.start && item.span.end >= span.end)?;
    let ItemKind::TypeDecl(declaration) = &item.kind else {
        return None;
    };
    if !matches!(declaration.def, crate::parser::ast::TypeDef::Record(_))
        || declaration
            .def
            .record_fields()
            .any(|field| field.name == name)
    {
        return None;
    }
    let text = source.get(item.span.start..item.span.end)?;
    let tokens = crate::lexer::Lexer::new(text).tokenize();
    let mut significant = tokens.iter().filter(|token| !token.kind.is_trivia()).rev();
    let closing =
        significant.find(|token| token.kind == crate::lexer::token::TokenKind::RightBrace)?;
    let separator = if significant.next().is_some_and(|token| {
        matches!(
            token.kind,
            crate::lexer::token::TokenKind::Comma | crate::lexer::token::TokenKind::LeftBrace
        )
    }) {
        ""
    } else {
        ","
    };
    let offset = item.span.start + closing.span.start;
    let indent = source
        .get(..item.span.start)?
        .rsplit_once('\n')
        .map_or("", |(_, line)| line);
    let indent: String = indent
        .chars()
        .take_while(|character| matches!(character, ' ' | '\t'))
        .collect();
    Some(Suggestion {
        title: format!("Add required `{name}` field"),
        edit: Some(Edit {
            start: offset,
            end: offset,
            expected: String::new(),
            replacement: format!("{separator}\n{indent}    {field},\n{indent}"),
        }),
        reason: None,
    })
}

/// Diagnostic text includes compiler help in the editor. Import candidates must
/// already be resolved to explicit, relative Tangi module specifiers.
pub fn suggest(source: &str, span: Span, message: &str, imports: &[String]) -> Option<Suggestion> {
    if let Some(suggestion) = missing_contract_field(source, span, message) {
        return Some(suggestion);
    }
    let message = diagnostic_message(message);
    let headline = message.lines().next()?;
    if headline.starts_with("public function `")
        && headline.ends_with("` is missing a return annotation")
    {
        return public_return_suggestion(source, span, message);
    }
    let highlighted = source.get(span.start..span.end)?;
    let correction = if undefined_name(source, span, message).is_some() {
        let typo = message.lines().find_map(|line| {
            line.strip_prefix("help: did you mean `")?
                .strip_suffix("`?")
        });
        if message.lines().any(|line| line == "help: multiple similarly spelled bindings are in scope; choose the intended value or import explicitly") {
            return Some(manual("Resolve ambiguous spelling", "Multiple similarly spelled bindings are in scope; an exact exported value does not disambiguate the intended binding."));
        }
        if typo.is_some() && !imports.is_empty() {
            return Some(manual(
                "Choose spelling or import",
                "A similarly spelled local binding and an exact exported value both exist; choose the intended value explicitly.",
            ));
        }
        if let Some(name) = typo {
            Some((
                format!("Replace with `{name}`"),
                span.start,
                span.end,
                name.to_owned(),
            ))
        } else if let [path] = imports {
            if path.contains(['"', '\\', '\n', '\r']) {
                return None;
            }
            Some((
                format!("Import `{highlighted}` from `{path}`"),
                0,
                0,
                format!("import {{ {highlighted} }} from \"{path}\"\n"),
            ))
        } else {
            return Some(manual(
                "Resolve missing identifier",
                "Check the spelling or add an explicit import from the module exporting this value; multiple candidates require a choice.",
            ));
        }
    } else if let Some((_, field)) = headline
        .strip_prefix("type `")
        .and_then(|message| message.strip_suffix('`'))
        .and_then(|message| message.rsplit_once("` has no field `"))
    {
        return field_suggestion(source, span, message, field);
    } else if headline == "if condition must be boolean, found `string`"
        && matches!(highlighted, "\"true\"" | "\"false\"")
    {
        let literal = &highlighted[1..highlighted.len() - 1];
        Some((
            format!("Use boolean `{literal}`"),
            span.start,
            span.end,
            literal.to_owned(),
        ))
    } else if headline.starts_with("`?` can only be used on `Result` or `Option`, found `")
        && !headline.contains("`unknown`")
        && !headline.contains("`any`")
        && !headline.contains("<error>")
        && highlighted.ends_with('?')
    {
        Some((
            "Remove `?` from a plain value".into(),
            span.end - 1,
            span.end,
            String::new(),
        ))
    } else {
        None
    };
    if let Some((title, start, end, replacement)) = correction {
        return Some(Suggestion {
            title,
            edit: Some(Edit {
                start,
                end,
                expected: source.get(start..end)?.into(),
                replacement,
            }),
            reason: None,
        });
    }
    manual_suggestion(headline, message)
}

fn public_return_suggestion(source: &str, span: Span, message: &str) -> Option<Suggestion> {
    let title = "Add public return annotation";
    let Some(ty) = message.lines().find_map(|line| {
        line.strip_prefix("help: add return annotation `")?
            .strip_suffix('`')
    }) else {
        return Some(manual(
            title,
            message
                .lines()
                .find_map(|line| line.strip_prefix("help: "))
                .unwrap_or(
                    "The inferred public signature cannot safely be written as an annotation.",
                ),
        ));
    };
    let head = format!("fn __return(): {ty} ");
    let probe = format!("{head}{{ () }}");
    let parsed = crate::parser::Parser::new(&probe).parse_program().ok()?;
    if !matches!(parsed.items.as_slice(), [item]
        if matches!(&item.kind, ItemKind::Function(function)
            if function.return_type.is_some() && function.body.span.start == head.len()))
    {
        return Some(manual(
            title,
            "The inferred type cannot be represented as a Tangi return annotation.",
        ));
    }
    let program = crate::parser::Parser::new(source).parse_program().ok()?;
    let (decl, start) = program.items.iter().find_map(|item| match &item.kind {
        ItemKind::Function(decl) if item.span.start == span.start => Some((decl, item.span.start)),
        ItemKind::ForBlock(block) => {
            let mut start = block.span.start;
            for decl in &block.functions {
                if decl.body.span.start == span.start {
                    return Some((decl, start));
                }
                start = decl.body.span.end;
            }
            None
        }
        _ => None,
    })?;
    if decl.return_type.is_some() || decl.overload {
        return None;
    }
    let prefix = source.get(start..decl.body.span.start)?;
    use crate::lexer::{Lexer, token::TokenKind};
    let mut lexer = Lexer::new(prefix);
    let mut function = false;
    let mut depth = 0usize;
    let mut angles = 0usize;
    let offset = loop {
        let token = lexer.next_token();
        match token.kind {
            TokenKind::Eof => return None,
            TokenKind::Fn => function = true,
            TokenKind::LessThan if function && depth == 0 => angles += 1,
            TokenKind::GreaterThan if function && depth == 0 => angles = angles.saturating_sub(1),
            TokenKind::LeftParen if function && angles == 0 => depth += 1,
            TokenKind::RightParen if function && depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    break start + token.span.end;
                }
            }
            _ => {}
        }
    };
    Some(Suggestion {
        title: title.into(),
        edit: Some(Edit {
            start: offset,
            end: offset,
            expected: String::new(),
            replacement: format!(": {ty}"),
        }),
        reason: None,
    })
}

fn manual_suggestion(headline: &str, message: &str) -> Option<Suggestion> {
    if headline.starts_with("non-exhaustive match") {
        Some(manual(
            "Handle missing match branches",
            &format!(
                "{headline}. Add these patterns with results appropriate to the function; branch results cannot be inferred safely."
            ),
        ))
    } else if headline.contains("expected return type") {
        Some(manual(
            "Reconcile function return type",
            &format!(
                "{headline}. Correct the returned value or deliberately change the API annotation; neither choice is automatic."
            ),
        ))
    } else if headline.starts_with("missing required argument `")
        || (headline.starts_with('`')
            && headline.contains(" expects ")
            && headline.contains("argument"))
        || headline.starts_with("unknown argument `")
    {
        Some(manual(
            "Reconcile call arguments",
            &format!(
                "{message}\nChoose the intended parameter labels and values explicitly; adding values or removing arguments can change behavior and is not automatic."
            ),
        ))
    } else if (headline.contains("`?`") || headline.contains("expected"))
        && (headline.contains("Option") || headline.contains("Result"))
    {
        Some(manual(
            "Handle Option/Result explicitly",
            &format!(
                "{headline}. Match Some(value)/None or Ok(value)/Err(error) and handle both paths. Use ? only with a compatible enclosing return type; do not silently discard absence or errors."
            ),
        ))
    } else {
        None
    }
}

fn field_suggestion(source: &str, span: Span, message: &str, field: &str) -> Option<Suggestion> {
    source.get(span.start..span.end)?.strip_suffix(field)?;
    let start = span.end - field.len();
    if !source.get(..start)?.trim_end().ends_with('.') {
        return None;
    }
    let Some(name) = message.lines().find_map(|line| {
        line.strip_prefix("help: did you mean field `")?
            .strip_suffix("`?")
    }) else {
        return Some(manual(
            "Choose a record field",
            "Use a field declared on this receiver; similarly spelled fields require an explicit choice.",
        ));
    };
    // Foreign keys are arbitrary strings. A spelling replacement must
    // remain one member token, never turn access into an expression.
    let mut lexer = crate::lexer::Lexer::new(name);
    let token = lexer.next_token_with_trivia();
    if !matches!(&token.kind, crate::lexer::token::TokenKind::Identifier(value) if value == name)
        || !name.bytes().enumerate().all(|(index, byte)| {
            byte.is_ascii_alphabetic()
                || byte == b'_'
                || byte == b'$'
                || (index > 0 && byte.is_ascii_digit())
        })
        || lexer.next_token_with_trivia().kind != crate::lexer::token::TokenKind::Eof
    {
        return None;
    }
    Some(Suggestion {
        title: format!("Replace field with `{name}`"),
        edit: Some(Edit {
            start,
            end: span.end,
            expected: field.into(),
            replacement: name.into(),
        }),
        reason: None,
    })
}

fn manual(title: &str, reason: &str) -> Suggestion {
    Suggestion {
        title: title.into(),
        edit: None,
        reason: Some(reason.into()),
    }
}

/// All edits refer to one exact snapshot. Reject stale, overlapping, unordered
/// or non-UTF-8-boundary edits instead of partially applying a batch.
pub fn apply(source: &str, edits: &[Edit]) -> Option<String> {
    let mut previous = 0;
    for edit in edits {
        if edit.start < previous || source.get(edit.start..edit.end)? != edit.expected {
            return None;
        }
        previous = edit.end;
    }
    let mut result = String::new();
    previous = 0;
    for edit in edits {
        result.push_str(source.get(previous..edit.start)?);
        result.push_str(&edit.replacement);
        previous = edit.end;
    }
    result.push_str(source.get(previous..)?);
    Some(result)
}

pub fn arity_help(expected: usize, supplied: usize) -> String {
    if supplied < expected {
        format!(
            "provide {} more required argument(s) in declaration order; choose values of the declared parameter types",
            expected - supplied
        )
    } else {
        format!(
            "remove {} extra argument(s), or call a function whose signature accepts them; preserve any intended side effects explicitly",
            supplied - expected
        )
    }
}

/// Explain both alternatives without silently changing a function's contract.
pub fn type_mismatch_help(expected: &crate::checker::Type, found: &crate::checker::Type) -> String {
    let handling = if expected.is_option() && !found.is_option() {
        "use Some(value) for a present value or None for absence"
    } else if expected.is_result() && !found.is_result() {
        "use Ok(value) for success or Err(error) for failure"
    } else if found.is_option() {
        "match Some(value) and None explicitly; use ? only in a function returning a compatible Option"
    } else if found.is_result() {
        "match Ok(value) and Err(error) explicitly; use ? only in a function returning a compatible Result"
    } else {
        "correct the returned expression or deliberately change the return annotation"
    };
    format!(
        "the body returns `{found}`, but the contract requires `{expected}`: {handling}; changing the annotation changes the API"
    )
}

pub fn relative_import_path(base: &std::path::Path, target: &std::path::Path) -> Option<String> {
    use std::path::Component;
    if !base.is_absolute() || !target.is_absolute() {
        return None;
    }
    let from: Vec<_> = base.components().collect();
    let to: Vec<_> = target.components().collect();
    let common = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    if common == 0
        || from[common..]
            .iter()
            .chain(&to[common..])
            .any(|part| !matches!(part, Component::Normal(_)))
    {
        return None;
    }
    let mut parts = vec![".."; from.len() - common];
    for part in &to[common..] {
        let Component::Normal(name) = part else {
            return None;
        };
        parts.push(name.to_str()?);
    }
    let path = parts.join("/");
    Some(if path.starts_with("../") {
        path
    } else {
        format!("./{path}")
    })
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spelling_refuses_ambiguous_names() {
        assert_eq!(
            spelling("coun", ["count"].into_iter()),
            Spelling::Unique("count".into())
        );
        assert_eq!(
            spelling("coun", ["count", "coin"].into_iter()),
            Spelling::Ambiguous
        );
        assert_eq!(spelling("x", ["y"].into_iter()), Spelling::Absent);
        assert_eq!(
            spelling("coutn", ["count"].into_iter()),
            Spelling::Unique("count".into())
        );
        assert_eq!(
            spelling("coutn", ["count", "couth"].into_iter()),
            Spelling::Ambiguous
        );
        assert_eq!(spelling("ctoun", ["count"].into_iter()), Spelling::Absent);
    }

    #[test]
    fn batches_preserve_unicode_comments_and_refuse_stale_or_overlapping_edits() {
        let source = "// λ\ncount?";

        let edit = Edit {
            start: source.len() - 1,
            end: source.len(),
            expected: "?".into(),
            replacement: String::new(),
        };
        assert_eq!(
            apply(source, std::slice::from_ref(&edit)).as_deref(),
            Some("// λ\ncount")
        );
        assert!(apply("// λ\ncount!", std::slice::from_ref(&edit)).is_none());
        assert!(apply(source, &[edit.clone(), edit]).is_none());
    }

    #[test]
    fn field_replacements_cannot_change_expression_structure() {
        let source = "stats.rate2024";
        let span = Span::new(0, source.len(), 1, 1);
        for field in ["rate-2024", "rate 2024", "123", "return", "@", "rate/*x*/"] {
            let message = format!(
                "type `Stats` has no field `rate2024`\nhelp: did you mean field `{field}`?"
            );
            assert!(suggest(source, span, &message, &[]).is_none());
        }
    }

    #[test]
    fn semantic_choices_never_produce_edits() {
        let span = Span::new(0, 1, 1, 1);
        for message in [
            "non-exhaustive match: missing None",
            "function `f`: expected return type `number`, found `string`",
            "`?` cannot propagate `Option<number>` from a function returning `Result<number, string>`",
        ] {
            assert!(suggest("x", span, message, &[]).unwrap().edit.is_none());
        }
        for message in [
            "missing required argument `count` in call to `scale`",
            "`scale` expects at most 1 argument, found 2",
            "unknown argument `coutn` in call to `scale`",
        ] {
            let suggestion = suggest("x", span, message, &[]).unwrap();
            assert!(suggestion.edit.is_none());
            assert!(suggestion.reason.unwrap().contains("not automatic"));
        }
    }
}
