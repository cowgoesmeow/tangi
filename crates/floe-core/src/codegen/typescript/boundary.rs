use crate::interop::TsType;
use crate::parser::ast::{ExprKind, TypedExpr, TypedTypeExpr};
use crate::pretty::{self, Document};

use super::generator::TypeScriptGenerator;

fn parameter_tuple(params: &[crate::interop::FunctionParam], floe: bool, arity: usize) -> String {
    use super::abi::parameter_ty;

    // The local adapter consumes exactly the supplied slots. A variadic
    // array would make every indexed read possibly undefined under strict TS.
    // Keep the foreign function variadic, including its optional prefix.
    let fixed_rest = floe
        && params
            .last()
            .is_some_and(|p| matches!(p.ty, TsType::Rest(_)));
    format!(
        "[{}]",
        params
            .iter()
            .map(|p| if let TsType::Rest(element) = &p.ty {
                if fixed_rest {
                    let item = parameter_ty(element, floe);
                    vec![item.as_str(); arity + 1 - params.len()].join(", ")
                } else {
                    format!("...{}", parameter_ty(&p.ty, floe))
                }
            } else if fixed_rest && p.optional {
                format!("({}) | undefined", parameter_ty(&p.ty, floe))
            } else {
                format!(
                    "({}){}",
                    parameter_ty(&p.ty, floe),
                    if p.optional { "?" } else { "" }
                )
            })
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn abi_return(return_type: &TsType) -> String {
    use super::abi::convert;
    if let TsType::Generic { name, args } = return_type
        && name == "Promise"
        && args.len() == 1
    {
        let value = convert(&args[0], "$value", false);
        return format!("return fn(...wire).then($value => {value});");
    }
    let result = convert(return_type, "result", false);
    format!("const result = fn(...wire); return {result};")
}

impl TypeScriptGenerator<'_> {
    pub(super) fn emit_inference_input(&mut self, expr: &TypedExpr) -> Document {
        use super::generator::CaptureContext;
        let previous = std::mem::replace(&mut self.capture_context, CaptureContext::ConstArgument);
        let doc = self.emit_expr(expr);
        self.capture_context = previous;
        doc
    }

    pub(super) fn inference_ref(reference: Document, boundary: Option<bool>) -> Document {
        let promise = boundary == Some(true);
        let async_keyword = if promise { "async " } else { "" };
        let await_keyword = if promise { "await " } else { "" };
        let invoke = "(fn as ((...args: A) => R) & F)(...args)";
        let body = if boundary.is_some() {
            format!(
                "try {{ return {{ ok: true as const, value: {await_keyword}({invoke}) }}; }} catch (error) {{ return {{ ok: false as const, error: error instanceof Error ? error : new Error(\"Foreign call failed\", {{ cause: error }}) }}; }}"
            )
        } else {
            format!("return {invoke};")
        };
        pretty::concat([
            pretty::str(format!(
                "((<F extends (...args: never[]) => unknown>(fn: F) => {async_keyword}<const A extends unknown[], R>(_infer: (receiver: ThisParameterType<F> & {{ call: F }}, ...args: A) => R, ...args: A) => {{ {body} }})("
            )),
            reference,
            pretty::str("))"),
        ])
    }

    pub(super) fn emit_abi_ref<'input>(
        &mut self,
        callee: &TypedExpr,
        type_args: &[TypedTypeExpr],
        arity: usize,
        source_type: &impl Fn(usize) -> Option<&'input crate::checker::Type>,
    ) -> Option<Document> {
        use super::abi::{convert_with_source, ty};
        let signature = match &callee.kind {
            ExprKind::Member { object, field } => {
                let TsType::Object(fields) = self.ctx.resolution.foreign_types.get(&object.id)?
                else {
                    return None;
                };
                &fields.iter().find(|f| f.name == *field)?.ty
            }
            _ => self.ctx.resolution.foreign_types.get(&callee.id)?,
        };
        let TsType::Function {
            params,
            return_type,
        } = signature
        else {
            return None;
        };
        use super::abi::needs_conversion;
        // Do not materialize trailing, unsupplied formals. Their types may
        // include names private to the dependency, and omission needs no work.
        let params = &params[..arity.min(params.len())];
        let changed = params
            .iter()
            .any(|p| (p.optional && !matches!(p.ty, TsType::Rest(_))) || needs_conversion(&p.ty))
            || needs_conversion(return_type)
            || matches!(return_type.as_ref(), TsType::Generic { name, args } if name == "Promise" && args.first().is_some_and(needs_conversion));
        if !changed {
            return None;
        }
        let tuple = |floe| parameter_tuple(params, floe, arity);
        let wire = params
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let source = |slot| source_type(slot).map(|ty| (self.ctx, ty));
                if let TsType::Rest(element) = &p.ty {
                    // Each supplied argument has its own Option/Settable contract.
                    return (i..arity).map(|slot| {
                        convert_with_source(element, &format!("args[{slot}]"), true, source(slot))
                    }).collect::<Vec<_>>().join(", ");

                }
                let source = source(i);
                let value = format!("args[{i}]");
                if p.optional {
                    let nullable = matches!(&p.ty, TsType::Union(parts) if parts.contains(&TsType::Null))
                        || matches!(p.ty, TsType::Null);
                    let nullable = nullable && !source.is_some_and(|(_, ty)| ty.resolved().is_option());
                    let absent = if nullable { "=== undefined" } else { "== null" };
                    let converted = convert_with_source(&p.ty, &value, true, source);
                    let present = if nullable {
                        format!("({value} === null ? null : {converted})")
                    } else {
                        converted
                    };
                    format!("({value} {absent} ? undefined : {present})")
                } else {
                    convert_with_source(&p.ty, &value, true, source)
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        let minimum = params
            .iter()
            .rposition(|p| !p.optional && !matches!(p.ty, TsType::Rest(_)))
            .map_or(0, |i| i + 1);
        let body = abi_return(return_type);
        let trim = if params.iter().any(|p| matches!(p.ty, TsType::Rest(_))) {
            String::new()
        } else {
            format!(
                "while (wire.length > {minimum} && wire[wire.length - 1] === undefined) wire.pop();"
            )
        };
        let wire_type = tuple(false);
        let prefix = format!(
            "((fn: (...args: {wire_type}) => {}) => (...args: {}) => {{ const wire: {wire_type} = [{wire}]; {trim} {body} }})(",
            ty(return_type, false),
            tuple(true),
        );
        let raw = self.emit_bound_callee(callee, type_args);
        Some(pretty::concat([pretty::str(prefix), raw, pretty::str(")")]))
    }

    fn emit_bound_callee(&mut self, callee: &TypedExpr, type_args: &[TypedTypeExpr]) -> Document {
        if let ExprKind::Member { object, field } = &callee.kind {
            pretty::concat([
                pretty::str(
                    "(<K extends PropertyKey, O extends Record<K, (...args: never[]) => unknown>>(o: O, key: K) => o[key].bind(o) as O[K])(",
                ),
                self.emit_expr(object),
                pretty::str(format!(", {field:?})")),
                self.emit_type_args(type_args),
            ])
        } else {
            pretty::concat([self.emit_expr(callee), self.emit_type_args(type_args)])
        }
    }

    /// Capture the reference before evaluating the arguments, then catch only
    /// invocation (and, for promise boundaries, settlement). All source
    /// expressions remain outside the generated catch and its lexical scope.
    pub(super) fn emit_boundary_ref<'input>(
        &mut self,
        callee: &TypedExpr,
        type_args: &[TypedTypeExpr],
        promise: bool,
        arity: usize,
        source_type: &impl Fn(usize) -> Option<&'input crate::checker::Type>,
    ) -> Document {
        let mut docs = Vec::new();
        // Keep F itself until arguments are available. The inference witness
        // invokes it as a member of its declared receiver type, so explicit
        // `this`, generic methods and overloads all retain their contracts.
        // Execute the captured function instead of the witness: its receiver
        // is already bound, and neither getters nor arguments may run again.
        if let Some(adapted) = self.emit_abi_ref(callee, type_args, arity, source_type) {
            docs.push(adapted);
        } else if let ExprKind::Member { object, field } = &callee.kind {
            docs.push(pretty::str("(<K extends PropertyKey, O extends Record<K, (...args: never[]) => unknown>>(receiver: O, key: K) => receiver[key].bind(receiver) as O[K])("));
            docs.push(self.emit_expr(object));
            docs.push(pretty::str(format!(", {field:?})")));
            docs.push(self.emit_type_args(type_args));
        } else if let ExprKind::Index { object, index } = &callee.kind {
            docs.push(pretty::str("(<K extends PropertyKey, O extends Record<K, (...args: never[]) => unknown>>(receiver: O, key: K) => receiver[key].bind(receiver) as O[K])("));
            docs.push(self.emit_expr(object));
            docs.push(pretty::str(", "));
            docs.push(self.emit_expr(index));
            docs.push(pretty::str(")"));
            docs.push(self.emit_type_args(type_args));
        } else {
            docs.push(self.emit_expr(callee));
            docs.push(self.emit_type_args(type_args));
        }
        Self::inference_ref(pretty::concat(docs), Some(promise))
    }
}
