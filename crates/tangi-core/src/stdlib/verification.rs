use super::{StdlibFn, Type, array_of, fun, stdlib_fn};

// A check is explicit, synchronous and always runs, including in production builds.
macro_rules! contract {
    ($kind:literal) => {
        concat!(
            "(($ok: boolean, $label: string): void => { if ($ok !== true) throw new Error('Contract.",
            $kind,
            ": ' + $label); })($0, $1)"
        )
    };
}

#[rustfmt::skip]
pub fn register(fns: &mut Vec<StdlibFn>) {
    fns.extend([
        stdlib_fn!("Contract", "requires", [Type::Bool, Type::String], Type::Unit, contract!("requires")),
        stdlib_fn!("Contract", "ensures", [Type::Bool, Type::String], Type::Unit, contract!("ensures")),
        stdlib_fn!("Contract", "invariant", [Type::Bool, Type::String], Type::Unit, contract!("invariant")),
        stdlib_fn!("Property", "integers", [Type::Number, Type::Number, fun(vec![Type::Number], Type::Bool)], Type::Unit,
            concat!(include_str!("property.ts.inc"), "<number>($0, $1, $2, true)")),
        stdlib_fn!("Property", "arrays", [Type::Number, Type::Number, fun(vec![array_of(Type::Number)], Type::Bool)], Type::Unit,
            concat!(include_str!("property.ts.inc"), "<number[]>($0, $1, $2, false)")),
    ]);
}
