use crate::parser::ast::{Arg, ExprKind};

/// Render a handler call site's arg list for a `__chain_call_` probe.
/// Literal values (numbers, strings, booleans) pass through so tsrs
/// narrows via literal-based overload resolution (hono's `c.json(body,
/// 201)` → `JSONRespondReturn<T, 201>`). Non-literal expressions
/// render as `null! as any` — their value doesn't affect overload
/// selection for the hono/db patterns we care about, and threading
/// concrete expressions through would drag the caller's whole type
/// graph into the probe.
pub(crate) fn render_call_args(args: &[Arg]) -> Vec<String> {
    args.iter().map(render_call_arg).collect()
}

fn render_call_arg(arg: &Arg) -> String {
    let expr = match arg {
        Arg::Positional(e) | Arg::Named { value: e, .. } => e,
    };
    match &expr.kind {
        ExprKind::Number(n) => n.clone(),
        ExprKind::String(s) => {
            let escaped = s.replace('\\', "\\\\").replace('"', "\\\"");
            format!("\"{escaped}\"")
        }
        ExprKind::Bool(b) => b.to_string(),
        _ => "null! as any".to_string(),
    }
}

/// Identifier-safe fingerprint for a rendered arg tuple — suffixes a
/// `__chain_call_` probe so distinct literal tuples produce distinct
/// probes (and distinct narrow return types from tsrs). Deterministic
/// within a single `floe` invocation, which is all the probe-gen and
/// checker-lookup paths need to agree on.
pub(crate) fn chain_call_fingerprint(rendered: &[String]) -> String {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    rendered.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}
