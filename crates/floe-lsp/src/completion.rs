pub(super) mod paths;
pub(super) mod records;
pub(super) mod workspace;

use std::collections::HashMap;

use tower_lsp::lsp_types::{CompletionItem, CompletionItemKind, InsertTextFormat, SymbolKind};

use floe_core::checker::Type;
use floe_core::interop::{TsType, ts_type_to_string};

use super::index::SymbolIndex;

/// Detect if the cursor is inside a comment (// or /* */).
pub(super) fn is_in_comment(source: &str, offset: usize) -> bool {
    let before = &source[..offset];

    // Check for line comment: find the last newline before offset,
    // then check if there's a `//` between that newline and the offset
    let line_start = before.rfind('\n').map(|i| i + 1).unwrap_or(0);
    let line_before = &source[line_start..offset];
    if let Some(slash_pos) = line_before.find("//") {
        // Make sure the // isn't inside a string
        let before_slash = &line_before[..slash_pos];
        let quote_count = before_slash.chars().filter(|&c| c == '"').count();
        if quote_count % 2 == 0 {
            return true;
        }
    }

    // Check for block comment: scan for /* ... */ pairs
    let mut i = 0;
    let bytes = source.as_bytes();
    while i < offset.saturating_sub(1) {
        if bytes[i] == b'/' && bytes[i + 1] == b'*' {
            // Found opening /*, look for closing */
            let mut j = i + 2;
            while j < source.len().saturating_sub(1) {
                if bytes[j] == b'*' && bytes[j + 1] == b'/' {
                    break;
                }
                j += 1;
            }
            // If offset is between /* and */, we're in a block comment
            if offset > i + 1 && offset <= j {
                return true;
            }
            i = j + 2;
        } else {
            i += 1;
        }
    }

    false
}

/// Detect if the cursor is inside a string literal (not an import path).
pub(super) fn is_in_string_literal(source: &str, offset: usize) -> bool {
    // Count unescaped quotes before the offset on the same line
    let before = &source[..offset];
    let line_start = before.rfind('\n').map(|i| i + 1).unwrap_or(0);
    let line_before = &source[line_start..offset];

    let mut in_string = false;
    let mut chars = line_before.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => in_string = !in_string,
            '\\' if in_string => {
                chars.next(); // skip escaped char
            }
            _ => {}
        }
    }
    // Also check for template literals (backtick)
    if !in_string {
        let backtick_count = line_before.chars().filter(|&c| c == '`').count();
        if backtick_count % 2 == 1 {
            return true;
        }
    }
    in_string
}

/// Extract the identifier before a dot at the cursor position.
/// For `row.fi|` returns `Some("row")`, for `foo|` returns `None`.
pub(super) fn identifier_before_dot(source: &str, offset: usize) -> Option<&str> {
    let bytes = source.as_bytes();

    let mut pos = offset;
    while pos > 0 && (bytes[pos - 1].is_ascii_alphanumeric() || bytes[pos - 1] == b'_') {
        pos -= 1;
    }

    if pos == 0 || bytes[pos - 1] != b'.' {
        return None;
    }
    pos -= 1;

    let end = pos;
    while pos > 0 && (bytes[pos - 1].is_ascii_alphanumeric() || bytes[pos - 1] == b'_') {
        pos -= 1;
    }

    if pos == end {
        return None;
    }

    Some(&source[pos..end])
}

/// Generate completions for dot-access on a variable (e.g., `row.` → row's fields).
pub(super) fn dot_access_completions<'a>(
    obj_name: &str,
    prefix: &str,
    type_map: &HashMap<String, String>,
    index: &SymbolIndex,
    imported_type: impl Fn(&str) -> Option<&'a TsType>,
) -> Vec<CompletionItem> {
    let Some(obj_type) = type_map.get(obj_name) else {
        return Vec::new();
    };
    type_field_completions(obj_type, prefix, type_map, index, imported_type)
}

pub(super) fn type_field_completions<'a>(
    obj_type: &str,
    prefix: &str,
    type_map: &HashMap<String, String>,
    index: &SymbolIndex,
    imported_type: impl Fn(&str) -> Option<&'a TsType>,
) -> Vec<CompletionItem> {
    let mut items = Vec::new();

    // Strategy 1: If the type matches a known type name, look up its fields in the symbol index
    for sym in &index.symbols {
        if sym.kind == SymbolKind::PROPERTY
            && sym.owner_type.as_deref() == Some(obj_type)
            && (prefix.is_empty() || sym.name.starts_with(prefix))
        {
            items.push(CompletionItem {
                label: sym.name.clone(),
                kind: Some(CompletionItemKind::PROPERTY),
                detail: Some(sym.detail.clone()),
                insert_text: Some(sym.name.clone()),
                insert_text_format: Some(InsertTextFormat::PLAIN_TEXT),
                ..Default::default()
            });
        }
    }

    // Strategy 2: If type_map has __field_ entries for this type, use those
    let field_prefix = format!("__field_{obj_type}_");
    for (key, field_ty) in type_map {
        if let Some(field_name) = key.strip_prefix(&field_prefix)
            && (prefix.is_empty() || field_name.starts_with(prefix))
            && !items.iter().any(|i| i.label == field_name)
        {
            items.push(CompletionItem {
                label: field_name.to_string(),
                kind: Some(CompletionItemKind::PROPERTY),
                detail: Some(format!("(property) {field_name}: {field_ty}")),
                insert_text: Some(field_name.to_string()),
                insert_text_format: Some(InsertTextFormat::PLAIN_TEXT),
                ..Default::default()
            });
        }
    }

    // Strategy 3: If the type is a record literal like "{ id: number, name: string }",
    // parse field names from the display string using depth-aware splitting
    // to handle nested generics like Map<string, number>
    if items.is_empty() && obj_type.starts_with('{') && obj_type.ends_with('}') {
        let inner = &obj_type[1..obj_type.len() - 1];
        for field_str in split_top_level(inner, ',') {
            let field_str = field_str.trim();
            if let Some(colon_pos) = field_str.find(':') {
                let field_name = field_str[..colon_pos].trim();
                let field_type = field_str[colon_pos + 1..].trim();
                if !field_name.is_empty() && (prefix.is_empty() || field_name.starts_with(prefix)) {
                    items.push(CompletionItem {
                        label: field_name.to_string(),
                        kind: Some(CompletionItemKind::PROPERTY),
                        detail: Some(format!("(property) {field_name}: {field_type}")),
                        insert_text: Some(field_name.to_string()),
                        insert_text_format: Some(InsertTextFormat::PLAIN_TEXT),
                        ..Default::default()
                    });
                }
            }
        }
    }

    // Resolve the local alias, not the first package exporting this spelling.
    if items.is_empty()
        && let Some(TsType::Object(fields)) = imported_type(base_type_name(obj_type))
    {
        for field in fields {
            if !prefix.is_empty() && !field.name.starts_with(prefix) {
                continue;
            }
            if items.iter().any(|i: &CompletionItem| i.label == field.name) {
                continue;
            }
            let rendered = ts_type_to_string(&field.ty);
            let kind = if matches!(&field.ty, TsType::Function { .. }) {
                CompletionItemKind::METHOD
            } else {
                CompletionItemKind::PROPERTY
            };
            items.push(CompletionItem {
                label: field.name.clone(),
                kind: Some(kind),
                detail: Some(format!("(property) {}: {}", field.name, rendered)),
                insert_text: Some(field.name.clone()),
                insert_text_format: Some(InsertTextFormat::PLAIN_TEXT),
                ..Default::default()
            });
        }
    }

    items
}

/// Detect if the cursor is in a pipe context (after `|>`).
/// Returns true if we find `|>` before the cursor (ignoring whitespace).
pub(super) fn is_pipe_context(source: &str, offset: usize) -> bool {
    let before = source[..offset].trim_end_matches(|c: char| c.is_alphanumeric() || c == '_');
    let trimmed = before.trim_end();
    trimmed.ends_with("|>") || trimmed.ends_with("|>?")
}

/// Extract the base type name from a full type string.
/// e.g., "Array<User>" -> "Array", "Option<string>" -> "Option", "string" -> "string"
pub(super) fn base_type_name(type_str: &str) -> &str {
    match type_str.find('<') {
        Some(pos) => &type_str[..pos],
        None => type_str,
    }
}

/// Try to resolve the type of the expression being piped.
/// Looks at the text before `|>` and tries to determine its type using the type map.
pub(super) fn resolve_piped_type(
    source: &str,
    offset: usize,
    type_map: &HashMap<String, String>,
) -> Option<String> {
    let before = &source[..offset];
    let trimmed = before.trim_end();
    // Strip the `|>` suffix
    let before_pipe = trimmed.strip_suffix("|>")?;
    let before_pipe = before_pipe.trim_end();

    // Check for `?` unwrap at the end
    let (expr_text, unwrap) = if let Some(inner) = before_pipe.strip_suffix('?') {
        (inner.trim_end(), true)
    } else {
        (before_pipe, false)
    };

    // Try to find the last identifier or call expression
    let ident = extract_trailing_identifier(expr_text);

    if ident.is_empty() {
        // Try literal type inference
        return infer_literal_type(expr_text);
    }

    // Look up the identifier in the type map
    let type_str = type_map.get(ident)?;
    let resolved = if unwrap {
        unwrap_type(type_str)
    } else {
        type_str.clone()
    };
    Some(resolved)
}

/// Extract the trailing identifier from an expression string.
/// e.g., "users" -> "users", "getUsers()" -> "getUsers", "a.b.c" -> "c"
pub(super) fn extract_trailing_identifier(s: &str) -> &str {
    let s = s.trim_end();
    // Strip trailing () for function calls
    let s = if s.ends_with(')') {
        // Find matching open paren
        let mut depth = 0;
        let mut paren_start = s.len();
        for (i, c) in s.char_indices().rev() {
            match c {
                ')' => depth += 1,
                '(' => {
                    depth -= 1;
                    if depth == 0 {
                        paren_start = i;
                        break;
                    }
                }
                _ => {}
            }
        }
        &s[..paren_start]
    } else {
        s
    };

    // Extract last identifier (after `.` or standalone)
    let start = s
        .rfind(|c: char| !c.is_alphanumeric() && c != '_')
        .map(|i| i + 1)
        .unwrap_or(0);
    &s[start..]
}

/// Infer the type of a literal expression.
pub(super) fn infer_literal_type(s: &str) -> Option<String> {
    let s = s.trim();
    if s.starts_with('"') || s.starts_with('`') {
        Some("string".to_string())
    } else if s == "true" || s == "false" {
        Some("boolean".to_string())
    } else if s.starts_with('[') {
        Some("Array".to_string())
    } else if s.parse::<f64>().is_ok() {
        Some("number".to_string())
    } else {
        None
    }
}

/// Unwrap a Result or Option type: Result<T, E> -> T, Option<T> -> T
pub(super) fn unwrap_type(type_str: &str) -> String {
    if let Some(inner) = type_str.strip_prefix("Result<") {
        // Result<T, E> -> T (first type arg)
        if let Some(comma_pos) = find_top_level_comma(inner) {
            return inner[..comma_pos].to_string();
        }
    }
    if let Some(inner) = type_str.strip_prefix("Option<") {
        // Option<T> -> T
        if let Some(end) = inner.strip_suffix('>') {
            return end.to_string();
        }
    }
    type_str.to_string()
}

/// Find the position of the first top-level comma (not inside angle brackets).
pub(super) fn find_top_level_comma(s: &str) -> Option<usize> {
    let mut depth = 0;
    for (i, c) in s.char_indices() {
        match c {
            '<' => depth += 1,
            '>' => depth -= 1,
            ',' if depth == 0 => return Some(i),
            _ => {}
        }
    }
    None
}

/// Split a string at top-level commas, respecting nested `<>`, `()`, `{}`.
fn split_top_level(s: &str, delim: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut start = 0;
    for (i, c) in s.char_indices() {
        match c {
            '<' | '(' | '{' | '[' => depth += 1,
            '>' | ')' | '}' | ']' => depth -= 1,
            c if c == delim && depth == 0 => {
                parts.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&s[start..]);
    parts
}

/// Base-name compatibility: `Array<User>` matches `Array<T>`, single-letter
/// type vars match anything.
pub(super) fn is_pipe_compatible(fn_first_param: &str, piped_type: &str) -> bool {
    is_base_name_compatible(base_type_name(fn_first_param), base_type_name(piped_type))
}

/// Typed variant — avoids per-keystroke `.to_string()` on the symbol's
/// `Arc<Type>` since pipe completions iterate every function in every
/// open document.
pub(super) fn is_pipe_compatible_typed(fn_first_param: &Type, piped_type: &str) -> bool {
    is_base_name_compatible(type_base_name(fn_first_param), base_type_name(piped_type))
}

fn is_base_name_compatible(fn_base: &str, piped_base: &str) -> bool {
    if fn_base == piped_base {
        return true;
    }
    // Single uppercase letter (T, U, A…) acts as a generic type var.
    fn_base.len() == 1
        && fn_base
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_uppercase())
}

/// Base name of a `Type` for pipe compat without allocating.
fn type_base_name(ty: &Type) -> &str {
    match ty {
        Type::Number => "number",
        Type::String | Type::StringLiteral(_) => "string",
        Type::Bool => "boolean",
        Type::Unit => "()",
        Type::Undefined => "undefined",
        Type::Never => "never",
        Type::Unknown => "unknown",
        Type::Array(_) => "Array",
        Type::Map { .. } => "Map",
        Type::RecordMap { .. } => "Record",
        Type::Set { .. } => "Set",
        Type::Promise(_) => "Promise",
        Type::Settable(_) => "Settable",
        Type::Tuple(_) => "tuple",
        Type::Record(_) => "record",
        Type::Function { .. } => "function",
        Type::TsUnion(_) => "union",
        Type::Named(name)
        | Type::Applied { name, .. }
        | Type::Foreign { name, .. }
        | Type::Opaque { name, .. }
        | Type::Union { name, .. } => name,
        Type::Var(_) => "",
        Type::Error => "<error>",
    }
}

#[cfg(test)]
mod pipe_ranking_tests {
    use crate::FloeLsp;
    use floe_core::stdlib::StdlibRegistry;
    #[test]
    fn pipe_map_selects_receiver_overload_before_deduplication() {
        let registry = StdlibRegistry::new();
        let uri = tower_lsp::lsp_types::Url::from_file_path("/tmp/floe-pipe-ranking.fl").unwrap();
        for (receiver, module) in [
            ("Array<number>", "Array"),
            ("Option<number>", "Option"),
            ("Result<number, string>", "Result"),
        ] {
            let items = FloeLsp::pipe_completions(
                &registry, &std::collections::HashMap::new(), &uri, "map", Some(receiver),
            );
            let maps: Vec<_> = items.iter().filter(|item| item.label == "map").collect();
            assert_eq!(maps.len(), 1, "{receiver}: {maps:?}");
            assert!(maps[0].detail.as_ref().unwrap().starts_with(&format!("(for {module})")),
                "{receiver}: {maps:?}");
            assert!(maps[0].sort_text.as_ref().unwrap().starts_with('0'));
        }
    }
}
