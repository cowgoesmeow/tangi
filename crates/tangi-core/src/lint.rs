//! Shared project and source-level warning policy.
use std::collections::BTreeMap;

use crate::diagnostic::{Diagnostic, Severity};
use crate::lexer::{Lexer, token::TokenKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Allow,
    Warn,
    Deny,
}

pub type Policy = BTreeMap<String, Level>;

fn code(name: &str) -> Option<&str> {
    Some(match name {
        "missing-public-return" => "W012",
        "known-unhandled-exception" => "W013",
        "sensitive-logging" => "W010",
        "throw-bypasses-result" => "W011",
        "discarded-promise" => "W009",
        "W001" | "W002" | "W004" | "W005" | "W006" | "W007" | "W008" | "W009" | "W010" | "W011"
        | "W012" | "W013" | "W020" => name,
        _ => return None,
    })
}

fn level(value: &str) -> Result<Level, String> {
    match value {
        "allow" => Ok(Level::Allow),
        "warn" => Ok(Level::Warn),
        "deny" => Ok(Level::Deny),
        _ => Err(format!(
            "unknown lint level {value:?}; expected allow, warn or deny"
        )),
    }
}

pub fn parse(value: Option<&serde_json::Value>) -> Result<Policy, String> {
    let Some(value) = value else {
        return Ok(Policy::new());
    };
    let object = value
        .as_object()
        .ok_or("lints must be a record of rule names and levels")?;
    let mut policy = Policy::new();
    for (name, value) in object {
        let code = code(name).ok_or_else(|| format!("unknown lint rule {name:?}"))?;
        let value = value
            .as_str()
            .ok_or_else(|| format!("lint {name:?} requires allow, warn or deny"))?;
        if policy.insert(code.to_owned(), level(value)?).is_some() {
            return Err(format!("lint {name:?} configures the same rule twice"));
        }
    }
    Ok(policy)
}

fn directive(text: &str) -> Result<Policy, String> {
    let mut result = Policy::new();
    for entry in text.split(',') {
        let (name, value) = entry
            .trim()
            .split_once('=')
            .ok_or("lint directives require rule=allow, rule=warn or rule=deny")?;
        let name = name.trim();
        let code = code(name).ok_or_else(|| format!("unknown lint rule {name:?}"))?;
        if result
            .insert(code.to_owned(), level(value.trim())?)
            .is_some()
        {
            return Err(format!("lint {name:?} configures the same rule twice"));
        }
    }
    Ok(result)
}

/// File directives apply everywhere; next-line directives override just the
/// following physical line. Only real line-comment tokens can change policy.
pub fn apply(source: &str, diagnostics: &mut Vec<Diagnostic>, project: Option<&Policy>) {
    let directives = source.contains("tangi-lint-");
    if !directives && project.is_none_or(Policy::is_empty) {
        return;
    }
    let mut file = Policy::new();
    let mut local = BTreeMap::<usize, Policy>::new();
    let mut invalid = Vec::new();
    if directives {
        let mut lexer = Lexer::new(source);
        loop {
            let token = lexer.next_token_with_trivia();
            if token.kind == TokenKind::Eof {
                break;
            }
            if token.kind != TokenKind::Comment {
                continue;
            }
            let text = source[token.span.start..token.span.end]
                .trim_start_matches('/')
                .trim();
            let (text, next) = if let Some(text) = text.strip_prefix("tangi-lint-file:") {
                (text, false)
            } else if let Some(text) = text.strip_prefix("tangi-lint-next-line:") {
                (text, true)
            } else {
                continue;
            };
            match directive(text) {
                Ok(policy) if next => local.entry(token.span.line + 1).or_default().extend(policy),
                Ok(policy) => file.extend(policy),
                Err(message) => invalid.push(Diagnostic::error(
                    format!("invalid lint directive: {message}"),
                    token.span,
                )),
            }
        }
    }
    diagnostics.retain_mut(|diagnostic| {
        let Some(code) = diagnostic
            .code
            .as_deref()
            .filter(|code| code.starts_with('W'))
        else {
            return true;
        };
        let policy = local
            .get(&diagnostic.span.line)
            .and_then(|policy| policy.get(code))
            .or_else(|| file.get(code))
            .or_else(|| project.and_then(|policy| policy.get(code)));
        match policy {
            Some(Level::Allow) => false,
            Some(Level::Deny) => {
                diagnostic.severity = Severity::Error;
                true
            }
            Some(Level::Warn) => {
                diagnostic.severity = Severity::Warning;
                true
            }
            None => true,
        }
    });
    diagnostics.extend(invalid);
}
