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
}

/// Format a parseable file, refusing to write if any comment would be lost.
pub fn format(source: &str) -> Option<String> {
    format_with_error(source).ok()
}

/// Format with the first parse error or the first comment that would change.
pub fn format_with_error(source: &str) -> Result<String, FormatError> {
    let tokens = Lexer::new(source).tokenize_with_trivia();
    let extra = ModuleExtra::from_tokens(source, &tokens);
    let parse = CstParser::new(source, tokens).parse();
    if let Some(error) = parse.errors.first() {
        return Err(FormatError::Parse(error.clone()));
    }
    let root = parse.syntax();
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
    if result != source && !formatter.comments.is_empty() {
        let output = Lexer::new(&result).tokenize_with_trivia();
        let after = output
            .iter()
            .filter(|t| {
                matches!(
                    crate::syntax::token_kind_to_syntax(&t.kind),
                    SyntaxKind::COMMENT | SyntaxKind::BLOCK_COMMENT
                )
            })
            .map(|t| result[t.span.start..t.span.end].trim_end());
        let mut after = after;
        for &span in &formatter.comments {
            if after.next() != Some(formatter.text(span).trim_end()) {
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
            SyntaxKind::FOR_EXPR => self.fmt_for(node),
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
