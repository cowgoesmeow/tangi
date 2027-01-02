//! Contracts are checked in the function's parameter scope, never in the body
//! scope. Only a postcondition gets a binding for the normal return value.
use super::{Checker, ErrorCode, FunctionDecl, TestBlock, TestStatement, Type};
use crate::parser::ast::{ContractKind, ExprKind};

mod calls;

impl Checker {
    pub(super) fn check_contracts(
        &mut self,
        function: &FunctionDecl,
        output: &Type,
        asynchronous: bool,
    ) {
        if function.contracts.is_empty() {
            return;
        }
        let result_span = function
            .return_type
            .as_ref()
            .map_or(function.body.span, |ty| ty.span);
        let mut result = None;
        for clause in &function.contracts {
            let condition = &clause.condition;
            // Propagating a failure from inside a guard could skip the guard itself.
            let mut propagation = None;
            crate::walk::walk_expr(condition, &mut |node| {
                if matches!(node.kind, ExprKind::Unwrap(_)) {
                    propagation = Some(node.span);
                }
                propagation.is_none() && !matches!(node.kind, ExprKind::Arrow { .. })
            });
            if propagation.is_some() || super::body_has_promise_await(condition) {
                self.emit_error_with_help(
                    "a contract must produce a boolean without suspending or propagating failure",
                    propagation.unwrap_or(condition.span),
                    ErrorCode::AssertNotBoolean,
                    "contract cannot exit early",
                    "handle absence or errors explicitly with a match",
                );
                continue;
            }
            let post = clause.kind == ContractKind::Ensures;
            if post {
                let ty = result.get_or_insert_with(|| {
                    if asynchronous {
                        output.awaited_type()
                    } else {
                        output.resolved()
                    }
                });
                self.env.push_scope();
                self.env.define_with_span("result", ty.clone(), result_span);
                self.references.register_implicit("result", result_span);
            }
            let actual = self.check_expr_with_expected(condition, Some(Type::Bool));
            if post {
                self.env.pop_scope();
            }
            if !matches!(actual.resolved(), Type::Error | Type::Bool)
                && !(actual.is_unbound() && super::unify::unify(&actual, &Type::Bool).is_ok())
            {
                self.emit_error(
                    format!("contract condition must be boolean, found `{actual}`"),
                    condition.span,
                    ErrorCode::AssertNotBoolean,
                    "expected a boolean condition",
                );
            }
        }
    }

    pub(super) fn bind_property_inputs(&mut self, block: &TestBlock) {
        if block.params.is_empty() {
            return;
        }
        if !block
            .body
            .iter()
            .any(|statement| matches!(statement, TestStatement::Assert(..)))
        {
            self.emit_error(
                "property needs at least one assertion",
                block.span,
                ErrorCode::AssertNotBoolean,
                "state the expected behavior with `assert`",
            );
        }
        for param in &block.params {
            self.check_no_redefinition(&param.name, param.span);
            let Some(annotation) = &param.type_ann else {
                self.emit_error(
                    "property inputs need a type",
                    param.span,
                    ErrorCode::UnsupportedGenerator,
                    "add a type annotation",
                );
                continue;
            };
            if param.destructure.is_some() || param.default.is_some() {
                self.emit_error(
                    "a property input must be a named parameter without a default",
                    param.span,
                    ErrorCode::UnsupportedGenerator,
                    "destructure the generated value inside the property",
                );
            }
            let ty = self.resolve_type(annotation);
            match crate::property::schema(annotation, &|name| {
                let info = self.env.lookup_type(name)?;
                (!info.opaque && !info.attrs.brand)
                    .then_some((info.type_params.as_slice(), &info.def))
            }) {
                Ok(schema) => {
                    self.expr_types
                        .resolution_mut()
                        .property_schemas
                        .insert(param.span, schema);
                }
                Err(reason) => self.emit_error(
                    format!("cannot generate `{}`: {reason}", param.name),
                    annotation.span,
                    ErrorCode::UnsupportedGenerator,
                    "generate ordinary inputs, then construct branded values through their constructor or a public factory inside the property",
                ),
            }
            self.env
                .define_with_span(&param.name, ty.clone(), param.span);
            self.references.register_binding(&param.name, param.span);
            self.name_types.insert(param.name.clone(), ty.to_string());
        }
    }
}

impl Checker {
    pub(super) fn is_foreign_contract(&self, contract: &str) -> bool {
        contract
            .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '$')
            .any(|name| {
                self.npm_imports.contains(name)
                    || self.env.lookup_def_span(name).is_some_and(|id| {
                        self.expr_types
                            .resolution()
                            .foreign_imports
                            .contains_key(&id)
                    })
            })
    }
}
