mod literal;
pub(super) use literal::BrandConstants;

use std::sync::Arc;

use super::{Checker, ErrorCode, Type};
use crate::parser::ast::{ItemKind, Program, TypeDecl, TypeDef};

impl Checker {
    fn check_brand_predicate(
        &mut self,
        predicate: &crate::parser::ast::Expr,
        expected: Type,
    ) -> Type {
        let expression = if let crate::parser::ast::ExprKind::Identifier(name) = &predicate.kind
            && self.env.lookup(name).is_none()
        {
            self.unused.used_names.insert(name.clone());
            self.brand_constants.expression(name).cloned()
        } else {
            None
        };
        let expression = expression.as_ref().unwrap_or(predicate);
        self.env.push_scope();
        let mut constants = Vec::new();
        let mut callbacks = Vec::new();
        crate::walk::walk_expr(expression, &mut |expr| {
            if let crate::parser::ast::ExprKind::Identifier(name) = &expr.kind
                && self.env.lookup(name).is_none()
                && let Some(value) = self.brand_constants.expression(name)
            {
                if matches!(value.kind, crate::parser::ast::ExprKind::Arrow { .. }) {
                    if !callbacks.iter().any(|(binding, _)| binding == name) {
                        callbacks.push((name.clone(), value.clone()));
                    }
                } else if let Some(ty) = self.brand_constants.constant_type(name) {
                    constants.push((name.clone(), ty));
                }
            }
        });
        // Check a referenced module lambda before entering the validator's
        // parameter scope, so a same-named parameter cannot capture its constants.
        for (binding, callback) in callbacks {
            crate::walk::walk_expr(&callback, &mut |expr| {
                if let crate::parser::ast::ExprKind::Identifier(name) = &expr.kind
                    && self.env.lookup(name).is_none()
                    && let Some(ty) = self.brand_constants.constant_type(name)
                {
                    self.env.define(name, ty);
                }
            });
            let ty = self.check_expr(&callback);
            self.env.define(&binding, ty);
            self.unused.used_names.insert(binding);
        }
        for (name, ty) in constants {
            self.env.define(&name, ty);
        }
        let ty = self.check_expr_with_expected(expression, Some(expected));
        self.env.pop_scope();
        self.expr_types.insert(predicate.id, Arc::new(ty.clone()));
        ty
    }

    pub(super) fn check_brand_literal(
        &mut self,
        name: &str,
        args: &[crate::parser::ast::Arg],
        span: crate::lexer::span::Span,
    ) -> Type {
        use crate::parser::ast::{Arg, TypeExprKind};
        self.unused.used_names.insert(name.to_owned());
        let Some(mut info) = self.env.lookup_type(name).cloned() else {
            return Type::Error;
        };
        if crate::record_resolution::is_scoped_alias(&info.def)
            && let TypeDef::Alias(alias) = &info.def
            && let TypeExprKind::Named { name: target, .. } = &alias.kind
        {
            if let Some(target) = self.env.lookup_type(target) {
                info = target.clone();
            }
        }
        if info.opaque && !self.local_type_names.contains(name) {
            self.emit_error(
                "cannot construct an opaque brand outside its defining module",
                span,
                ErrorCode::OpaqueConstruction,
                "use an exported factory",
            );
            return Type::Error;
        }
        let [Arg::Positional(value)] = args else {
            self.emit_error(
                "brand literal requires exactly one constant argument",
                span,
                ErrorCode::TypeMismatch,
                "use Brand.literal(value)",
            );
            return Type::Error;
        };
        let mut shadowed_constant = false;
        crate::walk::walk_expr(value, &mut |expr| {
            if let crate::parser::ast::ExprKind::Identifier(name) = &expr.kind
                && self.brand_constants.definition(name) != self.env.lookup_def_span(name)
            {
                shadowed_constant = true;
            }
        });
        if shadowed_constant {
            self.emit_error(
                "brand literal must use known immutable constants",
                value.span,
                ErrorCode::TypeMismatch,
                "a local runtime binding shadows this constant",
            );
            return Type::Error;
        }
        let checked = self
            .check_brand_construct(
                name,
                None,
                args,
                crate::parser::ast::ConstructSyntax::Paren,
                span,
            )
            .awaited_type();
        let output = checked.result_ok().cloned().unwrap_or(checked);
        let producer = match &output {
            Type::Named(name) | Type::Applied { name, .. } => {
                name.rsplit_once("::").map(|(producer, _)| producer)
            }
            _ => None,
        }
        .filter(|_| !info.attrs.validators.is_empty());
        match self.brand_constants.validate(
            value,
            info.attrs
                .validators
                .iter()
                .map(|validator| validator.predicate.clone()),
            producer,
        ) {
            Ok(true) => output,
            Ok(false) => {
                self.emit_error(
                    "brand literal does not satisfy its validators",
                    value.span,
                    ErrorCode::TypeMismatch,
                    "invalid branded constant",
                );
                Type::Error
            }
            Err(()) => {
                self.emit_error(
                    "brand literal cannot be evaluated in the bounded constant subset",
                    value.span,
                    ErrorCode::TypeMismatch,
                    "use the checked constructor for runtime values",
                );
                Type::Error
            }
        }
    }

    pub(super) fn check_brand_construct(
        &mut self,
        name: &str,
        spread: Option<&crate::parser::ast::Expr>,
        args: &[crate::parser::ast::Arg],
        syntax: crate::parser::ast::ConstructSyntax,
        span: crate::lexer::span::Span,
    ) -> Type {
        use crate::parser::ast::{ConstructSyntax, Expr, ExprKind};
        if syntax != ConstructSyntax::Paren || spread.is_some() {
            self.emit_error(
                "brands require one representation argument",
                span,
                ErrorCode::TypeMismatch,
                "use Brand(value)",
            );
        }
        if self.env.lookup_type(name).is_some_and(|info| info.opaque)
            && !self.local_type_names.contains(name)
        {
            self.emit_error(
                "cannot construct an opaque brand outside its defining module",
                span,
                ErrorCode::OpaqueConstruction,
                "use an exported factory",
            );
        }
        let callee_span = crate::lexer::span::Span {
            end: span.start + name.len(),
            ..span
        };
        let call = Expr::synthetic(
            ExprKind::Call {
                callee: Box::new(Expr::synthetic(
                    ExprKind::Identifier(name.to_owned()),
                    callee_span,
                )),
                type_args: Vec::new(),
                args: args.to_vec(),
            },
            span,
        );
        self.check_expr(&call)
    }

    pub(crate) fn register_brand_constructor(&mut self, decl: &TypeDecl) {
        let TypeDef::Alias(alias) = &decl.def else {
            return;
        };
        if crate::record_resolution::is_scoped_alias(&decl.def) {
            if let crate::parser::ast::TypeExprKind::Named { name, .. } = &alias.kind
                && let Some(signature @ Type::Function { .. }) = self.env.lookup(name).cloned()
            {
                self.name_types
                    .insert(decl.name.clone(), signature.to_string());
                self.env.define(&decl.name, signature);
            }
            return;
        }
        let input = self.resolve_type(alias);
        let output = if decl.type_params.is_empty() {
            Type::Named(decl.name.clone())
        } else {
            Type::Applied {
                name: decl.name.clone(),
                args: decl
                    .type_params
                    .iter()
                    .map(|name| Type::Named(name.clone()))
                    .collect(),
            }
        };
        self.env.define(
            &decl.name,
            Type::Function {
                params: vec![input],
                required_params: 1,
                return_type: Arc::new(output),
            },
        );
    }

    pub(crate) fn prepare_brand_constructors(&mut self, program: &Program) {
        let imported: Vec<_> = self
            .resolved_imports
            .values()
            .flat_map(|module| {
                module
                    .type_decls
                    .iter()
                    .filter(|decl| decl.attrs.brand)
                    .map(|decl| {
                        (
                            decl.clone(),
                            module.brand_validator_types.get(&decl.name).cloned(),
                        )
                    })
            })
            .collect();
        let local: Vec<_> = program
            .items
            .iter()
            .filter_map(|item| {
                if let ItemKind::TypeDecl(decl) = &item.kind {
                    Some(decl)
                } else {
                    None
                }
            })
            .filter(|decl| decl.attrs.brand)
            .collect();
        // Literal evaluation owns a copy of module constants and functions.
        // Ordinary modules have no brand constructor that could use it.
        if local.is_empty() && imported.is_empty() {
            return;
        }
        self.brand_constants.collect(program);
        for module in self.resolved_imports.values() {
            for (name, program) in &module.brand_literal_scopes {
                self.brand_constants.collect_producer(name, program);
            }
        }
        let saved_types = std::mem::take(&mut self.expr_types);
        for (decl, signatures) in &imported {
            if !crate::record_resolution::is_scoped_alias(&decl.def) {
                self.prepare_brand_constructor(decl, signatures.as_deref());
            }
        }
        self.expr_types = saved_types;
        for (decl, _) in &imported {
            if crate::record_resolution::is_scoped_alias(&decl.def) {
                self.register_brand_constructor(decl);
            }
        }
        for decl in local {
            self.prepare_brand_constructor(decl, None);
        }
        let bindings: Vec<_> = program
            .items
            .iter()
            .filter_map(|item| {
                if let ItemKind::Import(import) = &item.kind {
                    Some(import)
                } else {
                    None
                }
            })
            .flat_map(|import| {
                let module = self.resolved_imports.get(&import.source);
                import.specifiers.iter().filter_map(move |spec| {
                    let decl = module?
                        .type_decls
                        .iter()
                        .find(|decl| decl.exported && decl.name == spec.name && decl.attrs.brand)?;
                    let canonical = match &decl.def {
                        TypeDef::Alias(alias)
                            if crate::record_resolution::is_scoped_alias(&decl.def) =>
                        {
                            alias.base_name()?
                        }
                        _ => decl.name.clone(),
                    };
                    Some((
                        spec.alias.as_ref().unwrap_or(&spec.name).clone(),
                        canonical,
                        spec.span,
                    ))
                })
            })
            .collect();
        for (binding, canonical, span) in bindings {
            if let Some(signature @ Type::Function { .. }) = self.env.lookup(&canonical).cloned() {
                self.name_types
                    .insert(binding.clone(), signature.to_string());
                self.env.define_with_span(&binding, signature, span);
            }
        }
    }

    fn prepare_brand_constructor(
        &mut self,
        decl: &TypeDecl,
        signatures: Option<&[crate::parser::ast::TypeExpr]>,
    ) {
        let TypeDef::Alias(alias) = &decl.def else {
            return;
        };
        let previous = std::mem::take(&mut self.active_type_params);
        for param in &decl.type_params {
            let generic = Type::Var(super::type_var::generic(self.next_var));
            self.next_var += 1;
            self.active_type_params.insert(param.clone(), generic);
        }
        let registering = self.registering_types;
        self.registering_types |= !decl.type_params.is_empty();
        let input = self.resolve_type(alias);
        self.registering_types = registering;
        let mut errors = Vec::new();
        let mut asynchronous = false;
        for (index, validator) in decl.attrs.validators.iter().enumerate() {
            let expected = Type::Function {
                params: vec![input.clone()],
                required_params: 1,
                return_type: Arc::new(Type::Unknown),
            };
            let predicate = match signatures.and_then(|signatures| signatures.get(index)) {
                Some(signature) => self.resolve_type(signature),
                None => self.check_brand_predicate(&validator.predicate, expected),
            };
            let Type::Function {
                params,
                required_params,
                return_type,
            } = predicate
            else {
                self.emit_error(
                    "validator must be a function",
                    validator.span,
                    ErrorCode::TypeMismatch,
                    "expected a predicate or Result-returning check",
                );
                continue;
            };
            if params.len() != 1
                || required_params > 1
                || !self.types_compatible(&params[0], &input)
            {
                self.emit_error(
                    "validator must accept the brand representation",
                    validator.span,
                    ErrorCode::TypeMismatch,
                    "expected one representation argument",
                );
            }
            let result = if let Type::Promise(inner) = return_type.as_ref() {
                asynchronous = true;
                inner.as_ref()
            } else {
                return_type.as_ref()
            };
            if matches!(result, Type::Bool) {
                errors.push(Type::Record(vec![
                    ("message".into(), Type::String),
                    (
                        "path".into(),
                        Type::Array(Arc::new(Type::TsUnion(vec![Type::String, Type::Number]))),
                    ),
                    ("code".into(), Type::String),
                ]));
            } else if result.is_result() && matches!(result.result_ok(), Some(Type::Unit)) {
                if validator.message.is_some() || validator.code.is_some() {
                    self.emit_error(
                        "message and code apply only to Boolean validators",
                        validator.span,
                        ErrorCode::TypeMismatch,
                        "fallible checks preserve their original error",
                    );
                }
                if let Some(error) = result.result_err() {
                    errors.push(error.clone());
                }
            } else if !matches!(result, Type::Error) {
                self.emit_error(
                    "validator must return bool, Result<(), E>, or a Promise of either",
                    validator.span,
                    ErrorCode::TypeMismatch,
                    "validators cannot transform the value",
                );
            }
        }
        let mut output = if decl.type_params.is_empty() {
            Type::Named(decl.name.clone())
        } else {
            Type::Applied {
                name: decl.name.clone(),
                args: decl
                    .type_params
                    .iter()
                    .map(|name| self.active_type_params[name].clone())
                    .collect(),
            }
        };
        if !errors.is_empty() {
            let error = if errors.len() == 1 {
                errors.pop().unwrap()
            } else {
                Type::TsUnion(errors)
            };
            output = Type::result_of(output, error);
        }
        if asynchronous {
            output = Type::Promise(Arc::new(output));
        }
        let signature = Type::Function {
            params: vec![input],
            required_params: 1,
            return_type: Arc::new(output),
        };
        let signature = super::hydrator::generalise(&signature);
        self.name_types
            .insert(decl.name.clone(), signature.to_string());
        self.env.define(&decl.name, signature);
        self.active_type_params = previous;
    }
}
