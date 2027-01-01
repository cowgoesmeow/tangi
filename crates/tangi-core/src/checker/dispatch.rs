use super::{Checker, Type};
use crate::lexer::span::Span;
use crate::parser::ast::ExprId;

/// The callable selected by checking, independent of emitter scope or type inference.
#[derive(Clone, Debug, PartialEq)]
pub struct Dispatch {
    pub receiver: String,
    pub method: String,
    pub trait_name: Option<String>,
    pub callable: Option<crate::hir::CallableId>,
    pub span: Span,
    pub overload: Option<usize>,
    pub stdlib: bool,
    /// A direct method supplies its member receiver as argument zero.
    pub receiver_argument: bool,
    pub(crate) lift: Lift,
}

/// Promise adoption is a property of the checked call, not the spelling of a callback.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Lift {
    pub input: bool,
    pub callback: bool,
}

impl Lift {
    pub fn supports(module: &str, name: &str) -> bool {
        matches!(
            (module, name),
            ("Result" | "Option", "map" | "flatMap" | "orElse") | ("Result", "mapErr")
        )
    }

    pub fn receiver(ty: &Type, name: &str) -> Option<&'static str> {
        let ty = match ty {
            Type::Promise(inner) => inner.as_ref(),
            _ => ty,
        };
        let module = if ty.is_result() {
            "Result"
        } else if ty.is_option() {
            "Option"
        } else {
            return None;
        };
        Self::supports(module, name).then_some(module)
    }

    pub fn argument(&mut self, slot: usize, mut ty: Type) -> Type {
        match (slot, &mut ty) {
            (0, Type::Promise(inner)) => {
                self.input = true;
                return inner.awaited_type();
            }
            (1, Type::Function { return_type, .. })
                if matches!(return_type.resolved(), Type::Promise(_)) =>
            {
                self.callback = true;
                *return_type = std::sync::Arc::new(return_type.awaited_type());
            }
            _ => {}
        }
        ty
    }
}

impl Checker {
    fn option_payload_is_adopted(&self, ty: &Type, depth: usize) -> bool {
        if depth >= 64 {
            return true;
        }
        let ty = ty.resolved();
        if let Some(concrete) = self.resolve_named_to_concrete(&ty) {
            return self.option_payload_is_adopted(&concrete, depth + 1);
        }
        match ty {
            Type::Promise(_) => true,
            Type::TsUnion(parts) => parts
                .iter()
                .any(|part| self.option_payload_is_adopted(part, depth + 1)),
            Type::Opaque { base, .. } => self.option_payload_is_adopted(&base, depth + 1),
            _ => false,
        }
    }

    pub(super) fn check_async_option_payload(&mut self, ty: &Type, span: Span) -> bool {
        if ty
            .option_inner()
            .is_some_and(|payload| self.option_payload_is_adopted(payload, 0))
        {
            self.emit_error_with_help(
                format!("async `{ty}` cannot preserve a promise as a present Option payload"),
                span,
                super::ErrorCode::TypeMismatch,
                "Promise adoption would erase the payload's promise identity",
                "await the payload before constructing Some, or wrap the promise in a record or tagged enum; synchronous Option and Result payloads may still store promises",
            );
            return false;
        }
        true
    }

    pub(super) fn lifted_result(&mut self, id: ExprId, lift: Lift, result: Type) -> Type {
        if lift.input || lift.callback {
            let dispatch = self
                .expr_types
                .resolution_mut()
                .dispatch
                .get_mut(&id)
                .expect("checked intrinsic");
            dispatch.lift = lift;
            return result.async_return_type();
        }
        result
    }
}

impl Checker {
    pub(super) fn record_dispatch(
        &mut self,
        id: ExprId,
        receiver: &str,
        method: &str,
        span: Span,
        stdlib: bool,
        trait_name: Option<String>,
    ) {
        if stdlib
            && receiver == "Promise"
            && method == "await"
            && self.ctx.callback == Some(super::CallbackKind::Shorthand)
        {
            self.emit_error_with_help(
                "`await` cannot be used inside a synchronous shorthand callback",
                span,
                super::ErrorCode::TypeMismatch,
                "this callback cannot suspend",
                "await the value before the callback or use an explicit async callback with an API that accepts one",
            );
        }
        let resolution = self.expr_types.resolution_mut();
        let callable = resolution.method(receiver, method);
        let overload = self
            .for_block_overloads
            .get(method)
            .and_then(|entries| entries.iter().position(|(name, _)| name == receiver));
        resolution.dispatch.insert(
            id,
            Dispatch {
                receiver: receiver.to_string(),
                method: method.to_string(),
                trait_name,
                callable,
                span,
                overload,
                stdlib,
                receiver_argument: false,
                lift: Lift::default(),
            },
        );
    }

    pub(super) fn record_overload_dispatch(
        &mut self,
        id: ExprId,
        name: &str,
        receiver: &Type,
        span: Span,
    ) {
        self.record_dispatch(id, &receiver_name(receiver), name, span, false, None);
    }
}

pub(super) fn receiver_name(receiver: &Type) -> std::borrow::Cow<'_, str> {
    match receiver.without_readonly() {
        Type::Named(name)
        | Type::Applied { name, .. }
        | Type::Foreign { name, .. }
        | Type::Union { name, .. } => name.as_str().into(),
        Type::Array(_) => "Array".into(),
        _ => receiver.to_string().into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dispatches(source: &str) -> Vec<Dispatch> {
        let program = crate::parser::Parser::new(source)
            .parse_program()
            .expect("parse");
        let (diagnostics, mut facts, _, _) = Checker::new().check_full(&program);
        assert!(
            !diagnostics
                .iter()
                .any(|d| d.severity == crate::diagnostic::Severity::Error),
            "{diagnostics:?}"
        );
        facts.resolution_mut().dispatch.values().cloned().collect()
    }

    #[test]
    fn distinct_overloads_keep_the_selected_receiver() {
        let facts = dispatches(
            r#"
struct First { id: number }
struct Second { id: number }
impl First { fn getId(self): number { self.id } }
impl Second { fn getId(self): number { self.id } }
const a = First { id: 1 } |> getId
const b = Second.getId(Second { id: 2 })
"#,
        );
        let first = facts
            .iter()
            .find(|d| d.method == "getId" && d.receiver == "First")
            .expect("first overload");
        let second = facts
            .iter()
            .find(|d| d.method == "getId" && d.receiver == "Second")
            .expect("second overload");
        assert_ne!(first.receiver, second.receiver);
        assert_ne!(first.callable, second.callable);
    }

    #[test]
    fn bare_pipe_uses_array_declaration_not_instantiated_display_name() {
        let facts = dispatches(
            "impl Array<number> { fn marker(self): number { 1 } }\nconst x = [1] |> marker",
        );
        assert!(
            facts
                .iter()
                .any(|d| d.receiver == "Array" && d.method == "marker" && d.overload == Some(0))
        );
    }

    #[test]
    fn local_function_shadows_for_block_dispatch() {
        let facts = dispatches(
            r#"
struct First { id: number }
impl First { fn getId(self): number { self.id } }
fn run(getId: (First) -> number): number {
    const row = First { id: 1 }
    const direct = getId(row)
    direct + (row |> getId)
}
"#,
        );
        assert!(!facts.iter().any(|d| d.method == "getId"));
    }
}
