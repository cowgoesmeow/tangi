use super::{StdlibFn, Type, array_of, record_of, stdlib_fn, tv};

#[rustfmt::skip]
pub fn register(fns: &mut Vec<StdlibFn>) {
    let value = tv(0);
    let key = Type::TsUnion(vec![Type::String, Type::Number, Type::Named("symbol".into())]);
    fns.extend([
        stdlib_fn!("StandardSchema", "validate", [Type::Unknown, Type::Unknown],
            super::standard_validation(tv(0)), concat!(include_str!("standard_schema.ts.inc"), "($0, $1)")),
        stdlib_fn!("Array", "isArray", [Type::Unknown], Type::Bool, "globalThis.Array.isArray($0)"),
        stdlib_fn!("Object", "hasOwn", [Type::Unknown, key.clone()], Type::Bool, "globalThis.Object.hasOwn($0 as object, $1)"),
        stdlib_fn!("Object", "entries", [record_of(Type::String, value.clone())], array_of(Type::Tuple(vec![Type::String, value.clone()])), "globalThis.Object.entries($0)"),
        stdlib_fn!("Object", "fromEntries", [array_of(Type::Tuple(vec![Type::String, value.clone()]))], record_of(Type::String, value), "globalThis.Object.fromEntries($0)"),
        stdlib_fn!("Reflect", "ownKeys", [Type::Unknown], array_of(Type::TsUnion(vec![Type::String, Type::Named("symbol".into())])), "globalThis.Reflect.ownKeys($0 as object)"),
        stdlib_fn!("Reflect", "get", [Type::Unknown, key], Type::Unknown, "globalThis.Reflect.get($0 as object, $1)"),
        stdlib_fn!("Object", "isPlainObject", [Type::Unknown], Type::Bool, "(($value: unknown): boolean => { if ($value === null || typeof $value !== 'object') return false; const $prototype = globalThis.Object.getPrototypeOf($value); return $prototype === null || $prototype === globalThis.Object.prototype; })($0)"),
    ]);
}
