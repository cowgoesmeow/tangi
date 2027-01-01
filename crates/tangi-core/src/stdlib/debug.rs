use super::{StdlibFn, stdlib_fn, tv};
use crate::checker::Type;

pub fn register(fns: &mut Vec<StdlibFn>) {
    let secret = Type::Applied {
        name: crate::type_layout::TYPE_SECRET.into(),
        args: vec![tv(0)].into(),
    };
    fns.push(stdlib_fn!(
        "Secret",
        "wrap",
        [tv(0)],
        secret.clone(),
        r#"(<T,>(input: T): { reveal(): T; toJSON(): string; toString(): string } => new class {
        #value = input;
        reveal() { return this.#value; }
        toJSON() { return "[REDACTED]"; }
        toString() { return "[REDACTED]"; }
        [globalThis.Symbol.for("nodejs.util.inspect.custom")]() { return "[REDACTED]"; }
        [globalThis.Symbol.for("Bun.inspect.custom")]() { return "[REDACTED]"; }
    }())($0)"#
    ));
    fns.push(stdlib_fn!(
        "Secret",
        "reveal",
        [secret],
        tv(0),
        "($0).reveal()"
    ));
    fns.push(stdlib_fn!("Debug", "inspect", [tv(0)], tv(0), "((value) => { globalThis.console.debug(\"Debug.inspect\", \"[REDACTED]\"); return value; })($0)"));
}
