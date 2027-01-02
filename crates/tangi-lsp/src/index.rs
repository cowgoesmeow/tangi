//! Symbol indexing driven off the typed AST.
//!
//! `SymbolIndex::build` walks a `TypedProgram` and records each
//! declaration, import, binding, and record field as a `Symbol`. The
//! checker's resolved `name_types` / `name_type_map` maps are folded in
//! at build time so `Symbol.detail` is the final hover string and
//! `first_param_type` is the resolved `Type`.

use std::collections::HashMap;
use std::sync::Arc;

use tower_lsp::lsp_types::{CompletionItemKind, SymbolKind};

use tangi_core::checker::{Type, simple_resolve_type_expr};
use tangi_core::formatter;
pub(super) use tangi_core::parser::ast::type_expr_to_string;
use tangi_core::parser::ast::{
    Arg, ConstBinding, ContractKind, ExprKind, FunctionDecl, ItemKind, JsxChild, JsxElementKind,
    JsxProp, LiteralPattern, PatternKind, RecordEntry, TypeDef, TypeExpr, TypeExprKind, TypedArg,
    TypedExpr, TypedItem, TypedJsxElement, TypedParam, TypedProgram, UnaryOp, VariantField,
};

pub(super) fn symbol_kind_to_completion(kind: SymbolKind) -> CompletionItemKind {
    match kind {
        SymbolKind::FUNCTION => CompletionItemKind::FUNCTION,
        SymbolKind::CONSTANT => CompletionItemKind::CONSTANT,
        SymbolKind::VARIABLE => CompletionItemKind::VARIABLE,
        SymbolKind::TYPE_PARAMETER => CompletionItemKind::CLASS,
        SymbolKind::ENUM_MEMBER => CompletionItemKind::ENUM_MEMBER,
        SymbolKind::INTERFACE => CompletionItemKind::INTERFACE,
        _ => CompletionItemKind::TEXT,
    }
}

/// A symbol defined in a document.
#[derive(Debug, Clone)]
pub(super) struct Symbol {
    pub(super) name: String,
    pub(super) kind: SymbolKind,
    /// Byte offset range in the source
    pub(super) start: usize,
    pub(super) end: usize,
    /// The source module for imported symbols
    pub(super) import_source: Option<String>,
    /// Type signature for hover
    pub(super) detail: String,
    /// First parameter's resolved `Type`. Consulted by pipe-aware
    /// completion ranking to decide whether a function can sit on the
    /// right of `|>` given the piped expression's type.
    pub(super) first_param_type: Option<Arc<Type>>,
    /// Parent of a property or an inherent method callable with dot syntax.
    pub(super) owner_type: Option<String>,
    pub(super) has_receiver: bool,
    /// For `ENUM_MEMBER` variants: shape of the declared field list. Drives
    /// match-arm completion to insert the right snippet — `Variant`, `Variant(..)`,
    /// or `Variant { .. }` — instead of always plain `Variant`.
    pub(super) variant_shape: Option<VariantShapeHint>,
    infer_return: bool,
}

/// Summary of a variant declaration's field list, used by LSP completion.
#[derive(Debug, Clone)]
pub(super) enum VariantShapeHint {
    /// Unit variant: no fields — `Variant`.
    Unit,
    /// Positional fields: `Variant(Type1, Type2)` — suggests `Variant($1, $2)`.
    Positional(usize),
    /// Named fields: `Variant { f1: Type1, f2: Type2 }` — suggests
    /// `Variant { f1, f2 }`.
    Named(Vec<String>),
}

/// Index of all symbols in a document.
#[derive(Debug, Clone, Default)]
pub(super) struct SymbolIndex {
    /// All defined/imported symbols
    pub(super) symbols: Vec<Symbol>,
    completion_scopes: Vec<(usize, usize)>,
    completion_starts: HashMap<(usize, usize), usize>,
}

impl SymbolIndex {
    /// Walk the typed program, then fold in the checker's resolved
    /// names so each `Symbol` carries its final hover string and
    /// pipe-compat `Type` without a second pass at query time.
    pub(super) fn build(
        program: &TypedProgram,
        name_types: &HashMap<String, String>,
        name_type_map: &HashMap<String, Arc<Type>>,
    ) -> Self {
        let mut symbols = Vec::new();
        collect_items(&program.items, &mut symbols);
        for sym in &mut symbols {
            enrich_symbol(sym, name_types, name_type_map);
        }
        let mut completion_scopes = Vec::new();
        let mut completion_starts = HashMap::new();
        let mut item_visibility = |items: &[TypedItem]| {
            for item in items {
                if let ItemKind::Const(declaration) = &item.kind {
                    completion_starts
                        .insert((item.span.start, item.span.end), declaration.value.span.end);
                }
                if let ItemKind::TestBlock(block) = &item.kind {
                    completion_scopes.push((block.span.start, block.span.end));
                    for statement in &block.body {
                        if let tangi_core::parser::ast::TestStatement::Let(decl, span) = statement {
                            completion_starts.insert((span.start, span.end), decl.value.span.end);
                        }
                    }
                }
                let functions = match &item.kind {
                    ItemKind::Function(function) => std::slice::from_ref(function),
                    ItemKind::ForBlock(block) => block.functions.as_slice(),
                    _ => continue,
                };
                for function in functions {
                    if let Some(param) = function.params.first() {
                        completion_scopes.push((param.span.start, function.body.span.end));
                    }
                    for contract in &function.contracts {
                        if contract.kind == ContractKind::Ensures {
                            completion_scopes
                                .push((contract.condition.span.start, contract.condition.span.end));
                        }
                    }
                }
            }
        };
        item_visibility(&program.items);
        tangi_core::walk::walk_program(program, &mut |expr| match &expr.kind {
            ExprKind::Block(items) | ExprKind::Collect(items) => {
                item_visibility(items);
            }
            _ => {}
        });
        tangi_core::walk::walk_program(program, &mut |expr| match &expr.kind {
            ExprKind::Block(_) | ExprKind::Collect(_) => {
                completion_scopes.push((expr.span.start, expr.span.end));
            }
            ExprKind::Arrow { params, body, .. } => {
                if let Some(param) = params.first() {
                    completion_scopes.push((param.span.start, body.span.end));
                }
            }
            ExprKind::Match { arms, .. } => {
                for arm in arms {
                    completion_scopes.push((arm.pattern.span.start, arm.body.span.end));
                }
            }
            _ => {}
        });
        Self {
            symbols,
            completion_scopes,
            completion_starts,
        }
    }

    /// Add symbols for imported for-block functions from resolved imports.
    /// These don't appear in the current file's AST but are defined via cross-file resolution.
    pub(super) fn add_imported_for_blocks(
        &mut self,
        typed_program: &TypedProgram,
        resolved_imports: &HashMap<String, tangi_core::resolve::ResolvedImports>,
    ) {
        for item in &typed_program.items {
            let ItemKind::Import(import) = &item.kind else {
                continue;
            };
            let source = &import.source;
            let Some(resolved) = resolved_imports.get(source) else {
                continue;
            };
            for decl in &resolved.type_decls {
                let Some(spec) = import.specifiers.iter().find(|spec| spec.name == decl.name)
                else {
                    continue;
                };
                let owner = spec.alias.as_deref().unwrap_or(&decl.name);
                let Some((origin, span)) = resolved.origins.get(&decl.name) else {
                    continue;
                };
                let representation = match &decl.def {
                    TypeDef::Alias(ty) if decl.attrs.brand && !decl.opaque => {
                        Some(type_expr_to_string(ty))
                    }
                    _ => None,
                };
                let mut generated = generated_symbols(
                    owner,
                    !decl.opaque && matches!(decl.def, TypeDef::Record(_)),
                    decl.attrs.eq,
                    decl.attrs.patch.is_some(),
                    representation.as_deref(),
                    span.start,
                    span.end,
                );
                for symbol in &mut generated {
                    symbol.import_source = Some(origin.to_string_lossy().into_owned());
                }
                self.symbols.extend(generated);
            }
            for block in &resolved.for_blocks {
                if block.trait_name.is_none() {
                    let Some(owner) = block.type_name.base_name() else {
                        continue;
                    };
                    if !import.specifiers.iter().any(|spec| spec.name == owner)
                        && !import
                            .for_specifiers
                            .iter()
                            .any(|spec| spec.type_name == owner)
                    {
                        continue;
                    }
                }
                for func in &block.functions {
                    self.symbols.push(for_block_function_symbol(
                        func,
                        &block.type_name,
                        block.trait_name.is_none(),
                        block.span.start,
                        func.body.span.end,
                        Some(
                            block
                                .origin
                                .as_deref()
                                .and_then(std::path::Path::to_str)
                                .unwrap_or(source)
                                .to_owned(),
                        ),
                    ));
                }
            }
        }
        // Named structs and enums support method calls. Other extensions remain
        // regular functions for pipe completion, including those on primitives.
        if !self
            .symbols
            .iter()
            .any(|s| s.kind == SymbolKind::FUNCTION && s.owner_type.is_some())
        {
            return;
        }
        let local = typed_program
            .items
            .iter()
            .filter_map(|item| match &item.kind {
                ItemKind::TypeDecl(decl)
                    if matches!(decl.def, TypeDef::Record(_) | TypeDef::Union(_)) =>
                {
                    Some(decl.name.as_str())
                }
                _ => None,
            });
        let imported = resolved_imports.values().flat_map(|module| {
            let declarations: HashMap<_, _> = module
                .type_decls
                .iter()
                .map(|decl| (decl.name.as_str(), &decl.def))
                .collect();
            module.type_decls.iter().filter_map(move |decl| {
                let mut definition = &decl.def;
                // Nominal imports keep their public name as a scoped alias.
                // Resolve only within this module, never a colliding import.
                for _ in 0..=declarations.len() {
                    match definition {
                        TypeDef::Record(_) | TypeDef::Union(_) => {
                            return Some(decl.name.as_str());
                        }
                        TypeDef::Alias(alias) => {
                            let TypeExprKind::Named { name, .. } = &alias.kind else {
                                return None;
                            };
                            if !name.contains("::") {
                                return None;
                            }
                            definition = declarations.get(name.as_str()).copied()?;
                        }
                        TypeDef::StringLiteralUnion(_) => return None,
                    }
                }
                None
            })
        });
        let owners: std::collections::HashSet<_> = local.chain(imported).collect();
        for symbol in &mut self.symbols {
            if symbol.kind == SymbolKind::FUNCTION
                && !symbol.detail.ends_with("[generated]")
                && symbol
                    .owner_type
                    .as_deref()
                    .is_some_and(|name| !owners.contains(name))
            {
                symbol.owner_type = None;
            }
        }
    }

    pub(super) fn find_by_name(&self, name: &str) -> Vec<&Symbol> {
        self.symbols.iter().filter(|s| s.name == name).collect()
    }

    /// True if `span` falls inside an import declaration. Used by features
    /// that resolve a tracker hit (where every importing module rebinds the
    /// name) and need to follow through to the source file instead of
    /// landing on the local rebinding.
    pub(super) fn covers_import(&self, start: usize, end: usize) -> bool {
        self.symbols.iter().any(|s| {
            s.owner_type.is_none() && s.import_source.is_some() && s.start <= start && s.end >= end
        })
    }

    pub(super) fn completions_at(&self, offset: usize) -> Vec<&Symbol> {
        let mut visible: HashMap<&str, (&Symbol, usize)> = HashMap::new();
        for symbol in &self.symbols {
            if symbol.kind == SymbolKind::PROPERTY
                || symbol.owner_type.is_some()
                || symbol.detail.starts_with("(pattern)")
            {
                continue;
            }
            let scope = self
                .completion_scopes
                .iter()
                .filter(|(start, end)| *start <= symbol.start && symbol.end <= *end)
                .min_by_key(|(start, end)| end - start);
            if scope.is_some_and(|(start, end)| offset < *start || offset >= *end) {
                continue;
            }
            if matches!(symbol.kind, SymbolKind::VARIABLE | SymbolKind::CONSTANT)
                && symbol.import_source.is_none()
                && self
                    .completion_starts
                    .get(&(symbol.start, symbol.end))
                    .copied()
                    .unwrap_or(symbol.end)
                    > offset
            {
                continue;
            }
            let depth = scope.map_or(0, |(start, _)| start + 1);
            let entry = visible.entry(&symbol.name).or_insert((symbol, depth));
            if (depth, symbol.start) > (entry.1, entry.0.start) {
                *entry = (symbol, depth);
            }
        }
        let mut symbols: Vec<_> = visible.into_values().map(|(symbol, _)| symbol).collect();
        symbols.sort_by_key(|symbol| symbol.start);
        symbols
    }
}

fn push_contract_result(
    function: &FunctionDecl<Arc<Type>>,
    contract: &tangi_core::parser::ast::Contract<Arc<Type>>,
    symbols: &mut Vec<Symbol>,
) {
    if contract.kind != ContractKind::Ensures {
        return;
    }
    let ty = function
        .return_type
        .as_ref()
        .map(type_expr_to_string)
        .unwrap_or_else(|| function.body.ty.to_string());
    symbols.push(Symbol {
        name: "result".to_owned(),
        kind: SymbolKind::VARIABLE,
        start: contract.condition.span.start,
        end: contract.condition.span.start,
        import_source: None,
        detail: format!("result: {ty}"),
        first_param_type: None,
        owner_type: None,
        has_receiver: false,
        variant_shape: None,
        infer_return: false,
    });
}

fn collect_const(
    decl: &tangi_core::parser::ast::ConstDecl<Arc<Type>>,
    span: tangi_core::lexer::span::Span,
    symbols: &mut Vec<Symbol>,
) {
    let keyword = if decl.mutable { "let" } else { "const" };
    let name = match &decl.binding {
        ConstBinding::Name(n) => n.clone(),
        ConstBinding::Object(fields) => format!(
            "{{ {} }}",
            fields
                .iter()
                .map(|f| match &f.alias {
                    Some(a) => format!("{}: {}", f.field, a),
                    None => f.field.clone(),
                })
                .collect::<Vec<_>>()
                .join(", ")
        ),
        ConstBinding::Tuple(names) => format!("({})", names.join(", ")),
    };
    let vis = if decl.internal {
        "internal "
    } else if decl.exported {
        "export "
    } else {
        ""
    };
    let type_ann = decl
        .type_ann
        .as_ref()
        .map(|t| format!(": {}", type_expr_to_string(t)))
        .or_else(|| {
            (matches!(decl.binding, ConstBinding::Name(_))
                && !decl.value.ty.is_undetermined()
                && !matches!(decl.value.ty.as_ref(), Type::Error))
            .then(|| format!(": {}", decl.value.ty))
        })
        .unwrap_or_default();
    symbols.push(Symbol {
        name: name.clone(),
        kind: if decl.mutable {
            SymbolKind::VARIABLE
        } else {
            SymbolKind::CONSTANT
        },
        start: span.start,
        end: span.end,
        import_source: None,
        detail: format!("{vis}{keyword} {name}{type_ann}"),
        first_param_type: None,
        owner_type: None,
        has_receiver: false,
        variant_shape: None,
        infer_return: false,
    });

    // Also index destructured names.
    match &decl.binding {
        ConstBinding::Tuple(names) => {
            for n in names {
                symbols.push(Symbol {
                    name: n.clone(),
                    kind: SymbolKind::VARIABLE,
                    start: span.start,
                    end: span.end,
                    import_source: None,
                    detail: format!("{keyword} {{ {n} }}"),
                    first_param_type: None,
                    owner_type: None,
                    has_receiver: false,
                    variant_shape: None,
                    infer_return: false,
                });
            }
        }
        ConstBinding::Object(fields) => {
            for f in fields {
                let n = f.bound_name();
                symbols.push(Symbol {
                    name: n.to_string(),
                    kind: SymbolKind::VARIABLE,
                    start: span.start,
                    end: span.end,
                    import_source: None,
                    detail: format!("{keyword} {{ {n} }}"),
                    first_param_type: None,
                    owner_type: None,
                    has_receiver: false,
                    variant_shape: None,
                    infer_return: false,
                });
            }
        }
        ConstBinding::Name(_) => {}
    }

    collect_expr(&decl.value, symbols);
}

#[allow(clippy::too_many_lines)]
#[allow(clippy::cognitive_complexity)]
fn collect_items(items: &[TypedItem], symbols: &mut Vec<Symbol>) {
    for item in items {
        match &item.kind {
            ItemKind::Import(decl) => {
                for spec in &decl.specifiers {
                    let name = spec.alias.as_ref().unwrap_or(&spec.name);
                    symbols.push(Symbol {
                        name: name.clone(),
                        kind: SymbolKind::VARIABLE,
                        start: spec.span.start,
                        end: spec.span.end,
                        import_source: Some(decl.source.clone()),
                        detail: format!("import {{ {} }} from \"{}\"", spec.name, decl.source),
                        first_param_type: None,
                        owner_type: None,
                        has_receiver: false,
                        variant_shape: None,
                        infer_return: false,
                    });
                }
                // `import { for TraitName }` brings the trait name into scope
                // for use in `for Type: TraitName { ... }` headers. Register
                // each for-specifier as an import symbol so hover and goto-def
                // on the trait name resolve to the source module.
                for for_spec in &decl.for_specifiers {
                    symbols.push(Symbol {
                        name: for_spec.type_name.clone(),
                        kind: SymbolKind::INTERFACE,
                        start: for_spec.span.start,
                        end: for_spec.span.end,
                        import_source: Some(decl.source.clone()),
                        detail: format!(
                            "import {{ for {} }} from \"{}\"",
                            for_spec.type_name, decl.source
                        ),
                        first_param_type: None,
                        owner_type: None,
                        has_receiver: false,
                        variant_shape: None,
                        infer_return: false,
                    });
                }
            }
            ItemKind::Const(decl) => {
                collect_const(decl, item.span, symbols);
            }
            ItemKind::Function(decl) => {
                let vis = if decl.internal {
                    "internal "
                } else if decl.exported {
                    "export "
                } else {
                    ""
                };
                let async_kw = if decl.async_fn { "async " } else { "" };
                let params: Vec<String> = decl.params.iter().map(format_param).collect();
                let ret = decl
                    .return_type
                    .as_ref()
                    .map(|t| format!(": {}", type_expr_to_string(t)))
                    .unwrap_or_default();

                let type_params = if decl.type_params.is_empty() {
                    String::new()
                } else {
                    let parts: Vec<String> =
                        decl.type_params.iter().map(format_type_param).collect();
                    format!("<{}>", parts.join(", "))
                };

                symbols.push(Symbol {
                    name: decl.name.clone(),
                    kind: SymbolKind::FUNCTION,
                    start: item.span.start,
                    end: item.span.end,
                    import_source: None,
                    detail: if decl.overload_signatures.is_empty() {
                        format!(
                            "{vis}{async_kw}fn {}{type_params}({}){ret}",
                            decl.name,
                            params.join(", ")
                        )
                    } else {
                        decl.overload_signatures
                            .iter()
                            .map(function_detail)
                            .collect::<Vec<_>>()
                            .join("\n")
                    },
                    first_param_type: None,
                    owner_type: None,
                    has_receiver: false,
                    variant_shape: None,
                    infer_return: decl.return_type.is_none() && decl.overload_signatures.is_empty(),
                });

                for param in &decl.params {
                    push_param_symbol(param, symbols);
                }
                for contract in &decl.contracts {
                    push_contract_result(decl, contract, symbols);
                    collect_expr(&contract.condition, symbols);
                }

                // Recurse into function body
                collect_expr(&decl.body, symbols);
            }
            ItemKind::TypeDecl(decl) => {
                let vis = if decl.internal {
                    "internal "
                } else if decl.exported {
                    "export "
                } else {
                    ""
                };
                let opaque = format!(
                    "{}{}{}",
                    if decl.opaque { "#[opaque]\n" } else { "" },
                    if decl.attrs.sensitive {
                        "#[sensitive]\n"
                    } else {
                        ""
                    },
                    match (decl.attrs.eq, decl.attrs.patch.is_some()) {
                        (true, true) => "#[derive(Eq, Patch)]\n",
                        (true, false) => "#[derive(Eq)]\n",
                        (false, true) => "#[derive(Patch)]\n",
                        (false, false) => "",
                    }
                );
                let type_params = if decl.type_params.is_empty() {
                    String::new()
                } else {
                    format!("<{}>", decl.type_params.join(", "))
                };

                let (body, kind_tag) = match &decl.def {
                    TypeDef::Record(entries) => {
                        let members: Vec<String> = entries
                            .iter()
                            .map(|e| match e {
                                RecordEntry::Field(f) => {
                                    let default = f
                                        .default
                                        .as_ref()
                                        .filter(|_| !f.sensitive)
                                        .map(|value| format!(" = {}", expr_to_short_string(value)))
                                        .unwrap_or_default();
                                    let sensitive = if f.sensitive { "#[sensitive] " } else { "" };
                                    format!(
                                        "    {sensitive}{}: {}{default}",
                                        f.name,
                                        type_expr_to_string(&f.type_ann)
                                    )
                                }
                                RecordEntry::Spread(s) => {
                                    if let Some(ref type_expr) = s.type_expr {
                                        format!("    ...{}", type_expr_to_string(type_expr))
                                    } else {
                                        format!("    ...{}", s.type_name)
                                    }
                                }
                            })
                            .collect();
                        let body = if members.is_empty() {
                            " {}".to_string()
                        } else {
                            format!(" {{\n{},\n}}", members.join(",\n"))
                        };
                        (body, "[record — nominal]".to_string())
                    }
                    TypeDef::Union(variants) => {
                        let rendered: Vec<String> = variants
                            .iter()
                            .map(|v| {
                                if v.fields.is_empty() {
                                    v.name.clone()
                                } else {
                                    let fs: Vec<String> = v
                                        .fields
                                        .iter()
                                        .map(|f| {
                                            if let Some(name) = &f.name {
                                                format!(
                                                    "{}: {}",
                                                    name,
                                                    type_expr_to_string(&f.type_ann)
                                                )
                                            } else {
                                                type_expr_to_string(&f.type_ann)
                                            }
                                        })
                                        .collect();
                                    if v.fields.iter().all(|field| field.name.is_some()) {
                                        format!("{} {{ {} }}", v.name, fs.join(", "))
                                    } else {
                                        format!("{}({})", v.name, fs.join(", "))
                                    }
                                }
                            })
                            .collect();
                        let inline = rendered.join(", ");
                        let one_line = format!(
                            "{vis}{opaque}enum {}{type_params} {{ {inline}, }}",
                            decl.name
                        );
                        let body = if one_line.chars().count() <= formatter::MAX_WIDTH {
                            format!(" {{ {inline}, }}")
                        } else {
                            let vs: Vec<String> =
                                rendered.iter().map(|v| format!("    {v},")).collect();
                            format!(" {{\n{}\n}}", vs.join("\n"))
                        };
                        let tag = if variants.len() == 1 && variants[0].name == decl.name {
                            "[newtype — nominal]".to_string()
                        } else {
                            format!("[sum — nominal, {} variants]", variants.len())
                        };
                        (body, tag)
                    }
                    TypeDef::Alias(ty) => {
                        let body = format!(" = {}", type_expr_to_string(ty));
                        (
                            body,
                            if decl.attrs.brand {
                                "[brand — nominal]".to_string()
                            } else {
                                alias_kind_tag(ty)
                            },
                        )
                    }
                    TypeDef::StringLiteralUnion(variants) => {
                        let vs: Vec<String> = variants.iter().map(|v| format!("\"{v}\"")).collect();
                        let body = format!(" = {}", vs.join(" | "));
                        (body, "[union — structural]".to_string())
                    }
                };
                let keyword = match &decl.def {
                    TypeDef::Record(_) => "struct",
                    TypeDef::Union(_) => "enum",
                    TypeDef::Alias(_) if decl.attrs.brand => "brand",
                    TypeDef::Alias(_) | TypeDef::StringLiteralUnion(_) => "type",
                };

                symbols.push(Symbol {
                    name: decl.name.clone(),
                    kind: SymbolKind::TYPE_PARAMETER,
                    start: item.span.start,
                    end: item.span.end,
                    import_source: None,
                    detail: format!(
                        "{opaque}{vis}{keyword} {}{type_params}{body}\n{kind_tag}",
                        decl.name
                    ),
                    first_param_type: None,
                    owner_type: None,
                    has_receiver: false,
                    variant_shape: None,
                    infer_return: false,
                });

                // Both nominal records and structural record aliases own
                // source-addressable fields.
                for field in decl.def.record_fields() {
                    symbols.push(Symbol {
                        name: field.name.clone(),
                        kind: SymbolKind::PROPERTY,
                        start: field.span.start,
                        end: field.span.end,
                        import_source: None,
                        detail: format!(
                            "(property) {}: {}",
                            field.name,
                            type_expr_to_string(&field.type_ann)
                        ),
                        first_param_type: None,
                        owner_type: Some(decl.name.clone()),
                        has_receiver: false,
                        variant_shape: None,
                        infer_return: false,
                    });
                    if let Some(default) = &field.default {
                        collect_expr(default, symbols);
                    }
                }
                for validator in &decl.attrs.validators {
                    collect_expr(&validator.predicate, symbols);
                }
                let representation = match &decl.def {
                    TypeDef::Alias(ty) if decl.attrs.brand => Some(type_expr_to_string(ty)),
                    _ => None,
                };
                symbols.extend(generated_symbols(
                    &decl.name,
                    !decl.opaque && matches!(decl.def, TypeDef::Record(_)),
                    decl.attrs.eq,
                    decl.attrs.patch.is_some(),
                    representation.as_deref(),
                    item.span.start,
                    item.span.end,
                ));

                // Index union variants
                if let TypeDef::Union(variants) = &decl.def {
                    for variant in variants {
                        symbols.push(Symbol {
                            name: variant.name.clone(),
                            kind: SymbolKind::ENUM_MEMBER,
                            start: variant.span.start,
                            end: variant.span.end,
                            import_source: None,
                            detail: format!("{}.{}", decl.name, variant.name),
                            first_param_type: None,
                            owner_type: None,
                            has_receiver: false,
                            variant_shape: Some(variant_shape_from_decl(&variant.fields)),
                            infer_return: false,
                        });
                    }
                }
            }
            ItemKind::ForBlock(block) => {
                let type_str = type_expr_to_string(&block.type_name);

                // Index the type name in the header so hover shows the type
                // signature at the cursor position inside `impl Type`.
                if let TypeExprKind::Named { name, .. } = &block.type_name.kind {
                    symbols.push(Symbol {
                        name: name.clone(),
                        kind: SymbolKind::TYPE_PARAMETER,
                        start: block.type_name.span.start,
                        end: block.type_name.span.end,
                        import_source: None,
                        detail: format!("impl {type_str}"),
                        first_param_type: None,
                        owner_type: None,
                        has_receiver: false,
                        variant_shape: None,
                        infer_return: false,
                    });
                }

                // Index the trait name in the header. Hover shows the trait
                // reference; goto-def falls through to the import specifier
                // (registered above) via the cursor-on-def-name skip.
                if let (Some(trait_name), Some(trait_span)) =
                    (&block.trait_name, &block.trait_name_span)
                {
                    symbols.push(Symbol {
                        name: trait_name.clone(),
                        kind: SymbolKind::INTERFACE,
                        start: trait_span.start,
                        end: trait_span.end,
                        import_source: None,
                        detail: format!("trait {trait_name}"),
                        first_param_type: None,
                        owner_type: None,
                        has_receiver: false,
                        variant_shape: None,
                        infer_return: false,
                    });
                }

                for func in &block.functions {
                    symbols.push(for_block_function_symbol(
                        func,
                        &block.type_name,
                        block.trait_name.is_none(),
                        block.span.start,
                        func.body.span.end,
                        None,
                    ));

                    // Index `self` parameter so hover works on it
                    for param in &func.params {
                        if param.name == "self" {
                            symbols.push(Symbol {
                                name: "self".to_string(),
                                kind: SymbolKind::VARIABLE,
                                start: param.span.start,
                                end: param.span.end,
                                import_source: None,
                                detail: format!("self: {type_str}"),
                                first_param_type: None,
                                owner_type: None,
                                has_receiver: false,
                                variant_shape: None,
                                infer_return: false,
                            });
                        } else {
                            push_param_symbol(param, symbols);
                        }
                    }

                    for contract in &func.contracts {
                        push_contract_result(func, contract, symbols);
                        collect_expr(&contract.condition, symbols);
                    }
                    collect_expr(&func.body, symbols);
                }
            }
            ItemKind::TraitDecl(decl) => {
                let vis = if decl.internal {
                    "internal "
                } else if decl.exported {
                    "export "
                } else {
                    ""
                };
                symbols.push(Symbol {
                    name: decl.name.clone(),
                    kind: SymbolKind::INTERFACE,
                    start: item.span.start,
                    end: item.span.end,
                    import_source: None,
                    detail: format!("{vis}trait {}", decl.name),
                    first_param_type: None,
                    owner_type: None,
                    has_receiver: false,
                    variant_shape: None,
                    infer_return: false,
                });

                // Index trait methods
                for method in &decl.methods {
                    let params: Vec<String> = method.params.iter().map(format_param).collect();
                    let ret = method
                        .return_type
                        .as_ref()
                        .map(|t| format!(": {}", type_expr_to_string(t)))
                        .unwrap_or_default();
                    let generics = if method.type_params.is_empty() {
                        String::new()
                    } else {
                        format!(
                            "<{}>",
                            method
                                .type_params
                                .iter()
                                .map(format_type_param)
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    };

                    symbols.push(Symbol {
                        name: method.name.clone(),
                        kind: SymbolKind::FUNCTION,
                        start: method.span.start,
                        end: method.span.end,
                        import_source: None,
                        detail: format!(
                            "{}.fn {}{generics}({}){ret}",
                            decl.name,
                            method.name,
                            params.join(", ")
                        ),
                        first_param_type: None,
                        owner_type: None,
                        has_receiver: false,
                        variant_shape: None,
                        infer_return: method.return_type.is_none(),
                    });

                    // Recurse into default method bodies
                    if let Some(body) = &method.body {
                        collect_expr(body, symbols);
                    }
                }
            }
            ItemKind::TestBlock(block) => {
                for param in &block.params {
                    push_param_symbol(param, symbols);
                }
                for statement in &block.body {
                    match statement {
                        tangi_core::parser::ast::TestStatement::Assert(expr, _)
                        | tangi_core::parser::ast::TestStatement::Expr(expr) => {
                            collect_expr(expr, symbols)
                        }
                        tangi_core::parser::ast::TestStatement::Let(decl, span) => {
                            collect_const(decl, *span, symbols);
                        }
                    }
                }
            }
            ItemKind::ReExport(_) | ItemKind::DefaultExport(_) => {
                // Re-exports contribute no local symbols; the target binding is
                // indexed in its defining module.
            }
            ItemKind::Expr(expr) | ItemKind::Assign { value: expr, .. } => {
                collect_expr(expr, symbols);
            }
        }
    }
}

/// Walk an expression tree to find symbols inside blocks, arrows, etc.
fn collect_expr(expr: &TypedExpr, symbols: &mut Vec<Symbol>) {
    match &expr.kind {
        ExprKind::Block(items) | ExprKind::Collect(items) => {
            collect_items(items, symbols);
        }
        ExprKind::Arrow { params, body, .. } => {
            for param in params {
                push_param_symbol(param, symbols);
            }
            collect_expr(body, symbols);
        }
        ExprKind::If {
            branches,
            otherwise,
        } => {
            for branch in branches {
                collect_expr(&branch.condition, symbols);
                collect_expr(&branch.body, symbols);
            }
            collect_expr(otherwise, symbols);
        }
        ExprKind::While { condition, body } => {
            collect_expr(condition, symbols);
            collect_expr(body, symbols);
        }
        ExprKind::Loop { body } => collect_expr(body, symbols),
        ExprKind::Break(Some(value)) => collect_expr(value, symbols),
        ExprKind::Match { subject, arms } => {
            collect_expr(subject, symbols);
            for arm in arms {
                collect_pattern_bindings(&arm.pattern, symbols);
                collect_expr(&arm.body, symbols);
            }
        }
        ExprKind::Call { callee, args, .. } => {
            collect_expr(callee, symbols);
            collect_args(args, symbols);
        }
        ExprKind::TaggedTemplate { tag, parts } => {
            collect_expr(tag, symbols);
            for part in parts {
                if let tangi_core::parser::ast::TemplatePart::Expr(e) = part {
                    collect_expr(e, symbols);
                }
            }
        }
        ExprKind::Construct { args, .. }
        | ExprKind::Mock {
            overrides: args, ..
        } => {
            collect_args(args, symbols);
        }
        ExprKind::Pipe { left, right } | ExprKind::Binary { left, right, .. } => {
            collect_expr(left, symbols);
            collect_expr(right, symbols);
        }
        ExprKind::Grouped(inner)
        | ExprKind::Unwrap(inner)
        | ExprKind::Unary { operand: inner, .. }
        | ExprKind::Spread(inner)
        | ExprKind::Value(inner) => {
            collect_expr(inner, symbols);
        }
        ExprKind::Array(items) | ExprKind::Tuple(items) => {
            for item in items {
                collect_expr(item, symbols);
            }
        }
        ExprKind::Index { object, index } => {
            collect_expr(object, symbols);
            collect_expr(index, symbols);
        }
        ExprKind::Member { object, .. } => {
            collect_expr(object, symbols);
        }
        ExprKind::Jsx(element) => {
            collect_jsx(element, symbols);
        }
        _ => {}
    }
}

/// Walk match patterns to index binding names and literals for hover.
fn collect_pattern_bindings(pattern: &tangi_core::parser::ast::Pattern, symbols: &mut Vec<Symbol>) {
    match &pattern.kind {
        PatternKind::Literal(lit) => {
            let (name, ty) = match lit {
                LiteralPattern::Bool(b) => (b.to_string(), "boolean"),
                LiteralPattern::Number(n) => (n.clone(), "number"),
                LiteralPattern::String(s) => (format!("\"{s}\""), "string"),
                LiteralPattern::Null => ("null".to_string(), "null"),
            };
            symbols.push(Symbol {
                name,
                kind: SymbolKind::CONSTANT,
                start: pattern.span.start,
                end: pattern.span.end,
                import_source: None,
                detail: format!("(pattern) {ty}"),
                first_param_type: None,
                owner_type: None,
                has_receiver: false,
                variant_shape: None,
                infer_return: false,
            });
        }
        PatternKind::Binding(name) if name != "_" && !pattern.span.is_empty() => {
            symbols.push(Symbol {
                name: name.clone(),
                kind: SymbolKind::VARIABLE,
                start: pattern.span.start,
                end: pattern.span.end,
                import_source: None,
                detail: format!("binding {name}"),
                first_param_type: None,
                owner_type: None,
                has_receiver: false,
                variant_shape: None,
                infer_return: false,
            });
        }
        PatternKind::Variant { fields, .. } => {
            for field in fields.patterns() {
                collect_pattern_bindings(field, symbols);
            }
        }
        PatternKind::Record { fields, .. } => {
            for (_, field) in fields {
                collect_pattern_bindings(field, symbols);
            }
        }
        PatternKind::Array { elements, rest } => {
            for elem in elements {
                collect_pattern_bindings(elem, symbols);
            }
            if let Some(rest_name) = rest {
                symbols.push(Symbol {
                    name: rest_name.clone(),
                    kind: SymbolKind::VARIABLE,
                    start: pattern.span.start,
                    end: pattern.span.end,
                    import_source: None,
                    detail: format!("binding {rest_name}"),
                    first_param_type: None,
                    owner_type: None,
                    has_receiver: false,
                    variant_shape: None,
                    infer_return: false,
                });
            }
        }
        _ => {}
    }
}

fn collect_args(args: &[TypedArg], symbols: &mut Vec<Symbol>) {
    for arg in args {
        match arg {
            Arg::Positional(e) | Arg::Named { value: e, .. } => {
                collect_expr(e, symbols);
            }
        }
    }
}

fn collect_jsx(element: &TypedJsxElement, symbols: &mut Vec<Symbol>) {
    if let JsxElementKind::Element { props, .. } = &element.kind {
        for prop in props {
            match prop {
                JsxProp::Named { value: Some(e), .. } | JsxProp::Spread { expr: e, .. } => {
                    collect_expr(e, symbols);
                }
                JsxProp::Named { .. } => {}
            }
        }
    }
    let children = match &element.kind {
        JsxElementKind::Element { children, .. } | JsxElementKind::Fragment { children } => {
            children
        }
    };
    for child in children {
        match child {
            JsxChild::Expr(e) => collect_expr(e, symbols),
            JsxChild::Element(el) => collect_jsx(el, symbols),
            JsxChild::Text(_) => {}
        }
    }
}

fn push_param_symbol(param: &TypedParam, symbols: &mut Vec<Symbol>) {
    if let Some(destructure) = &param.destructure {
        let mut push = |name: &str, span: tangi_core::lexer::span::Span| {
            symbols.push(Symbol {
                name: name.to_string(),
                kind: SymbolKind::VARIABLE,
                start: span.start,
                end: span.end,
                import_source: None,
                detail: format!("parameter {name}"),
                first_param_type: None,
                owner_type: None,
                has_receiver: false,
                variant_shape: None,
                infer_return: false,
            });
        };
        match destructure {
            tangi_core::parser::ast::ParamDestructure::Object(fields) => {
                for field in fields {
                    push(field.bound_name(), field.binding_span);
                }
            }
            tangi_core::parser::ast::ParamDestructure::Array(names) => {
                for name in names {
                    push(name, param.span);
                }
            }
        }
        return;
    }
    let type_ann = param
        .type_ann
        .as_ref()
        .map(|t| format!(": {}", type_expr_to_string(t)))
        .unwrap_or_default();
    symbols.push(Symbol {
        name: param.name.clone(),
        kind: SymbolKind::VARIABLE,
        start: param.span.start,
        end: param.span.end,
        import_source: None,
        detail: format!(
            "parameter {}{type_ann}",
            if param.field_binding {
                format!("self.{}", param.name)
            } else {
                param.name.clone()
            }
        ),
        first_param_type: None,
        owner_type: None,
        has_receiver: false,
        variant_shape: None,
        infer_return: false,
    });
}

/// Convert a simple expression to a short display string for default values.
fn expr_to_short_string<T>(expr: &tangi_core::parser::ast::Expr<T>) -> String {
    match &expr.kind {
        ExprKind::Number(n) => n.clone(),
        ExprKind::String(s) => format!("\"{s}\""),
        ExprKind::Bool(b) => b.to_string(),
        ExprKind::Null => "null".to_string(),
        ExprKind::Identifier(name) => name.clone(),
        ExprKind::Array(items) if items.is_empty() => "[]".to_string(),
        ExprKind::Unary { op, operand } => {
            let op_str = match op {
                UnaryOp::Neg => "-",
                UnaryOp::Not => "!",
                UnaryOp::Readonly => "readonly ",
                UnaryOp::New => "new ",
                UnaryOp::Optional => return format!("{}?.", expr_to_short_string(operand)),
            };
            format!("{}{}", op_str, expr_to_short_string(operand))
        }
        _ => "...".to_string(),
    }
}

/// Format a function parameter including type annotation and default value.
fn format_param<T>(p: &tangi_core::parser::ast::Param<T>) -> String {
    let mut s = if p.field_binding {
        format!("self.{}", p.name)
    } else {
        p.name.clone()
    };
    if let Some(ty) = &p.type_ann {
        s.push_str(&format!(": {}", type_expr_to_string(ty)));
    }
    if let Some(default) = &p.default {
        s.push_str(&format!(" = {}", expr_to_short_string(default)));
    }
    s
}

fn format_type_param(param: &tangi_core::parser::ast::TypeParam) -> String {
    let mut text = param.name.clone();
    if !param.bounds.is_empty() {
        text.push_str(": ");
        text.push_str(&param.bounds.join(" & "));
    }
    if let Some(default) = &param.default {
        text.push_str(" = ");
        text.push_str(&type_expr_to_string(default));
    }
    text
}

pub(super) fn function_detail<T>(function: &FunctionDecl<T>) -> String {
    let visibility = if function.exported {
        "export "
    } else if function.internal {
        "internal "
    } else {
        ""
    };
    let async_keyword = if function.async_fn { "async " } else { "" };
    let generics = if function.type_params.is_empty() {
        String::new()
    } else {
        format!(
            "<{}>",
            function
                .type_params
                .iter()
                .map(format_type_param)
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    let result = function
        .return_type
        .as_ref()
        .map(|ty| format!(": {}", type_expr_to_string(ty)))
        .unwrap_or_default();
    format!(
        "{visibility}{async_keyword}fn {}{generics}({}){result}",
        function.name,
        function
            .params
            .iter()
            .map(format_param)
            .collect::<Vec<_>>()
            .join(", ")
    )
}

pub(super) fn alias_kind_tag<T>(ty: &TypeExpr<T>) -> String {
    match &ty.kind {
        TypeExprKind::Named { name, .. } if name == tangi_core::type_layout::TYPE_ONE_OF => {
            "[union — structural]".to_string()
        }
        TypeExprKind::Named { name, .. } if name == tangi_core::type_layout::TYPE_INTERSECT => {
            "[intersection — structural]".to_string()
        }
        TypeExprKind::Function { .. } => "[function — structural]".to_string(),
        TypeExprKind::Intersection(_) => "[intersection — structural]".to_string(),
        _ => "[alias — structural]".to_string(),
    }
}

/// Build the function symbol for a for-block entry. Used both when
/// walking an in-file `impl Type { ... }` block and when injecting
/// cross-file for-blocks via `add_imported_for_blocks` — both paths share
/// the same formatting and type-resolution logic.
fn for_block_function_symbol<T>(
    func: &FunctionDecl<T>,
    block_type: &TypeExpr<T>,
    inherent: bool,
    start: usize,
    end: usize,
    import_source: Option<String>,
) -> Symbol {
    let block_type_str = type_expr_to_string(block_type);

    let source_suffix = import_source
        .as_ref()
        .map(|src| format!(" (from \"{src}\")"))
        .unwrap_or_default();

    let first_param_type = if func.params.first().is_some_and(|p| p.name == "self") {
        Some(Arc::new(simple_resolve_type_expr(block_type)))
    } else {
        func.params
            .first()
            .and_then(|p| p.type_ann.as_ref())
            .map(|t| Arc::new(simple_resolve_type_expr(t)))
    };

    Symbol {
        name: func.name.clone(),
        kind: SymbolKind::FUNCTION,
        start,
        end,
        import_source,
        detail: if func.overload_signatures.is_empty() {
            let detail = function_detail(func);
            let detail =
                if func.params.first().is_some_and(|parameter| {
                    parameter.name == "self" && parameter.type_ann.is_none()
                }) {
                    detail.replacen("(self", &format!("(self: {block_type_str}"), 1)
                } else {
                    detail
                };
            format!("{detail}{source_suffix}")
        } else {
            func.overload_signatures
                .iter()
                .map(function_detail)
                .collect::<Vec<_>>()
                .join("\n")
        },
        first_param_type,
        owner_type: inherent.then(|| block_type.base_name().unwrap_or(block_type_str)),
        has_receiver: func.params.first().is_some_and(|p| p.name == "self"),
        variant_shape: None,
        infer_return: func.return_type.is_none() && func.overload_signatures.is_empty(),
    }
}

fn enrich_symbol(
    sym: &mut Symbol,
    name_types: &HashMap<String, String>,
    name_type_map: &HashMap<String, Arc<Type>>,
) {
    if sym.import_source.is_some()
        && matches!(
            name_type_map.get(&sym.name).map(AsRef::as_ref),
            Some(Type::Function { .. })
        )
    {
        sym.kind = SymbolKind::FUNCTION;
    }
    // Detail string: imports render from scratch with the resolved type,
    // consts/variables append their inferred type when annotation was
    // omitted, functions pick up the inferred return type similarly.
    if let Some(source) = sym.import_source.clone() {
        if let Some(inferred) = name_types.get(&sym.name)
            && !inferred.contains("?T")
            && inferred != "unknown"
            && inferred != &sym.name
        {
            sym.detail = format!("(import) {}: {inferred}\nfrom \"{source}\"", sym.name);
        } else {
            sym.detail = format!("(type) {}\nfrom \"{source}\"", sym.name);
        }
    } else if sym.kind == SymbolKind::CONSTANT || sym.kind == SymbolKind::VARIABLE {
        if let Some(inferred) = name_types.get(&sym.name)
            && !inferred.contains("?T")
            && !sym.detail.contains(':')
        {
            sym.detail = format!("{}: {inferred}", sym.detail);
        }
    } else if sym.kind == SymbolKind::FUNCTION
        && sym.infer_return
        && let Some(Type::Function { return_type, .. }) =
            name_type_map.get(&sym.name).map(AsRef::as_ref)
        && !return_type.is_undetermined()
    {
        sym.detail = format!("{}: {return_type}", sym.detail);
    }

    // Typed fields — only meaningful for functions, and only if the
    // checker saw the full signature (for-block / trait / cross-file
    // symbols are already populated by `for_block_function_symbol`).
    if sym.kind == SymbolKind::FUNCTION
        && sym.first_param_type.is_none()
        && let Some(ty) = name_type_map.get(&sym.name)
        && let Type::Function { params, .. } = ty.as_ref()
    {
        sym.first_param_type = params.first().cloned().map(Arc::new);
    }
}

/// Summarize a variant's declared fields into a shape hint. Empty field list
/// is a unit variant; all-named means a brace-form variant; otherwise
/// positional. The parser rejects mixed forms, so we don't have to handle
/// that case here.
fn variant_shape_from_decl<T>(fields: &[VariantField<T>]) -> VariantShapeHint {
    if fields.is_empty() {
        return VariantShapeHint::Unit;
    }
    let names: Vec<String> = fields.iter().filter_map(|f| f.name.clone()).collect();
    if names.len() == fields.len() {
        VariantShapeHint::Named(names)
    } else {
        VariantShapeHint::Positional(fields.len())
    }
}

#[cfg(test)]
mod tests {
    use super::SymbolIndex;
    use tangi_core::checker::{self, Checker};
    use tangi_core::diagnostic::Severity;
    use tangi_core::parser::Parser;

    #[test]
    fn conditional_branch_bindings_remain_available_to_editor_queries() {
        let source = "const choice = if true { const first = 1\nfirst } else if false { const middle = 2\nmiddle } else { const last = 3\nlast }";
        let program = Parser::new(source)
            .parse_program()
            .expect("conditional parses");
        let (diagnostics, types, invalid, shadowed) = Checker::new().check_full(&program);
        assert!(
            diagnostics.iter().all(|d| d.severity != Severity::Error),
            "{diagnostics:?}"
        );
        let typed =
            checker::lower_to_typed(program, &types, &invalid, &shadowed, &Default::default());
        let index = SymbolIndex::build(&typed, &Default::default(), &Default::default());
        for name in ["first", "middle", "last"] {
            let symbols = index.find_by_name(name);
            assert_eq!(symbols.len(), 1, "{name}");
            let symbol = symbols[0];
            assert!(
                source[symbol.start..symbol.end].contains(name),
                "{symbol:?}"
            );
        }
    }
}

fn generated_symbols(
    owner: &str,
    input: bool,
    eq: bool,
    patch: bool,
    brand: Option<&str>,
    start: usize,
    end: usize,
) -> Vec<Symbol> {
    let mut generated = Vec::new();
    if let Some(representation) = brand {
        generated.push((
            "literal",
            SymbolKind::FUNCTION,
            format!("fn {owner}.literal(value: {representation}): {owner}"),
            false,
        ));
    }
    if input {
        generated.push((
            "Input",
            SymbolKind::TYPE_PARAMETER,
            format!("type {owner}.Input — constructor input; defaulted fields may be omitted"),
            false,
        ));
    }
    if eq {
        generated.push((
            "eq",
            SymbolKind::FUNCTION,
            format!("fn {owner}.eq(self: {owner}, other: {owner}): bool"),
            true,
        ));
    }
    if patch {
        generated.push((
            "Mutation",
            SymbolKind::TYPE_PARAMETER,
            format!("type {owner}.Mutation — omit to keep, assign to replace, use None to clear an optional field"),
            false,
        ));
        generated.push((
            "Changes",
            SymbolKind::TYPE_PARAMETER,
            format!("type {owner}.Changes — previous and next values of fields that changed"),
            false,
        ));
        generated.push((
            "patchWithChanges",
            SymbolKind::FUNCTION,
            format!("fn {owner}.patchWithChanges(self: {owner}, mutation: {owner}.Mutation): {{ value: {owner}, changes: {owner}.Changes }}"),
            true,
        ));
        generated.push((
            "diff",
            SymbolKind::FUNCTION,
            format!("fn {owner}.diff(self: {owner}, other: {owner}): {owner}.Changes"),
            true,
        ));
        generated.push((
            "patch",
            SymbolKind::FUNCTION,
            format!("fn {owner}.patch(self: {owner}, mutation: {owner}.Mutation): {owner}"),
            true,
        ));
    }
    generated
        .into_iter()
        .map(|(name, kind, detail, has_receiver)| Symbol {
            name: name.to_string(),
            kind,
            start,
            end,
            import_source: None,
            detail: format!("{detail}\n[generated]"),
            first_param_type: None,
            owner_type: Some(owner.to_owned()),
            has_receiver,
            variant_shape: None,
            infer_return: false,
        })
        .collect()
}
