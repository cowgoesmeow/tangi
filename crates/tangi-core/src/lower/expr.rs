use super::{
    Arg, Expr, ExprKind, Item, ItemKind, Lowerer, Param, ParamDestructure, Span, SyntaxKind,
    SyntaxNode, TangiLang, TypeExpr, UnaryOp,
};

impl Lowerer<'_> {
    /// Run after `use` has attached continuations to their stage calls. A
    /// projection then lowers to an ordinary irrefutable match binding.
    pub(super) fn lower_pipe_projections(expr: &mut Expr) {
        let ExprKind::Pipe { left, right } = &mut expr.kind else {
            return;
        };
        let mut name = None;
        visit_pipe_projections(right, &mut |root| {
            let name = name.get_or_insert_with(|| format!("$pipe{}", expr.id.0));
            root.kind = ExprKind::Identifier(name.clone());
        });
        let Some(name) = name else { return };
        // A bare slot in the same stage still denotes the whole pipe input.
        // Holes in nested calls remain partial-application parameters.
        bind_whole_pipe_input(right, &name);
        let binding_span = Span {
            end: left.span.start,
            ..left.span
        };
        let ExprKind::Pipe { left, right } = std::mem::replace(&mut expr.kind, ExprKind::Unit)
        else {
            unreachable!("projection lowering retains its pipe until the scoped binding is ready");
        };
        expr.kind = ExprKind::Match {
            subject: left,
            arms: vec![crate::parser::ast::MatchArm {
                pattern: crate::parser::ast::Pattern {
                    kind: crate::parser::ast::PatternKind::Binding(name),
                    span: binding_span,
                },
                guard: None,
                span: right.span,
                body: *right,
            }],
        };
    }

    fn lower_pipe(&self, left: Expr, right: Expr, span: Span) -> Expr {
        self.expr(
            ExprKind::Pipe {
                left: Box::new(left),
                right: Box::new(right),
            },
            span,
        )
    }

    fn lower_for_node(&mut self, node: &SyntaxNode, span: Span) -> Option<Expr> {
        let mut bindings = Vec::new();
        let mut is_async = false;
        for token in node
            .children_with_tokens()
            .filter_map(|child| child.into_token())
        {
            if token.text() == "in" {
                break;
            }
            if token.text() == "await" {
                is_async = true;
            } else if token.kind() == SyntaxKind::IDENT {
                bindings.push(token.text().to_owned());
            }
        }
        let mut children = node.children();
        let iterable = self.lower_expr_node(&children.next()?)?;
        let body = self.lower_expr_node(&children.next()?)?;
        Some(self.expr(
            ExprKind::For {
                bindings,
                iterable: Box::new(iterable),
                body: Box::new(body),
                is_async,
            },
            span,
        ))
    }

    fn lower_try_node(&mut self, node: &SyntaxNode, span: Span) -> Option<Expr> {
        let block = node
            .children()
            .find(|c| c.kind() == SyntaxKind::BLOCK_EXPR)?;
        let body = Box::new(self.lower_expr_node(&block)?);
        let clauses: Vec<_> = node
            .children()
            .filter(|c| c.kind() == SyntaxKind::CATCH_CLAUSE)
            .collect();
        let catch = if clauses.is_empty() {
            None
        } else if clauses.len() == 1
            && !clauses[0]
                .children()
                .any(|c| c.kind() == SyntaxKind::TYPE_EXPR)
        {
            let clause = &clauses[0];
            let name = self.collect_idents_direct(clause).into_iter().next();
            let block = clause
                .children()
                .find(|c| c.kind() == SyntaxKind::BLOCK_EXPR)?;
            Some((name, Box::new(self.lower_expr_node(&block)?)))
        } else {
            use crate::parser::ast::{BinOp, MatchArm, Pattern, PatternKind};
            let caught = format!("$caught{}", span.start);
            let mut arms = Vec::with_capacity(clauses.len() + 1);
            let mut exhaustive = false;
            for clause in clauses {
                let clause_span = self.node_span(&clause);
                let name = self
                    .collect_idents_direct(&clause)
                    .into_iter()
                    .next()
                    .unwrap_or_else(|| format!("$ignored{}", clause_span.start));
                let block = clause
                    .children()
                    .find(|c| c.kind() == SyntaxKind::BLOCK_EXPR)?;
                let handler = self.lower_expr_node(&block)?;
                let guard = if let Some(target) = clause
                    .children()
                    .find(|c| c.kind() == SyntaxKind::TYPE_EXPR)
                {
                    let ty = self.lower_type_expr(&target)?;
                    let right = self.expr(
                        ExprKind::Identifier(crate::parser::ast::type_expr_to_string(&ty)),
                        self.node_span(&target),
                    );
                    let left = self.expr(ExprKind::Identifier(name.clone()), clause_span);
                    Some(self.expr(
                        ExprKind::Binary {
                            left: Box::new(left),
                            op: BinOp::Is,
                            right: Box::new(right),
                        },
                        clause_span,
                    ))
                } else {
                    exhaustive = true;
                    None
                };
                arms.push(MatchArm {
                    pattern: Pattern {
                        kind: PatternKind::Binding(name),
                        span: clause_span,
                    },
                    guard,
                    body: handler,
                    span: clause_span,
                });
            }
            if !exhaustive {
                let value = self.expr(ExprKind::Identifier(caught.clone()), span);
                let rethrow = self.expr(ExprKind::Throw(Box::new(value)), span);
                arms.push(MatchArm {
                    pattern: Pattern {
                        kind: PatternKind::Wildcard,
                        span,
                    },
                    guard: None,
                    body: rethrow,
                    span,
                });
            }
            let subject = self.expr(ExprKind::Identifier(caught.clone()), span);
            let handler = self.expr(
                ExprKind::Match {
                    subject: Box::new(subject),
                    arms,
                },
                span,
            );
            Some((Some(caught), Box::new(handler)))
        };
        let finally = if let Some(clause) = node
            .children()
            .find(|c| c.kind() == SyntaxKind::FINALLY_CLAUSE)
        {
            let block = clause
                .children()
                .find(|c| c.kind() == SyntaxKind::BLOCK_EXPR)?;
            Some(Box::new(self.lower_expr_node(&block)?))
        } else {
            None
        };
        Some(self.expr(
            ExprKind::Try {
                body,
                catch,
                finally,
            },
            span,
        ))
    }

    fn lower_pipe_node(&mut self, node: &SyntaxNode) -> Option<Expr> {
        // Check for pipe-into-match: `x |> match { ... }`
        // If the last child node is a MATCH_EXPR without a subject, desugar
        // to `match x { ... }` by using the left side as the match subject.
        let last_child_node = node.children().last();
        let has_pipe_match = last_child_node
            .as_ref()
            .is_some_and(|c| c.kind() == SyntaxKind::MATCH_EXPR && self.is_subjectless_match(c));

        if has_pipe_match {
            // Lower the left side: collect all expressions except the match
            let match_node = last_child_node?;
            let mut left_exprs = Vec::new();
            for child_or_token in node.children_with_tokens() {
                match child_or_token {
                    rowan::NodeOrToken::Node(ref child) => {
                        if child.kind() != SyntaxKind::MATCH_EXPR
                            && let Some(expr) = self.lower_expr_node(child)
                        {
                            left_exprs.push(expr);
                        }
                    }
                    rowan::NodeOrToken::Token(ref token) => {
                        if !matches!(token.kind(), SyntaxKind::PIPE | SyntaxKind::PIPE_UNWRAP)
                            && let Some(expr) = self.token_to_expr(token)
                        {
                            left_exprs.push(expr);
                        }
                    }
                }
            }
            let left = left_exprs.into_iter().next()?;

            // Lower the match arms from the MATCH_EXPR node
            let mut arms = Vec::new();
            for child in match_node.children() {
                if child.kind() == SyntaxKind::MATCH_ARM {
                    self.lower_match_arms(&child, &mut arms);
                }
            }

            Some(self.expr(
                ExprKind::Match {
                    subject: Box::new(left),
                    arms,
                },
                self.node_span(node),
            ))
        } else {
            let exprs = self.lower_child_exprs(node);
            if exprs.len() >= 2 {
                let mut iter = exprs.into_iter();
                let left = iter.next()?;
                let right = iter.next()?;

                // `|>?` operator: wrap the pipe in Unwrap
                let is_pipe_unwrap = node.children_with_tokens().any(|ct| {
                    ct.as_token()
                        .is_some_and(|t| t.kind() == SyntaxKind::PIPE_UNWRAP)
                });
                let pipe_span = self.node_span(node);

                if is_pipe_unwrap {
                    Some(self.expr(
                        ExprKind::Unwrap(Box::new(self.lower_pipe(left, right, pipe_span))),
                        pipe_span,
                    ))
                } else if let ExprKind::Unwrap(inner) = right.kind {
                    // `a |> f?` restructure: lift `?` above the pipe → `(a |> f)?`
                    Some(self.expr(
                        ExprKind::Unwrap(Box::new(self.lower_pipe(left, *inner, pipe_span))),
                        pipe_span,
                    ))
                } else {
                    Some(self.lower_pipe(left, right, pipe_span))
                }
            } else {
                exprs.into_iter().next()
            }
        }
    }

    fn lower_implies_node(&mut self, node: &SyntaxNode, span: Span) -> Option<Expr> {
        let mut operands = Vec::new();
        let mut saw_left = false;
        let mut saw_operator = false;
        for element in node.children_with_tokens() {
            match element {
                rowan::NodeOrToken::Node(child) => {
                    if let Some(expr) = self.lower_expr_node(&child) {
                        operands.push(expr);
                        saw_left = true;
                    }
                }
                rowan::NodeOrToken::Token(token) => {
                    if saw_left
                        && !saw_operator
                        && token.kind() == SyntaxKind::IDENT
                        && token.text() == "implies"
                    {
                        saw_operator = true;
                    } else if let Some(expr) = self.token_to_expr(&token) {
                        operands.push(expr);
                        saw_left = true;
                    }
                }
            }
        }
        let mut operands = operands.into_iter();
        let left = operands.next()?;
        let right = operands.next()?;
        let negated = self.expr(
            ExprKind::Unary {
                op: super::UnaryOp::Not,
                operand: Box::new(left),
            },
            span,
        );
        Some(self.expr(
            ExprKind::Binary {
                left: Box::new(negated),
                op: super::BinOp::Or,
                right: Box::new(right),
            },
            span,
        ))
    }

    fn lower_member_node(&mut self, node: &SyntaxNode, span: Span) -> Option<Expr> {
        let exprs = self.lower_child_exprs(node);
        let object = exprs.into_iter().next()?;
        // Find the field name: the token AFTER the DOT
        let mut found_dot = matches!(
            object.kind,
            ExprKind::Unary {
                op: UnaryOp::Optional,
                ..
            }
        );
        let mut field = String::new();
        let mut field_span = span;
        for token in node.children_with_tokens() {
            if let Some(token) = token.as_token() {
                if token.kind() == SyntaxKind::DOT {
                    found_dot = true;
                } else if found_dot
                    && !matches!(token.kind(), SyntaxKind::WHITESPACE | SyntaxKind::COMMENT)
                {
                    field = Self::ident_text(token.text()).to_string();
                    field_span = self.token_span(token);
                    break;
                }
            }
        }
        // `Std` is the explicit standard-library namespace. Keep its
        // qualification in the name so local modules cannot capture it.
        if matches!(&object.kind, ExprKind::Identifier(name) if name == "Std")
            && node
                .first_token()
                .is_some_and(|token| token.text() == "Std")
        {
            return Some(self.expr(ExprKind::Identifier(format!("Std.{field}")), span));
        }
        // A called `.await()` is an ordinary JavaScript member call.
        // Bare `.await` is the postfix spelling of the await pipe.
        let called = node.parent().is_some_and(|parent| {
            parent.kind() == SyntaxKind::CALL_EXPR
                && parent.children().next().as_ref() == Some(node)
        });
        let named_await = matches!(&object.kind, ExprKind::Identifier(name) if name == "Promise");
        if field == "await" && !called && !named_await {
            let rhs = self.expr(ExprKind::Identifier("await".into()), field_span);
            return Some(self.expr(
                ExprKind::Pipe {
                    left: Box::new(object),
                    right: Box::new(rhs),
                },
                span,
            ));
        }
        Some(self.expr(
            ExprKind::Member {
                object: Box::new(object),
                field,
            },
            span,
        ))
    }

    fn lower_call_node(&mut self, node: &SyntaxNode, span: Span) -> Option<Expr> {
        let mut child_exprs = Vec::new();
        let mut args = Vec::new();

        for child in node.children() {
            match child.kind() {
                SyntaxKind::ARG => {
                    if let Some(arg) = self.lower_arg(&child) {
                        args.push(arg);
                    }
                }
                _ => {
                    if let Some(expr) = self.lower_expr_node(&child) {
                        child_exprs.push(expr);
                    }
                }
            }
        }

        // Also check for token-level expressions (ident, number, etc.)
        if child_exprs.is_empty()
            && let Some(expr) = self.lower_token_expr(node)
        {
            child_exprs.push(expr);
        }

        let callee = child_exprs.into_iter().next()?;

        // Collect type arguments from TYPE_EXPR children that appear
        // between the callee and the args (for generic calls like f<T>(x))
        let type_args: Vec<TypeExpr> = node
            .children()
            .filter(|c| c.kind() == SyntaxKind::TYPE_EXPR)
            .filter_map(|c| self.lower_type_expr(&c))
            .collect();

        Some(self.expr(
            ExprKind::Call {
                callee: Box::new(callee),
                type_args,
                args,
            },
            span,
        ))
    }

    fn lower_construct_node(&mut self, node: &SyntaxNode, span: Span) -> Option<Expr> {
        // Retain the qualifier so same-named variants cannot select
        // another enum's constructor during checking.
        let idents = self.collect_idents_before_lparen(node);
        let type_name = idents.join(".");

        let spread = None;
        let mut args = Vec::new();

        for child in node.children() {
            match child.kind() {
                SyntaxKind::SPREAD_EXPR => {
                    let inner = self.lower_child_exprs(&child).into_iter().next()?;
                    let spread =
                        self.expr(ExprKind::Spread(Box::new(inner)), self.node_span(&child));
                    args.push(Arg::Positional(spread));
                }
                SyntaxKind::ARG => {
                    if let Some(arg) = self.lower_arg(&child) {
                        args.push(arg);
                    }
                }
                _ => {}
            }
        }

        Some(self.expr(
            ExprKind::Construct {
                type_name,
                spread,
                args,
                syntax: crate::parser::ast::ConstructSyntax::Paren,
            },
            span,
        ))
    }

    fn lower_brace_construct_node(&mut self, node: &SyntaxNode, span: Span) -> Option<Expr> {
        let mut type_name = String::new();
        for tok in node.children_with_tokens() {
            if let Some(tok) = tok.as_token() {
                if tok.kind() == SyntaxKind::L_BRACE {
                    break;
                }
                if tok.kind() == SyntaxKind::IDENT {
                    type_name = Self::ident_text(tok.text()).to_string();
                }
            }
        }

        let spread = None;
        let mut args = Vec::new();

        for child in node.children() {
            match child.kind() {
                SyntaxKind::SPREAD_EXPR => {
                    let inner = self.lower_child_exprs(&child).into_iter().next()?;
                    let spread =
                        self.expr(ExprKind::Spread(Box::new(inner)), self.node_span(&child));
                    args.push(Arg::Positional(spread));
                }
                SyntaxKind::BRACE_CONSTRUCT_FIELD => {
                    if let Some(arg) = self.lower_brace_construct_field(&child) {
                        args.push(arg);
                    }
                }
                _ => {}
            }
        }

        Some(self.expr(
            ExprKind::Construct {
                type_name,
                spread,
                args,
                syntax: crate::parser::ast::ConstructSyntax::Brace,
            },
            span,
        ))
    }

    fn lower_match_node(&mut self, node: &SyntaxNode, span: Span) -> Option<Expr> {
        let mut subject = None;
        let mut arms = Vec::new();

        for child in node.children() {
            match child.kind() {
                SyntaxKind::MATCH_ARM => {
                    self.lower_match_arms(&child, &mut arms);
                }
                _ => {
                    if subject.is_none() {
                        subject = self.lower_expr_node(&child);
                        if subject.is_none() {
                            subject = self.lower_token_expr_in_node(&child);
                        }
                    }
                }
            }
        }

        // If subject wasn't a child node, try as token in match expr node directly
        if subject.is_none() {
            subject = self.lower_token_expr(node);
        }

        Some(self.expr(
            ExprKind::Match {
                subject: Box::new(subject?),
                arms,
            },
            span,
        ))
    }

    fn lower_if_node(&mut self, node: &SyntaxNode, span: Span) -> Option<Expr> {
        let mut branches = Vec::new();
        let mut current = node.clone();
        let otherwise = loop {
            let mut elements = current.children_with_tokens();
            let (condition, body) = {
                let mut expressions = elements.by_ref().filter_map(|element| match element {
                    rowan::NodeOrToken::Node(child) => self.lower_expr_node(&child),
                    rowan::NodeOrToken::Token(token) => self.token_to_expr(&token),
                });
                (expressions.next()?, expressions.next()?)
            };
            branches.push(crate::parser::ast::IfBranch { condition, body });
            let alternative = elements.find_map(|element| element.into_node())?;
            // A braced `else { if ... }` is not a continuation.
            if alternative.kind() == SyntaxKind::IF_EXPR {
                current = alternative;
            } else {
                break self.lower_expr_node(&alternative)?;
            }
        };
        Some(self.expr(
            ExprKind::If {
                branches,
                otherwise: Box::new(otherwise),
            },
            span,
        ))
    }

    fn lower_arrow_node(&mut self, node: &SyntaxNode, span: Span) -> Option<Expr> {
        let mut params = Vec::new();
        let mut body = None;

        for child in node.children() {
            match child.kind() {
                SyntaxKind::PARAM => {
                    if let Some(param) = self.lower_param(&child) {
                        params.push(param);
                    }
                }
                _ => {
                    if body.is_none() {
                        body = self.lower_expr_node(&child);
                    }
                }
            }
        }

        // If no child expression nodes, try token expr
        if body.is_none() {
            body = self.lower_token_expr_after_lambda_delim(node);
        }

        Some(self.expr(
            ExprKind::Arrow {
                async_fn: false,
                params,
                body: Box::new(body?),
            },
            span,
        ))
    }

    fn lower_object_node(&mut self, node: &SyntaxNode, span: Span) -> Option<Expr> {
        let mut fields = Vec::new();
        for child in node.children() {
            if child.kind() == SyntaxKind::OBJECT_FIELD {
                let key = child.children_with_tokens().find_map(|element| {
                    let token = element.into_token()?;
                    if token.kind().is_trivia() {
                        return None;
                    }
                    Some(if token.kind() == SyntaxKind::STRING {
                        self.unquote_string(token.text())
                    } else {
                        token.text().to_string()
                    })
                });
                if let Some(key) = key {
                    let value = self.lower_object_field_value(&child).unwrap_or_else(|| {
                        // Shorthand: { name } means { name: name }
                        self.expr(ExprKind::Identifier(key.clone()), self.node_span(&child))
                    });
                    fields.push((key, value));
                }
            } else if child.kind() == SyntaxKind::SPREAD_EXPR {
                if let Some(value) = self.lower_expr_node(&child) {
                    fields.push((String::new(), value));
                }
            }
        }
        Some(self.expr(ExprKind::Object(fields), span))
    }

    fn lower_parse_node(&mut self, node: &SyntaxNode, span: Span) -> Option<Expr> {
        // parse<T>(value) or parse<T> (pipe context, placeholder)
        let type_arg = node
            .children()
            .find(|c| c.kind() == SyntaxKind::TYPE_EXPR)
            .and_then(|c| self.lower_type_expr(&c))?;

        let value = self
            .lower_child_exprs(node)
            .into_iter()
            .next()
            .unwrap_or_else(|| self.expr(ExprKind::Placeholder, span));

        Some(self.expr(
            ExprKind::Parse {
                type_arg,
                value: Box::new(value),
            },
            span,
        ))
    }

    fn lower_mock_node(&mut self, node: &SyntaxNode, span: Span) -> Option<Expr> {
        // mock<T> or mock<T>(overrides...)
        let type_arg = node
            .children()
            .find(|c| c.kind() == SyntaxKind::TYPE_EXPR)
            .and_then(|c| self.lower_type_expr(&c))?;

        let mut overrides = Vec::new();
        for child in node.children() {
            if child.kind() == SyntaxKind::ARG
                && let Some(arg) = self.lower_arg(&child)
            {
                overrides.push(arg);
            }
        }

        Some(self.expr(
            ExprKind::Mock {
                type_arg,
                overrides,
            },
            span,
        ))
    }

    #[allow(clippy::cognitive_complexity)]
    #[allow(clippy::too_many_lines)]
    pub(super) fn lower_expr_node(&mut self, node: &SyntaxNode) -> Option<Expr> {
        let span = self.node_span(node);

        match node.kind() {
            SyntaxKind::FOR_EXPR => self.lower_for_node(node, span),
            SyntaxKind::WHILE_EXPR => {
                let mut children = node.children();
                let condition = Box::new(self.lower_expr_node(&children.next()?)?);
                let body = Box::new(self.lower_expr_node(&children.next()?)?);
                Some(self.expr(ExprKind::While { condition, body }, span))
            }
            SyntaxKind::LOOP_EXPR => {
                let body = Box::new(self.lower_expr_node(&node.children().next()?)?);
                Some(self.expr(ExprKind::Loop { body }, span))
            }
            SyntaxKind::BREAK_EXPR => {
                let value = self.lower_first_expr(node).map(Box::new);
                Some(self.expr(ExprKind::Break(value), span))
            }
            SyntaxKind::CONTINUE_EXPR => Some(self.expr(ExprKind::Continue, span)),
            SyntaxKind::THROW_EXPR => {
                let value = self.lower_child_exprs(node).into_iter().next()?;
                Some(self.expr(ExprKind::Throw(Box::new(value)), span))
            }
            SyntaxKind::TRY_EXPR => self.lower_try_node(node, span),
            SyntaxKind::PIPE_EXPR => self.lower_pipe_node(node),

            SyntaxKind::IMPLIES_EXPR => self.lower_implies_node(node, span),
            SyntaxKind::BINARY_EXPR => {
                let op = self.find_binary_op(node)?;
                let exprs = self.lower_child_exprs(node);
                if exprs.len() >= 2 {
                    let mut iter = exprs.into_iter();
                    let left = iter.next()?;
                    let right = iter.next()?;
                    Some(self.expr(
                        ExprKind::Binary {
                            left: Box::new(left),
                            op,
                            right: Box::new(right),
                        },
                        span,
                    ))
                } else {
                    None
                }
            }

            SyntaxKind::UNARY_EXPR => {
                let op = self.find_unary_op(node)?;
                let operand = if op == UnaryOp::New {
                    node.children()
                        .find_map(|child| self.lower_expr_node(&child))?
                } else if op == UnaryOp::Readonly {
                    node.children_with_tokens()
                        .skip(1)
                        .find_map(|element| match element {
                            rowan::NodeOrToken::Node(child) => self.lower_expr_node(&child),
                            rowan::NodeOrToken::Token(token) => self.token_to_expr(&token),
                        })?
                } else {
                    self.lower_child_exprs(node).into_iter().next()?
                };
                Some(self.expr(
                    ExprKind::Unary {
                        op,
                        operand: Box::new(operand),
                    },
                    span,
                ))
            }

            SyntaxKind::UNWRAP_EXPR => {
                let operand = self.lower_child_exprs(node).into_iter().next()?;
                Some(self.expr(ExprKind::Unwrap(Box::new(operand)), span))
            }

            SyntaxKind::MEMBER_EXPR => self.lower_member_node(node, span),

            SyntaxKind::INDEX_EXPR => {
                let exprs = self.lower_child_exprs(node);
                let mut iter = exprs.into_iter();
                let object = iter.next()?;
                let index = iter.next()?;
                Some(self.expr(
                    ExprKind::Index {
                        object: Box::new(object),
                        index: Box::new(index),
                    },
                    span,
                ))
            }

            SyntaxKind::CALL_EXPR => self.lower_call_node(node, span),

            SyntaxKind::TAGGED_TEMPLATE_EXPR => {
                let tag = self.lower_first_expr(node)?;
                let template = node
                    .children_with_tokens()
                    .filter_map(|ct| ct.into_token())
                    .find(|t| t.kind() == SyntaxKind::TEMPLATE_LITERAL)?;
                let template_start: usize = template.text_range().start().into();
                let parts = self.lower_template_literal(template.text(), template_start, true);
                Some(self.expr(
                    ExprKind::TaggedTemplate {
                        tag: Box::new(tag),
                        parts,
                    },
                    span,
                ))
            }

            SyntaxKind::CONSTRUCT_EXPR => self.lower_construct_node(node, span),

            SyntaxKind::BRACE_CONSTRUCT_EXPR => self.lower_brace_construct_node(node, span),

            SyntaxKind::ARROW_EXPR => self.lower_arrow_node(node, span),

            SyntaxKind::IF_EXPR => self.lower_if_node(node, span),

            SyntaxKind::MATCH_EXPR => self.lower_match_node(node, span),

            SyntaxKind::COLLECT_EXPR => {
                // collect { ... } — the child is a BLOCK_EXPR
                let mut items = Vec::new();
                for child in node.children() {
                    if child.kind() == SyntaxKind::BLOCK_EXPR {
                        for block_child in child.children() {
                            match block_child.kind() {
                                SyntaxKind::ITEM | SyntaxKind::EXPR_ITEM => {
                                    if let Some(item) = self.lower_item(&block_child) {
                                        items.push(item);
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                }
                Some(self.expr(ExprKind::Collect(items), span))
            }

            SyntaxKind::BLOCK_EXPR => {
                // Collect all child nodes first so we can look ahead for `use`
                let children: Vec<_> = node.children().collect();
                let items = self.lower_block_children(&children, span);
                Some(self.expr(ExprKind::Block(items), span))
            }

            SyntaxKind::PARSE_EXPR => self.lower_parse_node(node, span),

            SyntaxKind::MOCK_EXPR => self.lower_mock_node(node, span),

            SyntaxKind::VALUE_EXPR => {
                let inner = self.lower_first_expr_in(node)?;
                Some(self.expr(ExprKind::Value(Box::new(inner)), span))
            }

            SyntaxKind::GROUPED_EXPR => {
                let inner = self.lower_first_expr_in(node)?;
                Some(self.expr(ExprKind::Grouped(Box::new(inner)), span))
            }

            SyntaxKind::OBJECT_EXPR => self.lower_object_node(node, span),

            SyntaxKind::ARRAY_EXPR => {
                let elements = self.lower_child_exprs_and_tokens(node);
                Some(self.expr(ExprKind::Array(elements), span))
            }

            SyntaxKind::TUPLE_EXPR => {
                let elements = self.lower_child_exprs_and_tokens(node);
                if elements.is_empty() {
                    // Empty tuple: () → Unit
                    Some(self.expr(ExprKind::Unit, span))
                } else {
                    Some(self.expr(ExprKind::Tuple(elements), span))
                }
            }

            SyntaxKind::JSX_ELEMENT => {
                let element = self.lower_jsx_element(node);
                Some(self.expr(ExprKind::Jsx(element), span))
            }

            SyntaxKind::SPREAD_EXPR => {
                let inner = self.lower_first_expr_in(node)?;
                Some(self.expr(ExprKind::Spread(Box::new(inner)), span))
            }

            SyntaxKind::DOT_SHORTHAND => {
                let idents = self.collect_idents_direct(node);
                let field = idents.first()?.clone();

                // Check for binary op and RHS expression
                let predicate = self.find_binary_op(node).and_then(|op| {
                    // Find the RHS expression after the binary operator
                    let rhs = self.lower_expr_after_binary_op(node)?;
                    Some((op, Box::new(rhs)))
                });

                Some(self.expr(ExprKind::DotShorthand { field, predicate }, span))
            }

            // Error nodes, type expressions, patterns, and other non-expression nodes
            SyntaxKind::ERROR
            | SyntaxKind::TYPE_EXPR
            | SyntaxKind::TYPE_EXPR_FUNCTION
            | SyntaxKind::TYPE_EXPR_RECORD
            | SyntaxKind::TYPE_EXPR_TUPLE
            | SyntaxKind::TYPE_DEF_RECORD
            | SyntaxKind::TYPE_DEF_UNION
            | SyntaxKind::TYPE_DEF_ALIAS
            | SyntaxKind::TYPE_DEF_STRING_UNION
            | SyntaxKind::PARAM
            | SyntaxKind::PARAM_LIST
            | SyntaxKind::IMPORT_DECL
            | SyntaxKind::IMPORT_SPECIFIER
            | SyntaxKind::IMPORT_FOR_SPECIFIER
            | SyntaxKind::RECORD_FIELD
            | SyntaxKind::VARIANT
            | SyntaxKind::VARIANT_FIELD
            | SyntaxKind::MATCH_GUARD
            | SyntaxKind::OBJECT_FIELD => None,

            // For other kinds, try to extract token-level expressions
            _ => self.lower_token_expr_in_node(node),
        }
    }

    pub(super) fn lower_first_expr(&mut self, node: &SyntaxNode) -> Option<Expr> {
        // First try child nodes
        for child in node.children() {
            if let Some(expr) = self.lower_expr_node(&child) {
                return Some(expr);
            }
        }
        // Then try tokens
        self.lower_token_expr(node)
    }

    pub(super) fn lower_first_expr_in(&mut self, node: &SyntaxNode) -> Option<Expr> {
        self.lower_first_expr(node)
    }

    pub(super) fn lower_child_exprs(&mut self, node: &SyntaxNode) -> Vec<Expr> {
        // Walk children_with_tokens so we pick up both child nodes (like CALL_EXPR)
        // and bare tokens (like NUMBER, IDENT) that represent expression operands.
        let mut exprs = Vec::new();
        let mut runtime_operator = node.kind() == SyntaxKind::BINARY_EXPR
            && self.find_binary_op(node) == Some(super::BinOp::Is);

        for child_or_token in node.children_with_tokens() {
            match child_or_token {
                rowan::NodeOrToken::Node(child) => {
                    if child.kind() == SyntaxKind::TYPE_EXPR
                        && node.kind() == SyntaxKind::BINARY_EXPR
                        && self.find_binary_op(node) == Some(super::BinOp::Is)
                    {
                        if let Some(target) = self.lower_type_expr(&child) {
                            exprs.push(self.expr(
                                ExprKind::Identifier(crate::parser::ast::type_expr_to_string(
                                    &target,
                                )),
                                self.node_span(&child),
                            ));
                        }
                        continue;
                    }
                    if let Some(expr) = self.lower_expr_node(&child) {
                        exprs.push(expr);
                    }
                }
                rowan::NodeOrToken::Token(token) => {
                    if runtime_operator
                        && exprs.len() == 1
                        && token.kind() == SyntaxKind::IDENT
                        && token.text() == "is"
                    {
                        runtime_operator = false;
                        continue;
                    }
                    if let Some(expr) = self.token_to_expr(&token) {
                        exprs.push(expr);
                    }
                }
            }
        }

        exprs
    }

    pub(super) fn lower_child_exprs_and_tokens(&mut self, node: &SyntaxNode) -> Vec<Expr> {
        let mut exprs = Vec::new();

        for child_or_token in node.children_with_tokens() {
            match child_or_token {
                rowan::NodeOrToken::Node(child) => {
                    if let Some(expr) = self.lower_expr_node(&child) {
                        exprs.push(expr);
                    }
                }
                rowan::NodeOrToken::Token(token) => {
                    if let Some(expr) = self.token_to_expr(&token) {
                        exprs.push(expr);
                    }
                }
            }
        }

        exprs
    }

    pub(super) fn lower_token_expr(&mut self, node: &SyntaxNode) -> Option<Expr> {
        for token in node.children_with_tokens() {
            if let Some(token) = token.as_token()
                && let Some(expr) = self.token_to_expr(token)
            {
                return Some(expr);
            }
        }
        None
    }

    pub(super) fn lower_token_expr_in_node(&mut self, node: &SyntaxNode) -> Option<Expr> {
        self.lower_token_expr(node)
    }

    /// Lower the value expression from an OBJECT_FIELD node.
    /// An OBJECT_FIELD contains: IDENT COLON expr (or just IDENT for shorthand).
    /// We must skip the key IDENT and COLON tokens to find the value expression,
    /// otherwise `lower_first_expr` would pick up the key IDENT as the value.
    fn lower_object_field_value(&mut self, node: &SyntaxNode) -> Option<Expr> {
        // Check if there's a colon — if not, it's shorthand (no value to lower)
        let has_colon = node
            .children_with_tokens()
            .any(|t| t.as_token().is_some_and(|t| t.kind() == SyntaxKind::COLON));

        if !has_colon {
            // Shorthand: { name } — caller will create Identifier expr
            return None;
        }

        // First, try child expression nodes (these are unambiguous — they're always the value)
        for child in node.children() {
            if let Some(expr) = self.lower_expr_node(&child) {
                return Some(expr);
            }
        }

        // Then try tokens, but only those after the colon
        let mut saw_colon = false;
        for child_or_token in node.children_with_tokens() {
            if let Some(token) = child_or_token.as_token() {
                if token.kind() == SyntaxKind::COLON {
                    saw_colon = true;
                    continue;
                }
                if saw_colon && let Some(expr) = self.token_to_expr(token) {
                    return Some(expr);
                }
            }
        }
        None
    }

    pub(super) fn lower_token_expr_after_lambda_delim(
        &mut self,
        node: &SyntaxNode,
    ) -> Option<Expr> {
        // The lambda body can be a single token after `=>`.
        let mut found_arrow = false;
        for token in node.children_with_tokens() {
            if let Some(token) = token.as_token() {
                if token.kind() == SyntaxKind::FAT_ARROW {
                    found_arrow = true;
                    continue;
                }
                if found_arrow && let Some(expr) = self.token_to_expr(token) {
                    return Some(expr);
                }
            }
        }
        None
    }

    #[allow(clippy::unused_self)]
    pub(super) fn token_to_expr(&mut self, token: &rowan::SyntaxToken<TangiLang>) -> Option<Expr> {
        let span = self.token_span(token);
        let text = token.text();

        match token.kind() {
            SyntaxKind::NUMBER => Some(self.expr(ExprKind::Number(text.to_string()), span)),
            SyntaxKind::STRING => {
                Some(self.expr(ExprKind::String(self.unquote_string(text)), span))
            }
            SyntaxKind::TEMPLATE_LITERAL => {
                let parts = self.lower_template_literal(text, span.start, false);
                Some(self.expr(ExprKind::TemplateLiteral(parts), span))
            }
            SyntaxKind::BOOL => Some(self.expr(ExprKind::Bool(text == "true"), span)),
            SyntaxKind::NULL => Some(self.expr(ExprKind::Null, span)),
            SyntaxKind::IDENT => Some(self.expr(
                ExprKind::Identifier(Self::ident_text(text).to_string()),
                span,
            )),
            SyntaxKind::UNDERSCORE => Some(self.expr(ExprKind::Placeholder, span)),
            SyntaxKind::KW_CLEAR => Some(self.expr(ExprKind::Clear, span)),
            SyntaxKind::KW_UNCHANGED => Some(self.expr(ExprKind::Unchanged, span)),
            SyntaxKind::KW_TODO => Some(self.expr(ExprKind::Todo, span)),
            SyntaxKind::KW_UNREACHABLE => Some(self.expr(ExprKind::Unreachable, span)),
            SyntaxKind::KW_SELF => Some(self.expr(ExprKind::Identifier("self".to_string()), span)),
            _ => None,
        }
    }

    /// Lower a `BRACE_CONSTRUCT_FIELD` node into a named `Arg`. Both
    /// `{ name }` and `{ name: }` desugar to `{ name: name }` here.
    pub(super) fn lower_brace_construct_field(&mut self, node: &SyntaxNode) -> Option<Arg> {
        let span = self.node_span(node);
        let idents = self.collect_idents_direct(node);
        let label = idents.first()?.clone();
        let value = if self.has_token(node, SyntaxKind::COLON) {
            self.lower_expr_after_colon(node)
                .unwrap_or_else(|| self.expr(ExprKind::Identifier(label.clone()), span))
        } else {
            self.expr(ExprKind::Identifier(label.clone()), span)
        };
        Some(Arg::Named { label, value })
    }

    pub(super) fn lower_arg(&mut self, node: &SyntaxNode) -> Option<Arg> {
        let has_colon = self.has_token(node, SyntaxKind::COLON);
        if has_colon {
            let idents = self.collect_idents_direct(node);
            let label = idents.first()?.clone();
            // Find the expression after the colon
            let value = self.lower_expr_after_colon(node).unwrap_or_else(|| {
                // Punning: `label:` without value → `label: label`
                self.expr(ExprKind::Identifier(label.clone()), self.node_span(node))
            });
            Some(Arg::Named { label, value })
        } else {
            let expr = self.lower_first_expr(node)?;
            Some(Arg::Positional(expr))
        }
    }

    fn lower_expr_after_binary_op(&mut self, node: &SyntaxNode) -> Option<Expr> {
        let mut past_op = false;
        for child_or_token in node.children_with_tokens() {
            match child_or_token {
                rowan::NodeOrToken::Token(token) => {
                    let is_binop = matches!(
                        token.kind(),
                        SyntaxKind::EQUAL_EQUAL
                            | SyntaxKind::BANG_EQUAL
                            | SyntaxKind::LESS_THAN
                            | SyntaxKind::GREATER_THAN
                            | SyntaxKind::LESS_EQUAL
                            | SyntaxKind::GREATER_EQUAL
                            | SyntaxKind::AMP_AMP
                            | SyntaxKind::PIPE_PIPE
                            | SyntaxKind::PLUS
                            | SyntaxKind::MINUS
                            | SyntaxKind::STAR
                            | SyntaxKind::SLASH
                            | SyntaxKind::PERCENT
                    );
                    if is_binop {
                        past_op = true;
                        continue;
                    }
                    if past_op && let Some(expr) = self.token_to_expr(&token) {
                        return Some(expr);
                    }
                }
                rowan::NodeOrToken::Node(child) => {
                    if past_op {
                        return self.lower_expr_node(&child);
                    }
                }
            }
        }
        None
    }

    fn lower_expr_after_colon(&mut self, node: &SyntaxNode) -> Option<Expr> {
        let mut past_colon = false;
        for child_or_token in node.children_with_tokens() {
            match child_or_token {
                rowan::NodeOrToken::Token(token) => {
                    if token.kind() == SyntaxKind::COLON {
                        past_colon = true;
                        continue;
                    }
                    if past_colon && let Some(expr) = self.token_to_expr(&token) {
                        return Some(expr);
                    }
                }
                rowan::NodeOrToken::Node(child) => {
                    if past_colon {
                        return self.lower_expr_node(&child);
                    }
                }
            }
        }
        None
    }

    // ── Use desugaring ──────────────────────────────────────────

    /// Lower block children, desugaring any `use` declarations.
    /// When a `use` is encountered, all remaining children become the callback body.
    pub(super) fn lower_block_children(
        &mut self,
        children: &[SyntaxNode],
        block_span: Span,
    ) -> Vec<Item> {
        let mut items = Vec::with_capacity(children.len());
        let mut i = 0;

        while i < children.len() {
            let child = &children[i];

            // Check if this ITEM contains a USE_DECL
            if child.kind() == SyntaxKind::ITEM && self.item_contains_use(child) {
                // Desugar: use binding <- call becomes call(fn(binding) { rest... })
                if let Some(expr) = self.desugar_use(child, &children[i + 1..], block_span) {
                    items.push(Item {
                        kind: ItemKind::Expr(expr),
                        span: block_span,
                    });
                }
                // All remaining children are consumed by the use desugaring
                break;
            }

            match child.kind() {
                SyntaxKind::ITEM | SyntaxKind::EXPR_ITEM => {
                    if let Some(item) = self.lower_item(child) {
                        items.push(item);
                    }
                }
                _ => {}
            }
            i += 1;
        }

        items
    }

    /// Check if an ITEM node contains a USE_DECL child.
    #[allow(clippy::unused_self)]
    fn item_contains_use(&self, node: &SyntaxNode) -> bool {
        node.children()
            .any(|child| child.kind() == SyntaxKind::USE_DECL)
    }

    /// Desugar a `use` declaration into a function call with callback.
    ///
    /// `use x <- doSomething(arg)` with remaining items becomes:
    /// `doSomething(arg, fn(x) { remaining items... })`
    fn desugar_use(
        &mut self,
        use_item: &SyntaxNode,
        remaining: &[SyntaxNode],
        block_span: Span,
    ) -> Option<Expr> {
        let use_node = use_item
            .children()
            .find(|c| c.kind() == SyntaxKind::USE_DECL)?;

        let use_span = self.node_span(&use_node);

        // Walk the tokens between `use` and `<-` once, gathering both the
        // shape (object destructure vs bare idents) and the identifiers.
        let mut found_arrow = false;
        let mut has_lbrace = false;
        let mut bindings: Vec<String> = Vec::new();
        for token in use_node
            .children_with_tokens()
            .filter_map(|t| t.into_token())
        {
            match token.kind() {
                SyntaxKind::LEFT_ARROW => {
                    found_arrow = true;
                    break;
                }
                SyntaxKind::L_BRACE => has_lbrace = true,
                SyntaxKind::IDENT if !has_lbrace => {
                    bindings.push(Self::ident_text(token.text()).to_string());
                }
                _ => {}
            }
        }

        if !found_arrow {
            return None;
        }

        let call_expr = self.lower_use_call_expr(&use_node)?;
        let body_items = self.lower_block_children(remaining, block_span);
        let body = self.expr(ExprKind::Block(body_items), block_span);

        let params: Vec<Param> = if has_lbrace {
            let fields = self.collect_object_destructure_fields(&use_node, false);
            let synthetic_name = format!(
                "_{}",
                fields
                    .iter()
                    .map(|f| f.bound_name())
                    .collect::<Vec<_>>()
                    .join("_")
            );
            vec![Param {
                name: synthetic_name,
                field_binding: false,
                rest: false,
                type_ann: None,
                default: None,
                destructure: Some(ParamDestructure::Object(fields)),
                span: use_span,
            }]
        } else {
            bindings
                .into_iter()
                .map(|name| Param {
                    name,
                    field_binding: false,
                    rest: false,
                    type_ann: None,
                    default: None,
                    destructure: None,
                    span: use_span,
                })
                .collect()
        };

        let lambda = self.expr(
            ExprKind::Arrow {
                async_fn: false,
                params,
                body: Box::new(body),
            },
            use_span,
        );

        // Append the lambda as the last argument to the call
        Some(self.append_use_continuation(call_expr, lambda, use_span))
    }

    /// Thread the `use`-generated continuation into the RHS of `<-`.
    ///
    /// For pipes, the continuation must land on the piped-into function so the
    /// checker's lambda-param hints (derived from that function's signature)
    /// flow into the continuation. Wrapping the whole pipe as a callee —
    /// `(a |> f(x))(continuation)` — strands the continuation outside the
    /// hint-bearing call and the parameter types come back as `unknown`.
    fn append_use_continuation(&self, call_expr: Expr, lambda: Expr, use_span: Span) -> Expr {
        match call_expr.kind {
            ExprKind::Call {
                callee,
                type_args,
                mut args,
            } => {
                args.push(Arg::Positional(lambda));
                self.expr(
                    ExprKind::Call {
                        callee,
                        type_args,
                        args,
                    },
                    use_span,
                )
            }
            ExprKind::Pipe { left, right } => {
                let pipe_span = call_expr.span;
                let new_right = self.append_use_continuation(*right, lambda, use_span);
                self.expr(
                    ExprKind::Pipe {
                        left,
                        right: Box::new(new_right),
                    },
                    pipe_span,
                )
            }
            // Bare identifier / member / other: wrap it as a call with the lambda.
            _ => self.expr(
                ExprKind::Call {
                    callee: Box::new(call_expr),
                    type_args: Vec::new(),
                    args: vec![Arg::Positional(lambda)],
                },
                use_span,
            ),
        }
    }

    /// Lower the call expression from a USE_DECL node (everything after `<-`).
    fn lower_use_call_expr(&mut self, node: &SyntaxNode) -> Option<Expr> {
        let mut after_arrow = false;
        for child_or_token in node.children_with_tokens() {
            if let Some(token) = child_or_token.as_token() {
                if token.kind() == SyntaxKind::LEFT_ARROW {
                    after_arrow = true;
                    continue;
                }
                if after_arrow && !token.kind().is_trivia() {
                    return self.token_to_expr(token);
                }
            } else if after_arrow && let Some(child) = child_or_token.into_node() {
                return self.lower_expr_node(&child);
            }
        }
        None
    }
}

/// A pipe owns projections in its eager stage expressions, but never in a
/// nested stage, closure, match arm or block with its own lexical scope.
fn visit_pipe_projections(expr: &mut Expr, visit: &mut impl FnMut(&mut Expr)) {
    fn root(expr: &mut Expr) -> Option<&mut Expr> {
        if matches!(expr.kind, ExprKind::Placeholder) {
            return Some(expr);
        }
        match &mut expr.kind {
            ExprKind::Member { object, .. } | ExprKind::Grouped(object) => root(object),
            _ => None,
        }
    }
    crate::walk::walk_expr_mut(expr, &mut |expr| match &expr.kind {
        ExprKind::Arrow { .. }
        | ExprKind::Pipe { .. }
        | ExprKind::Match { .. }
        | ExprKind::Block(_)
        | ExprKind::For { .. }
        | ExprKind::While { .. }
        | ExprKind::Loop { .. }
        | ExprKind::Collect(_)
        | ExprKind::DotShorthand { .. } => false,
        ExprKind::Member { .. } => {
            if let Some(input) = root(expr) {
                visit(input);
                return false;
            }
            true
        }
        _ => true,
    });
}

fn bind_whole_pipe_input(stage: &mut Expr, name: &str) {
    match &mut stage.kind {
        ExprKind::Grouped(inner) => bind_whole_pipe_input(inner, name),
        ExprKind::Call { args, .. } => {
            for arg in args {
                let (Arg::Positional(value) | Arg::Named { value, .. }) = arg;
                if matches!(value.kind, ExprKind::Placeholder) {
                    value.kind = ExprKind::Identifier(name.to_owned());
                }
            }
        }
        _ => {}
    }
}
