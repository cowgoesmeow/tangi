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
    /// A direct struct method call supplies its member receiver as argument zero.
    pub receiver_argument: bool,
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
    match receiver {
        Type::Named(name) | Type::Applied { name, .. } | Type::Foreign { name, .. } | Type::Union { name, .. } => {
            name.as_str().into()
        }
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
