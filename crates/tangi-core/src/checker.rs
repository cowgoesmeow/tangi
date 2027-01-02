mod attach;
pub(crate) use attach::typed_annotation;
mod brands;
mod classes;
mod codec;
mod collections;
mod contracts;
mod dispatch;
mod resolution;
pub use dispatch::Dispatch;
mod derives;
mod environment;
pub mod error_codes;
mod expr;
mod generic_parameters;
mod hydrator;
mod imports;
mod inferred_signature;
mod inspection;
mod items;
mod known_exceptions;
mod match_check;
mod methods;
pub(crate) mod overload;
pub mod prelude;
mod printer;
pub mod problems;
mod reflection;
mod runtime_narrowing;
#[cfg(test)]
mod tests;
mod traits;
mod type_compat;
mod type_registration;
mod type_resolve;
mod type_var;
mod types;
mod unify;
mod visibility;

pub use attach::{
    attach_trait_decl_shallow, attach_type_decl_shallow, attach_types, lower_to_typed,
};
pub use error_codes::ErrorCode;
pub use expr::simple_resolve_type_expr;
pub(crate) use inferred_signature::annotation as inferred_type_annotation;
pub use inferred_signature::return_fix_semantics;
pub use prelude::UNKNOWN;
pub use printer::TypeDisplay;
pub use problems::Problems;
pub use type_var::any_nested as type_any_nested;
pub use type_var::map_children as map_type_children;
pub use type_var::substitute_params;
pub use types::Type;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::parser::ast::ExprId;

/// Maps expression IDs to their resolved types. Stored as `Arc<Type>` so
/// downstream consumers (`attach_types`, LSP hover) can share the same
/// type instance without deep-cloning the Type tree on every lookup.
#[derive(Debug, Default, Clone)]
pub struct ExprTypeMap {
    types: HashMap<ExprId, Arc<Type>>,
    resolution: Arc<crate::hir::Resolution>,
}

impl ExprTypeMap {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn resolution(&self) -> &crate::hir::Resolution {
        &self.resolution
    }

    pub(crate) fn resolution_mut(&mut self) -> &mut crate::hir::Resolution {
        Arc::make_mut(&mut self.resolution)
    }

    pub fn insert(&mut self, id: ExprId, ty: Arc<Type>) -> Option<Arc<Type>> {
        self.types.insert(id, ty)
    }
}

impl std::ops::Deref for ExprTypeMap {
    type Target = HashMap<ExprId, Arc<Type>>;

    fn deref(&self) -> &Self::Target {
        &self.types
    }
}

/// Walk the AST and set `async_fn = true` on functions/arrows whose bodies
/// contain `Promise.await` calls or whose return type is `Promise<T>`.
/// Preserves the parser-set `async_fn` flag (from the `async fn` sugar).
pub fn mark_async_functions<T>(program: &mut Program<T>) {
    for item in &mut program.items {
        match &mut item.kind {
            ItemKind::Function(decl) => {
                decl.async_fn = decl.async_fn || body_has_promise_await(&decl.body);
            }
            ItemKind::ForBlock(block) => {
                for func in &mut block.functions {
                    func.async_fn = func.async_fn || body_has_promise_await(&func.body);
                }
            }
            _ => {}
        }
    }
    // Mark nested fn declarations and arrows inside all expressions.
    // The walker visits Block/Collect items recursively, so this catches
    // nested `fn` declarations (e.g. handleDragEnd inside a component body).
    crate::walk::walk_program_mut(program, &mut |expr| match &mut expr.kind {
        ExprKind::Arrow { async_fn, body, .. } => {
            *async_fn = *async_fn || body_has_promise_await(body);
        }
        ExprKind::Block(items) | ExprKind::Collect(items) => {
            for item in items {
                if let ItemKind::Function(decl) = &mut item.kind {
                    decl.async_fn = decl.async_fn || body_has_promise_await(&decl.body);
                }
            }
        }
        _ => {}
    });
}

/// Check if an expression body contains a `Promise.await` member access
/// or bare `await` identifier (shorthand for `Promise.await` in pipes).
pub(crate) fn body_has_promise_await<T>(expr: &Expr<T>) -> bool {
    let mut found = false;
    let mut function_bodies = std::collections::HashSet::new();
    crate::walk::walk_expr(expr, &mut |node| {
        if found || function_bodies.contains(&node.id) {
            return false;
        }
        match &node.kind {
            ExprKind::Arrow { .. } => return false,
            ExprKind::For { is_async: true, .. } => found = true,
            ExprKind::Block(items) | ExprKind::Collect(items) => {
                for item in items {
                    match &item.kind {
                        ItemKind::Function(function) => {
                            function_bodies.insert(function.body.id);
                        }
                        ItemKind::ForBlock(block) => {
                            function_bodies.extend(block.functions.iter().map(|f| f.body.id));
                        }
                        _ => {}
                    }
                }
            }
            ExprKind::Member { object, field }
                if field == "await"
                    && matches!(&object.kind, ExprKind::Identifier(name) if name == "Promise") =>
            {
                found = true;
            }
            ExprKind::Identifier(name) if name == "await" => found = true,
            _ => {}
        }
        !found
    });
    found
}

use crate::diagnostic::Diagnostic;
use crate::interop::{self, DtsExport};
use crate::lexer::span::Span;
use crate::parser::ast::{
    Arg, BinOp, ConstBinding, ConstDecl, ConstructSyntax, DefaultExportDecl, Expr, ExprKind,
    ForBlock, FunctionDecl, ImportDecl, Item, ItemKind, JsxChild, JsxElement, JsxElementKind,
    JsxProp, LiteralPattern, MatchArm, ObjectDestructureField, Param, ParamDestructure, Pattern,
    PatternKind, Program, RecordEntry, RecordField, StringPatternSegment, TemplatePart, TestBlock,
    TestStatement, TraitDecl, TypeDecl, TypeDef, TypeExpr, TypeExprKind, UnaryOp,
    VariantPatternFields, params_have_self,
};
use crate::resolve::ResolvedImports;
use crate::stdlib::StdlibRegistry;
use crate::type_layout;
use environment::{TypeEnv, TypeInfo};

// ── Context flags ────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq)]
enum CallbackKind {
    Arrow,
    Shorthand,
}
#[derive(Default)]
struct Propagation {
    first: Option<Span>,
    option: bool,
    errors: Vec<Type>,
}

/// Transient context flags that change during recursive expression checking.

#[derive(Default)]
pub(crate) struct CheckContext {
    callback: Option<CallbackKind>,
    /// The return type of the current function (for ? validation).
    pub current_return_type: Option<Type>,
    /// Native catch boundaries in the current function only.
    pub native_catch_depth: usize,
    /// Nearest loop: accepts a value, joined exits, contextual result type.
    pub loops: Vec<(bool, Option<Type>, Option<Type>)>,
    pub pipe_input_literal: Option<String>,
    /// Whether we are currently inside a `collect` block.
    pub inside_collect: bool,
    /// The error type collected from `?` operations inside a `collect` block.
    pub collect_err_type: Option<Type>,
    propagation: Option<Propagation>,
    /// Whether we are checking an event handler prop value (onChange, onClick, etc.)
    pub event_handler_context: bool,
    /// Hints for lambda parameter type inference from calling context.
    /// Each element corresponds to a parameter position (index 0 = first param, etc.).
    pub lambda_param_hints: Vec<Type>,
    /// When inside a pipe, holds the type of the piped (left) value.
    pub pipe_input_type: Option<Type>,
    /// An ordinary member callee checked before its pipe input, consumed by id.
    pub checked_pipe_callee: Option<(ExprId, Type)>,
    /// Expected type from surrounding context (const annotation, function return type, etc.).
    /// Used by Ok/Err for bidirectional inference to fill missing type parameters.
    pub expected_type: Option<Type>,
    /// Name of the function currently being checked (top-level function
    /// declarations only — lambdas and nested scopes leave this as `None`).
    /// Used to look up per-function chain probes so `c.req.param(...)`
    /// inside a handler registered at a specific route can narrow via
    /// the path-threaded Context emitted by the probe generator.
    pub current_function: Option<String>,
}

// ── Unused name tracking ────────────────────────────────────────

/// Tracks used/defined/imported names for unused detection.
#[derive(Default)]
pub(crate) struct UnusedTracker {
    /// Keyed by declaration, so nested bindings with the same spelling stay independent.
    pub mutable: HashMap<Span, bool>,
    /// Variables/functions referenced.
    pub used_names: HashSet<String>,
    /// Defined variables with spans (for unused warnings).
    pub defined_names: Vec<(String, Span)>,
    /// Imported names with spans (for unused import errors).
    pub imported_names: Vec<(String, Span)>,
    /// Where each name was defined — for shadowing error messages.
    pub defined_sources: HashMap<String, String>,
}

// ── Trait registry ──────────────────────────────────────────────

/// Tracks trait declarations and implementations.
#[derive(Default)]
pub(crate) struct TraitRegistry {
    /// Registered trait declarations: trait name -> methods.
    pub trait_defs: HashMap<String, Vec<TraitMethodSig>>,
    /// Tracks which (type, trait) pairs have been implemented.
    pub trait_impls: HashSet<(String, String)>,
}

// ── Checker ──────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq)]
enum SignatureScope {
    Local,
    Imported,
}

/// A single source query. Keep lexical scope information only for the selected expression.
#[derive(Debug)]
pub struct ExpressionInfo {
    pub span: Span,
    pub actual: Type,
    pub expected: Option<Type>,
    pub functions: std::collections::BTreeMap<String, String>,
    // Function bodies can refer to later functions, unlike module initializers.
    forward_locals: Option<std::collections::HashSet<String>>,
}

/// The Tangi type checker.
pub struct Checker {
    env: TypeEnv,
    problems: Problems,
    /// Expressions that produced a type error — `attach_types` converts
    /// them to `ExprKind::Invalid` so codegen skips broken subtrees.
    invalid_exprs: HashSet<ExprId>,
    sensitive_bindings: HashMap<Span, HashSet<String>>,
    collection_lengths: HashMap<Span, usize>,
    /// Per-analysis only: a module edit can change the selected fields or their types.
    patch_shapes: HashMap<String, Type>,
    change_shapes: HashMap<String, Type>,
    next_var: u64,
    inferred_input_requirements: Vec<inferred_signature::InputRequirement>,
    brand_constants: brands::BrandConstants,
    /// Standard library function registry.
    stdlib: StdlibRegistry,
    /// Maps expression IDs to their resolved types.
    /// Used by codegen for type-directed pipe resolution.
    expr_types: ExprTypeMap,
    argument_slots: HashMap<ExprId, Vec<crate::hir::Argument>>,
    selected_probes: HashMap<ExprId, String>,
    /// Context flags for the current checking position.
    pub(crate) ctx: CheckContext,
    /// Unused name tracking.
    pub(crate) unused: UnusedTracker,
    /// Trait declarations and implementations.
    pub(crate) traits: TraitRegistry,
    /// Names this file declares at its own top level, from
    /// `ast::file_scope_names`. A bare name in a pipe resolves against the
    /// stdlib only when this set does not hold it, which is the rule
    /// codegen applies in `try_emit_bare_stdlib_pipe` (glb #1492).
    local_names: HashSet<String>,
    checked_predicates: HashMap<String, (Span, usize, String, crate::parser::ast::TypeExpr)>,
    /// Names from npm imports.
    npm_imports: HashSet<String>,
    /// Whether we are in the type registration pass (suppress unknown type errors).
    registering_types: bool,
    /// Pre-resolved imports from other .tg files, keyed by import source string.
    resolved_imports: Arc<HashMap<String, ResolvedImports>>,
    /// Pre-resolved .d.ts exports for npm imports, keyed by specifier (e.g. "react").
    dts_imports: HashMap<String, Vec<DtsExport>>,
    /// Instantiated signatures keyed by the callee expression, never by export name.
    pub(crate) foreign_calls: HashMap<ExprId, interop::TsType>,
    pub(crate) foreign_predicates: HashMap<ExprId, (usize, interop::TsType)>,
    pub(crate) foreign_constructs: HashSet<ExprId>,
    /// Failed native queries already have mapped diagnostics. Do not retry
    /// unresolved bindings as unchecked foreign functions.
    pub(crate) foreign_query_failed: bool,
    failed_foreign_argument_context: bool,
    /// Generic type parameter metadata (name + optional default) captured
    /// from .d.ts declarations, keyed by the generic's simple name
    /// (e.g. "Context"). Used to pad partial type argument lists with
    /// TypeScript's own defaults so a 1-arg user reference can unify with
    /// a 3-arg library reference when the declaration has defaults.
    dts_generic_params: HashMap<String, Vec<crate::interop::GenericParamInfo>>,
    /// Tracks consumed probe exports to prevent reuse.
    /// Uses (specifier_name, export_index) pairs for stable identification
    /// across HashMap iteration orders.
    probe_consumed: HashSet<(String, usize)>,
    /// Maps variable/function names to their inferred type display names.
    /// Accumulated as names are defined so inner-scope names aren't lost.
    name_types: HashMap<String, String>,
    /// Top-level names keyed to their resolved `Type` (in `Arc` so
    /// callers can share without deep-cloning). Populated from the env
    /// at the end of `check_all`; consumed by the LSP for typed pipe
    /// compat. Narrower than `name_types`: only global-scope entries
    /// land here, not inner-scope shadows.
    name_type_map: HashMap<String, std::sync::Arc<Type>>,
    /// Variant names that appear in multiple unions: variant name -> list of union names.
    /// Used to detect ambiguous bare variant usage.
    ambiguous_variants: HashMap<String, Vec<String>>,
    /// Maps function names to their required (non-default) parameter count.
    /// Functions not in this map require all parameters.
    fn_required_params: HashMap<String, usize>,
    imported_fn_type_params: HashMap<String, Vec<Type>>,
    fn_generic_defaults: HashMap<String, Vec<Option<Type>>>,
    fn_inference_params: HashMap<String, Vec<Option<Type>>>,
    generic_constraints: HashMap<u64, Vec<Type>>,
    /// Explicit callable binders, indexed by their first variable identity.
    callable_generics: HashMap<u64, (Type, Vec<Type>, Vec<Option<Type>>)>,
    imported_const_types: HashMap<String, HashMap<String, Type>>,
    /// Maps function names to their parameter names (for validating named arguments).
    fn_param_names: HashMap<String, Vec<String>>,
    /// Maps for-block function names to all overloads: (receiver_type_name, fn_type).
    /// Used to resolve the correct overload when multiple for-blocks define the same function name,
    /// and to detect redefinition conflicts (same name on same type).
    for_block_overloads: HashMap<String, Vec<(String, Type)>>,
    dispatch_matches: HashSet<Span>,
    dispatch_functions: HashMap<Span, ExprId>,
    imported_dispatch: HashMap<Span, overload::DispatchSignature>,
    /// Inherent struct functions by method name and nominal receiver, never lexical bindings.
    struct_methods: HashMap<String, HashMap<String, Arc<methods::StructMethod>>>,
    extension_overload_sets: HashMap<String, HashMap<String, (ExprId, Span)>>,
    method_owners: HashMap<String, String>,
    lexical_class: Option<String>,
    /// Maps component_name -> prop_name -> resolved callback parameter type.
    /// Populated from tsrs probe results for JSX props with arrow function values.
    jsx_callback_hints: HashMap<String, HashMap<String, Type>>,
    /// Maps component_name -> Vec of parameter types for children render props.
    /// Populated from tsrs probe results (__jsxc_Component_N entries).
    jsx_children_hints: HashMap<String, Vec<Type>>,
    /// Ambient type definitions from TypeScript lib files (e.g., lib.dom.d.ts).
    /// Maps interface names (Window, Navigator, Console, etc.) to their Record types.
    /// Used by `resolve_type_to_concrete()` to resolve member access on globals.
    ambient_types: HashMap<String, Type>,
    /// Constructor/static values whose names also denote ambient instance types.
    /// Kept separate so a type annotation never resolves to the constructor.
    ambient_constructors: HashMap<String, Type>,
    /// Names of ambient namespaces from TypeScript lib files: `Intl`, `NodeJS`,
    /// `JSX`, and any nested one such as `A.B`. `ambient_types` holds a
    /// namespace member under its bare name and loses the namespace, so this
    /// set is the only record that the namespace exists. `resolve_dotted_type`
    /// reads it to tell `Intl.DateTimeFormat` apart from a typo.
    ambient_namespaces: HashSet<String>,
    /// Names bound by an `import` item anywhere in this module, collected
    /// before the item walk. `unused.imported_names` fills during the walk, so
    /// it cannot answer a question asked by an item above the import.
    ///
    /// This holds only the names `check_import` really binds. A trait
    /// specifier binds no name, so a trait is not a root that a dotted type
    /// name can stand on.
    imported_root_names: HashSet<String>,
    /// npm imports whose package is not installed, as `import specifier
    /// → package name`. `check_import` reports each one as E013 and
    /// binds its names to `Type::Error`, so one diagnostic stands in for
    /// the whole import instead of a warning at every call site.
    missing_npm_packages: HashMap<String, String>,
    /// User-written generic type parameter names mapped to the `Generic`
    /// variables minted for them. Populated at the top of each fn decl
    /// (see `hydrator::Hydrator`) and cleared when the fn scope pops.
    active_type_params: HashMap<String, Type>,
    /// Free parameters whose alias requirements await an actual application.
    alias_template_parameters: Vec<String>,
    /// Stop at nominal back-edges while expanding generic record fields.
    expanding_types: Vec<String>,
    shadowed_import_types: HashSet<String>,
    nominal_import_types: HashSet<String>,
    signature_scope: SignatureScope,
    /// Shared by a root annotation and all of its generic substitutions.
    type_resolution_depth: usize,
    type_resolution_budget: Option<usize>,
    type_resolution_span: Span,
    /// Closed literal projections shared by fields of one annotation.
    literal_projections: HashMap<String, Type>,
    /// Tracks `(definition_span, reference_span)` pairs across the whole
    /// program. LSP features (go-to-definition, find-references, rename)
    /// query this side-table instead of re-walking the AST.
    pub(crate) references: crate::reference::ReferenceTracker,
    pub(crate) query_offset: Option<usize>,
    pub(crate) expression_info: Option<Box<ExpressionInfo>>,
    /// Names of types declared in the current module (not imported). Used
    /// by the orphan rule on `impl Trait for Type { ... }` — at least one
    /// of Trait or Type must be local to avoid coherence chaos.
    pub(crate) local_type_names: HashSet<String>,
    /// Names of traits declared in the current module.
    pub(crate) local_trait_names: HashSet<String>,
    /// Tracks `(type_name, trait_name)` pairs already implemented in the
    /// transitive import closure — used to reject duplicate impls at
    /// import time with a focused diagnostic.
    pub(crate) impl_sources: HashMap<(String, String), (String, Option<std::path::PathBuf>)>,
    /// `ExprId`s of `Todo`/`Unreachable`/`Clear`/`Unchanged` that resolved
    /// to a local binding of the same name. `attach_types` rewrites them
    /// to `ExprKind::Identifier` so codegen emits the variable read.
    pub(crate) shadowed_keyword_exprs: HashMap<ExprId, &'static str>,
}

/// Signature of a trait method (for checking implementations).
#[derive(Debug, Clone)]
pub(crate) struct TraitMethodSig {
    pub name: String,
    pub span: Span,
    /// Whether this method has a default implementation.
    pub has_default: bool,
    /// Whether the trait method's first parameter is `self`.
    pub has_self: bool,
    /// Non-self parameters from the trait definition (for signature checking).
    pub params: Vec<Param>,
    pub type_params: Vec<crate::parser::ast::TypeParam>,
    /// Return type from the trait definition (for signature checking).
    pub return_type: Option<TypeExpr>,
}

impl Default for Checker {
    fn default() -> Self {
        Self::new()
    }
}

fn uppercase_initial(name: &str) -> String {
    let (first, rest) = name.split_at(name.ceil_char_boundary(1));
    format!("{}{rest}", first.to_uppercase())
}

impl Checker {
    pub fn new() -> Self {
        Self::with_runtime_defaults(true)
    }

    #[allow(clippy::too_many_lines)]
    fn with_runtime_defaults(fallback: bool) -> Self {
        let mut env = TypeEnv::new();

        // ── Built-in runtime types ──────────────────────────────────
        //
        // These are web/JS standard types that Tangi code can use without
        // importing. Defined as Records so member access works through
        // the normal type-checking path.

        let mut response_fields = vec![
            (
                "json".to_string(),
                Type::Function {
                    params: vec![],
                    return_type: Arc::new(Type::Unknown),
                    required_params: 0,
                },
            ),
            (
                "text".to_string(),
                Type::Function {
                    params: vec![],
                    return_type: Arc::new(Type::String),
                    required_params: 0,
                },
            ),
            ("ok".to_string(), Type::Bool),
            ("status".to_string(), Type::Number),
            ("statusText".to_string(), Type::String),
            ("headers".to_string(), Type::Named("Headers".to_string())),
            ("url".to_string(), Type::String),
        ];
        crate::interop::inject_implicit_object_methods(&mut response_fields);
        let response_record = Type::Record(response_fields);

        let mut error_fields = vec![
            ("message".to_string(), Type::String),
            ("name".to_string(), Type::String),
            ("stack".to_string(), Type::option_of(Type::String)),
        ];
        crate::interop::inject_implicit_object_methods(&mut error_fields);
        let error_record = Type::Record(error_fields);

        let mut event_fields = vec![
            (
                "target".to_string(),
                Type::Record(vec![
                    ("value".to_string(), Type::String),
                    ("checked".to_string(), Type::Bool),
                ]),
            ),
            ("key".to_string(), Type::String),
            ("code".to_string(), Type::String),
            (
                "preventDefault".to_string(),
                Type::Function {
                    params: vec![],
                    return_type: Arc::new(Type::Unit),
                    required_params: 0,
                },
            ),
            (
                "stopPropagation".to_string(),
                Type::Function {
                    params: vec![],
                    return_type: Arc::new(Type::Unit),
                    required_params: 0,
                },
            ),
        ];
        crate::interop::inject_implicit_object_methods(&mut event_fields);
        let event_record = Type::Record(event_fields);

        // Register as named types that display nicely and resolve to
        // records for member access via resolve_type_to_concrete
        env.define("Response", response_record);
        env.define("Error", error_record);
        env.define(
            "ParseError",
            Type::Record(vec![("message".to_string(), Type::String)]),
        );
        env.define("Event", event_record);

        // Register Option variant names so Some/None resolve as variants
        let option_unknown = Type::option_of(Type::Unknown);
        env.define(type_layout::VARIANT_SOME, option_unknown.clone());
        env.define(type_layout::VARIANT_NONE, option_unknown);

        // Register Result variant names so Ok/Err resolve as variants
        let result_unknown = Type::result_of(Type::Unknown, Type::Unknown);
        env.define(type_layout::VARIANT_OK, result_unknown.clone());
        env.define(type_layout::VARIANT_ERR, result_unknown);

        // ── Browser/runtime globals ─────────────────────────────────
        if fallback {
            let browser_globals: &[(&str, Type)] = &[
                (
                    "fetch",
                    Type::Function {
                        params: vec![Type::String],
                        return_type: Arc::new(Type::Promise(Arc::new(Type::Named(
                            "Response".to_string(),
                        )))),
                        required_params: 1,
                    },
                ),
                ("window", Type::Unknown),
                ("document", Type::Unknown),
                (
                    "setTimeout",
                    Type::Function {
                        params: vec![
                            Type::Function {
                                params: vec![],
                                return_type: Arc::new(Type::Unit),
                                required_params: 0,
                            },
                            Type::Number,
                        ],
                        return_type: Arc::new(Type::Number),
                        required_params: 2,
                    },
                ),
                (
                    "setInterval",
                    Type::Function {
                        params: vec![
                            Type::Function {
                                params: vec![],
                                return_type: Arc::new(Type::Unit),
                                required_params: 0,
                            },
                            Type::Number,
                        ],
                        return_type: Arc::new(Type::Number),
                        required_params: 2,
                    },
                ),
                (
                    "clearTimeout",
                    Type::Function {
                        params: vec![Type::Number],
                        return_type: Arc::new(Type::Unit),
                        required_params: 1,
                    },
                ),
                (
                    "clearInterval",
                    Type::Function {
                        params: vec![Type::Number],
                        return_type: Arc::new(Type::Unit),
                        required_params: 1,
                    },
                ),
                ("Promise", Type::Unknown),
                ("JSON", Type::Unknown),
            ];

            for (name, ty) in browser_globals {
                env.define(name, ty.clone());
            }
        }

        Self {
            env,
            problems: Problems::new(),
            invalid_exprs: HashSet::new(),
            sensitive_bindings: HashMap::new(),
            collection_lengths: HashMap::new(),
            patch_shapes: HashMap::new(),
            change_shapes: HashMap::new(),
            next_var: 0,
            inferred_input_requirements: Vec::new(),
            brand_constants: Default::default(),
            stdlib: StdlibRegistry::new(),
            expr_types: ExprTypeMap::new(),
            argument_slots: HashMap::new(),
            selected_probes: HashMap::new(),
            ctx: CheckContext::default(),
            unused: UnusedTracker::default(),
            traits: TraitRegistry::default(),
            local_names: HashSet::new(),
            checked_predicates: HashMap::new(),
            npm_imports: HashSet::new(),
            registering_types: false,
            resolved_imports: Arc::default(),
            dts_imports: HashMap::new(),
            foreign_calls: HashMap::new(),
            foreign_predicates: HashMap::new(),
            foreign_constructs: HashSet::new(),
            foreign_query_failed: false,
            failed_foreign_argument_context: false,
            dts_generic_params: HashMap::new(),
            probe_consumed: HashSet::new(),
            name_types: HashMap::new(),
            name_type_map: HashMap::new(),
            ambiguous_variants: HashMap::new(),
            fn_required_params: HashMap::new(),
            imported_fn_type_params: HashMap::new(),
            fn_generic_defaults: HashMap::new(),
            fn_inference_params: HashMap::new(),
            generic_constraints: HashMap::new(),
            callable_generics: HashMap::new(),
            imported_const_types: HashMap::new(),
            fn_param_names: HashMap::new(),
            for_block_overloads: HashMap::new(),
            dispatch_matches: HashSet::new(),
            dispatch_functions: HashMap::new(),
            imported_dispatch: HashMap::new(),
            struct_methods: HashMap::new(),
            extension_overload_sets: HashMap::new(),
            method_owners: HashMap::new(),
            lexical_class: None,
            jsx_callback_hints: HashMap::new(),
            jsx_children_hints: HashMap::new(),
            ambient_types: HashMap::new(),
            ambient_constructors: HashMap::new(),
            ambient_namespaces: HashSet::new(),
            imported_root_names: HashSet::new(),
            missing_npm_packages: HashMap::new(),
            active_type_params: HashMap::new(),
            alias_template_parameters: Vec::new(),
            expanding_types: Vec::new(),
            shadowed_import_types: HashSet::new(),
            nominal_import_types: HashSet::new(),
            signature_scope: SignatureScope::Local,
            type_resolution_depth: 0,
            type_resolution_budget: Some(4096),
            type_resolution_span: Span::new(0, 0, 0, 0),
            literal_projections: HashMap::new(),
            references: crate::reference::ReferenceTracker::new(),
            query_offset: None,
            expression_info: None,
            local_type_names: HashSet::new(),
            local_trait_names: HashSet::new(),
            impl_sources: HashMap::new(),
            shadowed_keyword_exprs: HashMap::new(),
        }
    }

    /// Create a checker with pre-resolved imports from other .tg files.
    pub fn with_imports(imports: HashMap<String, ResolvedImports>) -> Self {
        Self {
            resolved_imports: Arc::new(imports),
            ..Self::new()
        }
    }

    /// Create a checker with both .tg and .d.ts imports.
    pub fn with_all_imports(
        tg_imports: HashMap<String, ResolvedImports>,
        dts_imports: HashMap<String, Vec<DtsExport>>,
    ) -> Self {
        Self {
            resolved_imports: Arc::new(tg_imports),
            dts_imports,
            ..Self::new()
        }
    }

    /// Register generic type parameter metadata (including defaults) from
    /// .d.ts declarations. Each entry maps a generic's simple name to its
    /// positional parameter list. Called by `from_context` with data
    /// parsed from imported `.d.ts` files; exposed publicly so tests can
    /// exercise the default-padding logic with inline fixtures.
    pub fn set_dts_generic_params(
        &mut self,
        params: HashMap<String, Vec<crate::interop::GenericParamInfo>>,
    ) {
        self.dts_generic_params = params;
    }

    /// Register the npm imports whose package is not installed, as
    /// `import specifier → package name`. Kept out of `from_context`'s
    /// positional parameter list for the same reason as
    /// `set_dts_generic_params`. `interop::packages` produces the map by
    /// reading the filesystem, which keeps that I/O out of the checker.
    pub fn set_missing_npm_packages(&mut self, missing: HashMap<String, String>) {
        self.missing_npm_packages = missing;
    }

    /// Create a checker with all available type context.
    ///
    /// This is the single entry point for constructing a checker with imports
    /// and ambient types. Replaces the need to branch between `new()`,
    /// `with_imports()`, `with_all_imports()` at call sites.
    pub fn from_context(
        tg_imports: Arc<HashMap<String, ResolvedImports>>,
        dts_imports: HashMap<String, Vec<DtsExport>>,
        ambient: Option<crate::interop::ambient::AmbientDeclarations>,
    ) -> Self {
        let mut checker = Self::with_runtime_defaults(ambient.is_none());
        checker.resolved_imports = tg_imports;
        checker.dts_imports = dts_imports;
        if let Some(ambient) = ambient {
            checker.register_ambient_types(ambient);
            // Module declarations can shadow globals such as window.open.
            checker.env.begin_module();
        }
        checker
    }

    /// Register ambient types from TypeScript lib definitions, replacing
    /// the hardcoded browser globals with real typed declarations.
    fn register_ambient_types(&mut self, ambient: crate::interop::ambient::AmbientDeclarations) {
        self.ambient_types = ambient.types;
        self.ambient_namespaces = ambient.namespaces;

        // These stdlib instance shapes remain available for type resolution.
        // Their ambient constructor values belong to the value namespace.
        const PRESERVED: &[&str] = &["Response", "Error", "Event"];

        for (name, ty) in ambient.globals {
            if PRESERVED.contains(&name.as_str()) {
                self.ambient_constructors.insert(name, ty);
                continue;
            }
            // Same rule, read from the stdlib instead of a list: a global
            // that binds a name Tangi owns as a type is the constructor for
            // that type, not a name of the user's own. lib.dom.d.ts binds
            // `URL` this way. Defining it as a value would put it in front
            // of the type in `resolve_named_type`, and `type X = URL` would
            // then report "`URL` is a value, not a type".
            if self.stdlib.declares_type(&name) {
                self.ambient_constructors.insert(name, ty);
                continue;
            }
            // A constructor and its instance interface share a spelling, but
            // member access on the value must retain the constructor surface.
            if self.ambient_types.contains_key(&name) && matches!(ty, Type::Record(_)) {
                self.ambient_constructors.insert(name, ty);
                continue;
            }
            self.env.define(&name, ty);
        }
    }

    /// True if `name` was brought in by any `import` declaration — Tangi, npm,
    /// or relative TS. Used when `resolve_named_type` needs to distinguish a
    /// locally-declared Tangi function (not a type) from an imported alias
    /// like hono's `Next`, which bind identically in the value namespace but
    /// only the latter should be usable in type position.
    pub(crate) fn is_imported_name(&self, name: &str) -> bool {
        self.unused.imported_names.iter().any(|(n, _)| n == name)
    }

    /// Push a new scope, run `f`, then pop the scope.
    pub(crate) fn in_scope<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        self.env.push_scope();
        let result = f(self);
        self.env.pop_scope();
        result
    }

    /// Check a program and return diagnostics.
    pub fn check(self, program: &Program) -> Vec<Diagnostic> {
        self.check_full(program).0
    }

    /// Check a program and return (diagnostics, expr_type_map, invalid_exprs). The
    /// map keys each expression by its `ExprId` and is consumed by
    /// `attach_types` to produce a `TypedProgram` for codegen. Expressions in
    /// `invalid_exprs` become `ExprKind::Invalid` nodes in the typed tree.
    pub fn check_full(
        mut self,
        program: &Program,
    ) -> (
        Vec<Diagnostic>,
        ExprTypeMap,
        HashSet<ExprId>,
        HashMap<ExprId, &'static str>,
    ) {
        let (diags, _, expr_types, invalid) = self.check_all(program);
        let shadowed = self.take_shadowed_keyword_exprs();
        (diags, expr_types, invalid, shadowed)
    }

    /// Check a program and return diagnostics, name_type_map, expr_type_map,
    /// and invalid_exprs set.
    /// The name_type_map maps variable/function names to their inferred type display names.
    /// The expr_type_map maps `ExprId` to `Arc<Type>` and is consumed by `attach_types`.
    pub fn check_with_types(
        mut self,
        program: &Program,
    ) -> (
        Vec<Diagnostic>,
        HashMap<String, String>,
        ExprTypeMap,
        HashSet<ExprId>,
    ) {
        self.check_all(program)
    }

    /// Check a program and return diagnostics along with the reference
    /// tracker. LSP features consume the tracker to answer go-to-definition
    /// and find-references queries without re-walking the AST.
    pub fn check_with_references(
        mut self,
        program: &Program,
    ) -> (Vec<Diagnostic>, crate::reference::ReferenceTracker) {
        let (diags, _, _, _) = self.check_all(program);
        (diags, self.references)
    }

    /// Take the checker's top-level `name -> Arc<Type>` map.
    pub fn take_name_type_map(&mut self) -> HashMap<String, std::sync::Arc<Type>> {
        std::mem::take(&mut self.name_type_map)
    }

    pub fn take_shadowed_keyword_exprs(&mut self) -> HashMap<ExprId, &'static str> {
        std::mem::take(&mut self.shadowed_keyword_exprs)
    }

    fn complete_query(&mut self, program: &Program) {
        let Some(query) = self.expression_info.as_mut() else {
            return;
        };
        let Some(locals) = query.forward_locals.take() else {
            return;
        };
        if query.actual.is_undetermined() {
            return;
        }
        for item in &program.items {
            if let ItemKind::Function(function) = &item.kind
                && !locals.contains(&function.name)
                && let Some(signature) = self.name_type_map.get(&function.name)
                && let Type::Function { params, .. } = signature.as_ref()
                && params.first() == Some(&query.actual)
            {
                query
                    .functions
                    .insert(function.name.clone(), signature.to_string());
            }
        }
    }

    /// Run all checks and return all maps. Takes `&mut self` so callers
    /// that need additional state off the checker (references, traits,
    /// etc.) can read it afterward.
    #[allow(clippy::type_complexity)]
    #[allow(clippy::too_many_lines)]
    #[allow(clippy::cognitive_complexity)]
    pub(crate) fn check_all(
        &mut self,
        program: &Program,
    ) -> (
        Vec<Diagnostic>,
        HashMap<String, String>,
        ExprTypeMap,
        HashSet<ExprId>,
    ) {
        // Transparent cycles must never reach inference or downstream expansion.
        if self.reject_recursive_aliases(program) {
            return (
                self.problems.take(),
                HashMap::new(),
                ExprTypeMap::default(),
                HashSet::new(),
            );
        }
        // Codegen reads the same set, so both passes agree on whether a bare
        // name in a pipe means the user's function or a stdlib template.
        self.local_names = crate::parser::ast::file_scope_names(&program.items);
        // Retain foreign source identity before resolving native declarations:
        // a projected TS interface can otherwise look like an ordinary record.
        for item in &program.items {
            if let ItemKind::Import(import) = &item.kind
                && !self.resolved_imports.contains_key(&import.source)
            {
                self.npm_imports.extend(
                    import
                        .specifiers
                        .iter()
                        .map(|spec| spec.alias.as_ref().unwrap_or(&spec.name).clone()),
                );
                self.npm_imports
                    .extend(import.default_import.iter().cloned());
            }
        }
        for item in &program.items {
            if let ItemKind::Function(function) = &item.kind
                && let Some((parameter, target)) = function.predicate.as_deref()
                && let Some(index) = function.params.iter().position(|p| &p.name == parameter)
            {
                self.checked_predicates.insert(
                    function.name.clone(),
                    (item.span, index, parameter.clone(), target.clone()),
                );
            }
        }
        self.expr_types
            .resolution_mut()
            .index(program, &self.resolved_imports);

        // First pass: collect the names of types and traits declared in
        // this module so the orphan rule on `impl Trait for Type` has
        // something to check against.
        for item in &program.items {
            match &item.kind {
                ItemKind::TypeDecl(decl) => {
                    self.local_type_names.insert(decl.name.clone());
                }
                ItemKind::TraitDecl(decl) => {
                    self.local_trait_names.insert(decl.name.clone());
                }
                ItemKind::Import(decl) => {
                    // Collected here, not during the item walk, so a type
                    // written above its import still sees the import.
                    //
                    // This has to bind the same names that `check_import`
                    // binds. A default import binds its name, and a specifier
                    // binds its alias, but a specifier that names a trait
                    // takes the trait branch and binds nothing. A
                    // `for_specifiers` entry binds nothing either.
                    let mut bound_names: Vec<String> = Vec::new();
                    if let Some(default_name) = &decl.default_import {
                        bound_names.push(default_name.clone());
                    }
                    for spec in &decl.specifiers {
                        let names_a_trait =
                            self.resolved_imports
                                .get(&decl.source)
                                .is_some_and(|resolved| {
                                    resolved.trait_decls.iter().any(|t| t.name == spec.name)
                                });
                        if names_a_trait {
                            continue;
                        }
                        bound_names.push(spec.alias.as_deref().unwrap_or(&spec.name).to_string());
                    }
                    self.imported_root_names.extend(bound_names);
                }
                _ => {}
            }
        }

        // Pre-register traits from resolved imports.
        self.registering_types = true;
        // Keep immutable imports available to nested checker calls without
        // copying every exported declaration for each registration pass.
        let resolved_imports = Arc::clone(&self.resolved_imports);
        for resolved in resolved_imports.values() {
            for decl in &resolved.trait_decls {
                self.register_trait_decl(decl);
            }
        }
        self.registering_types = false;

        // A bare type name cannot identify a record once a different
        // declaration with the same name replaces it in the type environment.
        let mut seen = HashMap::new();
        for module in self.resolved_imports.values() {
            for decl in &module.type_decls {
                let origin = module.origins.get(&decl.name).map(|(path, _)| path);
                if self.local_type_names.contains(&decl.name)
                    || seen
                        .insert(&decl.name, (origin, decl))
                        .is_some_and(|(previous, other)| previous != origin || other != decl)
                {
                    self.shadowed_import_types.insert(decl.name.clone());
                }
            }
            // A barrel can carry two identical declarations in a single
            // import. Its flat origin map has only one entry per name.
            for scope in module.type_scopes.values() {
                for (name, origin) in &scope.type_origins {
                    if module
                        .origins
                        .get(name)
                        .is_some_and(|(path, _)| path != origin)
                    {
                        self.shadowed_import_types.insert(name.clone());
                    }
                }
            }
        }
        if !self.shadowed_import_types.is_empty() {
            // A unique outer name can still reach a shadowed inner record.
            let mut parents = HashMap::<String, Vec<&String>>::new();
            let mut dependencies = HashSet::new();
            for (_, decl) in seen.values() {
                crate::resolve::collect_type_decl_type_names(decl, &mut dependencies);
                for dependency in dependencies.drain() {
                    parents.entry(dependency).or_default().push(&decl.name);
                }
            }
            let mut pending: Vec<_> = self.shadowed_import_types.iter().cloned().collect();
            while let Some(name) = pending.pop() {
                for parent in parents.remove(&name).unwrap_or_default() {
                    if self.shadowed_import_types.insert(parent.clone()) {
                        pending.push(parent.clone());
                    }
                }
            }
        }

        // An explicitly imported record must stay nominal in signatures
        // from its producer. Only the competing declarations need expansion.
        let mut selected = HashMap::new();
        if !self.shadowed_import_types.is_empty() {
            for item in &program.items {
                let ItemKind::Import(import) = &item.kind else {
                    continue;
                };
                let Some(module) = self.resolved_imports.get(&import.source) else {
                    continue;
                };
                for spec in &import.specifiers {
                    if spec.alias.is_none()
                        && self.shadowed_import_types.contains(&spec.name)
                        && let Some(decl) = module
                            .type_decls
                            .iter()
                            .rev()
                            .find(|decl| decl.exported && decl.name == spec.name)
                        && let Some((origin, _)) = module.origins.get(&spec.name)
                    {
                        selected.insert(&spec.name, (origin.clone(), decl.clone()));
                    }
                }
            }
        }

        // Register value signatures from resolved imports.
        self.signature_scope = SignatureScope::Imported;
        for (source, resolved) in resolved_imports.iter() {
            // Hydrate each signature against its producer's declarations, not
            // whichever identically named private type another import registered.
            self.registering_types = true;
            for name in &resolved.foreign_type_names {
                self.env.define(name, Type::foreign(name.clone()));
            }
            for decl in &resolved.type_decls {
                self.register_type_decl(decl, Span::new(0, 0, 0, 0));
            }
            self.registering_types = false;
            let mut active_scope = None;
            let mut activate = |checker: &mut Self, name: &str| {
                if let Some(origin) = resolved.value_type_scopes.get(name)
                    && active_scope != Some(origin)
                    && let Some(scope) = resolved.type_scopes.get(origin)
                {
                    checker.nominal_import_types.clear();
                    for (&name, (producer, _)) in &selected {
                        if scope.type_origins.get(name) == Some(producer) {
                            checker.nominal_import_types.insert(name.clone());
                        }
                    }
                    checker.registering_types = true;
                    for name in &scope.foreign_type_names {
                        checker.env.define(name, Type::foreign(name.clone()));
                    }
                    for decl in &scope.type_decls {
                        checker.register_type_decl(decl, Span::new(0, 0, 0, 0));
                    }
                    checker.registering_types = false;
                    active_scope = Some(origin);
                }
            };
            if !resolved.const_annotations.is_empty() {
                let mut values = HashMap::new();
                for name in &resolved.const_names {
                    if let Some(annotation) = resolved.const_annotations.get(name) {
                        activate(self, name);
                        values.insert(name.clone(), self.resolve_type(annotation));
                    }
                }
                self.imported_const_types.insert(source.clone(), values);
            }
            for func in &resolved.function_decls {
                activate(self, &func.name);
                let previous = std::mem::take(&mut self.active_type_params);
                let mut hydrator = hydrator::Hydrator::new();
                let type_params = func
                    .type_params
                    .iter()
                    .map(|param| {
                        let ty = hydrator.generic_for(&param.name, &mut self.next_var);
                        self.active_type_params
                            .insert(param.name.clone(), ty.clone());
                        ty
                    })
                    .collect();
                self.imported_fn_type_params
                    .insert(func.name.clone(), type_params);
                self.register_generic_metadata(
                    &func.name,
                    &func.type_params,
                    &func.params,
                    Span::new(0, 0, 0, 0),
                );
                let return_type = func
                    .return_type
                    .as_ref()
                    .map(|t| self.resolve_type(t))
                    .unwrap_or(Type::Unknown);
                // Explicit async annotations describe the awaited payload. Inferred
                // interfaces may already carry the full promise type.
                let return_type = if func.async_fn {
                    return_type.async_return_type()
                } else {
                    return_type
                };
                let param_types: Vec<_> = func
                    .params
                    .iter()
                    .map(|p| {
                        p.type_ann
                            .as_ref()
                            .map(|t| self.resolve_type(t))
                            .unwrap_or(Type::Unknown)
                    })
                    .collect();
                self.active_type_params = previous;
                // Track required (non-default) parameter count
                let required_params = func.params.iter().filter(|p| p.default.is_none()).count();
                let fn_type = Type::Function {
                    params: param_types,
                    return_type: Arc::new(return_type),
                    required_params,
                };
                self.env.define(&func.name, fn_type);
                self.unused
                    .defined_sources
                    .insert(func.name.clone(), format!("function from \"{source}\""));
                if required_params < func.params.len() {
                    self.fn_required_params
                        .insert(func.name.clone(), required_params);
                }

                // Track parameter names for named argument validation
                self.fn_param_names.insert(
                    func.name.clone(),
                    func.params.iter().map(|p| p.name.clone()).collect(),
                );
            }
        }
        self.signature_scope = SignatureScope::Local;
        self.nominal_import_types.clear();

        // First pass: register all type declarations and traits
        self.registering_types = true;
        for (_, decl) in selected.into_values() {
            self.register_type_decl(&decl, Span::new(0, 0, 0, 0));
        }
        for item in &program.items {
            let ItemKind::Import(import) = &item.kind else {
                continue;
            };
            let Some(module) = self.resolved_imports.get(&import.source) else {
                continue;
            };
            let bindings: Vec<_> = import
                .specifiers
                .iter()
                .filter_map(|spec| {
                    let decl = module.record_bindings.get(&spec.name).or_else(|| {
                        spec.alias.as_ref()?;
                        module
                            .type_decls
                            .iter()
                            .rev()
                            .find(|decl| decl.exported && decl.name == spec.name)
                    })?;
                    // Unshadowed, directly imported records already have their
                    // native declaration. Replacing it with a structural copy
                    // erases the identity of nested records used by trait calls.
                    if spec.alias.is_none()
                        && matches!(decl.def, TypeDef::Record(_))
                        && !self.shadowed_import_types.contains(&spec.name)
                    {
                        return None;
                    }
                    Some((
                        crate::record_resolution::binding(
                            decl,
                            spec.alias.as_deref().unwrap_or(&spec.name),
                            spec.span,
                        ),
                        spec.span,
                    ))
                })
                .collect();
            for (decl, span) in bindings {
                self.register_type_decl(&decl, span);
            }
        }
        self.shadowed_import_types.clear();
        for item in &program.items {
            match &item.kind {
                ItemKind::TypeDecl(decl) => {
                    self.register_type_decl(decl, item.span);
                }
                ItemKind::TraitDecl(decl) => {
                    self.register_trait_decl(decl);
                }
                _ => {}
            }
        }
        self.registering_types = false;

        // Build JSX callback hints from tsrs probe results (__jsx_Component_prop entries)
        // and children render prop hints (__jsxc_Component_N entries)
        for exports in self.dts_imports.values() {
            for export in exports {
                if let Some(rest) = export.name.strip_prefix("__jsxc_") {
                    if let Some(sep) = rest.rfind('_') {
                        let component = &rest[..sep];
                        let index: usize = match rest[sep + 1..].parse() {
                            Ok(i) => i,
                            Err(_) => continue,
                        };
                        let ty = interop::wrap_boundary_type(&export.ts_type);
                        if !matches!(ty, Type::Unknown | Type::Never) {
                            let params = self
                                .jsx_children_hints
                                .entry(component.to_string())
                                .or_default();
                            if index >= params.len() {
                                params.resize(index + 1, Type::Unknown);
                            }
                            params[index] = ty;
                        }
                    }
                } else if let Some(rest) = export.name.strip_prefix("__jsx_")
                    && let Some(sep) = rest.find('_')
                {
                    let component = &rest[..sep];
                    let prop = &rest[sep + 1..];
                    let ty = interop::wrap_boundary_type(&export.ts_type);
                    if !matches!(ty, Type::Unknown | Type::Never) {
                        self.jsx_callback_hints
                            .entry(component.to_string())
                            .or_default()
                            .insert(prop.to_string(), ty);
                    }
                }
            }
        }

        // Generate __field_ entries for DTS Object types (npm interfaces/types)
        // so dot-completions work for Foreign types like DraggableProvided.
        for exports in self.dts_imports.values() {
            for export in exports {
                if let interop::TsType::Object(fields) = &export.ts_type {
                    for field in fields {
                        let field_ty = interop::wrap_boundary_type(&field.ty);
                        self.name_types.insert(
                            format!("__field_{}_{}", export.name, field.name),
                            field_ty.to_string(),
                        );
                    }
                }
            }
        }

        // Imports must be bound before inherent signatures resolve their
        // parameter and return types, just as they are for function bodies.
        for item in &program.items {
            if matches!(item.kind, ItemKind::Import(_)) {
                self.check_item(item);
            }
        }

        // Make inherent methods available to preceding functions and other impls.
        for item in &program.items {
            if let ItemKind::ForBlock(block) = &item.kind
                && !self.register_struct_impl(block, false)
            {
                self.local_names
                    .extend(block.functions.iter().map(|func| func.name.clone()));
            }
        }

        self.prepare_inherited_constructors(program);
        self.register_derived_declarations(program);
        self.check_module_items(program);
        self.check_shape_contracts(program);
        self.check_derived_patch_inputs(program);
        self.complete_type_arguments();
        self.check_call_contracts(program);
        self.check_stdlib_callback_returns();

        self.check_default_exports(program);

        // Check for unused imports
        for (name, span) in &self.unused.imported_names {
            if !self.unused.used_names.contains(name) {
                self.problems.push(
                    Diagnostic::error(format!("unused import `{name}`"), *span)
                        .with_label("imported but never used")
                        .with_help("remove this import or use it in the code")
                        .with_error_code(ErrorCode::UnusedImport),
                );
            }
        }

        // Check for unused variables
        for (name, span) in &self.unused.defined_names {
            if self.unused.mutable.get(span) == Some(&false) {
                self.problems.push(
                    Diagnostic::warning(format!("`{name}` is never reassigned"), *span)
                        .with_help("use `const` instead of `let`")
                        .with_error_code(ErrorCode::UnnecessaryMutability),
                );
            }
            if !name.starts_with('_') && !self.unused.used_names.contains(name) {
                self.problems.push(
                    Diagnostic::warning(format!("unused variable `{name}`"), *span)
                        .with_label("defined but never used")
                        .with_help(format!("prefix with underscore `_{name}` to suppress"))
                        .with_code("W001"),
                );
            }
        }

        // Merge remaining scope entries so top-level names land in both
        // the display map and the typed map.
        for scope in self.env.scopes.iter().rev() {
            for (name, ty) in scope {
                self.name_types
                    .entry(name.clone())
                    .or_insert_with(|| ty.to_string());
                self.name_type_map
                    .entry(name.clone())
                    .or_insert_with(|| std::sync::Arc::new(ty.clone()));
            }
        }
        self.complete_query(program);
        self.check_declared_predicates(program);
        self.check_known_exceptions(program);

        self.check_visibility(program);
        self.problems.sort();
        (
            self.problems.take(),
            std::mem::take(&mut self.name_types),
            std::mem::take(&mut self.expr_types),
            std::mem::take(&mut self.invalid_exprs),
        )
    }

    // ── Diagnostic helpers ────────────────────────────────────────

    fn emit_error(
        &mut self,
        msg: impl Into<String>,
        span: Span,
        code: ErrorCode,
        label: impl Into<String>,
    ) {
        self.problems.push(
            Diagnostic::error(msg, span)
                .with_label(label)
                .with_error_code(code),
        );
    }

    fn emit_error_with_help(
        &mut self,
        msg: impl Into<String>,
        span: Span,
        code: ErrorCode,
        label: impl Into<String>,
        help: impl Into<String>,
    ) {
        self.problems.push(
            Diagnostic::error(msg, span)
                .with_label(label)
                .with_help(help)
                .with_error_code(code),
        );
    }

    fn emit_warning_with_help(
        &mut self,
        msg: impl Into<String>,
        span: Span,
        code: ErrorCode,
        label: impl Into<String>,
        help: impl Into<String>,
    ) {
        self.problems.push(
            Diagnostic::warning(msg, span)
                .with_label(label)
                .with_help(help)
                .with_error_code(code),
        );
    }

    /// Returns true if an error diagnostic has already been emitted within the given span.
    fn has_error_within_span(&self, span: Span) -> bool {
        self.problems.has_error_within_span(span)
    }

    // ── Type helpers ────────────────────────────────────────────────

    fn fresh_type_var(&mut self) -> Type {
        let id = self.next_var;
        self.next_var += 1;
        Type::unbound(id)
    }

    fn check_no_redefinition(&mut self, name: &str, span: Span) {
        // Allow shadowing from outer scopes (like Rust/Gleam) — only reject
        // duplicate definitions within the same scope.
        if self.env.is_defined_in_current_scope(name) {
            let msg = format!("`{name}` is already defined in this scope");
            self.emit_error(msg, span, ErrorCode::DuplicateDefinition, "already defined");
        }
    }
}

/// Standard-library operations available through direct method syntax.
pub fn lifted_method_receiver(ty: &Type, name: &str) -> Option<&'static str> {
    dispatch::Lift::receiver(ty, name)
}
