mod comments;
mod expr;
mod items;
mod jsx;
#[cfg(test)]
mod tests;

use crate::cst::CstParser;
use crate::lexer::Lexer;
use crate::parse::extra::{ModuleExtra, SrcSpan};
use crate::pretty::{self, Document};
use crate::syntax::{SyntaxKind, SyntaxNode};

/// Column budget the formatter targets. Exposed so other crates (the LSP
/// hover renderer in particular) can decide inline-vs-split with the same
/// threshold, instead of keeping a parallel number in sync by convention.
pub const MAX_WIDTH: usize = 100;

/// Why formatting was refused. The original source is always left intact.
#[derive(Debug)]
pub enum FormatError {
    Parse(crate::cst::CstError),
    UnsafeComment { offset: usize },
    UnsafeStructure { offset: usize, reason: String },
}

/// Format a parseable file, refusing changes to its program or comments.
pub fn format(source: &str) -> Option<String> {
    format_with_error(source).ok()
}

/// Format with a diagnostic when syntax, program structure or comments are unsafe.
pub fn format_with_error(source: &str) -> Result<String, FormatError> {
    let tokens = Lexer::new(source).tokenize_with_trivia();
    let extra = ModuleExtra::from_tokens(source, &tokens);
    let parse = CstParser::new(source, tokens).parse();
    if let Some(error) = parse.errors.first() {
        return Err(FormatError::Parse(error.clone()));
    }
    let root = parse.syntax();
    let program = parsed_program(&root, source)?;
    let mut formatter = Formatter::new(source, extra);
    let doc = formatter.fmt_node(&root);
    let rendered = doc.pretty_print(MAX_WIDTH);
    let mut result = strip_trailing_whitespace(&rendered);
    if !result.ends_with('\n') {
        result.push('\n');
    }
    while result.ends_with("\n\n") {
        result.pop();
    }
    if result == source {
        return Ok(result);
    }
    let output = verify_structure(&program, source, &result)?;
    if !formatter.comments.is_empty() {
        let mut after = output
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| {
                matches!(
                    token.kind(),
                    SyntaxKind::COMMENT | SyntaxKind::BLOCK_COMMENT
                )
            });
        for &span in &formatter.comments {
            if after.next().as_ref().map(|token| token.text().trim_end())
                != Some(formatter.text(span).trim_end())
            {
                return Err(FormatError::UnsafeComment {
                    offset: span.start as usize,
                });
            }
        }
        if after.next().is_some() {
            return Err(FormatError::UnsafeComment {
                offset: formatter.comments.last().unwrap().start as usize,
            });
        }
    }
    Ok(result)
}

impl std::fmt::Display for FormatError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Parse(error) => write!(f, "parse error: {}", error.message),
            Self::UnsafeComment { .. } => {
                f.write_str("formatting refused: a comment would change; source left unchanged")
            }
            Self::UnsafeStructure { reason, .. } => {
                write!(f, "formatting refused: {reason}; source left unchanged")
            }
        }
    }
}

/// Compare lowered programs, not a token bag: punctuation may be optional,
/// but grouping, names, visibility, attributes and initializers are not.
/// The original CST is reused rather than reparsing the input.
fn parsed_program(
    root: &SyntaxNode,
    source: &str,
) -> Result<crate::parser::ast::Program, FormatError> {
    crate::lower::lower_program(root, source).map_err(|errors| {
        let error = errors.into_iter().next().expect("lowering failed");
        FormatError::Parse(crate::cst::CstError {
            message: error.message,
            span: error.span,
            kind: error.kind,
        })
    })
}

fn verify_structure(
    before: &crate::parser::ast::Program,
    source: &str,
    output: &str,
) -> Result<SyntaxNode, FormatError> {
    let parse = CstParser::new(output, Lexer::new(output).tokenize_with_trivia()).parse();
    if let Some(error) = parse.errors.first() {
        return Err(FormatError::UnsafeStructure {
            offset: 0,
            reason: format!("formatted output does not parse: {}", error.message),
        });
    }
    let root = parse.syntax();
    let after = parsed_program(&root, output).map_err(|error| FormatError::UnsafeStructure {
        offset: 0,
        reason: format!("formatted output does not parse: {error}"),
    })?;
    if normalized_program(before, source) != normalized_program(&after, output) {
        return Err(FormatError::UnsafeStructure {
            offset: 0,
            reason: "formatted output changes the parsed program".into(),
        });
    }
    Ok(root)
}

fn normalized_program(program: &crate::parser::ast::Program, source: &str) -> serde_json::Value {
    use std::collections::HashSet;

    fn collect_written_gensym_references(
        value: &serde_json::Value,
        source: &str,
        written: &mut HashSet<String>,
    ) {
        match value {
            serde_json::Value::Object(fields) => {
                if let Some(name) = fields
                    .get("kind")
                    .and_then(|kind| kind.get("Identifier"))
                    .and_then(serde_json::Value::as_str)
                    .filter(|name| name.starts_with('$'))
                {
                    if fields
                        .get("span")
                        .and_then(|span| span.get("start"))
                        .and_then(serde_json::Value::as_u64)
                        .and_then(|start| source.get(start as usize..))
                        .is_some_and(|tail| tail.starts_with(name))
                    {
                        written.insert(name.to_owned());
                    }
                }
                for child in fields.values() {
                    collect_written_gensym_references(child, source, written);
                }
            }
            serde_json::Value::Array(values) => {
                for child in values {
                    collect_written_gensym_references(child, source, written);
                }
            }
            _ => {}
        }
    }

    fn rename_generated_references(
        value: &mut serde_json::Value,
        original: &str,
        canonical: &str,
        source: &str,
    ) {
        match value {
            serde_json::Value::Object(fields) => {
                if fields
                    .get("kind")
                    .and_then(|kind| kind.get("Identifier"))
                    .and_then(serde_json::Value::as_str)
                    == Some(original)
                {
                    let start = fields
                        .get("span")
                        .and_then(|span| span.get("start"))
                        .and_then(serde_json::Value::as_u64);
                    // Source-written identifiers, even ones that resemble a
                    // compiler gensym, must never be renamed by normalization.
                    if start.is_some_and(|start| {
                        !source
                            .get(start as usize..)
                            .is_some_and(|tail| tail.starts_with(original))
                    }) {
                        fields.get_mut("kind").unwrap()["Identifier"] =
                            serde_json::Value::String(canonical.into());
                    }
                }
                for child in fields.values_mut() {
                    rename_generated_references(child, original, canonical, source);
                }
            }
            serde_json::Value::Array(values) => {
                for child in values {
                    rename_generated_references(child, original, canonical, source);
                }
            }
            _ => {}
        }
    }

    fn normalize_caught_binding(
        fields: &mut serde_json::Map<String, serde_json::Value>,
        source: &str,
        next_generated: &mut usize,
        written: &HashSet<String>,
    ) -> Option<()> {
        let start = fields.get("span")?.get("start")?.as_u64()?;
        let end = fields.get("span")?.get("end")?.as_u64()?;
        let catch = fields
            .get_mut("kind")?
            .get_mut("Try")?
            .get_mut("catch")?
            .as_array_mut()?;
        let original = catch.first()?.as_str()?;
        if written.contains(original) {
            return None;
        }
        if original.strip_prefix("$caught")?.parse::<u64>().ok()? != start {
            return None;
        }
        let original = original.to_owned();
        let handler = catch.get_mut(1)?;
        // A synthesized handler is a Match spanning the owning try, unlike
        // any source-written catch block (which retains its own block span).
        if handler.pointer("/span/start")?.as_u64()? != start
            || handler.pointer("/span/end")?.as_u64()? != end
            || handler
                .pointer("/kind/Match/subject/kind/Identifier")?
                .as_str()?
                != original
        {
            return None;
        }
        let canonical = format!("\0formatter:caught:{}", *next_generated);
        *next_generated += 1;
        rename_generated_references(handler, &original, &canonical, source);
        catch[0] = serde_json::Value::String(canonical);
        Some(())
    }

    fn normalize_ignored_binding(
        fields: &mut serde_json::Map<String, serde_json::Value>,
        source: &str,
        written: &HashSet<String>,
    ) -> Option<()> {
        let start = fields.get("span")?.get("start")?.as_u64()?;
        let binding = fields.get_mut("pattern")?.pointer_mut("/kind/Binding")?;
        if written.contains(binding.as_str()?) {
            return None;
        }
        if binding
            .as_str()?
            .strip_prefix("$ignored")?
            .parse::<u64>()
            .ok()?
            != start
        {
            return None;
        }
        let mut lexer = Lexer::new(source.get(start as usize..)?);
        if lexer.next_token().kind != crate::lexer::token::TokenKind::Catch
            || lexer.next_token().kind != crate::lexer::token::TokenKind::LeftBrace
        {
            return None;
        }
        *binding = serde_json::Value::String("\0formatter:ignored".into());
        Some(())
    }

    fn normalize_pipe_binding(
        fields: &mut serde_json::Map<String, serde_json::Value>,
        source: &str,
        next_generated: &mut usize,
        written: &HashSet<String>,
    ) -> Option<()> {
        let id = fields.get("id")?.as_u64()?;
        let arms = fields
            .get_mut("kind")?
            .get_mut("Match")?
            .get_mut("arms")?
            .as_array_mut()?;
        if arms.len() != 1 {
            return None;
        }
        let arm = &mut arms[0];
        let start = arm.pointer("/pattern/span/start")?.as_u64()?;
        let end = arm.pointer("/pattern/span/end")?.as_u64()?;
        let original = arm.pointer("/pattern/kind/Binding")?.as_str()?;
        if written.contains(original) {
            return None;
        }
        // A projection's binding is synthetic and has a zero-width span;
        // source-written match patterns always consume their identifier.
        if start != end || original.strip_prefix("$pipe")?.parse::<u64>().ok()? != id {
            return None;
        }
        let original = original.to_owned();
        let canonical = format!("\0formatter:pipe:{}", *next_generated);
        *next_generated += 1;
        rename_generated_references(arm.get_mut("body")?, &original, &canonical, source);
        *arm.pointer_mut("/pattern/kind/Binding")? = serde_json::Value::String(canonical);
        Some(())
    }

    fn normalize_type_test_binding(
        fields: &mut serde_json::Map<String, serde_json::Value>,
        source: &str,
        written: &HashSet<String>,
    ) -> Option<()> {
        // `is Type` lowers to a generated binding and an Is guard. Its
        // `$is<source offset>` name is an identity, not a source identifier.
        // Recognize the complete lowering pair, and rewrite only its two
        // generated names; never normalize arbitrary identifiers or strings.
        let binding = fields.get("pattern")?.pointer("/kind/Binding")?.as_str()?;
        if written.contains(binding) {
            return None;
        }
        let start = fields.get("span")?.get("start")?.as_u64()?;
        if binding.strip_prefix("$is")?.parse::<u64>().ok()? != start {
            return None;
        }
        let spelling = source.get(start as usize..)?;
        let token = Lexer::new(spelling).next_token();
        if &spelling[token.span.start..token.span.end] != "is" {
            return None;
        }
        let generated = binding.to_owned();
        let mut test = fields.get_mut("guard")?.pointer_mut("/kind/Binary")?;
        if test.get("op")?.as_str()? == "And" {
            test = test.pointer_mut("/left/kind/Binary")?;
        }
        if test.get("op")?.as_str()? != "Is" {
            return None;
        }
        let reference = test.pointer_mut("/left/kind/Identifier")?;
        if reference.as_str()? != generated {
            return None;
        }
        *reference = serde_json::Value::String("\0formatter:type_test".into());
        *fields.get_mut("pattern")?.pointer_mut("/kind/Binding")? =
            serde_json::Value::String("\0formatter:type_test".into());
        Some(())
    }

    fn normalize(
        value: &mut serde_json::Value,
        source: &str,
        next_generated: &mut usize,
        written: &HashSet<String>,
    ) {
        match value {
            serde_json::Value::Object(fields) => {
                let _ = normalize_type_test_binding(fields, source, written);
                let _ = normalize_caught_binding(fields, source, next_generated, written);
                let _ = normalize_ignored_binding(fields, source, written);
                let _ = normalize_pipe_binding(fields, source, next_generated, written);
                // Span also occurs in tuple variants and fields such as
                // Assign.target, so normalize its serialized shape, not a
                // list of field names. User records are named entry arrays,
                // never arbitrary JSON maps that could resemble a Span.
                if fields.len() == 4
                    && ["start", "end", "line", "column"]
                        .iter()
                        .all(|key| fields.get(*key).is_some_and(serde_json::Value::is_u64))
                {
                    *value = serde_json::Value::Null;
                    return;
                }
                if fields.contains_key("kind") && fields.contains_key("ty") {
                    fields.remove("id");
                }
                for child in fields.values_mut() {
                    normalize(child, source, next_generated, written);
                }
            }
            serde_json::Value::Array(values) => {
                for child in values {
                    normalize(child, source, next_generated, written);
                }
            }
            _ => {}
        }
    }
    let mut value = serde_json::to_value(program).expect("untyped AST is serializable");
    // A source-written dollar name can collide with a lowerer's gensym.
    // Preserve such identities verbatim: changing its generated binder could
    // change capture, even when the source reference's spelling is unchanged.
    let mut written = HashSet::new();
    if ["$is", "$caught", "$ignored", "$pipe"]
        .iter()
        .any(|prefix| source.contains(prefix))
    {
        collect_written_gensym_references(&value, source, &mut written);
    }
    normalize(&mut value, source, &mut 0, &written);
    value
}

fn strip_trailing_whitespace(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for (i, line) in s.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
        }
        out.push_str(line.trim_end());
    }
    out
}

pub(crate) struct Formatter<'src> {
    source: &'src str,
    /// Sorted source spans. Each container owns only the gaps between its children.
    comments: Vec<SrcSpan>,
    empty_lines: Vec<u32>,
}

impl<'src> Formatter<'src> {
    fn new(source: &'src str, extra: ModuleExtra) -> Self {
        let mut comments = extra.comments;
        comments.extend(extra.doc_comments);
        comments.extend(extra.module_comments);
        comments.sort_by_key(|s| s.start);
        Self {
            source,
            comments,
            empty_lines: extra.empty_lines,
        }
    }

    pub(crate) fn fmt_node(&mut self, node: &SyntaxNode) -> Document {
        match node.kind() {
            SyntaxKind::PROGRAM => self.fmt_program(node),
            SyntaxKind::ITEM => self.fmt_item(node),
            SyntaxKind::EXPR_ITEM => self.fmt_expr_item(node),
            SyntaxKind::IMPORT_DECL => self.fmt_import(node),
            SyntaxKind::REEXPORT_DECL => self.fmt_reexport(node),
            SyntaxKind::CONST_DECL => self.fmt_const(node),
            SyntaxKind::ASSIGNMENT => self.fmt_assignment(node),
            SyntaxKind::FUNCTION_DECL => self.fmt_function(node),
            SyntaxKind::USE_DECL => self.fmt_use_decl(node),
            SyntaxKind::TYPE_DECL => self.fmt_type_decl(node),
            SyntaxKind::BLOCK_EXPR => self.fmt_block(node),
            SyntaxKind::FOR_EXPR
            | SyntaxKind::WHILE_EXPR
            | SyntaxKind::LOOP_EXPR
            | SyntaxKind::BREAK_EXPR
            | SyntaxKind::CONTINUE_EXPR => self.fmt_for(node),
            SyntaxKind::PIPE_EXPR => self.fmt_pipe(node),
            SyntaxKind::MATCH_EXPR => self.fmt_match(node),
            SyntaxKind::IF_EXPR => self.fmt_if(node),
            SyntaxKind::TRY_EXPR
            | SyntaxKind::CATCH_CLAUSE
            | SyntaxKind::FINALLY_CLAUSE
            | SyntaxKind::THROW_EXPR => self.fmt_exception(node),
            SyntaxKind::BINARY_EXPR | SyntaxKind::IMPLIES_EXPR => self.fmt_binary(node),
            SyntaxKind::UNARY_EXPR => self.fmt_unary(node),
            SyntaxKind::CALL_EXPR => self.fmt_call(node),
            SyntaxKind::TAGGED_TEMPLATE_EXPR => self.fmt_tagged_template(node),
            SyntaxKind::CONSTRUCT_EXPR => self.fmt_construct(node),
            SyntaxKind::BRACE_CONSTRUCT_EXPR => self.fmt_brace_construct(node),
            SyntaxKind::MEMBER_EXPR => self.fmt_member(node),
            SyntaxKind::INDEX_EXPR => self.fmt_index(node),
            SyntaxKind::UNWRAP_EXPR => self.fmt_unwrap(node),
            SyntaxKind::ARROW_EXPR => self.fmt_arrow(node),
            SyntaxKind::RETURN_EXPR => self.fmt_return(node),
            SyntaxKind::GROUPED_EXPR => self.fmt_grouped(node),
            SyntaxKind::TUPLE_EXPR => self.fmt_tuple(node),
            SyntaxKind::ARRAY_EXPR => self.fmt_array(node),
            SyntaxKind::VALUE_EXPR => self.fmt_wrapper_expr(node),
            SyntaxKind::PARSE_EXPR => self.fmt_parse_expr(node),
            SyntaxKind::MOCK_EXPR => self.fmt_mock_expr(node),
            SyntaxKind::JSX_ELEMENT => self.fmt_jsx(node),
            SyntaxKind::TYPE_DEF_UNION => self.fmt_union(node),
            SyntaxKind::TYPE_DEF_RECORD => self.fmt_record_def(node),
            SyntaxKind::TYPE_DEF_ALIAS => self.fmt_type_alias_def(node),
            SyntaxKind::TYPE_EXPR => self.fmt_type_expr(node),
            SyntaxKind::IMPL_BLOCK => self.fmt_impl_block(node),
            SyntaxKind::TRAIT_DECL => self.fmt_trait_decl(node),
            SyntaxKind::COLLECT_EXPR => pretty::concat(vec![
                pretty::str("collect "),
                self.fmt_expr_after_keyword(node, SyntaxKind::KW_COLLECT),
            ]),
            SyntaxKind::ASSERT_EXPR => pretty::concat(vec![
                pretty::str("assert "),
                self.fmt_expr_after_keyword(node, SyntaxKind::KW_ASSERT),
            ]),
            SyntaxKind::TEST_BLOCK | SyntaxKind::PROPERTY_BLOCK => self.fmt_test(node),
            // A single shorthand field also spells a one-expression closure
            // body. Don't introduce a comma or break its enclosing call.
            SyntaxKind::OBJECT_EXPR
                if !self.has_token(node, SyntaxKind::COMMA)
                    && node
                        .children()
                        .next()
                        .is_some_and(|field| !self.has_token(&field, SyntaxKind::COLON))
                    && !self
                        .between(node.text_range().start().into(), Self::content_end(node))
                        .is_empty() =>
            {
                self.fmt_block(node)
            }
            SyntaxKind::OBJECT_EXPR => self.fmt_list(node, "{", "}", false),
            _ => self.fmt_verbatim(node),
        }
    }

    // ── Program ─────────────────────────────────────────────────

    fn fmt_program(&mut self, node: &SyntaxNode) -> Document {
        let mut docs = Vec::new();
        let mut prev = 0;
        let mut was_import = false;
        for child in node.children() {
            let is_import = matches!(
                self.inner_decl_kind(&child),
                Some(SyntaxKind::IMPORT_DECL | SyntaxKind::REEXPORT_DECL)
            );
            let start = u32::from(child.text_range().start());
            let mut blank = !docs.is_empty() && !(was_import && is_import);
            let comments = self.between(prev, start);
            for &comment in comments {
                let inline = !docs.is_empty() && self.same_line(prev, comment.start);
                if inline {
                    docs.push(pretty::str(" "));
                } else if !docs.is_empty() {
                    docs.push(pretty::line());
                    if blank || self.has_empty_line_between(prev, comment.start) {
                        docs.push(pretty::line());
                    }
                }
                docs.push(pretty::str(self.text(comment)));
                prev = comment.end;
                blank = inline && blank;
            }
            if !docs.is_empty() {
                docs.push(pretty::line());
                if blank || !comments.is_empty() && self.has_empty_line_between(prev, start) {
                    docs.push(pretty::line());
                }
            }
            docs.push(self.fmt_node(&child));
            was_import = is_import;
            prev = Self::content_end(&child);
        }
        if docs.is_empty()
            && let Some(&first) = self.comments.first()
        {
            docs.push(pretty::str(self.text(first)));
            prev = first.end;
        }
        self.emit_gap(&mut docs, prev, self.source.len() as u32, false);
        pretty::concat(docs)
    }

    #[allow(clippy::unused_self)]
    fn inner_decl_kind(&self, node: &SyntaxNode) -> Option<SyntaxKind> {
        match node.kind() {
            SyntaxKind::ITEM => node
                .children()
                .find(|c| c.kind() != SyntaxKind::ATTRIBUTE)
                .map(|c| c.kind()),
            SyntaxKind::EXPR_ITEM => Some(SyntaxKind::EXPR_ITEM),
            other => Some(other),
        }
    }

    pub(crate) fn fmt_verbatim(&self, node: &SyntaxNode) -> Document {
        let start = usize::from(node.text_range().start());
        pretty::str(self.source[start..Self::content_end(node) as usize].trim())
    }

    // ── Comment handling ────────────────────────────────────────

    /// Check if the source has a blank line in `(from, to)` (exclusive both ends).
    pub(crate) fn has_empty_line_between(&self, from: u32, to: u32) -> bool {
        let idx = self.empty_lines.partition_point(|&off| off <= from);
        idx < self.empty_lines.len() && self.empty_lines[idx] < to
    }

    // ── CST query helpers ───────────────────────────────────────

    #[allow(clippy::unused_self)]
    pub(crate) fn has_token(&self, node: &SyntaxNode, kind: SyntaxKind) -> bool {
        node.children_with_tokens()
            .any(|t| t.as_token().is_some_and(|t| t.kind() == kind))
    }

    #[allow(clippy::unused_self)]
    pub(crate) fn first_ident(&self, node: &SyntaxNode) -> Option<String> {
        node.children_with_tokens()
            .filter_map(|t| t.into_token())
            .find(|t| t.kind() == SyntaxKind::IDENT)
            .map(|t| t.text().to_string())
    }

    pub(crate) fn collect_idents(&self, node: &SyntaxNode) -> Vec<String> {
        self.collect_idents_until(node, |_| false)
    }

    pub(crate) fn collect_idents_before_lparen(&self, node: &SyntaxNode) -> Vec<String> {
        self.collect_idents_until(node, |k| k == SyntaxKind::L_PAREN)
    }

    pub(crate) fn collect_idents_before_eq(&self, node: &SyntaxNode) -> Vec<String> {
        self.collect_idents_until(node, |k| k == SyntaxKind::EQUAL)
    }

    pub(crate) fn collect_idents_before_colon_or_eq(&self, node: &SyntaxNode) -> Vec<String> {
        self.collect_idents_until(node, |k| k == SyntaxKind::EQUAL || k == SyntaxKind::COLON)
    }

    #[allow(clippy::unused_self)]
    fn collect_idents_until(
        &self,
        node: &SyntaxNode,
        stop: impl Fn(SyntaxKind) -> bool,
    ) -> Vec<String> {
        let mut idents = Vec::new();
        for t in node.children_with_tokens() {
            if let Some(tok) = t.as_token() {
                if stop(tok.kind()) {
                    break;
                }
                if tok.kind() == SyntaxKind::IDENT {
                    idents.push(tok.text().to_string());
                }
            }
        }
        idents
    }

    #[allow(clippy::unused_self)]
    pub(crate) fn collect_destructure_fields(&self, node: &SyntaxNode) -> Vec<String> {
        let mut fields = Vec::new();
        let mut current_field: Option<String> = None;
        let mut saw_colon = false;

        for t in node.children_with_tokens() {
            if let Some(tok) = t.as_token() {
                match tok.kind() {
                    SyntaxKind::EQUAL => break,
                    SyntaxKind::IDENT => {
                        if saw_colon {
                            if let Some(ref mut field) = current_field {
                                field.push_str(": ");
                                field.push_str(tok.text());
                            }
                            saw_colon = false;
                        } else {
                            if let Some(field) = current_field.take() {
                                fields.push(field);
                            }
                            current_field = Some(tok.text().to_string());
                        }
                    }
                    SyntaxKind::COLON => saw_colon = true,
                    SyntaxKind::COMMA => {
                        if let Some(field) = current_field.take() {
                            fields.push(field);
                        }
                        saw_colon = false;
                    }
                    _ => {}
                }
            }
        }
        if let Some(field) = current_field {
            fields.push(field);
        }
        fields
    }

    #[allow(clippy::unused_self)]
    pub(crate) fn has_paren_destructuring(&self, node: &SyntaxNode) -> bool {
        for t in node.children_with_tokens() {
            if let Some(tok) = t.as_token() {
                if tok.kind() == SyntaxKind::L_PAREN {
                    return true;
                }
                if tok.kind() == SyntaxKind::EQUAL {
                    return false;
                }
            }
        }
        false
    }

    #[allow(clippy::unused_self)]
    pub(crate) fn has_brace_destructuring(&self, node: &SyntaxNode) -> bool {
        for t in node.children_with_tokens() {
            if let Some(tok) = t.as_token() {
                if tok.kind() == SyntaxKind::L_BRACE {
                    return true;
                }
                if tok.kind() == SyntaxKind::EQUAL {
                    return false;
                }
            }
        }
        false
    }

    #[allow(clippy::unused_self)]
    pub(crate) fn find_expr_after_eq(&self, node: &SyntaxNode) -> Option<SyntaxNode> {
        let mut past_eq = false;
        for child_or_tok in node.children_with_tokens() {
            if let Some(tok) = child_or_tok.as_token()
                && tok.kind() == SyntaxKind::EQUAL
            {
                past_eq = true;
            }
            if past_eq
                && let Some(child) = child_or_tok.into_node()
                && child.kind() != SyntaxKind::TYPE_EXPR
            {
                return Some(child);
            }
        }
        None
    }

    /// Format the expression after `=`
    pub(crate) fn fmt_expr_after_eq(&mut self, node: &SyntaxNode) -> Document {
        if let Some(expr) = self.find_expr_after_eq(node) {
            return self.fmt_node(&expr);
        }
        // Fall back to token expression
        let mut past_eq = false;
        for t in node.children_with_tokens() {
            if let Some(tok) = t.as_token() {
                if tok.kind() == SyntaxKind::EQUAL {
                    past_eq = true;
                    continue;
                }
                if past_eq && !tok.kind().is_trivia() {
                    return pretty::str(tok.text());
                }
            }
            if let Some(child) = t.into_node()
                && past_eq
            {
                return self.fmt_node(&child);
            }
        }
        pretty::nil()
    }

    /// Format expression after a keyword
    pub(crate) fn fmt_expr_after_keyword(
        &mut self,
        node: &SyntaxNode,
        keyword: SyntaxKind,
    ) -> Document {
        let mut past_kw = false;
        for t in node.children_with_tokens() {
            if let Some(tok) = t.as_token() {
                if tok.kind() == keyword {
                    past_kw = true;
                    continue;
                }
                if past_kw && !tok.kind().is_trivia() {
                    return pretty::str(tok.text());
                }
            }
            if let Some(child) = t.into_node()
                && past_kw
            {
                return self.fmt_node(&child);
            }
        }
        pretty::nil()
    }

    /// Get the first non-trivia, non-delimiter token text
    #[allow(clippy::unused_self)]
    pub(crate) fn first_content_token(&self, node: &SyntaxNode) -> Option<String> {
        node.children_with_tokens()
            .filter_map(|t| t.into_token())
            .find(|t| {
                !t.kind().is_trivia()
                    && !matches!(
                        t.kind(),
                        SyntaxKind::L_PAREN
                            | SyntaxKind::R_PAREN
                            | SyntaxKind::L_BRACKET
                            | SyntaxKind::R_BRACKET
                            | SyntaxKind::L_BRACE
                            | SyntaxKind::R_BRACE
                            | SyntaxKind::COMMA
                    )
            })
            .map(|t| t.text().to_string())
    }

    /// Check if a JSX element will format as multiline (heuristic).
    pub(crate) fn is_multiline_jsx(&self, node: &SyntaxNode) -> bool {
        if node.kind() != SyntaxKind::JSX_ELEMENT {
            return false;
        }
        if self.jsx_has_multiline_props(node) {
            return true;
        }
        let has_element_child = node.children().any(|c| c.kind() == SyntaxKind::JSX_ELEMENT);
        if has_element_child {
            return true;
        }
        let meaningful_children: Vec<_> = node
            .children()
            .filter(|c| {
                matches!(
                    c.kind(),
                    SyntaxKind::JSX_ELEMENT | SyntaxKind::JSX_EXPR_CHILD | SyntaxKind::JSX_TEXT
                ) && !(c.kind() == SyntaxKind::JSX_TEXT && c.text().to_string().trim().is_empty())
            })
            .collect();
        if meaningful_children.len() > 1 {
            return true;
        }
        if meaningful_children.len() == 1
            && meaningful_children[0].kind() == SyntaxKind::JSX_EXPR_CHILD
        {
            return self.jsx_expr_is_multiline_heuristic(&meaningful_children[0]);
        }
        false
    }

    /// Check if a JSX expression child contains multiline constructs.
    fn jsx_expr_is_multiline_heuristic(&self, node: &SyntaxNode) -> bool {
        node.descendants().any(|d| match d.kind() {
            SyntaxKind::MATCH_EXPR | SyntaxKind::BLOCK_EXPR => true,
            SyntaxKind::JSX_ELEMENT => self.jsx_has_multiline_props(&d),
            _ => false,
        })
    }
}
