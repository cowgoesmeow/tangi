use super::{Checker, Type};
use crate::parser::ast::Expr;

impl Checker {
    pub(super) fn check_declared_predicates(&mut self, program: &crate::parser::ast::Program) {
        use crate::parser::ast::{BinOp, ExprKind, ItemKind};
        fn proof<'a>(expr: &'a Expr) -> Option<(&'a str, &'a Expr)> {
            match &expr.kind {
                ExprKind::Grouped(inner) => proof(inner),
                ExprKind::Block(items) if items.len() == 1 => match &items.last()?.kind {
                    ItemKind::Expr(value) => proof(value),
                    _ => None,
                },
                ExprKind::Binary {
                    left,
                    op: BinOp::Is,
                    right,
                } => {
                    if let ExprKind::Identifier(name) = &left.kind {
                        Some((name, right))
                    } else {
                        None
                    }
                }
                _ => None,
            }
        }
        for item in &program.items {
            let ItemKind::Function(function) = &item.kind else {
                continue;
            };
            let Some((parameter, annotation)) = function.predicate.as_deref() else {
                continue;
            };
            let target = self.resolve_type(annotation);
            let parameter_type = function
                .params
                .iter()
                .find(|p| &p.name == parameter)
                .and_then(|p| p.type_ann.as_ref())
                .map(|ty| self.resolve_type(ty));
            let justified = !function.async_fn
                && parameter_type
                    .as_ref()
                    .is_some_and(|source| self.types_compatible(source, &target))
                && proof(&function.body).is_some_and(|(name, tested)| {
                    name == parameter && self.runtime_test_type(tested).as_ref() == Some(&target)
                });
            if !justified {
                self.emit_error("predicate does not justify both branches", annotation.span,
                    super::ErrorCode::TypeMismatch,
                    "return a complete runtime identity test of the declared parameter; partial tests should return Option or Result");
            }
        }
    }

    pub(super) fn predicate_call_target(&mut self, condition: &Expr) -> Option<(String, Type)> {
        use crate::parser::ast::{Arg, ExprKind};
        let ExprKind::Call { callee, args, .. } = &condition.kind else {
            return None;
        };
        if let Some((index, narrowed)) = self.foreign_predicates.get(&condition.id) {
            let Arg::Positional(argument) = args.get(*index)? else {
                return None;
            };
            let ExprKind::Identifier(name) = &argument.kind else {
                return None;
            };
            return Some((name.clone(), crate::interop::wrap_boundary_type(narrowed)));
        }
        let ExprKind::Identifier(name) = &callee.kind else {
            return None;
        };
        let (definition, index, parameter, annotation) = self.checked_predicates.get(name)?.clone();
        if self.env.lookup_def_span(name) != Some(definition) {
            return None;
        }
        let argument = args
            .iter()
            .find_map(|arg| match arg {
                Arg::Named { label, value } if label == &parameter => Some(value),
                _ => None,
            })
            .or_else(|| match args.get(index)? {
                Arg::Positional(value) => Some(value),
                _ => None,
            })?;
        let ExprKind::Identifier(name) = &argument.kind else {
            return None;
        };
        Some((name.clone(), self.resolve_type(&annotation)))
    }
    pub(super) fn runtime_test_type(&self, target: &Expr) -> Option<Type> {
        let name = crate::runtime_narrowing::target_name(target)?;
        if name == "Array<unknown>" {
            return Some(Type::Array(Type::Unknown.into()));
        }
        let primitive = match name.as_str() {
            "string" => Some(Type::String),
            "number" => Some(Type::Number),
            "boolean" | "bool" => Some(Type::Bool),
            "null" => Some(Type::Null),
            "undefined" | "unit" => Some(Type::Undefined),
            "bigint" | "symbol" => Some(Type::Named(name.clone())),
            _ => None,
        };
        if primitive.is_some() {
            return primitive;
        }
        if let Some(info) = self.env.lookup_type(&name) {
            return info.attrs.class.as_ref().map(|_| Type::Named(name));
        }
        if self.local_names.contains(&name) {
            return None;
        }
        if self.ambient_constructors.contains_key(&name)
            || matches!(
                name.as_str(),
                "Error"
                    | "TypeError"
                    | "RangeError"
                    | "SyntaxError"
                    | "ReferenceError"
                    | "URIError"
                    | "EvalError"
                    | "AggregateError"
            )
        {
            Some(Type::Named(name))
        } else {
            None
        }
    }

    pub(super) fn runtime_refinement(&self, source: &Type, target: &Type, truth: bool) -> Type {
        if let Type::TsUnion(members) = source {
            let members = members
                .iter()
                .filter(|member| self.runtime_member_matches(member, target) == truth)
                .cloned()
                .collect::<Vec<_>>();
            match members.len() {
                0 => Type::Never,
                1 => members.into_iter().next().unwrap(),
                _ => Type::TsUnion(members),
            }
        } else if truth {
            target.clone()
        } else {
            source.clone()
        }
    }

    pub(super) fn runtime_member_matches(&self, source: &Type, target: &Type) -> bool {
        match (source, target) {
            (Type::StringLiteral(_), Type::String)
            | (Type::NumberLiteral(_), Type::Number)
            | (Type::BoolLiteral(_), Type::Bool) => true,
            (Type::Named(_) | Type::Applied { .. }, Type::Named(target)) => {
                self.class_descends_from(source, target)
                    || (target == "Error"
                        && [
                            "TypeError",
                            "RangeError",
                            "SyntaxError",
                            "ReferenceError",
                            "URIError",
                            "EvalError",
                            "AggregateError",
                        ]
                        .iter()
                        .any(|name| self.class_descends_from(source, name)))
            }
            _ => source == target,
        }
    }
}
