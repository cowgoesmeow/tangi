use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::{Context, Result, bail};
use tangi_core::lexer::{
    Lexer,
    token::{Token, TokenKind as K},
};
use tangi_core::parser::{
    Parser,
    ast::{
        ConstBinding, Expr, ExprKind, FunctionDecl, Item, ItemKind, Param, ParamDestructure,
        Pattern, PatternKind, Program, StringPatternSegment, TestStatement, TypeExprKind,
        file_scope_names,
    },
};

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
// trait headers and extension imports must survive byte-for-byte.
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
            K::Impl if tokens.get(i + 2).is_some_and(|t| t.kind == K::For) => {
                // 0.35 permitted redundant exports on trait methods. Do not
                // touch nested bodies or the item after a bodyless impl.
                let mut j = i + 4;
                if matches!(tokens.get(j).map(|t| &t.kind), Some(K::LessThan)) {
                    let mut depth = 1;
                    j += 1;
                    while depth > 0 && j < tokens.len() {
                        match tokens[j].kind {
                            K::LessThan => depth += 1,
                            K::GreaterThan => depth -= 1,
                            _ => {}
                        }
                        j += 1;
                    }
                }
                if tokens.get(j).is_some_and(|t| t.kind == K::LeftBrace) {
                    let end = after_group(&tokens, j)?;
                    j += 1;
                    while j < end {
                        match tokens[j].kind {
                            K::Export => edits.push((tokens[j].span.start, tokens[j].span.end, "")),
                            K::LeftBrace | K::LeftParen | K::LeftBracket => {
                                j = after_group(&tokens, j)?;
                                continue;
                            }
                            _ => {}
                        }
                        j += 1;
                    }
                    i = end;
                    continue;
                }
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
    // The declaration rewrite produces 0.49 syntax, including opaque enums.
    let mut result = crate::migrate_050::convert_reviewed(&result, false)?;
    let mut program = Parser::new(&result).parse_program().map_err(|errors| {
        anyhow::anyhow!("migration did not parse; no files changed: {errors:?}")
    })?;
    let calls = qualify_methods(&mut program, &result)?;
    for (start, end, text) in calls.into_iter().rev() {
        result.replace_range(start..end, &text);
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
            i = after_group(tokens, i)?;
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

// Migrate only unambiguous calls to local nominal owners.
fn qualify_methods(program: &mut Program, source: &str) -> Result<Vec<(usize, usize, String)>> {
    let tokens = Lexer::new(source).tokenize();
    let structs: BTreeSet<_> = tokens
        .windows(2)
        .filter_map(|pair| match (&pair[0].kind, &pair[1].kind) {
            (K::Struct | K::Enum, K::Identifier(name)) => Some(name.clone()),
            _ => None,
        })
        .collect();
    let mut methods: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let ordinary = scope_names(&program.items);
    let mut extensions = BTreeSet::new();
    for item in &program.items {
        if let ItemKind::ForBlock(block) = &item.kind {
            let TypeExprKind::Named { name, .. } = &block.type_name.kind else {
                extensions.extend(block.functions.iter().map(|f| f.name.clone()));
                continue;
            };
            for function in &block.functions {
                if block.trait_name.is_none() && structs.contains(name) {
                    methods
                        .entry(function.name.clone())
                        .or_default()
                        .insert(name.clone());
                } else {
                    extensions.insert(function.name.clone());
                }
            }
        }
    }
    // Do not suppress a receiver overload just because a primitive or trait
    // dispatch also exists. Reject bare uses rather than guessing the receiver.
    for name in extensions {
        if let Some(owners) = methods.get_mut(&name) {
            owners.clear();
        }
    }
    let mut edits = Vec::new();
    for item in &mut program.items {
        migrate_item_calls(item, &ordinary, &methods, &mut edits)?;
    }
    edits.sort_by_key(|edit| edit.0);
    Ok(edits)
}

type CallEdits = Vec<(usize, usize, String)>;
type Methods = BTreeMap<String, BTreeSet<String>>;

fn bind(binding: &ConstBinding, names: &mut BTreeSet<String>) {
    match binding {
        ConstBinding::Name(name) => {
            names.insert(name.clone());
        }
        ConstBinding::Tuple(values) => names.extend(values.iter().cloned()),
        ConstBinding::Object(fields) => {
            names.extend(fields.iter().map(|field| field.bound_name().to_owned()))
        }
    }
}

fn scope_names(items: &[Item]) -> BTreeSet<String> {
    let mut names = file_scope_names(items).into_iter().collect::<BTreeSet<_>>();
    for item in items {
        match &item.kind {
            ItemKind::Const(decl) => bind(&decl.binding, &mut names),
            ItemKind::Import(decl) => names.extend(decl.default_import.iter().cloned()),
            _ => {}
        }
    }
    names
}

fn migrate_function_calls(
    function: &mut FunctionDecl,
    names: &BTreeSet<String>,
    methods: &Methods,
    edits: &mut CallEdits,
) -> Result<()> {
    let scope = parameter_scope(&function.params, names);
    for param in &mut function.params {
        if let Some(default) = &mut param.default {
            migrate_expr_calls(default, &scope, methods, edits)?;
        }
    }
    migrate_expr_calls(&mut function.body, &scope, methods, edits)
}

fn parameter_scope(params: &[Param], names: &BTreeSet<String>) -> BTreeSet<String> {
    let mut scope = names.clone();
    for param in params {
        scope.insert(param.name.clone());
        if let Some(pattern) = &param.destructure {
            match pattern {
                ParamDestructure::Object(fields) => {
                    scope.extend(fields.iter().map(|field| field.bound_name().to_owned()))
                }
                ParamDestructure::Array(values) => scope.extend(values.iter().cloned()),
            }
        }
    }
    scope
}

fn migrate_item_calls(
    item: &mut Item,
    names: &BTreeSet<String>,
    methods: &Methods,
    edits: &mut CallEdits,
) -> Result<()> {
    match &mut item.kind {
        ItemKind::Function(function) => migrate_function_calls(function, names, methods, edits),
        ItemKind::ForBlock(block) => {
            for function in &mut block.functions {
                migrate_function_calls(function, names, methods, edits)?;
            }
            Ok(())
        }
        ItemKind::TestBlock(test) => {
            let mut scope = names.clone();
            for statement in &mut test.body {
                match statement {
                    TestStatement::Let(decl, _) => {
                        migrate_expr_calls(&mut decl.value, &scope, methods, edits)?;
                        bind(&decl.binding, &mut scope);
                    }
                    TestStatement::Assert(expr, _) | TestStatement::Expr(expr) => {
                        migrate_expr_calls(expr, &scope, methods, edits)?
                    }
                }
            }
            Ok(())
        }
        _ => {
            let mut failure = None;
            tangi_core::walk::walk_item_mut(item, &mut |expr| {
                if failure.is_none() {
                    failure = migrate_expr_calls(expr, names, methods, edits).err();
                }
                false
            });
            failure.map_or(Ok(()), Err)
        }
    }
}

fn pattern_bindings(pattern: &Pattern, names: &mut BTreeSet<String>) {
    match &pattern.kind {
        PatternKind::Binding(name) => {
            names.insert(name.clone());
        }
        PatternKind::Tuple(patterns) => {
            for pattern in patterns {
                pattern_bindings(pattern, names);
            }
        }
        PatternKind::Array { elements, rest } => {
            for pattern in elements {
                pattern_bindings(pattern, names);
            }
            names.extend(rest.iter().cloned());
        }
        PatternKind::Record { fields } => {
            for (_, pattern) in fields {
                pattern_bindings(pattern, names);
            }
        }
        PatternKind::Variant { fields, .. } => {
            for pattern in fields.patterns() {
                pattern_bindings(pattern, names);
            }
        }
        PatternKind::StringPattern { segments } => {
            for segment in segments {
                if let StringPatternSegment::Capture(name) = segment {
                    names.insert(name.clone());
                }
            }
        }
        _ => {}
    }
}

fn migrate_expr_calls(
    expr: &mut Expr,
    names: &BTreeSet<String>,
    methods: &Methods,
    edits: &mut CallEdits,
) -> Result<()> {
    match &mut expr.kind {
        ExprKind::Block(items) | ExprKind::Collect(items) => {
            let mut scope = names.clone();
            scope.extend(scope_names(items));
            for item in items {
                migrate_item_calls(item, &scope, methods, edits)?;
            }
            return Ok(());
        }
        ExprKind::Arrow { params, body, .. } => {
            let scope = parameter_scope(params, names);
            for param in params {
                if let Some(default) = &mut param.default {
                    migrate_expr_calls(default, &scope, methods, edits)?;
                }
            }
            return migrate_expr_calls(body, &scope, methods, edits);
        }
        ExprKind::Match { subject, arms } => {
            migrate_expr_calls(subject, names, methods, edits)?;
            for arm in arms {
                let mut scope = names.clone();
                pattern_bindings(&arm.pattern, &mut scope);
                if let Some(guard) = &mut arm.guard {
                    migrate_expr_calls(guard, &scope, methods, edits)?;
                }
                migrate_expr_calls(&mut arm.body, &scope, methods, edits)?;
            }
            return Ok(());
        }
        ExprKind::Call { callee, .. } | ExprKind::Pipe { right: callee, .. } => {
            if let ExprKind::Identifier(name) = &callee.kind
                && !names.contains(name)
                && let Some(owners) = methods.get(name)
            {
                let Some(owner) = owners.first() else {
                    bail!(
                        "line {}: ambiguous 0.35 method call `{name}` shared by an extension or trait; qualify the owner first; no files changed",
                        callee.span.line
                    );
                };
                if owners.len() != 1 {
                    bail!(
                        "line {}: ambiguous 0.35 method call `{name}`; qualify it explicitly with one of: {}; no files changed",
                        callee.span.line,
                        owners
                            .iter()
                            .map(|owner| format!("{owner}.{name}(...)"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    );
                }

                if names.contains(owner) {
                    bail!(
                        "line {}: cannot qualify `{name}` because `{owner}` is shadowed; rename the binding or qualify the call manually; no files changed",
                        callee.span.line
                    );
                }
                edits.push((
                    callee.span.start,
                    callee.span.end,
                    format!("{owner}.{name}"),
                ));
            }
        }
        _ => {}
    }
    let mut failure = None;
    tangi_core::walk::walk_expr_children_mut(expr, &mut |child| {
        if failure.is_none() {
            failure = migrate_expr_calls(child, names, methods, edits).err();
        }
        false
    });
    failure.map_or(Ok(()), Err)
}

#[test]
fn migration_handles_pipes_aliases_and_shadowed_owners() {
    let source = "type User = { name: string }\nfor User { fn text(self): string { self.name } }\nfn piped(user: User): string { user |> text }\n";
    assert!(convert(source).unwrap().contains("user |> User.text"));
    let shadowed =
        format!("{source}\nfn blocked(User: number, user: User): string {{ text(user) }}");
    let error = convert(&shadowed).unwrap_err().to_string();
    assert!(error.contains("`User` is shadowed"), "{error}");
    let alias = "typealias Shape = { name: string }\nfor Shape { fn text(self): string { self.name } }\nfn use(value: Shape): string { text(value) }";
    assert!(convert(alias).unwrap().ends_with("{ text(value) }"));
}

#[cfg(test)]
mod tests {
    #[test]
    fn qualifies_local_methods_but_preserves_qualified_and_shadowed_calls() {
        let source = r#"type User = { name: string }
for User {
    fn text(self): string { self.name }
    fn make(name: string): User { User { name: name } }
}
fn use(user: User): string { text(user) }
fn factory(): User { make("Ada") }
fn qualified(user: User): string { User.text(user) }
fn shadow(text: (User) -> string, user: User): string { text(user) }
fn nested(user: User): string {
    const text = (value: User) => value.name
    text(user)
}
"#;
        let converted = convert(source).unwrap();
        assert!(converted.contains("{ User.text(user) }"));
        assert!(converted.contains("{ User.make(\"Ada\") }"));
        assert!(converted.contains("fn qualified(user: User): string { User.text(user) }"));
        assert!(
            converted
                .contains("fn shadow(text: (User) -> string, user: User): string { text(user) }")
        );
        assert!(converted.contains("    text(user)\n"));
    }

    #[test]
    fn preserves_ordinary_bindings_and_rejects_mixed_receiver_overloads() {
        for extra in [
            "fn text(user: User): string { user.name }",
            "for string { fn text(self): string { self } }",
            "for (number, number) { fn text(self): string { \"pair\" } }",
            "trait Display { fn text(self): string }\nimpl Display for User { fn text(self): string { self.name } }",
        ] {
            let source = format!(
                "type User = {{ name: string }}\nfor User {{ fn text(self): string {{ self.name }} }}\n{extra}\nfn use(user: User): string {{ text(user) }}"
            );
            if !extra.starts_with("fn ") {
                assert!(
                    convert(&source)
                        .unwrap_err()
                        .to_string()
                        .contains("ambiguous 0.35")
                );
                continue;
            }
            let converted = convert(&source).unwrap();
            assert!(
                converted.ends_with("fn use(user: User): string { text(user) }"),
                "{converted}"
            );
        }
    }

    #[test]
    fn ambiguous_calls_fail_before_dry_run_or_batch_writes() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("a.tg");
        let second = dir.path().join("b.tg");
        let valid = "type User = { name: string }\nfor User { fn text(self): string { self.name } }\nfn use(user: User): string { text(user) }";
        let ambiguous = format!(
            "{valid}\ntype Other = {{ name: string }}\nfor Other {{ fn text(self): string {{ self.name }} }}"
        );
        let error = convert(&ambiguous).unwrap_err().to_string();
        assert!(
            error.contains("ambiguous 0.35 method call `text`"),
            "{error}"
        );
        assert!(error.contains("User.text(...)"), "{error}");
        assert!(error.contains("Other.text(...)"), "{error}");
        std::fs::write(&first, valid).unwrap();
        run(&first, true).unwrap();
        assert_eq!(std::fs::read_to_string(&first).unwrap(), valid);
        std::fs::write(&second, &ambiguous).unwrap();
        for dry_run in [true, false] {
            assert!(run(dir.path(), dry_run).is_err());
            assert_eq!(std::fs::read_to_string(&first).unwrap(), valid);
            assert_eq!(std::fs::read_to_string(&second).unwrap(), ambiguous);
        }
    }
    use super::{convert, run};

    #[test]
    fn removes_only_redundant_trait_method_exports() {
        let source = "type User = { name: string }\nimpl Display for User { export fn text(self): string { self.name } }\nexport fn visible(): number { 1 }";
        let converted = convert(source).unwrap();
        assert!(!converted.contains("export fn text"));
        assert!(converted.contains("export fn visible"));
    }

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
#[opaque] enum Id { Id(string) }
enum Event<T> { First(T), // note
    Last { value: number | null } }
impl User { fn text(self): string { "for User" } }
impl Display for User"#
        );
    }

    #[test]
    fn preview_and_invalid_batches_do_not_write() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.tg");
        let src = "type Row = { id: number }";
        std::fs::write(&file, src).unwrap();
        run(dir.path(), true).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), src);
        std::fs::write(dir.path().join("b.tg"), "type Bad = | Broken(").unwrap();
        assert!(run(dir.path(), false).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), src);
        run(&file, false).unwrap();
        assert_eq!(
            std::fs::read_to_string(file).unwrap(),
            "struct Row { id: number }"
        );
    }
}
