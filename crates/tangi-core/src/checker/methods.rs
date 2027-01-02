use std::sync::Arc;

use super::{Checker, ErrorCode, ForBlock, Type, TypeDef, TypeExprKind};

pub(super) struct StructMethod {
    pub signature: Type,
    pub names: Vec<String>,
    pub generics: Vec<Type>,
    pub owner_params: usize,
    pub defaults: Vec<Option<Type>>,
    pub overload_body: Option<crate::parser::ast::ExprId>,
}

impl StructMethod {
    pub fn takes_self(&self) -> bool {
        self.names.first().is_some_and(|name| name == "self")
    }
}

impl Checker {
    pub(super) fn method_param(&mut self, name: &str) -> Type {
        let id = self.next_var;
        self.next_var += 1;
        self.expr_types
            .resolution_mut()
            .generic_names
            .insert(id, name.to_owned());
        let ty = Type::generic(id);
        self.active_type_params.insert(name.to_owned(), ty.clone());
        ty
    }

    pub(super) fn method_owner_info(&mut self, name: &str) -> Option<super::TypeInfo> {
        let info = self.env.lookup_type(name)?;
        if let TypeDef::Alias(alias) = &info.def
            && crate::record_resolution::is_scoped_alias(&info.def)
        {
            let scoped = alias.base_name()?;
            let info = self.env.lookup_type(&scoped)?;
            self.method_owners.insert(scoped, name.to_owned());
            return Some(info.clone());
        }
        Some(info.clone())
    }

    /// Inherent struct methods live in the owner's namespace. Extension and
    /// trait functions still follow their existing registration rules.
    pub(super) fn register_struct_impl(&mut self, block: &ForBlock, imported: bool) -> bool {
        let TypeExprKind::Named {
            name, type_args, ..
        } = &block.type_name.kind
        else {
            return false;
        };
        let Some(info) = self.method_owner_info(name) else {
            return false;
        };
        if block.trait_name.as_deref().is_some_and(|name| name != "Eq")
            || !matches!(info.def, TypeDef::Record(_) | TypeDef::Union(_))
        {
            return false;
        }
        if type_args.len() != info.type_params.len() || !type_args.iter().zip(&info.type_params).all(|(arg, param)| {
            matches!(&arg.kind, TypeExprKind::Named { name, type_args, .. } if name == param && type_args.is_empty())
        }) {
            self.emit_error(format!("impl must use the declared parameters of `{name}`"), block.span, ErrorCode::TypeMismatch, "use the same type parameters as the owner");
            return true;
        }
        let outer = std::mem::take(&mut self.active_type_params);
        let owner_params: Vec<_> = type_args
            .iter()
            .filter_map(|arg| arg.base_name())
            .map(|param| self.method_param(&param))
            .collect();
        let receiver = self.resolve_type(&block.type_name);
        for func in &block.functions {
            if func.name == "constructor" && info.attrs.class.is_some() {
                self.register_class_constructor(name, func);
                continue;
            }
            if matches!(&info.def, TypeDef::Union(variants) if variants.iter().any(|variant| variant.name == func.name))
            {
                self.emit_error(
                    format!(
                        "method `{name}.{}` conflicts with an enum variant",
                        func.name
                    ),
                    block.span,
                    ErrorCode::DuplicateDefinition,
                    "choose a method name distinct from the variants",
                );
                continue;
            }
            if !imported
                && func.overload_signatures.is_empty()
                && self
                    .contract_method(name, &func.name, func.body.span)
                    .is_none()
            {
                self.validate_non_self_params_have_types(&func.params, "impl method", &func.name);
            }
            if func.params.iter().skip(1).any(|p| p.name == "self") {
                self.emit_error(
                    "`self` must be the first parameter",
                    block.span,
                    ErrorCode::TypeMismatch,
                    "move `self` to the front",
                );
                continue;
            }
            let mut generics = owner_params.clone();
            for param in &func.type_params {
                if self.active_type_params.contains_key(&param.name) {
                    self.emit_error(
                        format!("duplicate type parameter `{}`", param.name),
                        block.span,
                        ErrorCode::DuplicateDefinition,
                        "choose a distinct name",
                    );
                } else {
                    generics.push(self.method_param(&param.name));
                }
            }
            self.register_generic_metadata(&func.name, &func.type_params, &func.params, block.span);
            let signature = self.struct_method_signature(func, &receiver, imported, block.span);
            if block.trait_name.as_deref() == Some("Eq")
                && (func.name != "eq"
                    || func.async_fn
                    || !func.type_params.is_empty()
                    || !matches!(&signature, Type::Function { params, required_params: 2, return_type } if params.len() == 2 && params.iter().all(|ty| self.types_compatible(&receiver, ty)) && matches!(return_type.as_ref(), Type::Bool)))
            {
                self.emit_error(
                    "Eq requires fn eq(self, other: Self): boolean",
                    block.span,
                    ErrorCode::TypeMismatch,
                    "provide exactly the synchronous equality signature",
                );
                continue;
            }
            // Explicit call arguments specialize the method first (map<U>);
            // trailing owner parameters are inferred from self or factory inputs.
            generics.rotate_left(owner_params.len());
            let method = Arc::new(StructMethod {
                signature,
                names: func.params.iter().map(|p| p.name.clone()).collect(),
                generics,
                defaults: self
                    .fn_generic_defaults
                    .get(&func.name)
                    .cloned()
                    .unwrap_or_default(),
                owner_params: owner_params.len(),
                overload_body: (!func.overload_signatures.is_empty()).then_some(func.body.id),
            });
            for param in &func.type_params {
                self.active_type_params.remove(&param.name);
            }
            if self
                .struct_methods
                .entry(func.name.clone())
                .or_default()
                .insert(name.clone(), method)
                .is_some()
            {
                self.emit_error(
                    format!("duplicate method `{name}.{}`", func.name),
                    block.span,
                    ErrorCode::DuplicateDefinition,
                    "already defined for this type",
                );
            }
        }
        self.active_type_params = outer;
        true
    }

    fn struct_method_signature(
        &mut self,
        func: &crate::parser::ast::FunctionDecl,
        receiver: &Type,
        imported: bool,
        span: super::Span,
    ) -> Type {
        if let Some((mut params, result, required)) =
            self.register_explicit_overloads(func, func.body.span)
        {
            if let Some(slot) = func.params.iter().position(|p| p.name == "self") {
                params[slot] = receiver.clone();
                if let Some(set) = self
                    .expr_types
                    .resolution_mut()
                    .overloads
                    .get_mut(&func.body.id)
                {
                    for contract in &mut set.contracts {
                        contract.params[slot] = receiver.clone();
                    }
                }
            }
            return Type::Function {
                params,
                return_type: Arc::new(result),
                required_params: required,
            };
        }
        let expected = match receiver {
            Type::Named(owner) | Type::Applied { name: owner, .. } => {
                self.contract_method(owner, &func.name, span)
            }
            _ => None,
        };
        let contextual = match &expected {
            Some(Type::Function {
                params,
                return_type,
                ..
            }) => Some((params, return_type)),
            _ => None,
        };
        let params = func
            .params
            .iter()
            .enumerate()
            .map(|(index, p)| {
                if p.name == "self" {
                    receiver.clone()
                } else {
                    p.type_ann
                        .as_ref()
                        .map(|t| self.resolve_type(t))
                        .or_else(|| {
                            contextual
                                .and_then(|(params, _)| {
                                    params.get(index.saturating_sub(usize::from(
                                        func.params.first().is_some_and(|p| p.name == "self"),
                                    )))
                                })
                                .cloned()
                        })
                        .unwrap_or(Type::Unknown)
                }
            })
            .collect();
        let ret = func
            .return_type
            .as_ref()
            .map(|t| self.resolve_type(t))
            .or_else(|| contextual.map(|(_, result)| result.as_ref().clone()))
            .unwrap_or_else(|| {
                if imported {
                    Type::Unknown
                } else {
                    self.fresh_type_var()
                }
            });
        let ret = if func.async_fn || super::body_has_promise_await(&func.body) {
            if matches!(ret, Type::Promise(_)) && func.async_fn && !imported {
                self.emit_error(
                    format!("async method `{}` already implies Promise<T>", func.name),
                    span,
                    ErrorCode::TypeMismatch,
                    "remove the redundant Promise wrapper",
                );
            }
            ret.async_return_type()
        } else {
            ret
        };
        Type::Function {
            params,
            return_type: Arc::new(ret),
            required_params: func.params.iter().filter(|p| p.default.is_none()).count(),
        }
    }

    pub(super) fn check_struct_impl(&mut self, block: &ForBlock) -> bool {
        let TypeExprKind::Named {
            name, type_args, ..
        } = &block.type_name.kind
        else {
            return false;
        };
        if block.trait_name.as_deref().is_some_and(|name| name != "Eq")
            || !self
                .env
                .lookup_type(name)
                .is_some_and(|info| matches!(info.def, TypeDef::Record(_) | TypeDef::Union(_)))
        {
            return false;
        }
        let outer_class = self.lexical_class.replace(name.clone());
        let outer = std::mem::take(&mut self.active_type_params);
        for func in &block.functions {
            if func.name == "constructor"
                && self
                    .env
                    .lookup_type(name)
                    .is_some_and(|info| info.attrs.class.is_some())
            {
                self.check_class_constructor(name, func);
                continue;
            }
            let Some(method) = self
                .struct_methods
                .get(&func.name)
                .and_then(|methods| methods.get(name))
                .cloned()
            else {
                continue;
            };
            let split = method.generics.len() - method.owner_params;
            for (param, ty) in type_args.iter().zip(&method.generics[split..]) {
                if let Some(param) = param.base_name() {
                    self.active_type_params.insert(param, ty.clone());
                }
            }
            for (param, ty) in func.type_params.iter().zip(&method.generics[..split]) {
                self.active_type_params
                    .insert(param.name.clone(), ty.clone());
            }
            if let Type::Function {
                params,
                return_type,
                ..
            } = &method.signature
            {
                for (param, ty) in func.params.iter().zip(params) {
                    if param.type_ann.is_none() && param.name != "self" {
                        if let Some(annotation) =
                            super::inferred_type_annotation(ty, param.span, &mut |id| {
                                format!("T{id}")
                            })
                        {
                            self.expr_types
                                .resolution_mut()
                                .inferred_params
                                .insert(param.span, annotation);
                        }
                    }
                }
                self.check_method_body(func, params, return_type);
                if func.return_type.is_none()
                    && self
                        .contract_method(name, &func.name, func.body.span)
                        .is_some()
                    && let Some(actual) = self.expr_types.get(&func.body.id).cloned()
                    && !self.types_compatible(return_type, actual.as_ref())
                {
                    self.emit_error(format!("method `{name}.{}` does not return the result required by its contract", func.name), func.body.span, ErrorCode::TypeMismatch, "return a value matching the contextual return type");
                }
                self.record_inferred_method_return(func, return_type);
            }
            for param in &func.type_params {
                self.active_type_params.remove(&param.name);
            }
        }
        self.active_type_params = outer;
        self.lexical_class = outer_class;
        true
    }
}
