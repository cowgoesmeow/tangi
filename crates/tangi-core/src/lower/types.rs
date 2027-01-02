use super::{
    FnTypeParam, Lowerer, RecordEntry, RecordField, RecordSpread, SyntaxKind, SyntaxNode, TypeDef,
    TypeExpr, TypeExprKind, Variant, VariantField,
};

impl Lowerer<'_> {
    /// Bounds and defaults also contain direct TYPE_EXPR children. Only a
    /// type after the parameter-list delimiter can be the written result.
    pub(super) fn function_return_annotation(&self, node: &SyntaxNode) -> Option<SyntaxNode> {
        let mut after_parameters = false;
        for element in node.children_with_tokens() {
            if let Some(token) = element.as_token() {
                after_parameters |= token.kind() == SyntaxKind::R_PAREN;
            } else if after_parameters
                && let Some(child) = element.into_node()
                && child.kind() == SyntaxKind::TYPE_EXPR
            {
                return Some(child);
            }
        }
        None
    }

    pub(super) fn lower_type_def_record(&mut self, node: &SyntaxNode) -> TypeDef {
        let mut entries = Vec::new();
        for child in node.children() {
            match child.kind() {
                SyntaxKind::RECORD_FIELD => {
                    if let Some(field) = self.lower_record_field(&child) {
                        entries.push(RecordEntry::Field(Box::new(field)));
                    }
                }
                SyntaxKind::RECORD_SPREAD => {
                    let span = self.node_span(&child);
                    // Lower the type expression inside the spread
                    let type_expr_node =
                        child.children().find(|c| c.kind() == SyntaxKind::TYPE_EXPR);
                    let type_expr = type_expr_node
                        .as_ref()
                        .and_then(|n| self.lower_type_expr(n));
                    // Extract the base type name for checker lookups
                    let type_name = type_expr
                        .as_ref()
                        .map(|te| match &te.kind {
                            TypeExprKind::Named { name, .. } | TypeExprKind::TypeOf(name) => {
                                name.clone()
                            }
                            _ => String::new(),
                        })
                        .or_else(|| self.collect_idents_direct(&child).first().cloned())
                        .unwrap_or_default();
                    if !type_name.is_empty() {
                        entries.push(RecordEntry::Spread(RecordSpread {
                            type_name,
                            type_expr,
                            span,
                        }));
                    }
                }
                _ => {}
            }
        }
        TypeDef::Record(entries)
    }

    pub(super) fn lower_type_def_union(&mut self, node: &SyntaxNode) -> TypeDef {
        let mut variants = Vec::new();

        for child in node.children() {
            if child.kind() == SyntaxKind::VARIANT
                && let Some(variant) = self.lower_variant(&child)
            {
                variants.push(variant);
            }
        }
        TypeDef::Union(variants)
    }

    pub(super) fn lower_type_def_alias(&mut self, node: &SyntaxNode) -> Option<TypeDef> {
        for child in node.children() {
            if child.kind() == SyntaxKind::TYPE_EXPR {
                let type_expr = self.lower_type_expr(&child)?;
                return Some(TypeDef::Alias(type_expr));
            }
        }
        None
    }

    pub(super) fn lower_type_def_string_literal_union(&mut self, node: &SyntaxNode) -> TypeDef {
        let mut variants = Vec::new();
        for token in node.children_with_tokens() {
            if let Some(token) = token.as_token()
                && token.kind() == SyntaxKind::STRING
            {
                variants.push(self.unquote_string(token.text()));
            }
        }
        TypeDef::StringLiteralUnion(variants)
    }

    pub(super) fn lower_variant(&mut self, node: &SyntaxNode) -> Option<Variant> {
        let span = self.node_span(node);
        let idents = self.collect_idents_direct(node);
        let name = idents.first()?.clone();

        let mut fields = Vec::new();
        for child in node.children() {
            if child.kind() == SyntaxKind::VARIANT_FIELD
                && let Some(field) = self.lower_variant_field(&child)
            {
                fields.push(field);
            }
        }

        Some(Variant { name, fields, span })
    }

    pub(super) fn lower_variant_field(&mut self, node: &SyntaxNode) -> Option<VariantField> {
        let span = self.node_span(node);
        let idents = self.collect_idents(node);

        // If there's an ident followed by a type expr, it's named
        let mut type_expr_node = None;
        for child in node.children() {
            if child.kind() == SyntaxKind::TYPE_EXPR {
                type_expr_node = Some(child);
                break;
            }
        }

        let type_ann = self.lower_type_expr(&type_expr_node?)?;

        // Check if first ident is the field name (before the colon)
        let has_colon = self.has_token(node, SyntaxKind::COLON);
        let name = if has_colon {
            idents.first().cloned()
        } else {
            None
        };

        Some(VariantField {
            name,
            type_ann,
            span,
        })
    }

    pub(super) fn lower_record_field(&mut self, node: &SyntaxNode) -> Option<RecordField> {
        let span = self.node_span(node);
        let idents = self.collect_idents_direct(node);
        let modifiers = idents
            .iter()
            .take(idents.len().saturating_sub(1))
            .take_while(|name| matches!(name.as_str(), "readonly" | "private"))
            .count();
        let readonly = idents[..modifiers].iter().any(|name| name == "readonly");
        let name = idents.get(modifiers)?.clone();

        let mut type_ann = None;
        for child in node.children() {
            if child.kind() == SyntaxKind::TYPE_EXPR {
                type_ann = self.lower_type_expr(&child);
                break;
            }
        }

        let default = self.lower_expr_after_eq(node);
        let mut type_ann = type_ann?;
        if readonly {
            type_ann = TypeExpr {
                kind: TypeExprKind::Named {
                    name: "__ReadonlyField".into(),
                    type_args: vec![type_ann],
                    bounds: Vec::new(),
                },
                span,
            };
        }

        Some(RecordField {
            sensitive: self.marker(node, "sensitive"),
            default_scope: None,
            name,
            type_ann,
            default,
            span,
        })
    }

    pub(super) fn lower_fn_type_param(&mut self, node: &SyntaxNode) -> Option<FnTypeParam> {
        let span = self.node_span(node);
        let label = self
            .has_token(node, SyntaxKind::COLON)
            .then(|| self.collect_idents_direct(node).first().cloned())
            .flatten();
        let type_expr_node = node
            .children()
            .find(|c| c.kind() == SyntaxKind::TYPE_EXPR)?;
        let type_ann = self.lower_type_expr(&type_expr_node)?;
        Some(FnTypeParam {
            label,
            optional: self.has_token(node, SyntaxKind::EQUAL),
            rest: self.has_token(node, SyntaxKind::DOT_DOT_DOT),
            type_ann,
            span,
        })
    }

    #[allow(clippy::too_many_lines)]
    pub(super) fn lower_type_expr(&mut self, node: &SyntaxNode) -> Option<TypeExpr> {
        let span = self.node_span(node);
        if self.has_token(node, SyntaxKind::NUMBER) || self.has_token(node, SyntaxKind::BOOL) {
            let name = node
                .children_with_tokens()
                .filter_map(|element| {
                    element.into_token().filter(|token| {
                        matches!(
                            token.kind(),
                            SyntaxKind::NUMBER | SyntaxKind::BOOL | SyntaxKind::MINUS
                        )
                    })
                })
                .map(|token| token.text().to_string())
                .collect::<String>();
            return Some(TypeExpr {
                kind: TypeExprKind::Named {
                    name,
                    type_args: Vec::new(),
                    bounds: Vec::new(),
                },
                span,
            });
        }
        if self.has_token(node, SyntaxKind::L_BRACKET)
            && node
                .children_with_tokens()
                .next()
                .is_some_and(|element| element.as_node().is_some())
        {
            let type_args = node
                .children()
                .filter(|child| child.kind() == SyntaxKind::TYPE_EXPR)
                .map(|child| self.lower_type_expr(&child))
                .collect::<Option<Vec<_>>>()?;
            return Some(TypeExpr {
                kind: TypeExprKind::Named {
                    name: "__Indexed".to_string(),
                    type_args,
                    bounds: Vec::new(),
                },
                span,
            });
        }
        if self.has_token(node, SyntaxKind::VERT_BAR) {
            let mut members = Vec::new();
            for child in node
                .children()
                .filter(|c| c.kind() == SyntaxKind::TYPE_EXPR)
            {
                let member = self.lower_type_expr(&child)?;
                match member.kind {
                    TypeExprKind::Named {
                        name, type_args, ..
                    } if name == "OneOf" => {
                        members.extend(type_args);
                    }
                    _ => members.push(member),
                }
            }
            return Some(TypeExpr {
                kind: TypeExprKind::Named {
                    name: "OneOf".to_string(),
                    type_args: members,
                    bounds: Vec::new(),
                },
                span,
            });
        }
        if self.has_token(node, SyntaxKind::NULL) {
            return Some(TypeExpr {
                kind: TypeExprKind::Named {
                    name: "null".to_string(),
                    type_args: Vec::new(),
                    bounds: Vec::new(),
                },
                span,
            });
        }

        // Intersection operands are complete child expressions, including groups.
        if self.has_token(node, SyntaxKind::AMP) {
            let mut types = Vec::new();
            for child in node
                .children()
                .filter(|child| child.kind() == SyntaxKind::TYPE_EXPR)
            {
                let ty = self.lower_type_expr(&child)?;
                match ty.kind {
                    TypeExprKind::Intersection(parts) => types.extend(parts),
                    _ => types.push(ty),
                }
            }
            return Some(TypeExpr {
                kind: TypeExprKind::Intersection(types),
                span,
            });
        }

        // Collect direct ident tokens
        let idents = self.collect_idents(node);

        // Check for parens → unit or function type
        let has_lparen = self.has_token(node, SyntaxKind::L_PAREN);
        let has_rparen = self.has_token(node, SyntaxKind::R_PAREN);
        let has_thin_arrow = self.has_token(node, SyntaxKind::THIN_ARROW);

        // Unit type: ()
        if has_lparen && has_rparen && idents.is_empty() && !has_thin_arrow {
            let child_type_exprs: Vec<_> = node
                .children()
                .filter(|c| c.kind() == SyntaxKind::TYPE_EXPR)
                .collect();
            if child_type_exprs.is_empty() {
                return Some(TypeExpr {
                    kind: TypeExprKind::Named {
                        name: "()".to_string(),
                        type_args: Vec::new(),
                        bounds: Vec::new(),
                    },
                    span,
                });
            }
            // Tuple type: (T, U) — parens with multiple child type exprs, no arrow
            if child_type_exprs.len() >= 2 {
                let types: Vec<TypeExpr> = child_type_exprs
                    .iter()
                    .filter_map(|c| self.lower_type_expr(c))
                    .collect();
                return Some(TypeExpr {
                    kind: TypeExprKind::Tuple(types),
                    span,
                });
            }
            if child_type_exprs.len() == 1 {
                return self.lower_type_expr(&child_type_exprs[0]);
            }
        }

        // Function type: (params) -> ReturnType
        if has_thin_arrow {
            let params: Vec<FnTypeParam> = node
                .children()
                .filter(|c| c.kind() == SyntaxKind::FN_TYPE_PARAM)
                .filter_map(|c| self.lower_fn_type_param(&c))
                .collect();
            let return_type = self
                .function_return_annotation(node)
                .and_then(|c| self.lower_type_expr(&c));

            if let Some(return_type) = return_type {
                return Some(TypeExpr {
                    kind: TypeExprKind::Function {
                        params,
                        type_params: self.collect_type_params(node),
                        return_type: Box::new(return_type),
                    },
                    span,
                });
            }
        }

        // Tuple: [T, U]
        let has_lbracket = self.has_token(node, SyntaxKind::L_BRACKET);
        if has_lbracket {
            let types: Vec<TypeExpr> = node
                .children()
                .filter(|c| c.kind() == SyntaxKind::TYPE_EXPR)
                .filter_map(|c| self.lower_type_expr(&c))
                .collect();
            return Some(TypeExpr {
                kind: TypeExprKind::Tuple(types),
                span,
            });
        }

        // Reuse record-alias lowering so inline records retain spreads as well
        // as ordinary fields. Composition uses the existing intersection AST.
        if self.has_token(node, SyntaxKind::L_BRACE) {
            let TypeDef::Record(entries) = self.lower_type_def_record(node) else {
                unreachable!("record lowering always produces record entries");
            };
            let mut fields = Vec::new();
            let mut parts = Vec::new();
            for entry in entries {
                match entry {
                    RecordEntry::Field(field) => fields.push(*field),
                    RecordEntry::Spread(spread) => {
                        if let Some(ty) = spread.type_expr {
                            parts.push(ty);
                        } else {
                            parts.push(TypeExpr {
                                kind: TypeExprKind::Named {
                                    name: spread.type_name,
                                    type_args: Vec::new(),
                                    bounds: Vec::new(),
                                },
                                span: spread.span,
                            });
                        }
                    }
                }
            }
            if parts.is_empty() {
                return Some(TypeExpr {
                    kind: TypeExprKind::Record(fields),
                    span,
                });
            }
            if !fields.is_empty() {
                parts.push(TypeExpr {
                    kind: TypeExprKind::Record(fields),
                    span,
                });
            }
            return Some(if parts.len() == 1 {
                parts.pop().unwrap()
            } else {
                TypeExpr {
                    kind: TypeExprKind::Intersection(parts),
                    span,
                }
            });
        }

        // typeof <ident> — check first token to avoid scanning all children
        let has_typeof = node
            .children_with_tokens()
            .next()
            .is_some_and(|first| first.kind() == SyntaxKind::KW_TYPEOF);
        if has_typeof && !idents.is_empty() {
            let name = idents.join(".");
            return Some(TypeExpr {
                kind: TypeExprKind::TypeOf(name),
                span,
            });
        }

        let string_lit = node.children_with_tokens().find_map(|t| {
            t.as_token()
                .filter(|tok| tok.kind() == SyntaxKind::STRING)
                .map(|tok| self.unquote_string(tok.text()))
        });
        if let Some(value) = string_lit {
            return Some(TypeExpr {
                kind: TypeExprKind::StringLiteral(value),
                span,
            });
        }

        // Named type with optional type args
        if !idents.is_empty() {
            // Join dotted names
            let name = match idents.join(".").as_str() {
                "Type.Key" => "KeyOf".to_owned(),
                "Type.Value" => "ValueOf".to_owned(),
                "Type.Element" => "ElementOf".to_owned(),
                _ => idents.join("."),
            };

            let type_args: Vec<TypeExpr> = node
                .children()
                .filter(|c| c.kind() == SyntaxKind::TYPE_EXPR)
                .filter_map(|c| self.lower_type_expr(&c))
                .collect();

            return Some(TypeExpr {
                kind: TypeExprKind::Named {
                    name,
                    type_args,
                    bounds: Vec::new(),
                },
                span,
            });
        }

        None
    }
}
