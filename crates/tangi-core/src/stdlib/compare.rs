use super::{StdlibFn, Type, fun, stdlib_fn, tv};

#[rustfmt::skip]
pub fn register(fns: &mut Vec<StdlibFn>) {
    let t = tv(0);
    let key = Type::TsUnion(vec![Type::Number, Type::String]);
    let comparator = fun(vec![t.clone(), t.clone()], Type::Number);
    fns.extend([
        stdlib_fn!("Compare", "asc", [fun(vec![t.clone()], key.clone())], comparator.clone(), "(<$T extends unknown>($key: ($item: $T) => number | string): (($a: $T, $b: $T) => number) => ($a, $b) => { const $left = $key($a); const $right = $key($b); return $left < $right ? -1 : $left > $right ? 1 : 0; })($0)"),
        stdlib_fn!("Compare", "desc", [fun(vec![t], key)], comparator, "(<$T extends unknown>($key: ($item: $T) => number | string): (($a: $T, $b: $T) => number) => ($a, $b) => { const $left = $key($a); const $right = $key($b); return $left < $right ? 1 : $left > $right ? -1 : 0; })($0)"),
    ]);
}
