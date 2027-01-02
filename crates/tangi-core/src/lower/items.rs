use super::{
    ConstBinding, ConstDecl, DefaultExportDecl, ForBlock, ForImportSpecifier, FunctionDecl,
    ImportDecl, ImportSpecifier, Item, ItemKind, Lowerer, Param, ParamDestructure, ReExportDecl,
    ReExportSpecifier, RecordEntry, RecordField, SyntaxKind, SyntaxNode, TestBlock, TestStatement,
    TraitDecl, TraitMethod, TypeDecl, TypeDef, TypeExpr, TypeExprKind,
};

impl Lowerer<'_> {
    pub(super) fn lower_item(&mut self, node: &SyntaxNode) -> Option<Item> {
        let span = self.node_span(node);

        // Find the declaration node inside ITEM
        for child in node.children() {
            match child.kind() {
                SyntaxKind::IMPORT_DECL => {
                    let decl = self.lower_import(&child);
                    return Some(Item {
                        kind: ItemKind::Import(decl),
                        span,
                    });
                }
                SyntaxKind::REEXPORT_DECL => {
                    let decl = self.lower_reexport(&child);
                    return Some(Item {
                        kind: ItemKind::ReExport(decl),
                        span,
                    });
                }
                SyntaxKind::DEFAULT_EXPORT_DECL => {
                    let decl = self.lower_default_export(&child)?;
                    return Some(Item {
                        kind: ItemKind::DefaultExport(decl),
                        span,
                    });
                }
                SyntaxKind::ASSIGNMENT => {
                    let token = child.first_token()?;
                    let place = child
                        .children_with_tokens()
                        .take_while(|element| {
                            element
                                .as_token()
                                .is_none_or(|token| token.kind() != SyntaxKind::EQUAL)
                        })
                        .find_map(|element| element.into_node())
                        .and_then(|node| self.lower_expr_node(&node));
                    return Some(Item {
                        kind: ItemKind::Assign {
                            name: Self::ident_text(token.text()).to_owned(),
                            target: self.token_span(&token),
                            place: place.map(Box::new),
                            value: self.lower_expr_after_eq(&child)?,
                        },
                        span,
                    });
                }
                SyntaxKind::CONST_DECL => {
                    let decl = self.lower_const(&child, node)?;
                    return Some(Item {
                        kind: ItemKind::Const(decl),
                        span,
                    });
                }
                SyntaxKind::FUNCTION_DECL => {
                    let decl = self.lower_function(&child, node)?;
                    return Some(Item {
                        kind: ItemKind::Function(decl),
                        span,
                    });
                }
                SyntaxKind::TYPE_DECL => {
                    let decl = self.lower_type_decl(&child, node)?;
                    return Some(Item {
                        kind: ItemKind::TypeDecl(decl),
                        span,
                    });
                }
                SyntaxKind::IMPL_BLOCK => {
                    let exported = self.has_keyword(node, SyntaxKind::KW_EXPORT);
                    let internal = self.has_keyword(node, SyntaxKind::KW_INTERNAL);
                    let block = self.lower_impl_block(&child, exported || internal, internal)?;
                    return Some(Item {
                        kind: ItemKind::ForBlock(block),
                        span,
                    });
                }
                SyntaxKind::TRAIT_DECL => {
                    let decl = self.lower_trait_decl(&child, node)?;
                    return Some(Item {
                        kind: ItemKind::TraitDecl(decl),
                        span,
                    });
                }
                SyntaxKind::TEST_BLOCK | SyntaxKind::PROPERTY_BLOCK => {
                    let block = self.lower_test_block(&child);
                    return Some(Item {
                        kind: ItemKind::TestBlock(block),
                        span,
                    });
                }
                _ => {}
            }
        }

        // Could be an expression item directly in ITEM
        if let Some(expr) = self.lower_first_expr(node) {
            return Some(Item {
                kind: ItemKind::Expr(expr),
                span,
            });
        }

        None
    }

    fn lower_import(&mut self, node: &SyntaxNode) -> ImportDecl {
        let mut specifiers = Vec::new();
        let mut for_specifiers = Vec::new();
        let mut source = String::new();

        // Check if the import has braces (named imports) or not (default import)
        let has_braces = node.children_with_tokens().any(|child| {
            child
                .as_token()
                .is_some_and(|t| t.kind() == SyntaxKind::L_BRACE)
        });

        for child in node.children() {
            if child.kind() == SyntaxKind::IMPORT_SPECIFIER
                && let Some(spec) = self.lower_import_specifier(&child)
            {
                specifiers.push(spec);
            } else if child.kind() == SyntaxKind::IMPORT_FOR_SPECIFIER
                && let Some(spec) = self.lower_import_for_specifier(&child)
            {
                for_specifiers.push(spec);
            }
        }

        // Find the string token for the source
        for token in node.children_with_tokens() {
            if let Some(token) = token.as_token()
                && token.kind() == SyntaxKind::STRING
            {
                source = self.unquote_string(token.text());
            }
        }

        // If no braces and exactly one specifier, it's a default import
        let default_import = if !has_braces && specifiers.len() == 1 {
            let name = specifiers.remove(0).name;
            Some(name)
        } else {
            None
        };

        ImportDecl {
            default_import,
            specifiers,
            for_specifiers,
            source,
        }
    }

    fn lower_reexport(&mut self, node: &SyntaxNode) -> ReExportDecl {
        let mut specifiers = Vec::new();
        let mut source = String::new();

        for child in node.children() {
            if child.kind() == SyntaxKind::REEXPORT_SPECIFIER {
                let span = self.node_span(&child);
                let idents = self.collect_idents(&child);
                if let Some(name) = idents.first() {
                    let alias = idents.get(1).cloned();
                    specifiers.push(ReExportSpecifier {
                        name: name.clone(),
                        alias,
                        span,
                    });
                }
            }
        }

        for token in node.children_with_tokens() {
            if let Some(token) = token.as_token()
                && token.kind() == SyntaxKind::STRING
            {
                source = self.unquote_string(token.text());
            }
        }

        ReExportDecl { specifiers, source }
    }

    fn lower_default_export(&mut self, node: &SyntaxNode) -> Option<DefaultExportDecl> {
        let binding = node
            .children_with_tokens()
            .filter_map(|c| c.into_token())
            .find(|t| t.kind() == SyntaxKind::IDENT)?;
        Some(DefaultExportDecl {
            name: Self::ident_text(binding.text()).to_string(),
            name_span: self.token_span(&binding),
        })
    }

    fn lower_import_for_specifier(&mut self, node: &SyntaxNode) -> Option<ForImportSpecifier> {
        let span = self.node_span(node);
        let idents = self.collect_idents(node);
        let type_name = idents.first()?.clone();

        Some(ForImportSpecifier { type_name, span })
    }

    fn lower_import_specifier(&mut self, node: &SyntaxNode) -> Option<ImportSpecifier> {
        let span = self.node_span(node);
        let idents = self.collect_idents(node);

        let name = idents.first()?.clone();
        let alias = idents.get(1).cloned();

        Some(ImportSpecifier { name, alias, span })
    }

    fn lower_const(&mut self, node: &SyntaxNode, item_node: &SyntaxNode) -> Option<ConstDecl> {
        self.validate_const_attributes(item_node);
        let exported = self.has_keyword(item_node, SyntaxKind::KW_EXPORT);

        let mut binding = None;
        let mut type_ann = None;

        // Collect idents only before `=` to avoid capturing value-side idents
        let idents = self.collect_idents_before_eq(node);
        let has_lbracket = self.has_token_before_eq(node, SyntaxKind::L_BRACKET);
        let has_lbrace = self.has_token_before_eq(node, SyntaxKind::L_BRACE);
        let has_lparen = self.has_token_before_eq(node, SyntaxKind::L_PAREN);

        if has_lbracket {
            // `[a, b]` was rejected by the parser — don't lower into an AST
            // node so downstream passes don't operate on a malformed binding.
            return None;
        }

        if has_lparen
            && idents.len() >= 2
            && !node.children().any(|c| c.kind() == SyntaxKind::TYPE_EXPR)
        {
            // Tuple destructuring: const (a, b) = ...
            binding = Some(ConstBinding::Tuple(idents));
        } else if has_lbrace && !node.children().any(|c| c.kind() == SyntaxKind::TYPE_EXPR) {
            // Object destructuring — but only if { } is NOT a type expr's record
            // We need to check if the braces are for destructuring vs type annotation
            let fields = self.collect_object_destructure_fields(node, true);
            binding = Some(ConstBinding::Object(fields));
        } else if let Some(name) = idents.first() {
            binding = Some(ConstBinding::Name(name.clone()));
        }

        // Type annotation
        for child in node.children() {
            if child.kind() == SyntaxKind::TYPE_EXPR {
                type_ann = self.lower_type_expr(&child);
                break;
            }
        }

        // Value expression — find the expression after `=`
        let value = self.lower_expr_after_eq(node);

        Some(ConstDecl {
            satisfies: self.contract_names(item_node),
            internal: self.has_keyword(item_node, SyntaxKind::KW_INTERNAL),
            exported: exported || self.has_keyword(item_node, SyntaxKind::KW_INTERNAL),
            mutable: self.has_keyword(node, SyntaxKind::KW_LET),
            binding: binding?,
            type_ann,
            value: value?,
        })
    }

    pub(super) fn lower_function(
        &mut self,
        node: &SyntaxNode,
        item_node: &SyntaxNode,
    ) -> Option<FunctionDecl> {
        let exported = self.has_keyword(item_node, SyntaxKind::KW_EXPORT);

        let idents = self.collect_idents_direct(node);
        let name = idents.first()?.clone();

        // Collect type parameters: idents between < and >
        let type_params = self.collect_type_params(node);

        let mut params = Vec::with_capacity(
            node.children()
                .filter(|child| child.kind() == SyntaxKind::PARAM)
                .count(),
        );
        let mut return_type = None;
        let mut body = None;
        let mut predicate = None;
        let mut contracts = Vec::new();
        let return_annotation = self.function_return_annotation(node);

        for child in node.children() {
            match child.kind() {
                SyntaxKind::PARAM => {
                    if let Some(param) = self.lower_for_block_param(&child) {
                        params.push(param);
                    }
                }
                SyntaxKind::TYPE_EXPR if return_annotation.as_ref() == Some(&child) => {
                    if return_type.is_none() {
                        if self
                            .collect_idents_direct(&child)
                            .iter()
                            .any(|name| name == "is")
                        {
                            let mut parts = child
                                .children()
                                .filter(|n| n.kind() == SyntaxKind::TYPE_EXPR);
                            let parameter = self.lower_type_expr(&parts.next()?)?;
                            let target = self.lower_type_expr(&parts.next()?)?;
                            let parameter = parameter.base_name()?;
                            predicate = Some(Box::new((parameter, target)));
                            return_type = Some(crate::parser::ast::TypeExpr {
                                kind: crate::parser::ast::TypeExprKind::Named {
                                    name: "boolean".into(),
                                    type_args: Vec::new(),
                                    bounds: Vec::new(),
                                },
                                span: self.node_span(&child),
                            });
                        } else {
                            return_type = self.lower_type_expr(&child);
                        }
                    }
                }
                SyntaxKind::CONTRACT_CLAUSE => {
                    let kind = match self
                        .collect_idents_direct(&child)
                        .first()
                        .map(String::as_str)
                    {
                        Some("requires") => crate::parser::ast::ContractKind::Requires,
                        Some("ensures") => crate::parser::ast::ContractKind::Ensures,
                        Some("invariant") => crate::parser::ast::ContractKind::Invariant,
                        _ => continue,
                    };
                    contracts.push(crate::parser::ast::Contract {
                        kind,
                        condition: self.lower_first_expr(&child.children().next()?)?,
                        span: self.node_span(&child),
                    });
                }
                SyntaxKind::BLOCK_EXPR => {
                    body = self.lower_expr_node(&child);
                }
                _ => {}
            }
        }

        Some(FunctionDecl {
            inline: self.marker(item_node, "inline"),
            overload: false,
            overload_signatures: Vec::new(),
            signature_only: body.is_none() && self.has_token(node, SyntaxKind::SEMICOLON),
            satisfies: self.contract_names(item_node),
            internal: self.has_keyword(item_node, SyntaxKind::KW_INTERNAL),
            exported: exported || self.has_keyword(item_node, SyntaxKind::KW_INTERNAL),
            async_fn: self.has_keyword(node, SyntaxKind::KW_ASYNC),
            name,
            type_params,
            params,
            return_type,
            predicate,
            contracts,
            body: Box::new(body.unwrap_or_else(|| {
                self.expr(super::ExprKind::Block(Vec::new()), self.node_span(node))
            })),
        })
    }

    pub(super) fn lower_param(&mut self, node: &SyntaxNode) -> Option<Param> {
        let span = self.node_span(node);
        let idents = self.collect_idents(node);
        let has_lbrace = self.has_token(node, SyntaxKind::L_BRACE);

        let has_lparen = self.has_token(node, SyntaxKind::L_PAREN);

        let (name, destructure) = if has_lbrace {
            // Destructured param: { name, age } or { name: n, age: a }
            let fields = self.collect_object_destructure_fields(node, false);
            let synthetic_name = format!(
                "_{}",
                fields
                    .iter()
                    .map(|f| f.bound_name())
                    .collect::<Vec<_>>()
                    .join("_")
            );
            (synthetic_name, Some(ParamDestructure::Object(fields)))
        } else if has_lparen {
            // Tuple destructured param: (a, b)
            let fields: Vec<String> = idents.clone();
            let synthetic_name = format!("_{}", fields.join("_"));
            (synthetic_name, Some(ParamDestructure::Array(fields)))
        } else if self.has_token(node, SyntaxKind::UNDERSCORE) {
            // Discard the binding, not its positional slot. The emitter gives
            // repeated discards distinct, non-capturing parameter names.
            ("_".to_owned(), None)
        } else {
            (idents.first()?.clone(), None)
        };

        let mut type_ann = None;

        for child in node.children() {
            if child.kind() == SyntaxKind::TYPE_EXPR && type_ann.is_none() {
                type_ann = self.lower_type_expr(&child);
            }
        }

        // Default value: find expression after `=`
        let default = self.lower_expr_after_eq(node).map(Box::new);

        Some(Param {
            name,
            field_binding: self.has_token(node, SyntaxKind::KW_SELF)
                && self.has_token(node, SyntaxKind::DOT),
            rest: self.has_token(node, SyntaxKind::DOT_DOT_DOT),
            type_ann,
            default,
            destructure,
            span,
        })
    }

    fn lower_type_decl(&mut self, node: &SyntaxNode, item_node: &SyntaxNode) -> Option<TypeDecl> {
        let exported = self.has_keyword(item_node, SyntaxKind::KW_EXPORT);
        let brand = self.has_keyword(node, SyntaxKind::KW_BRAND);
        let (mut attrs, opaque) = self.type_attributes(
            item_node,
            brand,
            self.has_keyword(node, SyntaxKind::KW_STRUCT),
        );
        let structural = self.has_keyword(node, SyntaxKind::KW_TYPE);

        // Collect idents: first is name, rest are type params
        let idents = self.collect_idents_direct(node);
        let name = idents.first()?.clone();
        let type_params = idents[1..].to_vec();

        let mut def = None;
        for child in node.children() {
            match child.kind() {
                SyntaxKind::TYPE_DEF_RECORD => {
                    let record_def = self.lower_type_def_record(&child);
                    def = Some(if structural {
                        self.record_def_to_structural_alias(record_def, &child)
                    } else {
                        record_def
                    });
                }
                SyntaxKind::TYPE_DEF_UNION => {
                    def = Some(self.lower_type_def_union(&child));
                }
                SyntaxKind::TYPE_DEF_ALIAS => {
                    def = Some(self.lower_type_def_alias(&child)?);
                }
                SyntaxKind::TYPE_DEF_STRING_UNION => {
                    def = Some(self.lower_type_def_string_literal_union(&child));
                }
                _ => {}
            }
        }
        for field in node
            .children()
            .filter(|child| child.kind() == SyntaxKind::TYPE_DEF_RECORD)
            .flat_map(|record| record.children())
            .filter(|child| child.kind() == SyntaxKind::RECORD_FIELD)
        {
            let names = self.collect_idents_direct(&field);
            let modifiers = names
                .iter()
                .take(names.len().saturating_sub(1))
                .take_while(|name| matches!(name.as_str(), "private" | "readonly"))
                .count();
            if names[..modifiers].iter().any(|name| name == "private") {
                if attrs.class.is_none() {
                    self.errors.push(crate::parser::ParseError {
                        message: "private storage requires `#[class]`".into(),
                        span: self.node_span(&field),
                        kind: crate::parser::ParseErrorKind::General,
                    });
                }
                if let Some(name) = names.get(modifiers) {
                    attrs.private_fields.push(name.clone());
                }
            }
        }

        Some(TypeDecl {
            attrs,
            internal: self.has_keyword(item_node, SyntaxKind::KW_INTERNAL),
            exported: exported || self.has_keyword(item_node, SyntaxKind::KW_INTERNAL),
            opaque,
            name,
            type_params,
            def: def?,
        })
    }

    /// Fold spreads in a structural record into an intersection.
    fn record_def_to_structural_alias(
        &mut self,
        def: TypeDef,
        record_node: &SyntaxNode,
    ) -> TypeDef {
        let entries = match def {
            TypeDef::Record(entries) => entries,
            other => return other,
        };
        let span = self.node_span(record_node);
        for entry in &entries {
            if let RecordEntry::Field(field) = entry
                && let Some(default) = &field.default
            {
                self.errors.push(crate::parser::ParseError {
                    message: "field defaults require a struct declaration".into(),
                    span: default.span,
                    kind: crate::parser::ParseErrorKind::General,
                });
            }
        }
        let has_spread = entries.iter().any(|e| matches!(e, RecordEntry::Spread(_)));

        if !has_spread {
            let fields = entries
                .into_iter()
                .filter_map(|e| match e {
                    RecordEntry::Field(f) => Some(*f),
                    RecordEntry::Spread(_) => None,
                })
                .collect();
            return TypeDef::Alias(TypeExpr {
                kind: TypeExprKind::Record(fields),
                span,
            });
        }

        let mut parts: Vec<TypeExpr> = Vec::new();
        let mut pending: Vec<RecordField> = Vec::with_capacity(entries.len());
        for entry in entries {
            match entry {
                RecordEntry::Field(f) => pending.push(*f),
                RecordEntry::Spread(s) => {
                    if !pending.is_empty() {
                        parts.push(TypeExpr {
                            kind: TypeExprKind::Record(std::mem::take(&mut pending)),
                            span,
                        });
                    }
                    if let Some(te) = s.type_expr {
                        parts.push(te);
                    }
                }
            }
        }
        if !pending.is_empty() {
            parts.push(TypeExpr {
                kind: TypeExprKind::Record(pending),
                span,
            });
        }

        TypeDef::Alias(TypeExpr {
            kind: TypeExprKind::Intersection(parts),
            span,
        })
    }

    /// Only trait implementations carry a direct trait identifier.
    fn lower_impl_block(
        &mut self,
        node: &SyntaxNode,
        item_exported: bool,
        item_internal: bool,
    ) -> Option<ForBlock> {
        let span = self.node_span(node);

        let mut trait_name = None;
        let mut trait_name_span = None;
        let mut type_name = None;
        let mut functions = Vec::new();
        let mut modifier = None;

        for child_or_token in node.children_with_tokens() {
            match child_or_token {
                rowan::NodeOrToken::Token(token) => {
                    if matches!(
                        token.kind(),
                        SyntaxKind::KW_EXPORT | SyntaxKind::KW_INTERNAL
                    ) {
                        modifier = Some(token.kind() == SyntaxKind::KW_INTERNAL);
                    } else if trait_name.is_none() && token.kind() == SyntaxKind::IDENT {
                        trait_name = Some(Self::ident_text(token.text()).to_string());
                        trait_name_span = Some(self.token_span(&token));
                    }
                }
                rowan::NodeOrToken::Node(child) => match child.kind() {
                    SyntaxKind::TYPE_EXPR if type_name.is_none() => {
                        type_name = self.lower_type_expr(&child);
                    }
                    SyntaxKind::FUNCTION_DECL => {
                        if let Some(mut decl) = self.lower_function(&child, &child) {
                            decl.exported = modifier.is_some() || item_exported;
                            decl.internal = modifier.unwrap_or(item_internal);
                            functions.push(decl);
                        }
                        modifier = None;
                    }
                    _ => {}
                },
            }
        }
        let mut function_items = functions
            .into_iter()
            .map(|function| Item {
                span: function.body.span,
                kind: ItemKind::Function(function),
            })
            .collect();
        self.group_overload_items(&mut function_items);
        let functions = function_items
            .into_iter()
            .filter_map(|item| match item.kind {
                ItemKind::Function(function) => Some(function),
                _ => None,
            })
            .collect();

        Some(ForBlock {
            origin: None,
            type_name: type_name?,
            trait_name,
            trait_name_span,
            functions,
            span,
        })
    }

    fn lower_trait_decl(&mut self, node: &SyntaxNode, item_node: &SyntaxNode) -> Option<TraitDecl> {
        let exported = self.has_keyword(item_node, SyntaxKind::KW_EXPORT);
        let span = self.node_span(node);

        let idents = self.collect_idents_direct(node);
        let name = idents.first()?.clone();

        let mut methods = Vec::new();
        for child in node.children() {
            if child.kind() == SyntaxKind::FUNCTION_DECL
                && let Some(method) = self.lower_trait_method(&child)
            {
                methods.push(method);
            }
        }

        Some(TraitDecl {
            internal: self.has_keyword(item_node, SyntaxKind::KW_INTERNAL),
            exported: exported || self.has_keyword(item_node, SyntaxKind::KW_INTERNAL),
            name,
            methods,
            span,
        })
    }

    fn lower_trait_method(&mut self, node: &SyntaxNode) -> Option<TraitMethod> {
        let span = self.node_span(node);

        let idents = self.collect_idents_direct(node);
        let name = idents.first()?.clone();

        let mut params = Vec::new();
        let mut return_type = None;
        let mut body = None;
        let return_annotation = self.function_return_annotation(node);

        for child in node.children() {
            match child.kind() {
                SyntaxKind::PARAM => {
                    if let Some(param) = self.lower_for_block_param(&child) {
                        params.push(param);
                    }
                }
                SyntaxKind::TYPE_EXPR if return_annotation.as_ref() == Some(&child) => {
                    if return_type.is_none() {
                        return_type = self.lower_type_expr(&child);
                    }
                }
                SyntaxKind::BLOCK_EXPR => {
                    body = self.lower_expr_node(&child);
                }
                _ => {}
            }
        }

        Some(TraitMethod {
            name,
            type_params: self.collect_type_params(node),
            params,
            return_type,
            body,
            span,
        })
    }

    fn lower_for_block_param(&mut self, node: &SyntaxNode) -> Option<Param> {
        let span = self.node_span(node);

        // Check if this is a `self` parameter
        let has_self = self.has_keyword(node, SyntaxKind::KW_SELF);
        if has_self && !self.has_token(node, SyntaxKind::DOT) {
            return Some(Param {
                name: "self".to_string(),
                field_binding: false,
                rest: false,
                type_ann: None,
                default: None,
                destructure: None,
                span,
            });
        }

        // Regular parameter
        self.lower_param(node)
    }

    fn lower_test_block(&mut self, node: &SyntaxNode) -> TestBlock {
        let span = self.node_span(node);

        // Find the string token for the test name
        let mut name = String::new();
        for token in node.children_with_tokens() {
            if let Some(token) = token.as_token()
                && token.kind() == SyntaxKind::STRING
            {
                name = self.unquote_string(token.text());
                break;
            }
        }

        // Lower body: let bindings, assert expressions, and regular expressions
        let mut body = Vec::new();
        for child in node.children() {
            match child.kind() {
                SyntaxKind::ASSERT_EXPR => {
                    let assert_span = self.node_span(&child);
                    if let Some(expr) = self.lower_first_expr(&child) {
                        body.push(TestStatement::Assert(expr, assert_span));
                    }
                }
                SyntaxKind::ITEM => {
                    // `let NAME = expr` inside a test block — reuses the
                    // top-level ConstDecl lowering path.
                    for sub in child.children() {
                        if sub.kind() == SyntaxKind::CONST_DECL
                            && let Some(decl) = self.lower_const(&sub, &child)
                        {
                            body.push(TestStatement::Let(decl, self.node_span(&sub)));
                        }
                    }
                }
                _ => {
                    if let Some(expr) = self.lower_expr_node(&child) {
                        body.push(TestStatement::Expr(expr));
                    }
                }
            }
        }

        let params = node
            .children()
            .filter(|child| child.kind() == SyntaxKind::PARAM)
            .filter_map(|child| self.lower_param(&child))
            .collect();
        TestBlock {
            name,
            params,
            body,
            span,
        }
    }
}
