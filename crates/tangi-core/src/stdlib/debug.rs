use super::{StdlibFn, stdlib_fn, tv};

pub fn register(fns: &mut Vec<StdlibFn>) {
    fns.push(stdlib_fn!("Debug", "inspect", [tv(0)], tv(0), "((value) => { globalThis.console.debug(\"Debug.inspect\", \"[REDACTED]\"); return value; })($0)"));
}
