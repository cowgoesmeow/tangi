//! Type environment: the scope stack of variable bindings, type
//! declarations, and type-parameter trait bounds that the checker
//! consults to resolve identifiers and type names.
//!
//! Extracted from the former `checker/types.rs` as part of #1107 so
//! that `types.rs` holds only the `Type` data structure and the
//! environment can evolve independently (future `Arc<RefCell<TypeVar>>`
//! unification in #1118 will plug into this module).

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use crate::parser::ast::TypeDef;

use super::types::Type;

/// Tracks types of variables, functions, and type declarations in scope.
#[derive(Debug, Clone)]
pub(crate) struct TypeEnv {
    /// Stack of scopes (innermost last). Each scope maps names to types.
    pub(crate) scopes: Vec<HashMap<String, Type>>,
    module_scope: usize,
    /// Only module values checked ahead of the current declaration need hiding.
    pub(super) deferred_values: std::collections::HashSet<usize>,
    pub(super) value_cutoff: usize,
    /// Function signatures may be registered early, but module initializers
    /// can only read functions declared before their own source position.
    pub(super) module_functions: std::collections::HashSet<usize>,
    pub(super) function_cutoff: usize,
    /// Parallel stack of definition spans — one span per name in the
    /// matching `scopes` entry. Populated when a name is defined with a
    /// known span so the reference tracker can wire references back to
    /// their definitions.
    def_spans: Vec<HashMap<String, crate::lexer::span::Span>>,
    /// Type declarations: type name -> TypeDef + metadata
    type_defs: HashMap<String, TypeInfo>,
    /// Checked aliases are type bindings, independent of value shadowing.
    checked_aliases: HashMap<String, Arc<Type>>,
    /// Trait bounds on type parameters: param name -> [trait names]
    type_param_bounds: HashMap<String, Vec<String>>,
    /// Semantic state is owned by this checker revision, never process-global.
    canonical_native: RefCell<CanonicalNativeTypes>,
}

#[derive(Debug, Clone)]
pub(crate) struct TypeInfo {
    #[allow(dead_code)]
    pub(crate) def: TypeDef,
    pub(crate) opaque: bool,
    pub(crate) attrs: crate::parser::ast::TypeAttributes,
    /// Explicit field set before spread flattening; safe for spelling choices.
    pub(crate) complete_record_fields: bool,
    #[allow(dead_code)]
    pub(crate) type_params: Vec<String>,
}

#[derive(Debug, Default)]
struct CanonicalNativeTypes {
    applications: HashMap<u64, Vec<(Type, Arc<Type>)>>,
    shapes: HashMap<u64, Vec<(Option<Type>, Arc<Type>)>>,
    entries: usize,
    value_dependent: bool,
}

const CANONICAL_NATIVE_LIMIT: usize = 4096;

impl Clone for CanonicalNativeTypes {
    fn clone(&self) -> Self {
        Self::default()
    }
}

// Inference variables can be linked after a query. Neither they nor types
// containing them are immutable cache keys or canonical values.
fn native_fingerprint(ty: &Type) -> Option<u64> {
    fn hash_type(
        ty: &Type,
        state: &mut impl Hasher,
        depth: usize,
        remaining: &mut usize,
    ) -> Option<()> {
        if depth >= 64 || *remaining == 0 {
            return None;
        }
        *remaining -= 1;
        std::mem::discriminant(ty).hash(state);
        match ty {
            Type::Var(_) => return None,
            Type::Named(name) | Type::StringLiteral(name) | Type::NumberLiteral(name) => {
                name.hash(state)
            }
            Type::BoolLiteral(value) => value.hash(state),
            Type::Applied { name, args } | Type::Foreign { name, args } => {
                name.hash(state);
                args.len().hash(state);
                for arg in args.iter() {
                    hash_type(arg, state, depth + 1, remaining)?;
                }
            }
            Type::Opaque { name, base } => {
                name.hash(state);
                hash_type(base, state, depth + 1, remaining)?;
            }
            Type::Array(inner)
            | Type::Promise(inner)
            | Type::Settable(inner)
            | Type::Set { element: inner } => hash_type(inner, state, depth + 1, remaining)?,
            Type::Map { key, value } | Type::RecordMap { key, value } => {
                hash_type(key, state, depth + 1, remaining)?;
                hash_type(value, state, depth + 1, remaining)?;
            }
            Type::Function {
                params,
                required_params,
                return_type,
            } => {
                required_params.hash(state);
                params.len().hash(state);
                for param in params {
                    hash_type(param, state, depth + 1, remaining)?;
                }
                hash_type(return_type, state, depth + 1, remaining)?;
            }
            Type::Tuple(items) | Type::TsUnion(items) => {
                items.len().hash(state);
                for item in items {
                    hash_type(item, state, depth + 1, remaining)?;
                }
            }
            Type::Record(fields) => {
                fields.len().hash(state);
                for (name, field) in fields {
                    name.hash(state);
                    hash_type(field, state, depth + 1, remaining)?;
                }
            }
            Type::Union { name, variants } => {
                name.hash(state);
                variants.len().hash(state);
                for (name, fields) in variants {
                    name.hash(state);
                    fields.len().hash(state);
                    for field in fields {
                        hash_type(field, state, depth + 1, remaining)?;
                    }
                }
            }
            Type::Number
            | Type::String
            | Type::Bool
            | Type::Undefined
            | Type::Null
            | Type::Unknown
            | Type::Error
            | Type::Unit
            | Type::Never => {}
        }
        Some(())
    }
    let mut state = std::collections::hash_map::DefaultHasher::new();
    let mut remaining = super::type_resolve::TYPE_STRUCTURE_BUDGET;
    hash_type(ty, &mut state, 0, &mut remaining)?;
    Some(state.finish())
}

fn can_project_definition(info: &TypeInfo, args: &[Type]) -> bool {
    use crate::parser::ast::{TypeExpr, TypeExprKind};
    fn charge(
        expression: &TypeExpr,
        substitutions: &HashMap<String, Type>,
        remaining: &mut usize,
        depth: usize,
    ) -> bool {
        if *remaining == 0 || depth >= 64 {
            return false;
        }
        *remaining -= 1;
        match &expression.kind {
            TypeExprKind::Named {
                name, type_args, ..
            } => {
                if type_args.is_empty()
                    && let Some(argument) = substitutions.get(name)
                {
                    return super::type_resolve::charge_substituted_type_structure(
                        argument,
                        remaining,
                        &HashMap::new(),
                        depth + 1,
                    );
                }
                type_args
                    .iter()
                    .all(|arg| charge(arg, substitutions, remaining, depth + 1))
            }
            TypeExprKind::Record(fields) => fields
                .iter()
                .all(|field| charge(&field.type_ann, substitutions, remaining, depth + 1)),
            TypeExprKind::Function {
                params,
                return_type,
                ..
            } => {
                params.iter().all(|parameter| {
                    charge(&parameter.type_ann, substitutions, remaining, depth + 1)
                }) && charge(return_type, substitutions, remaining, depth + 1)
            }
            TypeExprKind::Array(inner) => charge(inner, substitutions, remaining, depth + 1),
            TypeExprKind::Tuple(items) | TypeExprKind::Intersection(items) => items
                .iter()
                .all(|item| charge(item, substitutions, remaining, depth + 1)),
            TypeExprKind::TypeOf(_) | TypeExprKind::StringLiteral(_) => true,
        }
    }
    let substitutions = info
        .type_params
        .iter()
        .cloned()
        .zip(args.iter().cloned())
        .collect();
    let mut remaining = super::type_resolve::TYPE_STRUCTURE_BUDGET;
    match &info.def {
        TypeDef::Alias(expression) => charge(expression, &substitutions, &mut remaining, 0),
        TypeDef::Record(entries) => entries
            .iter()
            .filter_map(|entry| entry.as_field())
            .all(|field| charge(&field.type_ann, &substitutions, &mut remaining, 0)),
        TypeDef::Union(variants) => variants
            .iter()
            .flat_map(|variant| &variant.fields)
            .all(|field| charge(&field.type_ann, &substitutions, &mut remaining, 0)),
        TypeDef::StringLiteralUnion(_) => true,
    }
}

impl TypeEnv {
    pub(crate) fn new() -> Self {
        Self {
            scopes: vec![HashMap::new()],
            deferred_values: Default::default(),
            value_cutoff: usize::MAX,
            module_functions: Default::default(),
            function_cutoff: usize::MAX,
            module_scope: 0,
            def_spans: vec![HashMap::new()],
            type_defs: HashMap::new(),
            checked_aliases: HashMap::new(),
            type_param_bounds: HashMap::new(),
            canonical_native: RefCell::default(),
        }
    }

    pub(crate) fn begin_module(&mut self) {
        self.module_scope = self.scopes.len();
        self.push_scope();
    }

    pub(crate) fn has_local_binding(&self, name: &str) -> bool {
        self.scopes[self.module_scope + 1..]
            .iter()
            .any(|scope| scope.contains_key(name))
    }

    pub(super) fn local_names(&self) -> impl Iterator<Item = &String> {
        self.scopes[self.module_scope + 1..]
            .iter()
            .flat_map(|scope| scope.keys())
    }

    pub(crate) fn push_scope(&mut self) {
        self.invalidate_native_values();
        self.scopes.push(HashMap::new());
        self.def_spans.push(HashMap::new());
    }

    pub(crate) fn pop_scope(&mut self) {
        self.invalidate_native_values();
        self.scopes.pop();
        self.def_spans.pop();
    }

    pub(crate) fn define(&mut self, name: &str, ty: Type) {
        self.invalidate_native_values();
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name.to_string(), ty);
        }
    }

    /// Define a name along with the span of its declaration site. LSP
    /// reference-tracking keys off these spans; definitions without a
    /// span (stdlib, synthetic helpers) use `define`.
    pub(crate) fn define_with_span(
        &mut self,
        name: &str,
        ty: Type,
        span: crate::lexer::span::Span,
    ) {
        self.invalidate_native_values();
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name.to_string(), ty);
        }
        if let Some(spans) = self.def_spans.last_mut() {
            spans.insert(name.to_string(), span);
        }
    }

    pub(super) fn set_module_position(&mut self, start: usize) {
        self.invalidate_native_values();
        self.value_cutoff = start;
        self.function_cutoff = start;
    }

    pub(super) fn clear_module_visibility(&mut self) {
        self.invalidate_native_values();
        self.value_cutoff = usize::MAX;
        self.deferred_values.clear();
        self.function_cutoff = usize::MAX;
        self.module_functions.clear();
    }

    fn visible(&self, index: usize, name: &str) -> bool {
        index != self.module_scope
            || self.def_spans[index].get(name).is_none_or(|span| {
                (span.start < self.value_cutoff || !self.deferred_values.contains(&span.start))
                    && (span.start < self.function_cutoff
                        || !self.module_functions.contains(&span.start))
            })
    }

    /// Look up the definition span for a name, searching outward through
    /// the scope stack. Returns `None` for names that were defined without
    /// a span or aren't defined in any live scope.
    pub(crate) fn lookup_def_span(&self, name: &str) -> Option<crate::lexer::span::Span> {
        let index = (0..self.scopes.len())
            .rev()
            .find(|&i| self.scopes[i].contains_key(name) && self.visible(i, name))?;
        self.def_spans[index].get(name).copied()
    }

    /// Define a name in the parent scope (second-to-last), used to update
    /// function types after inferring the return type from the body.
    pub(crate) fn define_in_parent_scope(&mut self, name: &str, ty: Type) {
        self.invalidate_native_values();
        let len = self.scopes.len();
        if len >= 2 {
            self.scopes[len - 2].insert(name.to_string(), ty);
        }
    }

    /// Check if a name is defined in the current (innermost) scope only.
    pub(crate) fn is_defined_in_current_scope(&self, name: &str) -> bool {
        self.scopes
            .last()
            .is_some_and(|scope| scope.contains_key(name))
    }

    pub(crate) fn lookup(&self, name: &str) -> Option<&Type> {
        for (index, scope) in self.scopes.iter().enumerate().rev() {
            if let Some(ty) = scope.get(name)
                && self.visible(index, name)
            {
                return Some(ty);
            }
        }
        None
    }

    pub(crate) fn define_type(&mut self, name: &str, info: TypeInfo) {
        self.invalidate_native_types();
        self.type_defs.insert(name.to_string(), info);
        self.checked_aliases.remove(name);
    }

    pub(crate) fn lookup_type(&self, name: &str) -> Option<&TypeInfo> {
        self.type_defs.get(name)
    }

    pub(crate) fn define_type_alias(&mut self, name: &str, ty: Type) {
        self.cache_type_alias(name, ty.clone());
        self.define(name, ty);
    }

    pub(super) fn cache_type_alias(&mut self, name: &str, ty: Type) {
        self.invalidate_native_types();
        self.checked_aliases.insert(name.to_owned(), Arc::new(ty));
    }

    pub(super) fn has_checked_alias(&self, name: &str) -> bool {
        self.checked_aliases.contains_key(name)
    }

    pub(super) fn checked_type_alias(&self, name: &str) -> Option<&Type> {
        self.checked_aliases.get(name).map(Arc::as_ref)
    }

    pub(super) fn resolve_type_expression<T>(
        &self,
        expression: &crate::parser::ast::TypeExpr<T>,
    ) -> Type {
        super::expr::simple_resolve_type_expr_scoped(expression, &|name| {
            self.lookup_type(name).is_some()
        })
    }

    pub(super) fn type_expr_depends_on_value(
        &self,
        expression: &crate::parser::ast::TypeExpr,
    ) -> bool {
        use crate::parser::ast::{TypeExpr, TypeExprKind};
        fn depends(
            env: &TypeEnv,
            expression: &TypeExpr,
            active: &mut Vec<String>,
            remaining: &mut usize,
        ) -> bool {
            if *remaining == 0 || active.len() >= 64 {
                return true;
            }
            *remaining -= 1;
            match &expression.kind {
                TypeExprKind::TypeOf(_) => true,
                TypeExprKind::Named {
                    name, type_args, ..
                } => {
                    if type_args
                        .iter()
                        .any(|arg| depends(env, arg, active, remaining))
                    {
                        return true;
                    }
                    if active.contains(name) {
                        return false;
                    }
                    let Some(info) = env.lookup_type(name) else {
                        return false;
                    };
                    active.push(name.clone());
                    let dependent = match &info.def {
                        TypeDef::Alias(alias) => depends(env, alias, active, remaining),
                        TypeDef::Record(entries) => entries
                            .iter()
                            .filter_map(|entry| entry.as_field())
                            .any(|field| depends(env, &field.type_ann, active, remaining)),
                        TypeDef::Union(variants) => variants
                            .iter()
                            .flat_map(|variant| &variant.fields)
                            .any(|field| depends(env, &field.type_ann, active, remaining)),
                        TypeDef::StringLiteralUnion(_) => false,
                    };
                    active.pop();
                    dependent
                }
                TypeExprKind::Record(fields) => fields
                    .iter()
                    .any(|field| depends(env, &field.type_ann, active, remaining)),
                TypeExprKind::Function {
                    params,
                    return_type,
                    ..
                } => {
                    params
                        .iter()
                        .any(|parameter| depends(env, &parameter.type_ann, active, remaining))
                        || depends(env, return_type, active, remaining)
                }
                TypeExprKind::Array(inner) => depends(env, inner, active, remaining),
                TypeExprKind::Tuple(items) | TypeExprKind::Intersection(items) => items
                    .iter()
                    .any(|item| depends(env, item, active, remaining)),
                TypeExprKind::StringLiteral(_) => false,
            }
        }
        let mut remaining = super::type_resolve::TYPE_STRUCTURE_BUDGET;
        depends(self, expression, &mut Vec::new(), &mut remaining)
    }

    /// Define trait bounds for a type parameter.
    pub(crate) fn define_type_param_bounds(&mut self, name: &str, bounds: Vec<String>) {
        self.type_param_bounds.insert(name.to_string(), bounds);
    }

    /// Look up trait bounds for a type parameter.
    pub(crate) fn get_type_param_bounds(&self, name: &str) -> Option<&Vec<String>> {
        self.type_param_bounds.get(name)
    }

    /// Resolve a `Type::Named("Foo")` to its concrete type by looking up the type definition.
    /// For records, returns `Type::Record(fields)`. For unions, returns `Type::Union`.
    /// For aliases, follows the chain. Primitives and non-Named types pass through unchanged.
    pub(crate) fn resolve_to_concrete(&self, ty: &Type) -> Type {
        if !matches!(
            ty,
            Type::Named(_) | Type::Applied { .. } | Type::Foreign { .. }
        ) {
            return ty.clone();
        }
        self.canonical_concrete(ty).as_ref().clone()
    }

    fn invalidate_native_types(&mut self) {
        *self.canonical_native.get_mut() = CanonicalNativeTypes::default();
    }

    fn invalidate_native_values(&mut self) {
        if self.canonical_native.get_mut().value_dependent {
            self.invalidate_native_types();
        }
    }

    pub(super) fn canonical_concrete(&self, ty: &Type) -> Arc<Type> {
        if !matches!(
            ty,
            Type::Named(_) | Type::Applied { .. } | Type::Foreign { .. }
        ) {
            return Arc::new(ty.clone());
        }
        let fingerprint = native_fingerprint(ty);
        if let Some(key) = fingerprint
            && let Some(entries) = self.canonical_native.borrow().applications.get(&key)
            && let Some((_, canonical)) = entries.iter().find(|(application, _)| application == ty)
        {
            return canonical.clone();
        }
        let resolved = self.resolve_to_concrete_inner(
            ty,
            &|expression| self.resolve_type_expression(expression),
            &mut Vec::new(),
        );
        let (Some(key), Some(shape)) = (fingerprint, native_fingerprint(&resolved)) else {
            return Arc::new(resolved);
        };
        let owner = self.canonical_native_owner(ty);
        let mut cache = self.canonical_native.borrow_mut();
        if cache.entries >= CANONICAL_NATIVE_LIMIT {
            let value_dependent = cache.value_dependent;
            *cache = CanonicalNativeTypes::default();
            cache.value_dependent = value_dependent;
        }
        let shapes = cache.shapes.entry(shape).or_default();
        let canonical = if let Some((_, canonical)) = shapes
            .iter()
            .find(|(identity, canonical)| identity == &owner && **canonical == resolved)
        {
            canonical.clone()
        } else {
            let canonical = Arc::new(resolved);
            shapes.push((owner, canonical.clone()));
            canonical
        };
        cache
            .applications
            .entry(key)
            .or_default()
            .push((ty.clone(), canonical.clone()));
        cache.entries += 1;
        canonical
    }

    fn canonical_native_owner(&self, ty: &Type) -> Option<Type> {
        let mut current = ty.clone();
        let mut active = Vec::new();
        loop {
            if active.len() >= 64 || active.contains(&current) {
                return Some(current);
            }
            let (Type::Named(name) | Type::Applied { name, .. }) = &current else {
                return None;
            };
            let info = self.lookup_type(name)?;
            if matches!(info.def, TypeDef::Record(_) | TypeDef::Union(_))
                || ((info.opaque || info.attrs.brand)
                    && !crate::record_resolution::is_scoped_alias(&info.def))
            {
                return Some(current);
            }
            let TypeDef::Alias(alias) = &info.def else {
                return None;
            };
            let args = match &current {
                Type::Applied { args, .. } => args.as_ref(),
                _ => &[],
            };
            if !can_project_definition(info, args) {
                return Some(current);
            }
            let target = self.resolve_type_expression(alias);
            let target = match &current {
                Type::Applied { args, .. } => {
                    super::type_var::substitute_params(&target, &info.type_params, args)
                }
                _ => target,
            };
            active.push(current);
            current = target;
        }
    }

    fn resolve_to_concrete_inner(
        &self,
        ty: &Type,
        resolve_type_fn: &dyn Fn(&crate::parser::ast::TypeExpr) -> Type,
        active: &mut Vec<Type>,
    ) -> Type {
        if !matches!(
            ty,
            Type::Named(_) | Type::Applied { .. } | Type::Foreign { .. }
        ) {
            return ty.clone();
        }
        if active.contains(ty) || active.len() >= 64 {
            return ty.clone();
        }
        let mut remaining = super::type_resolve::TYPE_STRUCTURE_BUDGET;
        if !super::type_resolve::charge_substituted_type_structure(
            ty,
            &mut remaining,
            &HashMap::new(),
            0,
        ) {
            return ty.clone();
        }
        active.push(ty.clone());
        let resolved = self.resolve_concrete_step(ty, resolve_type_fn, active);
        active.pop();
        resolved
    }

    fn resolve_concrete_step(
        &self,
        ty: &Type,
        resolve_type_fn: &dyn Fn(&crate::parser::ast::TypeExpr) -> Type,
        active: &mut Vec<Type>,
    ) -> Type {
        match ty {
            Type::Applied { name, args } => {
                let Some(info) = self.lookup_type(name) else {
                    return ty.clone();
                };
                if !can_project_definition(info, args) {
                    return ty.clone();
                }
                self.resolve_type_def(
                    name,
                    info,
                    &|expression| {
                        super::type_var::substitute_params(
                            &resolve_type_fn(expression),
                            &info.type_params,
                            args,
                        )
                    },
                    active,
                )
            }
            Type::Named(name) | Type::Foreign { name, .. } => {
                if let Some(info) = self.lookup_type(name) {
                    if !can_project_definition(info, &[]) {
                        return ty.clone();
                    }
                    self.resolve_type_def(name, info, resolve_type_fn, active)
                } else {
                    ty.clone()
                }
            }
            _ => ty.clone(),
        }
    }

    fn resolve_type_def(
        &self,
        name: &str,
        info: &TypeInfo,
        resolve_type_fn: &dyn Fn(&crate::parser::ast::TypeExpr) -> Type,
        active: &mut Vec<Type>,
    ) -> Type {
        match &info.def {
            crate::parser::ast::TypeDef::Record(entries) => {
                let field_types: Vec<_> = entries
                    .iter()
                    .filter_map(|e| e.as_field())
                    .map(|f| (f.name.clone(), resolve_type_fn(&f.type_ann)))
                    .collect();
                Type::Record(field_types)
            }
            crate::parser::ast::TypeDef::Union(variants) => {
                let var_types: Vec<_> = variants
                    .iter()
                    .map(|v| {
                        let field_types: Vec<_> = v
                            .fields
                            .iter()
                            .map(|f| resolve_type_fn(&f.type_ann))
                            .collect();
                        (v.name.clone(), field_types)
                    })
                    .collect();
                Type::Union {
                    name: name.to_string(),
                    variants: var_types,
                }
            }
            crate::parser::ast::TypeDef::StringLiteralUnion(variants) => Type::TsUnion(
                variants
                    .iter()
                    .map(|s| Type::StringLiteral(s.clone()))
                    .collect(),
            ),
            crate::parser::ast::TypeDef::Alias(type_expr) => {
                let value_dependent = self.type_expr_depends_on_value(type_expr);
                if value_dependent {
                    self.canonical_native.borrow_mut().value_dependent = true;
                }
                if info.type_params.is_empty()
                    && let Some(resolved) = self.checked_aliases.get(name)
                {
                    return self.resolve_to_concrete_inner(resolved, resolve_type_fn, active);
                }
                if let crate::parser::ast::TypeExprKind::Intersection(parts) = &type_expr.kind {
                    let mut fields = Vec::new();
                    for part in parts {
                        let resolved = resolve_type_fn(part);
                        match self.resolve_to_concrete_inner(&resolved, resolve_type_fn, active) {
                            Type::Record(record) => fields.extend(record),
                            Type::Foreign { .. } => {
                                return Type::foreign(crate::parser::ast::type_expr_to_string(
                                    type_expr,
                                ));
                            }
                            _ => return resolve_type_fn(type_expr),
                        }
                    }
                    return Type::Record(fields);
                }
                // For typeof aliases, use the pre-resolved env binding
                // (simple_resolve_type_expr can't resolve typeof without env context)
                if value_dependent
                    && info.type_params.is_empty()
                    && let Some(resolved) = self.lookup(name)
                {
                    return self.resolve_to_concrete_inner(resolved, resolve_type_fn, active);
                }
                let resolved = resolve_type_fn(type_expr);
                if let Type::Named(target) | Type::Applied { name: target, .. } = &resolved
                    && self.lookup_type(target).is_some_and(|target| {
                        target.attrs.brand
                            && !crate::record_resolution::is_scoped_alias(&target.def)
                    })
                {
                    return resolved;
                }
                self.resolve_to_concrete_inner(&resolved, resolve_type_fn, active)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::ast::{TypeExpr, TypeExprKind};

    fn alias(target: &str) -> TypeInfo {
        TypeInfo {
            def: TypeDef::Alias(TypeExpr {
                kind: TypeExprKind::Named {
                    name: target.to_owned(),
                    type_args: Vec::new(),
                    bounds: Vec::new(),
                },
                span: crate::lexer::span::Span::new(0, 0, 1, 1),
            }),
            opaque: false,
            attrs: Default::default(),
            complete_record_fields: false,
            type_params: Vec::new(),
        }
    }

    #[test]
    fn concrete_alias_cycles_retain_a_finite_back_edge() {
        let mut env = TypeEnv::new();
        env.define_type("First", alias("Second"));
        env.define_type("Second", alias("First"));
        let first = Type::Named("First".into());
        assert_eq!(env.resolve_to_concrete(&first), first,);
    }

    #[test]
    fn independent_aliases_share_the_same_concrete_identity() {
        let mut env = TypeEnv::new();
        env.define_type("First", alias("Second"));
        env.define_type("Second", alias("string"));
        assert_eq!(
            env.resolve_to_concrete(&Type::Named("First".into())),
            Type::String,
        );
    }

    #[test]
    fn transparent_aliases_intern_one_shape_until_the_environment_changes() {
        let mut env = TypeEnv::new();
        env.define_type("First", alias("Second"));
        env.define_type("Second", alias("string"));
        let first = env.canonical_concrete(&Type::Named("First".into()));
        let second = env.canonical_concrete(&Type::Named("Second".into()));
        assert!(Arc::ptr_eq(&first, &second));
        env.define("unrelated", Type::Number);
        assert!(Arc::ptr_eq(
            &first,
            &env.canonical_concrete(&Type::Named("First".into()))
        ));
        env.define_type("Second", alias("number"));
        let changed = env.canonical_concrete(&Type::Named("First".into()));
        assert_eq!(*changed, Type::Number);
        assert!(!Arc::ptr_eq(&first, &changed));
    }

    #[test]
    fn canonical_applications_keep_substitutions_distinct() {
        let mut env = TypeEnv::new();
        let mut identity = alias("T");
        identity.type_params.push("T".into());
        env.define_type("Identity", identity);
        let string = Type::Applied {
            name: "Identity".into(),
            args: vec![Type::String].into(),
        };
        let number = Type::Applied {
            name: "Identity".into(),
            args: vec![Type::Number].into(),
        };
        let first = env.canonical_concrete(&string);
        assert!(Arc::ptr_eq(&first, &env.canonical_concrete(&string)));
        assert_eq!(*first, Type::String);
        assert_eq!(*env.canonical_concrete(&number), Type::Number);
    }

    #[test]
    fn canonical_queries_do_not_capture_mutable_inference_variables() {
        let mut env = TypeEnv::new();
        let mut identity = alias("T");
        identity.type_params.push("T".into());
        env.define_type("Identity", identity);
        let application = Type::Applied {
            name: "Identity".into(),
            args: vec![Type::unbound(100)].into(),
        };
        let first = env.canonical_concrete(&application);
        let second = env.canonical_concrete(&application);
        assert!(!Arc::ptr_eq(&first, &second));
        assert!(env.canonical_native.borrow().applications.is_empty());
    }

    #[test]
    fn typeof_alias_canonicalization_tracks_binding_changes() {
        let mut env = TypeEnv::new();
        let mut info = alias("number");
        let TypeDef::Alias(expression) = &mut info.def else {
            unreachable!()
        };
        expression.kind = TypeExprKind::TypeOf("value".into());
        env.define_type("Captured", info);
        env.define("Captured", Type::Number);
        let ty = Type::Named("Captured".into());
        assert_eq!(*env.canonical_concrete(&ty), Type::Number);
        env.define("Captured", Type::String);
        assert_eq!(*env.canonical_concrete(&ty), Type::String);
    }

    #[test]
    fn canonical_projection_does_not_merge_independent_brand_identities() {
        let mut env = TypeEnv::new();
        let mut first = alias("string");
        first.attrs.brand = true;
        env.define_type("First", first.clone());
        env.define_type("Second", first);
        let first = env.canonical_concrete(&Type::Named("First".into()));
        let second = env.canonical_concrete(&Type::Named("Second".into()));
        assert_eq!(*first, *second);
        assert!(!Arc::ptr_eq(&first, &second));
    }
}
