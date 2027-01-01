use std::collections::HashSet;
use std::sync::Arc;

use super::{Checker, ErrorCode, Span, Type};
use crate::parser::ast::{ItemKind, Program, TypeExpr, TypeExprKind};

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
            if let Type::Record(own) = checker
                .env
                .resolve_to_concrete(ty, &super::expr::simple_resolve_type_expr)
            {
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
        let Some(expected) = self.class_owner(expected) else {
            return false;
        };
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
    pub(super) fn check_class_constructor(
        &mut self,
        owner: &str,
        function: &crate::parser::ast::FunctionDecl,
    ) {
        let Some(info) = self.env.lookup_type(owner).cloned() else {
            return;
        };
        let Some(base) = info.attrs.class.filter(|base| !base.is_empty()) else {
            self.emit_error(
                "a constructor mapping requires a class base",
                function.body.span,
                ErrorCode::TypeMismatch,
                "remove the mapping or declare a base with #[class(Base)]",
            );
            return;
        };
        let Some(args) = crate::parser::ast::constructor_super_args(&function.body) else {
            self.emit_error(
                "a class constructor mapping must contain exactly one `super(...)` call",
                function.body.span,
                ErrorCode::TypeMismatch,
                "move other initialization into field defaults",
            );
            return;
        };
        if function.async_fn
            || super::body_has_promise_await(&function.body)
            || !function.type_params.is_empty()
            || function.return_type.is_some()
        {
            self.emit_error(
                "constructor mappings cannot be async, generic, or return a value",
                function.body.span,
                ErrorCode::TypeMismatch,
                "use a synchronous mapping without a return annotation",
            );
        }
        if function.exported {
            self.emit_error(
                "constructor mappings are not associated methods",
                function.body.span,
                ErrorCode::TypeMismatch,
                "remove export from the constructor mapping",
            );
        }
        let mut uses_self = false;
        crate::walk::walk_expr(&function.body, &mut |expr| {
            if matches!(&expr.kind, crate::parser::ast::ExprKind::Identifier(name) if name == "self")
            {
                uses_self = true;
            }
        });
        if uses_self {
            self.emit_error(
                "cannot access self before super initialization",
                function.body.span,
                ErrorCode::TypeMismatch,
                "map base arguments from constructor parameters only",
            );
        }
        self.env.push_scope();
        for param in &function.params {
            let field = info
                .def
                .record_fields()
                .find(|field| field.name == param.name);
            let Some(field) = field else {
                self.emit_error(
                    format!(
                        "constructor parameter `{}` does not name a struct field",
                        param.name
                    ),
                    param.span,
                    ErrorCode::TypeMismatch,
                    "map a declared field",
                );
                continue;
            };
            if param.default.is_some() {
                self.emit_error(
                    "constructor mapping defaults belong on struct fields",
                    param.span,
                    ErrorCode::TypeMismatch,
                    "move the default to the corresponding field",
                );
            }
            if let Some(default) = &field.default {
                let mut uses_self = false;
                crate::walk::walk_expr(default, &mut |expr| {
                    if matches!(&expr.kind, crate::parser::ast::ExprKind::Identifier(name) if name == "self")
                    {
                        uses_self = true;
                    }
                });
                if uses_self {
                    self.emit_error(
                        "a mapped base argument cannot depend on self before super initialization",
                        default.span,
                        ErrorCode::TypeMismatch,
                        "use an independent field default",
                    );
                }
            }
            let field_type = self.resolve_type(&field.type_ann);
            if let Some(annotation) = &param.type_ann {
                let annotated = self.resolve_type(annotation);
                if !self.types_compatible(&field_type, &annotated)
                    || !self.types_compatible(&annotated, &field_type)
                {
                    self.emit_error(
                        format!(
                            "constructor parameter `{}` must match its field type",
                            param.name
                        ),
                        param.span,
                        ErrorCode::TypeMismatch,
                        "use the declared field type",
                    );
                }
            }
            if let Some(annotation) =
                super::inferred_type_annotation(&field_type, param.span, &mut |id| format!("T{id}"))
            {
                self.expr_types
                    .resolution_mut()
                    .inferred_params
                    .insert(param.span, annotation);
            }
            self.env.define(&param.name, field_type);
        }
        let signature = self
            .ambient_constructors
            .get(&base)
            .cloned()
            .or_else(|| self.env.lookup(&base).cloned());
        if let Some(Type::Function {
            params,
            required_params,
            ..
        }) = &signature
        {
            if args.len() < *required_params || args.len() > params.len() {
                self.emit_error(format!("super constructor `{base}` expects {required_params}..{} arguments, found {}", params.len(), args.len()), function.body.span, ErrorCode::TypeMismatch, "match the base constructor signature");
            }
        }
        for (index, arg) in args.iter().enumerate() {
            let value = crate::lowering::value(arg);
            if matches!(arg, crate::parser::ast::Arg::Named { .. }) {
                self.emit_error(
                    "super constructor arguments must be positional",
                    value.span,
                    ErrorCode::TypeMismatch,
                    "map arguments in the base constructor's order",
                );
            }
            let expected = signature.as_ref().and_then(|signature| match signature {
                Type::Function { params, .. } => params.get(index),
                _ => None,
            });
            let actual = self.check_expr_with_expected(value, expected.cloned());
            if let Some(expected) = expected {
                if !self.types_compatible(expected, &actual)
                    && !self.native_argument_compatible(expected, &actual, Some(value), false)
                {
                    self.emit_error(
                        format!("super argument: expected `{expected}`, found `{actual}`"),
                        value.span,
                        ErrorCode::TypeMismatch,
                        "match the base constructor parameter type",
                    );
                }
            }
        }
        self.env.pop_scope();
    }
    pub(super) fn named_contract(&mut self, name: &str, span: Span) -> Type {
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
