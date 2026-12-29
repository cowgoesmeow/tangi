use super::{StdlibFn, Type, array_of, fun, stdlib_fn};

// A check is explicit, synchronous and always runs, including in production builds.
macro_rules! contract {
    ($kind:literal) => {
        concat!(
            "(($ok: boolean, $label: string): void => { if ($ok !== true) throw new $tangiContractError('Contract.",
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
            "$tangiProperty<number>($0, $1, $2, true)"),
        stdlib_fn!("Property", "arrays", [Type::Number, Type::Number, fun(vec![array_of(Type::Number)], Type::Bool)], Type::Unit,
            "$tangiProperty<number[]>($0, $1, $2, false)"),
        stdlib_fn!("Model", "explore", [Type::Number, Type::Number, Type::Number, fun(vec![Type::Number, Type::Number], Type::Number), fun(vec![Type::Number], Type::Bool)], Type::Number,
            "$tangiModel($0, $1, $2, $3, $4, null)"),
        stdlib_fn!("Model", "replay", [Type::Number, Type::Number, Type::Number, fun(vec![Type::Number, Type::Number], Type::Number), fun(vec![Type::Number], Type::Bool), array_of(Type::Number)], Type::Number,
            "$tangiModel($0, $1, $2, $3, $4, $5)"),
    ]);
}
