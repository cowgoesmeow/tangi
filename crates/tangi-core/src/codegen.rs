//! Codegen dispatcher.
//!
//! This module is a thin routing layer: it runs the collection pass to build
//! a `TypeContext`, then delegates emission to `typescript::TypeScriptGenerator`.
//! All actual TypeScript emission lives under `codegen/typescript/`, built on
//! the `pretty::Document` combinator.

mod typescript;

#[cfg(test)]
mod tests;

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use crate::checker::Type;
use crate::parser::ast::{
    Arg, BinOp, ExprKind, ItemKind, JsxChild, JsxElementKind, JsxProp, TemplatePart, TypeExpr,
    TypeExprKind, TypedExpr, TypedItem, TypedJsxElement, TypedProgram, UnaryOp,
};
use crate::resolve::ResolvedImports;

use typescript::generator::{TypeContext, TypeScriptGenerator};

/// Resolve inherited fields in the same scope as generated constructor inputs.
pub fn record_expander(
    module: &crate::analyse::AnalysedModule,
) -> impl Fn(&str) -> Option<Vec<crate::parser::ast::TypedRecordField>> {
    let ctx = TypeContext::from_program(&module.program, &module.resolved_imports, false);
    move |name| {
        crate::record_resolution::fields_for_emission(name, |owner| {
            ctx.type_defs.get(owner).map(|def| {
                (
                    ctx.decl_params.get(owner).cloned().unwrap_or_default(),
                    def.clone(),
                )
            })
        })
    }
}

/// Runtime deep-equality helper function name.
pub(crate) const DEEP_EQUAL_FN: &str = "__tangiEq";

/// Produce a mangled name for a for-block function: `TypeName__funcName`.
/// Generic types are flattened: `Array<User>` → `Array_User`, `Map<string, number>` → `Map_string_number`.
pub fn for_block_fn_name<T>(type_expr: &TypeExpr<T>, fn_name: &str) -> String {
    let type_prefix = mangle_type_name(type_expr);
    format!("{type_prefix}__{fn_name}")
}

/// Base type name of a for-block (`impl Display for User { ... }` -> `Some("User")`).
/// Returns `None` for structural type expressions that can't be targeted
/// by a nominal `T__make` factory (e.g. arrays, tuples).
pub(crate) fn for_block_base_type_name<T>(type_expr: &TypeExpr<T>) -> Option<&str> {
    match &type_expr.kind {
        TypeExprKind::Named { name, .. } => Some(name),
        _ => None,
    }
}

/// The name a written type annotation carries, when it carries one.
///
/// `Entry` gives `Entry` and `Array<number>` gives `Array`, which is what
/// the resolved `Type` for the same annotation prints. A structural
/// annotation (a record, a tuple, a function type) carries no name, so it
/// gives `None` and the guard skips that position rather than guessing.
pub(crate) fn written_annotation_name<T>(type_expr: &TypeExpr<T>) -> Option<String> {
    match &type_expr.kind {
        TypeExprKind::Named { name, .. } => Some(name.clone()),
        TypeExprKind::Array(_) => Some(crate::type_layout::TYPE_ARRAY.to_string()),
        _ => None,
    }
}

/// Mangle a type expression into a valid identifier fragment.
fn mangle_type_name<T>(type_expr: &TypeExpr<T>) -> String {
    match &type_expr.kind {
        TypeExprKind::Named {
            name, type_args, ..
        } => {
            if type_args.is_empty() {
                name.replace('.', "_")
            } else {
                let args: Vec<String> = type_args.iter().map(mangle_type_name).collect();
                format!("{}_{}", name.replace('.', "_"), args.join("_"))
            }
        }
        TypeExprKind::Array(inner) => format!("Array_{}", mangle_type_name(inner)),
        TypeExprKind::Tuple(parts) => {
            let parts: Vec<String> = parts.iter().map(mangle_type_name).collect();
            format!("Tuple_{}", parts.join("_"))
        }
        _ => unreachable!("for-block type must be Named, Array, or Tuple"),
    }
}

/// Code generation result: the emitted TypeScript source and whether it contains JSX.
pub struct CodegenOutput {
    pub code: String,
    pub has_jsx: bool,
    /// Diagnostics codegen itself raised. Codegen reports a state it
    /// cannot emit here, rather than writing a marker into the output
    /// that nothing reads (#1493).
    pub diagnostics: Vec<crate::diagnostic::Diagnostic>,
}

/// The Tangi code generator. Thin dispatcher that builds a `TypeContext` from
/// the program, then delegates to the `TypeScriptGenerator` built on `pretty::Document`.
pub struct Codegen {
    resolved_imports: HashMap<String, ResolvedImports>,
    test_mode: bool,
}

impl Codegen {
    pub fn new() -> Self {
        Self {
            resolved_imports: HashMap::new(),
            test_mode: false,
        }
    }

    /// Create a codegen with resolved import info.
    pub fn with_imports(resolved: &HashMap<String, ResolvedImports>) -> Self {
        Self {
            resolved_imports: resolved.clone(),
            test_mode: false,
        }
    }

    /// Enable test mode: test blocks will be emitted instead of stripped.
    pub fn with_test_mode(mut self) -> Self {
        self.test_mode = true;
        self
    }

    /// Inspect lowering without publishing artifacts or running declaration emit.
    pub fn preview_lowering(self, program: &TypedProgram) -> CodegenOutput {
        let ctx = TypeContext::from_program(program, &self.resolved_imports, self.test_mode);
        let mut generator = TypeScriptGenerator::new(&ctx);
        generator.generate(program, None)
    }

    pub fn generate_mapped(
        self,
        program: &TypedProgram,
        path: &std::path::Path,
        source: &str,
    ) -> CodegenOutput {
        let _codegen = crate::timings::CODEGEN.start();
        let ctx = TypeContext::from_program(program, &self.resolved_imports, self.test_mode);
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let content = if self.test_mode {
            Cow::Borrowed(source)
        } else {
            production_map_source(program, source)
        };
        TypeScriptGenerator::new(&ctx).generate(program, Some((&name, &content)))
    }
}

/// Keep inline tests private while preserving byte positions and line breaks.
/// Navigation compares production maps against the same projection.
pub fn production_map_source<'a, T>(
    program: &crate::parser::ast::Program<T>,
    source: &'a str,
) -> Cow<'a, str> {
    let mut redacted = None;
    for item in &program.items {
        if let ItemKind::TestBlock(test) = &item.kind {
            let bytes = redacted.get_or_insert_with(|| source.as_bytes().to_vec());
            for byte in &mut bytes[test.span.start..test.span.end] {
                if !matches!(*byte, b'\n' | b'\r') {
                    *byte = b' ';
                }
            }
        }
    }
    match redacted {
        Some(bytes) => Cow::Owned(String::from_utf8(bytes).expect("redacted UTF-8 source")),
        None => Cow::Borrowed(source),
    }
}

impl Default for Codegen {
    fn default() -> Self {
        Self::new()
    }
}

// ── Scope Guard For The File-Global Name Maps ────────────────────

/// A name that one of codegen's file-global maps claims to own.
///
/// The maps hold every variant, every variant constructor and every
/// for-block function in the file, under a bare name and with no scope.
pub(crate) enum GlobalName<'a> {
    /// A union variant, bare (`Red`) or qualified (`Color.Red`).
    Variant { union: &'a str },
    /// A for-block function, against the signature its declaration writes.
    ForBlockFn { shape: &'a FnShape },
}

/// The signature a for-block function declares, as written type names.
///
/// A position holds `None` where the declaration writes no name for it: an
/// unannotated parameter, an inferred return type, or a structural
/// annotation. The guard skips those positions, because it has nothing to
/// compare there.
#[derive(Clone)]
pub(crate) struct FnShape {
    /// One entry per declared parameter, in order. `self` carries the type
    /// name in the for-block header, because that is what the checker types
    /// the receiver as.
    pub params: Vec<Option<String>>,
    pub ret: Option<String>,
}

/// The name a resolved type is written with, without its type arguments.
///
/// `Type::Named("Entry")` gives `Entry` and `Array<number>` gives `Array`.
/// A structural type gives its own printed form, which matches no declared
/// name, so a comparison against one fails, which is what it must do.
fn written_type_name(ty: &Type) -> String {
    let printed = ty.to_string();
    match printed.split_once('<') {
        Some((head, _)) => head.to_string(),
        None => printed,
    }
}

/// True when the type the checker resolved for an expression agrees that
/// the expression names `global`.
///
/// Codegen must not resolve a name. The name maps are file global and carry
/// no scope, so a local binding that shadows a global name leaves them
/// answering for a name they no longer own. The checker resolved that name
/// with a scoped lookup and wrote the answer into `expr.ty`. Codegen reads
/// the type back and takes the map's answer only when the two agree, so the
/// two passes cannot part however odd the source is.
///
/// An undetermined type is no evidence, so it agrees. The checker left no
/// opinion for codegen to contradict.
pub(crate) fn checker_agrees(ty: &Type, global: &GlobalName<'_>) -> bool {
    if ty.is_undetermined() {
        return true;
    }
    match global {
        GlobalName::Variant { union } => written_type_name(ty) == **union,
        GlobalName::ForBlockFn { shape } => match ty.resolved() {
            Type::Function {
                params,
                return_type,
                ..
            } => {
                params.len() == shape.params.len()
                    && std::iter::zip(params.iter(), shape.params.iter())
                        .all(|(resolved, declared)| position_agrees(resolved, declared))
                    && position_agrees(&return_type, &shape.ret)
            }
            _ => false,
        },
    }
}

/// True when one resolved type agrees with one written name.
///
/// A declaration that writes no name for the position, and a type the
/// checker left undetermined, both agree: neither carries evidence.
fn position_agrees(resolved: &Type, declared: &Option<String>) -> bool {
    let Some(declared) = declared else {
        return true;
    };

    resolved.is_undetermined() || written_type_name(resolved) == *declared
}

// ── Public Helpers ───────────────────────────────────────────────

/// Expand a codegen template like `$0.map($1)` with actual arg strings.
pub(crate) fn expand_codegen_template(template: &str, args: &[String]) -> String {
    // Substitute only template tokens. A source string containing `$0` is data.
    let mut result = String::with_capacity(template.len());
    let mut rest = template;
    while let Some((head, tail)) = rest.split_once('$') {
        result.push_str(head);
        if let Some(after) = tail.strip_prefix("..") {
            result.push_str(&args.join(", "));
            rest = after;
            continue;
        }
        let digits = tail.bytes().take_while(u8::is_ascii_digit).count();
        let (index, after) = tail.split_at(digits);
        if let Some(arg) = index.parse::<usize>().ok().and_then(|i| args.get(i)) {
            let group = arg.contains(" ? ")
                && (after.starts_with(['.', '[', '(']) || head.ends_with("await "));
            if group {
                result.push('(');
            }
            result.push_str(arg);
            if group {
                result.push(')');
            }
        } else {
            result.push('$');
            result.push_str(index);
        }
        rest = after;
    }
    result.push_str(rest);
    result
}

pub(crate) fn binop_str(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "+",
        BinOp::Sub => "-",
        BinOp::Mul => "*",
        BinOp::Div => "/",
        BinOp::Mod => "%",
        BinOp::Eq => "===",
        BinOp::NotEq => "!==",
        BinOp::Is => "instanceof",
        BinOp::Lt => "<",
        BinOp::Gt => ">",
        BinOp::LtEq => "<=",
        BinOp::GtEq => ">=",
        BinOp::And => "&&",
        BinOp::Or => "||",
    }
}

pub(crate) fn unaryop_str(op: UnaryOp) -> &'static str {
    match op {
        UnaryOp::Neg => "-",
        UnaryOp::Not => "!",
        UnaryOp::Readonly => "",
        UnaryOp::New => "new ",
        UnaryOp::Optional => "?.",
    }
}

pub(crate) fn escape_string(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t")
}

// ── Name Collection Passes ───────────────────────────────────────

/// Collect type names used as constructors (e.g. `User(name: "x")`).
pub(crate) fn collect_constructor_names(program: &TypedProgram) -> HashSet<String> {
    let mut names = HashSet::new();
    for item in &program.items {
        collect_constructors_from_item(item, &mut names);
    }
    names
}

fn collect_constructors_from_expr(expr: &TypedExpr, names: &mut HashSet<String>) {
    match &expr.kind {
        ExprKind::While { condition, body } => {
            collect_constructors_from_expr(condition, names);
            collect_constructors_from_expr(body, names);
        }
        ExprKind::Loop { body } => collect_constructors_from_expr(body, names),
        ExprKind::Break(value) => {
            if let Some(value) = value {
                collect_constructors_from_expr(value, names);
            }
        }
        ExprKind::For { iterable, body, .. } => {
            collect_constructors_from_expr(iterable, names);
            collect_constructors_from_expr(body, names);
        }
        ExprKind::Construct {
            type_name,
            args,
            spread,
            ..
        } => {
            names.insert(type_name.clone());
            if let Some(s) = spread {
                collect_constructors_from_expr(s, names);
            }
            for arg in args {
                match arg {
                    Arg::Positional(e) | Arg::Named { value: e, .. } => {
                        collect_constructors_from_expr(e, names);
                    }
                }
            }
        }
        ExprKind::Block(items) | ExprKind::Collect(items) => {
            for item in items {
                collect_constructors_from_item(item, names);
            }
        }
        ExprKind::Call { callee, args, .. } => {
            collect_constructors_from_expr(callee, names);
            for arg in args {
                match arg {
                    Arg::Positional(e) | Arg::Named { value: e, .. } => {
                        collect_constructors_from_expr(e, names);
                    }
                }
            }
        }
        ExprKind::Arrow { body, .. } => collect_constructors_from_expr(body, names),
        ExprKind::Pipe { left, right } | ExprKind::Binary { left, right, .. } => {
            collect_constructors_from_expr(left, names);
            collect_constructors_from_expr(right, names);
        }
        ExprKind::If {
            branches,
            otherwise,
        } => {
            for branch in branches {
                collect_constructors_from_expr(&branch.condition, names);
                collect_constructors_from_expr(&branch.body, names);
            }
            collect_constructors_from_expr(otherwise, names);
        }
        ExprKind::Match { subject, arms } => {
            collect_constructors_from_expr(subject, names);
            for arm in arms {
                collect_constructors_from_expr(&arm.body, names);
            }
        }
        ExprKind::Unwrap(e) | ExprKind::Value(e) | ExprKind::Unary { operand: e, .. } => {
            collect_constructors_from_expr(e, names);
        }
        ExprKind::Array(items) | ExprKind::Tuple(items) => {
            for item in items {
                collect_constructors_from_expr(item, names);
            }
        }
        ExprKind::Jsx(jsx) => collect_constructors_from_jsx(jsx, names),
        _ => {}
    }
}

fn collect_constructors_from_jsx(jsx: &TypedJsxElement, names: &mut HashSet<String>) {
    match &jsx.kind {
        JsxElementKind::Element {
            props, children, ..
        } => {
            for prop in props {
                match prop {
                    JsxProp::Named { value: Some(v), .. } => {
                        collect_constructors_from_expr(v, names)
                    }
                    JsxProp::Spread { expr, .. } => collect_constructors_from_expr(expr, names),
                    JsxProp::Named { .. } => {}
                }
            }
            for child in children {
                match child {
                    JsxChild::Expr(e) => collect_constructors_from_expr(e, names),
                    JsxChild::Element(el) => collect_constructors_from_jsx(el, names),
                    JsxChild::Text(_) => {}
                }
            }
        }
        JsxElementKind::Fragment { children } => {
            for child in children {
                match child {
                    JsxChild::Expr(e) => collect_constructors_from_expr(e, names),
                    JsxChild::Element(el) => collect_constructors_from_jsx(el, names),
                    JsxChild::Text(_) => {}
                }
            }
        }
    }
}

fn collect_constructors_from_item(item: &TypedItem, names: &mut HashSet<String>) {
    match &item.kind {
        ItemKind::Const(decl) => collect_constructors_from_expr(&decl.value, names),
        ItemKind::Function(decl) => {
            collect_constructors_from_expr(&decl.body, names);
            for contract in &decl.contracts {
                collect_constructors_from_expr(&contract.condition, names);
            }
        }
        ItemKind::ForBlock(block) => {
            for func in &block.functions {
                collect_constructors_from_expr(&func.body, names);
                for contract in &func.contracts {
                    collect_constructors_from_expr(&contract.condition, names);
                }
            }
        }
        ItemKind::Expr(expr) | ItemKind::Assign { value: expr, .. } => {
            collect_constructors_from_expr(expr, names)
        }
        _ => {}
    }
}

/// Collect all names used in value positions (expressions, not type annotations).
/// Used to detect type-only imports for `import type { ... }` codegen.
pub(crate) fn collect_value_used_names<T>(
    program: &crate::parser::ast::Program<T>,
) -> HashSet<String> {
    let mut names = HashSet::new();
    for item in &program.items {
        if let ItemKind::TypeDecl(decl) = &item.kind
            && let Some(base) = decl.attrs.class.as_deref().filter(|base| !base.is_empty())
        {
            names.insert(base.split('.').next().unwrap_or(base).to_owned());
        }
        collect_value_names_from_item(item, &mut names);
    }
    names
}

fn collect_value_names_from_if<T>(
    branches: &[crate::parser::ast::IfBranch<T>],
    otherwise: &crate::parser::ast::Expr<T>,
    names: &mut HashSet<String>,
) {
    for branch in branches {
        collect_value_names_from_expr(&branch.condition, names);
        collect_value_names_from_expr(&branch.body, names);
    }
    collect_value_names_from_expr(otherwise, names);
}

pub(crate) fn collect_value_names_from_expr<T>(
    expr: &crate::parser::ast::Expr<T>,
    names: &mut HashSet<String>,
) {
    match &expr.kind {
        ExprKind::Identifier(name) => {
            names.insert(name.clone());
        }
        ExprKind::Construct {
            type_name,
            args,
            spread,
            ..
        } => {
            // Qualified calls inline their tags. Only references need the producer factory.
            if args.is_empty() || !type_name.contains('.') {
                names.insert(type_name.clone());
            }
            if let Some(s) = spread {
                collect_value_names_from_expr(s, names);
            }
            for arg in args {
                match arg {
                    Arg::Positional(e) | Arg::Named { value: e, .. } => {
                        collect_value_names_from_expr(e, names);
                    }
                }
            }
        }
        ExprKind::Call { callee, args, .. } => {
            collect_value_names_from_expr(callee, names);
            for arg in args {
                match arg {
                    Arg::Positional(e) | Arg::Named { value: e, .. } => {
                        collect_value_names_from_expr(e, names);
                    }
                }
            }
        }
        ExprKind::While { condition, body } => {
            collect_value_names_from_expr(condition, names);
            collect_value_names_from_expr(body, names);
        }
        ExprKind::Loop { body } => collect_value_names_from_expr(body, names),
        ExprKind::Break(value) => {
            if let Some(value) = value {
                collect_value_names_from_expr(value, names);
            }
        }
        ExprKind::For { iterable, body, .. } => {
            collect_value_names_from_expr(iterable, names);
            collect_value_names_from_expr(body, names);
        }
        ExprKind::Block(items) | ExprKind::Collect(items) => {
            for item in items {
                collect_value_names_from_item(item, names);
            }
        }
        ExprKind::Arrow { body, .. } => collect_value_names_from_expr(body, names),
        ExprKind::Member { object, .. } => collect_value_names_from_expr(object, names),
        ExprKind::Pipe { left, right } | ExprKind::Binary { left, right, .. } => {
            collect_value_names_from_expr(left, names);
            collect_value_names_from_expr(right, names);
        }
        ExprKind::Unary { operand, .. } => collect_value_names_from_expr(operand, names),
        ExprKind::Unwrap(e) | ExprKind::Value(e) => {
            collect_value_names_from_expr(e, names);
        }
        ExprKind::If {
            branches,
            otherwise,
        } => collect_value_names_from_if(branches, otherwise, names),
        ExprKind::Match { subject, arms } => {
            collect_value_names_from_expr(subject, names);
            for arm in arms {
                collect_value_names_from_expr(&arm.body, names);
                if let Some(guard) = &arm.guard {
                    collect_value_names_from_expr(guard, names);
                }
            }
        }
        ExprKind::Index { object, index } => {
            collect_value_names_from_expr(object, names);
            collect_value_names_from_expr(index, names);
        }
        ExprKind::Array(items) | ExprKind::Tuple(items) => {
            for item in items {
                collect_value_names_from_expr(item, names);
            }
        }
        ExprKind::TemplateLiteral(parts) => {
            for part in parts {
                if let TemplatePart::Expr(e) = part {
                    collect_value_names_from_expr(e, names);
                }
            }
        }
        ExprKind::TaggedTemplate { tag, parts } => {
            collect_value_names_from_expr(tag, names);
            for part in parts {
                if let TemplatePart::Expr(e) = part {
                    collect_value_names_from_expr(e, names);
                }
            }
        }
        ExprKind::Object(fields) => {
            for (_, value) in fields {
                collect_value_names_from_expr(value, names);
            }
        }
        ExprKind::Grouped(inner) | ExprKind::Spread(inner) => {
            collect_value_names_from_expr(inner, names);
        }
        ExprKind::Jsx(jsx) => collect_value_names_from_jsx(jsx, names),
        _ => {}
    }
}

fn collect_value_names_from_jsx<T>(
    jsx: &crate::parser::ast::JsxElement<T>,
    names: &mut HashSet<String>,
) {
    match &jsx.kind {
        JsxElementKind::Element {
            name,
            props,
            children,
            ..
        } => {
            // Member tags evaluate their base binding, e.g. <Select.Trigger/>.
            if let Some((base, _)) = name.split_once('.') {
                names.insert(base.to_owned());
            } else if name.starts_with(|c: char| c.is_ascii_uppercase()) {
                names.insert(name.clone());
            }
            for prop in props {
                match prop {
                    JsxProp::Named { value, .. } => {
                        if let Some(value) = value {
                            collect_value_names_from_expr(value, names);
                        }
                    }
                    JsxProp::Spread { expr, .. } => {
                        collect_value_names_from_expr(expr, names);
                    }
                }
            }
            for child in children {
                match child {
                    JsxChild::Expr(e) => collect_value_names_from_expr(e, names),
                    JsxChild::Element(el) => collect_value_names_from_jsx(el, names),
                    JsxChild::Text(_) => {}
                }
            }
        }
        JsxElementKind::Fragment { children } => {
            for child in children {
                match child {
                    JsxChild::Expr(e) => collect_value_names_from_expr(e, names),
                    JsxChild::Element(el) => collect_value_names_from_jsx(el, names),
                    JsxChild::Text(_) => {}
                }
            }
        }
    }
}

fn collect_value_names_from_item<T>(
    item: &crate::parser::ast::Item<T>,
    names: &mut HashSet<String>,
) {
    match &item.kind {
        // Private constructors also emit their initializer bodies.
        ItemKind::TypeDecl(decl) => {
            if let crate::parser::ast::TypeDef::Record(entries) = &decl.def {
                for entry in entries {
                    if let crate::parser::ast::RecordEntry::Field(field) = entry
                        && let Some(value) = &field.default
                    {
                        collect_value_names_from_expr(value, names);
                    }
                }
            }
        }
        ItemKind::Const(decl) => collect_value_names_from_expr(&decl.value, names),
        ItemKind::Function(decl) => {
            collect_value_names_from_expr(&decl.body, names);
            for contract in &decl.contracts {
                collect_value_names_from_expr(&contract.condition, names);
            }
            for param in &decl.params {
                if let Some(default) = &param.default {
                    collect_value_names_from_expr(default, names);
                }
            }
        }
        ItemKind::ForBlock(block) => {
            for func in &block.functions {
                collect_value_names_from_expr(&func.body, names);
                for contract in &func.contracts {
                    collect_value_names_from_expr(&contract.condition, names);
                }
                for param in &func.params {
                    if let Some(default) = &param.default {
                        collect_value_names_from_expr(default, names);
                    }
                }
            }
        }
        ItemKind::Expr(expr) | ItemKind::Assign { value: expr, .. } => {
            collect_value_names_from_expr(expr, names)
        }
        ItemKind::TestBlock(test) => {
            for param in &test.params {
                if let Some(default) = &param.default {
                    collect_value_names_from_expr(default, names);
                }
            }
            for statement in &test.body {
                match statement {
                    crate::parser::ast::TestStatement::Assert(expr, _)
                    | crate::parser::ast::TestStatement::Expr(expr) => {
                        collect_value_names_from_expr(expr, names)
                    }
                    crate::parser::ast::TestStatement::Let(decl, _) => {
                        collect_value_names_from_expr(&decl.value, names)
                    }
                }
            }
        }
        _ => {}
    }
}
