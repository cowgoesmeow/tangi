use std::collections::HashSet;
use std::sync::Arc;

use super::{Checker, ErrorCode, Span, Type};
use crate::parser::ast::{ItemKind, Program, TypeExpr, TypeExprKind};

fn constructor_annotation(annotation: &TypeExpr) -> &TypeExpr {
    if let TypeExprKind::Named {
        name, type_args, ..
    } = &annotation.kind
        && name == "__ReadonlyField"
        && let [inner] = type_args.as_slice()
    {
        return inner;
    }
    annotation
}

#[derive(Clone)]
struct ConstructorFlow {
    initialized: HashSet<String>,
    possibly_initialized: HashSet<String>,
    super_called: bool,
    possibly_super_called: bool,
    reachable: bool,
}

impl Checker {
    pub(super) fn class_surface(&self, ty: &Type) -> Option<Type> {
        self.class_shape(ty, true)
    }

    pub(super) fn class_spread_fields(&self, ty: &Type) -> Option<Type> {
        self.class_shape(ty, false)
    }

    fn class_shape(&self, ty: &Type, include_methods: bool) -> Option<Type> {
        fn surface(
            checker: &Checker,
            ty: &Type,
            include_methods: bool,
            seen: &mut HashSet<String>,
        ) -> Option<Vec<(String, Type)>> {
            let (owner, args) = match ty {
                Type::Named(owner) => (owner, &[][..]),
                Type::Applied { name, args } => (name, args.as_ref()),
                _ => return None,
            };
            let info = checker.env.lookup_type(owner)?;
            if info.attrs.class.is_none() {
                if let crate::parser::ast::TypeDef::Alias(alias) = &info.def {
                    if !seen.insert(owner.clone()) {
                        return None;
                    }
                    let target = super::expr::simple_resolve_type_expr(alias);
                    let target =
                        super::type_var::substitute_params(&target, &info.type_params, args);
                    return surface(checker, &target, include_methods, seen);
                }
                return None;
            }
            let base = info.attrs.class.as_ref()?;
            if !seen.insert(owner.clone()) {
                return None;
            }
            let mut fields = if base.is_empty() {
                Vec::new()
            } else {
                surface(checker, &Type::Named(base.clone()), include_methods, seen)
                    .unwrap_or_default()
            };
            if let Type::Record(own) = checker.env.resolve_to_concrete(ty) {
                for (name, ty) in own {
                    if info.attrs.private_fields.contains(&name) {
                        continue;
                    }
                    fields.retain(|(field, _)| field != &name);
                    fields.push((name, ty));
                }
            }
            for (name, methods) in checker.struct_methods.iter().filter(|_| include_methods) {
                let Some(method) = methods.get(owner).filter(|method| method.takes_self()) else {
                    continue;
                };
                let signature = super::type_var::map_children(&method.signature, &mut |ty| {
                    if let Type::Var(var) = ty {
                        let id = super::type_var::snapshot(var).id()?;
                        let index = method.generics[method.generics.len() - method.owner_params..].iter().position(|generic| {
                            matches!(generic, Type::Var(var) if super::type_var::snapshot(var).id() == Some(id))
                        })?;
                        args.get(index).cloned()
                    } else {
                        None
                    }
                });
                if let Type::Function {
                    mut params,
                    return_type,
                    required_params,
                } = signature
                {
                    params.remove(0);
                    fields.retain(|(field, _)| field != name);
                    fields.push((
                        name.clone(),
                        Type::Function {
                            params,
                            return_type,
                            required_params: required_params.saturating_sub(1),
                        },
                    ));
                }
            }
            Some(fields)
        }
        surface(self, ty, include_methods, &mut HashSet::new()).map(Type::Record)
    }

    fn class_owner<'a>(&'a self, name: &'a str) -> Option<&'a str> {
        let mut current = name;
        let mut seen = HashSet::new();
        while seen.insert(current) {
            let info = self.env.lookup_type(current)?;
            if info.attrs.class.is_some() {
                return Some(current);
            }
            let crate::parser::ast::TypeDef::Alias(alias) = &info.def else {
                return None;
            };
            let TypeExprKind::Named { name, .. } = &alias.kind else {
                return None;
            };
            current = name;
        }
        None
    }

    pub(super) fn class_private_storage(&self, ty: &Type, field: Option<&str>) -> bool {
        let name = match ty {
            Type::Named(name) | Type::Applied { name, .. } => name.as_str(),
            _ => return false,
        };
        let Some(mut current) = self.class_owner(name) else {
            return false;
        };
        let mut seen = HashSet::new();
        while let Some(info) = self.env.lookup_type(current) {
            if info.attrs.class.is_none() || !seen.insert(current) {
                return false;
            }
            if field.map_or(!info.attrs.private_fields.is_empty(), |field| {
                info.attrs.private_fields.iter().any(|name| name == field)
            }) {
                return true;
            }
            let Some(base) = info.attrs.class.as_deref().filter(|base| !base.is_empty()) else {
                return false;
            };
            current = base;
        }
        false
    }

    pub(super) fn class_descends_from(&self, actual: &Type, expected: &str) -> bool {
        let name = match actual {
            Type::Named(name) | Type::Applied { name, .. } => name.as_str(),
            _ => return false,
        };
        let Some(mut current) = self.class_owner(name) else {
            return false;
        };
        let expected = self.class_owner(expected).unwrap_or(expected);
        let mut seen = HashSet::new();
        while seen.insert(current) {
            if current == expected {
                return true;
            }
            let Some(base) = self
                .env
                .lookup_type(current)
                .and_then(|info| info.attrs.class.as_deref())
                .filter(|base| !base.is_empty())
            else {
                return false;
            };
            current = base;
        }
        false
    }
    pub(super) fn register_class_constructor(
        &mut self,
        owner: &str,
        function: &crate::parser::ast::FunctionDecl,
    ) {
        let Some(info) = self.env.lookup_type(owner).cloned() else {
            return;
        };
        let definition = self
            .env
            .lookup_def_span(owner)
            .unwrap_or(function.body.span);
        let owner_params: Vec<_> = info
            .type_params
            .iter()
            .filter_map(|name| self.active_type_params.get(name).cloned())
            .collect();
        if !owner_params.is_empty() {
            self.imported_fn_type_params
                .insert(owner.to_owned(), owner_params.clone());
        }
        let mut overload_decl = function.clone();
        for signature in &mut overload_decl.overload_signatures {
            signature.return_type = Some(TypeExpr {
                kind: TypeExprKind::Named {
                    name: owner.to_owned(),
                    type_args: info
                        .type_params
                        .iter()
                        .map(|name| TypeExpr {
                            kind: TypeExprKind::Named {
                                name: name.clone(),
                                type_args: Vec::new(),
                                bounds: Vec::new(),
                            },
                            span: signature.body.span,
                        })
                        .collect(),
                    bounds: Vec::new(),
                },
                span: signature.body.span,
            });
            for param in &mut signature.params {
                if param.field_binding {
                    param.type_ann = info
                        .def
                        .record_fields()
                        .find(|field| field.name == param.name)
                        .map(|field| constructor_annotation(&field.type_ann).clone());
                    if let Some(annotation) = &param.type_ann {
                        self.expr_types
                            .resolution_mut()
                            .inferred_params
                            .insert(param.span, annotation.clone());
                    } else {
                        self.emit_error(
                            format!("unknown constructor field `{}`", param.name),
                            param.span,
                            ErrorCode::TypeMismatch,
                            "bind a declared field",
                        );
                    }
                }
            }
        }
        let overload = self.register_explicit_overloads(&overload_decl, definition);
        let mut params = Vec::with_capacity(function.params.len());
        for param in &function.params {
            let annotation = if param.field_binding {
                info.def
                    .record_fields()
                    .find(|field| field.name == param.name)
                    .map(|field| &field.type_ann)
            } else {
                param.type_ann.as_ref()
            };
            let ty = annotation
                .map(|annotation| self.resolve_type(constructor_annotation(annotation)))
                .unwrap_or(Type::Unknown);
            if param.field_binding
                && let Some(annotation) = annotation
            {
                // This is a declared storage contract, not an inferred API.
                // Preserve explicit unknown payloads and producer-local aliases.
                self.expr_types
                    .resolution_mut()
                    .inferred_params
                    .insert(param.span, constructor_annotation(annotation).clone());
            }
            params.push(ty);
        }
        if let Some((overload_params, _, _)) = &overload {
            params = overload_params.clone();
            for (param, ty) in function.params.iter().zip(&params) {
                if param.field_binding {
                    continue;
                }
                if let Some(annotation) =
                    super::inferred_type_annotation(ty, param.span, &mut |id| format!("T{id}"))
                {
                    self.expr_types
                        .resolution_mut()
                        .inferred_params
                        .insert(param.span, annotation);
                }
            }
        }
        let required_params = overload
            .as_ref()
            .map(|(_, _, required)| *required)
            .unwrap_or_else(|| {
                function
                    .params
                    .iter()
                    .rposition(|param| param.default.is_none())
                    .map_or(0, |index| index + 1)
            });
        self.env.define_with_span(
            owner,
            Type::Function {
                params,
                return_type: Arc::new(if owner_params.is_empty() {
                    Type::Named(owner.to_owned())
                } else {
                    Type::Applied {
                        name: owner.to_owned(),
                        args: owner_params.into(),
                    }
                }),
                required_params,
            },
            definition,
        );
        self.expr_types
            .resolution_mut()
            .functions
            .insert(owner.to_owned(), definition);
        self.fn_param_names.insert(
            owner.to_owned(),
            function
                .params
                .iter()
                .map(|param| param.name.clone())
                .collect(),
        );
        self.fn_required_params
            .insert(owner.to_owned(), required_params);
    }

    pub(super) fn prepare_inherited_constructors(&mut self, program: &Program) {
        let classes: Vec<_> = program
            .items
            .iter()
            .filter_map(|item| {
                let ItemKind::TypeDecl(decl) = &item.kind else {
                    return None;
                };
                let base = decl
                    .attrs
                    .class
                    .as_deref()
                    .filter(|base| !base.is_empty())?;
                Some((decl.name.clone(), base.to_owned(), item.span))
            })
            .collect();
        let mut pending = classes;
        // A declaration can precede its base; each pass binds at least one base.
        loop {
            let before = pending.len();
            pending.retain(|(owner, base, span)| {
                if matches!(self.env.lookup(owner), Some(Type::Function { .. })) { return false; }
                let info = self.env.lookup_type(owner).cloned().expect("registered class");
                if info.def.record_fields().any(|field| field.default.is_none()
                    && !super::expr::simple_resolve_type_expr(constructor_annotation(&field.type_ann)).is_option()) {
                    self.emit_error(format!("derived class `{owner}` with required fields needs an explicit constructor"),
                        *span, ErrorCode::TypeMismatch, "declare a constructor and initialize the new fields");
                    return false;
                }
                if self.npm_imports.contains(base)
                    || matches!(self.env.lookup(base), Some(Type::Foreign { .. })) {
                    self.env.define_with_span(owner, Type::foreign(owner.clone()), *span);
                    self.unused.used_names.insert(base.clone());
                    return false;
                }
                let signature = self.ambient_constructors.get(base).cloned()
                    .or_else(|| self.env.lookup(base).cloned());
                if let Some(Type::Function { params, required_params, .. }) = signature {
                    let inherited_overloads = self.env.lookup_def_span(base).and_then(|definition| {
                        self.imported_dispatch.get(&definition).or_else(||
                            self.dispatch_functions.get(&definition)
                                .and_then(|body| self.expr_types.resolution().overloads.get(body)))
                    }).cloned();
                    if let Some(mut signatures) = inherited_overloads {
                        for contract in &mut signatures.contracts {
                            contract.result = Type::Named(owner.clone());
                        }
                        for (_, result) in &mut signatures.cases {
                            *result = Type::Named(owner.clone());
                        }
                        self.imported_dispatch.insert(*span, signatures);
                    }
                    self.env.define_with_span(owner, Type::Function {
                        params, required_params, return_type: Arc::new(Type::Named(owner.clone())),
                    }, *span);
                    self.expr_types.resolution_mut().functions.insert(owner.clone(), *span);
                    if let Some(names) = self.fn_param_names.get(base).cloned() {
                        self.fn_param_names.insert(owner.clone(), names);
                    }
                    self.fn_required_params.insert(owner.clone(), required_params);
                    self.unused.used_names.insert(base.clone());
                    false
                } else { true }
            });
            if pending.is_empty() || pending.len() == before {
                break;
            }
        }
    }

    pub(super) fn check_class_constructor(
        &mut self,
        owner: &str,
        function: &crate::parser::ast::FunctionDecl,
    ) {
        let Some(info) = self.env.lookup_type(owner).cloned() else {
            return;
        };
        let outer_params = std::mem::take(&mut self.active_type_params);
        if let Some(parameters) = self.imported_fn_type_params.get(owner) {
            self.active_type_params.extend(
                info.type_params
                    .iter()
                    .cloned()
                    .zip(parameters.iter().cloned()),
            );
        }
        if function.async_fn
            || super::body_has_promise_await(&function.body)
            || !function.type_params.is_empty()
            || function.return_type.is_some()
        {
            self.emit_error(
                "constructors cannot be async, generic, or return a value",
                function.body.span,
                ErrorCode::TypeMismatch,
                "use a synchronous constructor without a return annotation",
            );
        }
        self.env.push_scope();
        let mut bound = HashSet::new();
        let mut initialized = HashSet::new();
        let mut required = HashSet::new();
        for field in info.def.record_fields() {
            let ty = self.resolve_type(constructor_annotation(&field.type_ann));
            if field.default.is_some() || ty.is_option() {
                initialized.insert(field.name.clone());
            } else {
                required.insert(field.name.clone());
            }
        }
        let signature = self.env.lookup(owner).cloned();
        for (index, param) in function.params.iter().enumerate() {
            if !bound.insert(param.name.clone()) {
                self.emit_error(
                    format!("duplicate constructor parameter `{}`", param.name),
                    param.span,
                    ErrorCode::DuplicateDefinition,
                    "bind each parameter once",
                );
            }
            let field = info
                .def
                .record_fields()
                .find(|field| field.name == param.name);
            let ty = if param.field_binding {
                if let Some(field) = field {
                    initialized.insert(param.name.clone());
                    self.references.record(field.span, param.span);
                    self.resolve_type(constructor_annotation(&field.type_ann))
                } else {
                    self.emit_error(
                        format!("unknown constructor field `{}`", param.name),
                        param.span,
                        ErrorCode::TypeMismatch,
                        "bind a declared field",
                    );
                    Type::Error
                }
            } else if let Some(annotation) = &param.type_ann {
                self.resolve_type(constructor_annotation(annotation))
            } else if !function.overload_signatures.is_empty()
                && let Some(Type::Function { params, .. }) = &signature
                && let Some(ty) = params.get(index)
            {
                ty.clone()
            } else {
                self.emit_error(
                    format!("constructor parameter `{}` needs a type", param.name),
                    param.span,
                    ErrorCode::TypeMismatch,
                    "write a parameter type, or use self.field to initialize a declared field",
                );
                Type::Error
            };
            if param.field_binding
                && let Some(annotation) = &param.type_ann
            {
                let annotated = self.resolve_type(constructor_annotation(annotation));
                if !self.types_compatible(&ty, &annotated)
                    || !self.types_compatible(&annotated, &ty)
                {
                    self.emit_error(
                        "constructor field binding must match its declared type",
                        param.span,
                        ErrorCode::TypeMismatch,
                        "use the declared field type",
                    );
                }
            }
            if let Some(default) = &param.default {
                let actual = self.check_expr_with_expected(default, Some(ty.clone()));
                if !self.types_compatible(&ty, &actual) {
                    self.emit_error(
                        format!("constructor default: expected `{ty}`, found `{actual}`"),
                        default.span,
                        ErrorCode::TypeMismatch,
                        "use a compatible default",
                    );
                }
            }
            self.env.define(&param.name, ty);
        }
        self.env.define("self", Type::Named(owner.to_owned()));
        let derived = info
            .attrs
            .class
            .as_deref()
            .is_some_and(|base| !base.is_empty());
        let mut flow = ConstructorFlow {
            possibly_initialized: initialized.clone(),
            initialized,
            super_called: !derived,
            possibly_super_called: !derived,
            reachable: true,
        };
        self.check_constructor_flow(owner, &function.body, &mut flow);
        if flow.reachable {
            if !flow.super_called {
                self.emit_error(
                    "derived constructor must call super on every successful path",
                    function.body.span,
                    ErrorCode::TypeMismatch,
                    "initialize the base before returning",
                );
            }
            for name in required.difference(&flow.initialized) {
                self.emit_error(
                    format!(
                        "constructor does not initialize field `{name}` on every successful path"
                    ),
                    function.body.span,
                    ErrorCode::TypeMismatch,
                    "use self.field, a field default, or assign the field on every path",
                );
            }
        }
        self.expr_types
            .insert(function.body.id, Arc::new(Type::Unit));
        self.env.pop_scope();
        self.active_type_params = outer_params;
    }

    fn check_constructor_read(&mut self, expr: &crate::parser::ast::Expr, flow: &ConstructorFlow) {
        use crate::parser::ast::ExprKind;
        crate::walk::walk_expr(expr, &mut |value| {
            if !flow.super_called
                && matches!(&value.kind, ExprKind::Identifier(name) if name == "self")
            {
                self.emit_error(
                    "cannot access self before super initialization",
                    value.span,
                    ErrorCode::TypeMismatch,
                    "call super before using self",
                );
            }
            if let ExprKind::Member { object, field } = &value.kind
                && matches!(&object.kind, ExprKind::Identifier(name) if name == "self")
                && !flow.initialized.contains(field)
                && self
                    .lexical_class
                    .as_deref()
                    .and_then(|owner| self.env.lookup_type(owner))
                    .is_some_and(|info| info.def.record_fields().any(|decl| decl.name == *field))
            {
                self.emit_error(
                    format!("field `{field}` is read before initialization"),
                    value.span,
                    ErrorCode::TypeMismatch,
                    "initialize the field before reading it",
                );
            }
        });
    }

    fn check_constructor_flow(
        &mut self,
        owner: &str,
        expr: &crate::parser::ast::Expr,
        flow: &mut ConstructorFlow,
    ) {
        use crate::parser::ast::{ExprKind, ItemKind};
        if !flow.reachable {
            return;
        }
        match &expr.kind {
            ExprKind::Block(items) => {
                self.env.push_scope();
                for item in items {
                    if !flow.reachable {
                        break;
                    }
                    match &item.kind {
                        ItemKind::Expr(value) => self.check_constructor_flow(owner, value, flow),
                        ItemKind::Assign {
                            place: Some(place),
                            value,
                            ..
                        } if matches!(&place.kind, ExprKind::Member { object, .. }
                                if matches!(&object.kind, ExprKind::Identifier(name) if name == "self")) =>
                        {
                            let ExprKind::Member { field, .. } = &place.kind else {
                                unreachable!()
                            };
                            self.check_constructor_read(value, flow);
                            if !flow.super_called {
                                self.emit_error(
                                    "cannot initialize self before super",
                                    place.span,
                                    ErrorCode::TypeMismatch,
                                    "call super first",
                                );
                            }
                            let expected = self.check_expr(place);
                            let actual =
                                self.check_expr_with_expected(value, Some(expected.clone()));
                            if !self.types_compatible(&expected, &actual) {
                                self.emit_error(
                                    format!(
                                        "field `{field}`: expected `{expected}`, found `{actual}`"
                                    ),
                                    value.span,
                                    ErrorCode::TypeMismatch,
                                    "assign a compatible value",
                                );
                            }
                            if flow.possibly_initialized.contains(field)
                                && self.env.lookup_type(owner).is_some_and(|info| {
                                    info.def.record_fields().any(|decl| {
                                        decl.name == *field
                                            && decl.type_ann.base_name().as_deref()
                                                == Some("__ReadonlyField")
                                    })
                                })
                            {
                                self.emit_error(
                                    format!("readonly field `{field}` is already initialized"),
                                    place.span,
                                    ErrorCode::TypeMismatch,
                                    "initialize readonly storage once",
                                );
                            }
                            flow.initialized.insert(field.clone());
                            flow.possibly_initialized.insert(field.clone());
                        }
                        _ => {
                            if let ItemKind::Const(decl) = &item.kind {
                                self.check_constructor_read(&decl.value, flow);
                            }
                            crate::walk::walk_item(item, &mut |value| {
                                if matches!(&value.kind, ExprKind::Identifier(name) if name == "self")
                                    && !flow.super_called
                                {
                                    self.emit_error(
                                        "cannot access self before super initialization",
                                        value.span,
                                        ErrorCode::TypeMismatch,
                                        "call super first",
                                    );
                                }
                            });
                            self.check_item(item);
                        }
                    }
                }
                self.env.pop_scope();
                self.expr_types.insert(expr.id, Arc::new(Type::Unit));
            }
            ExprKind::Call { callee, args, .. } if matches!(&callee.kind, ExprKind::Identifier(name) if name == "super") =>
            {
                let base = self
                    .env
                    .lookup_type(owner)
                    .and_then(|info| info.attrs.class.clone())
                    .unwrap_or_default();
                if flow.possibly_super_called {
                    self.emit_error(
                        "constructor must call super exactly once",
                        expr.span,
                        ErrorCode::TypeMismatch,
                        "remove the duplicate or non-derived super call",
                    );
                }
                self.unused.used_names.insert(base.clone());
                // Native class validation owns foreign and ambient overloads;
                // their projected callable shape may retain only one signature.
                let signature = (!self.npm_imports.contains(&base)
                    && !self.ambient_constructors.contains_key(&base))
                .then(|| self.env.lookup(&base).cloned())
                .flatten();
                if let Some(Type::Function {
                    params,
                    required_params,
                    ..
                }) = &signature
                    && (args.len() < *required_params || args.len() > params.len())
                {
                    self.emit_error(format!("super constructor `{base}` expects {required_params}..{} arguments, found {}", params.len(), args.len()),
                        expr.span, ErrorCode::TypeMismatch, "match the base constructor signature");
                }
                for (index, arg) in args.iter().enumerate() {
                    let value = crate::lowering::value(arg);
                    if matches!(arg, crate::parser::ast::Arg::Named { .. }) {
                        self.emit_error(
                            "super constructor arguments must be positional",
                            value.span,
                            ErrorCode::TypeMismatch,
                            "supply base arguments in declaration order",
                        );
                    }
                    self.check_constructor_read(value, flow);
                    let expected = signature.as_ref().and_then(|signature| match signature {
                        Type::Function { params, .. } => params.get(index).cloned(),
                        _ => None,
                    });
                    let actual = self.check_expr_with_expected(value, expected.clone());
                    if let Some(expected) = expected
                        && !self.types_compatible(&expected, &actual)
                        && !self.native_argument_compatible(&expected, &actual, Some(value), false)
                    {
                        self.emit_error(
                            format!("super argument: expected `{expected}`, found `{actual}`"),
                            value.span,
                            ErrorCode::TypeMismatch,
                            "match the base constructor parameter type",
                        );
                    }
                }
                flow.super_called = true;
                flow.possibly_super_called = true;
                self.expr_types
                    .insert(callee.id, Arc::new(signature.unwrap_or(Type::Unknown)));
                self.expr_types.insert(expr.id, Arc::new(Type::Unit));
            }
            ExprKind::Match { subject, arms } => {
                self.check_constructor_read(subject, flow);
                let subject_ty = self.check_expr(subject);
                self.check_match_exhaustiveness(&subject_ty, arms, expr.span);
                let mut joined: Option<ConstructorFlow> = None;
                for arm in arms {
                    self.env.push_scope();
                    self.check_arm_pattern(&arm.pattern, &subject_ty);
                    if let Some(guard) = &arm.guard {
                        self.check_constructor_read(guard, flow);
                        self.check_boolean_condition(guard, "match guard");
                        self.narrow_null_condition(guard, true);
                    }
                    let mut exit = flow.clone();
                    self.check_constructor_flow(owner, &arm.body, &mut exit);
                    self.env.pop_scope();
                    if !exit.reachable {
                        continue;
                    }
                    if let Some(joined) = &mut joined {
                        joined.super_called &= exit.super_called;
                        joined.possibly_super_called |= exit.possibly_super_called;
                        joined
                            .possibly_initialized
                            .extend(exit.possibly_initialized);
                        joined
                            .initialized
                            .retain(|field| exit.initialized.contains(field));
                    } else {
                        joined = Some(exit);
                    }
                }
                if let Some(joined) = joined {
                    *flow = joined;
                } else {
                    flow.reachable = false;
                }
                self.expr_types.insert(expr.id, Arc::new(Type::Unit));
            }
            ExprKind::Try {
                body,
                catch,
                finally,
            } => {
                let mut success = flow.clone();
                self.check_constructor_flow(owner, body, &mut success);
                if let Some((binding, body)) = catch {
                    let mut caught = flow.clone();
                    caught.possibly_super_called |= success.possibly_super_called;
                    caught
                        .possibly_initialized
                        .extend(success.possibly_initialized.iter().cloned());
                    self.env.push_scope();
                    if let Some(binding) = binding {
                        self.env.define(binding, Type::Unknown);
                    }
                    self.check_constructor_flow(owner, body, &mut caught);
                    self.env.pop_scope();
                    if caught.reachable {
                        if success.reachable {
                            success.super_called &= caught.super_called;
                            success.possibly_super_called |= caught.possibly_super_called;
                            success
                                .possibly_initialized
                                .extend(caught.possibly_initialized);
                            success
                                .initialized
                                .retain(|field| caught.initialized.contains(field));
                        } else {
                            success = caught;
                        }
                    }
                }
                if let Some(finally) = finally {
                    // A throwing initializer or super call enters finally
                    // without establishing the corresponding success facts.
                    let mut exit = flow.clone();
                    exit.possibly_super_called |= success.possibly_super_called;
                    exit.possibly_initialized
                        .extend(success.possibly_initialized.iter().cloned());
                    self.check_constructor_flow(owner, finally, &mut exit);
                    // Only normally completed paths continue after the try.
                    success.reachable &= exit.reachable;
                    success.super_called |= exit.super_called;
                    success.possibly_super_called |= exit.possibly_super_called;
                    success.initialized.extend(exit.initialized);
                    success
                        .possibly_initialized
                        .extend(exit.possibly_initialized);
                }
                *flow = success;
                self.expr_types.insert(expr.id, Arc::new(Type::Unit));
            }
            ExprKind::If {
                branches,
                otherwise,
            } => {
                self.env.push_scope();
                let mut exits = Vec::with_capacity(branches.len() + 1);
                for branch in branches {
                    self.check_constructor_read(&branch.condition, flow);
                    self.check_boolean_condition(&branch.condition, "if condition");
                    self.env.push_scope();
                    self.narrow_null_condition(&branch.condition, true);
                    let mut exit = flow.clone();
                    self.check_constructor_flow(owner, &branch.body, &mut exit);
                    self.env.pop_scope();
                    self.narrow_null_condition(&branch.condition, false);
                    exits.push(exit);
                }
                let mut exit = flow.clone();
                self.env.push_scope();
                self.check_constructor_flow(owner, otherwise, &mut exit);
                self.env.pop_scope();
                self.env.pop_scope();
                exits.push(exit);
                let mut reachable = exits.into_iter().filter(|exit| exit.reachable);
                if let Some(mut joined) = reachable.next() {
                    for exit in reachable {
                        joined.super_called &= exit.super_called;
                        joined.possibly_super_called |= exit.possibly_super_called;
                        joined
                            .possibly_initialized
                            .extend(exit.possibly_initialized);
                        joined
                            .initialized
                            .retain(|field| exit.initialized.contains(field));
                    }
                    *flow = joined;
                } else {
                    flow.reachable = false;
                }
                self.expr_types.insert(expr.id, Arc::new(Type::Unit));
            }
            _ => {
                self.check_constructor_read(expr, flow);
                let ty = self.check_expr(expr);
                if matches!(ty, Type::Never) {
                    flow.reachable = false;
                }
            }
        }
    }
    pub(super) fn named_contract(&mut self, name: &str, span: Span) -> Type {
        if name.contains(['<', '[', '{', '|', '&', '(']) {
            let source = format!("type __Contract = {name}");
            if let Ok(program) = crate::parser::Parser::new(&source).parse_program()
                && let Some(crate::parser::ast::Item {
                    kind: crate::parser::ast::ItemKind::TypeDecl(decl),
                    ..
                }) = program.items.first()
                && let crate::parser::ast::TypeDef::Alias(target) = &decl.def
            {
                let mut target = target.clone();
                target.span = span;
                let ty = self.resolve_type(&target);
                return self.resolve_type_to_concrete(&ty);
            }
        }
        let ty = self.resolve_type(&TypeExpr {
            kind: TypeExprKind::Named {
                name: name.into(),
                type_args: Vec::new(),
                bounds: Vec::new(),
            },
            span,
        });
        self.resolve_type_to_concrete(&ty)
    }

    pub(super) fn contract_method(
        &mut self,
        owner: &str,
        method: &str,
        span: Span,
    ) -> Option<Type> {
        let attrs = self.env.lookup_type(owner)?.attrs.clone();
        let mut requirement = None;
        for contract in &attrs.satisfies {
            if let Type::Record(fields) = self.named_contract(contract, span) {
                if let Some((_, ty)) = fields.into_iter().find(|(name, _)| name == method) {
                    if let Some(previous) = &requirement {
                        if !self.types_compatible(previous, &ty)
                            || !self.types_compatible(&ty, previous)
                        {
                            self.emit_error(
                                format!("conflicting contracts for `{owner}.{method}`"),
                                span,
                                ErrorCode::TypeMismatch,
                                "provide compatible requirements",
                            );
                        }
                    } else {
                        requirement = Some(ty);
                    }
                }
            }
        }
        requirement
    }

    pub(super) fn class_member(
        &mut self,
        receiver: &Type,
        field: &str,
        span: Span,
    ) -> Option<Type> {
        let owner = match receiver {
            Type::Named(owner) | Type::Applied { name: owner, .. } => owner,
            _ => return None,
        };
        let owner = self.class_owner(owner)?.to_owned();
        let surface = self.class_surface(receiver);
        let mut current = owner.to_owned();
        let mut seen = HashSet::new();
        while seen.insert(current.clone()) {
            let info = self.env.lookup_type(&current)?.clone();
            info.attrs.class.as_ref()?;
            if info.attrs.private_fields.iter().any(|name| name == field)
                && self.lexical_class.as_deref() != Some(current.as_str())
            {
                self.emit_error(
                    format!(
                        "private field `{current}.{field}` is only accessible inside its class"
                    ),
                    span,
                    ErrorCode::TypeMismatch,
                    "access private storage through a class method",
                );
                return Some(Type::Error);
            }
            if let Some(Type::Record(fields)) = &surface
                && let Some((_, ty)) = fields.iter().find(|(name, _)| name == field)
            {
                return Some(ty.clone());
            }
            let instance = if current == owner {
                receiver.clone()
            } else {
                Type::Named(current.clone())
            };
            if let Type::Record(fields) = self.resolve_type_to_concrete(&instance) {
                if let Some((_, ty)) = fields.into_iter().find(|(name, _)| name == field) {
                    return Some(ty);
                }
            }
            let base = info.attrs.class.filter(|base| !base.is_empty())?;
            if self
                .env
                .lookup_type(&base)
                .is_some_and(|info| info.attrs.class.is_some())
            {
                current = base;
            } else {
                let base = self.named_contract(&base, span);
                return Some(self.resolve_member_type(&base, field, span));
            }
        }
        None
    }

    pub(super) fn check_shape_contracts(&mut self, program: &Program) {
        for item in &program.items {
            let ItemKind::TypeDecl(decl) = &item.kind else {
                continue;
            };
            if decl.attrs.class.is_some() {
                let mut seen = HashSet::new();
                let mut current = decl.name.clone();
                while let Some(base) = self
                    .env
                    .lookup_type(&current)
                    .and_then(|info| info.attrs.class.clone())
                    .filter(|base| !base.is_empty())
                {
                    if !seen.insert(current.clone()) {
                        self.emit_error(
                            format!("cyclic class inheritance involving `{}`", decl.name),
                            item.span,
                            ErrorCode::TypeMismatch,
                            "choose an acyclic class base",
                        );
                        break;
                    }
                    if let Some(info) = self.env.lookup_type(&base) {
                        if info.attrs.class.is_none() {
                            self.emit_error(
                                format!(
                                    "class `{}` cannot extend ordinary record `{base}`",
                                    decl.name
                                ),
                                item.span,
                                ErrorCode::TypeMismatch,
                                "mark the base #[class] or use a foreign constructor",
                            );
                            break;
                        }
                    } else {
                        break;
                    }
                    current = base;
                }
                let constructors = program
                    .items
                    .iter()
                    .filter_map(|item| match &item.kind {
                        ItemKind::ForBlock(block)
                            if block.type_name.base_name().as_deref()
                                == Some(decl.name.as_str()) =>
                        {
                            Some(block)
                        }
                        _ => None,
                    })
                    .flat_map(|block| &block.functions)
                    .filter(|function| function.name == "constructor")
                    .count();
                if constructors > 1 {
                    self.emit_error(
                        format!(
                            "class `{}` has more than one constructor mapping",
                            decl.name
                        ),
                        item.span,
                        ErrorCode::DuplicateDefinition,
                        "provide one super argument mapping",
                    );
                }
                for field in decl.def.record_fields() {
                    if field.name == "constructor"
                        || self
                            .struct_methods
                            .get(&field.name)
                            .is_some_and(|methods| methods.contains_key(&decl.name))
                    {
                        self.emit_error(
                            format!(
                                "class field `{}` conflicts with a method or constructor",
                                field.name
                            ),
                            field.span,
                            ErrorCode::DuplicateDefinition,
                            "choose distinct field and method names",
                        );
                    }
                }
            }
            if decl.attrs.satisfies.is_empty() {
                continue;
            }
            let concrete = self.resolve_type_to_concrete(&Type::Named(decl.name.clone()));
            let mut fields = match concrete {
                Type::Record(fields) => fields,
                _ => Vec::new(),
            };
            fields.retain(|(name, _)| !decl.attrs.private_fields.contains(name));
            if decl.attrs.class.is_some() {
                for (name, methods) in &self.struct_methods {
                    if let Some(method) =
                        methods.get(&decl.name).filter(|method| method.takes_self())
                    {
                        if let Type::Function {
                            params,
                            return_type,
                            required_params,
                        } = &method.signature
                        {
                            fields.push((
                                name.clone(),
                                Type::Function {
                                    params: params[1..].to_vec(),
                                    return_type: Arc::clone(return_type),
                                    required_params: required_params.saturating_sub(1),
                                },
                            ));
                        }
                    }
                }
            }
            for contract in &decl.attrs.satisfies {
                let required = self.named_contract(contract, item.span);
                let Type::Record(requirements) = required else {
                    self.emit_error(
                        format!("`{contract}` is not an object contract for `{}`", decl.name),
                        item.span,
                        ErrorCode::TypeMismatch,
                        "use a record or interface contract",
                    );
                    continue;
                };
                for (name, required) in requirements {
                    let actual = fields
                        .iter()
                        .find(|(field, _)| field == &name)
                        .map(|(_, ty)| ty.clone())
                        .or_else(|| {
                            if decl.attrs.class.is_some()
                                && !decl.attrs.private_fields.contains(&name)
                            {
                                self.class_member(&Type::Named(decl.name.clone()), &name, item.span)
                            } else {
                                None
                            }
                        });
                    if let Some(actual) = actual {
                        if !self.types_compatible(&required, &actual) {
                            self.emit_error(format!("`{}.{name}` does not satisfy `{contract}`: expected `{required}`, found `{actual}`", decl.name), item.span, ErrorCode::TypeMismatch, "match the required member signature");
                        }
                    } else if !required.is_option() {
                        let help = crate::suggestions::required_contract_field_help(&name, &required)
                            .unwrap_or_else(|| "add a field or a class method implementing this member; its type needs an explicit, source-visible annotation".to_owned());
                        self.emit_error_with_help(
                            format!(
                                "`{}` is missing runtime member `{name}` required by `{contract}`",
                                decl.name
                            ),
                            item.span,
                            ErrorCode::TypeMismatch,
                            "add a runtime-visible member",
                            help,
                        );
                    }
                }
            }
        }
    }
}
