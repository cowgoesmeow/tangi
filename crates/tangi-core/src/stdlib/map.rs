use super::{StdlibFn, Type, array_of, fun, map_of, option_of, stdlib_fn, tv};

#[rustfmt::skip]
pub fn register(fns: &mut Vec<StdlibFn>) {
    let t = tv(0);
    let u = tv(1);

    fns.extend([
        stdlib_fn!("Map", "eq", [map_of(t.clone(), u.clone()), map_of(t.clone(), u.clone())], Type::Bool, "__tangiEq($0, $1)"),
        stdlib_fn!("Map", "empty", [], map_of(t.clone(), u.clone()), "new Map()"),
        stdlib_fn!("Map", "fromArray", [array_of(Type::Tuple(vec![t.clone(), u.clone()]))], map_of(t.clone(), u.clone()), "new Map($0)"),
        stdlib_fn!("Map", "get", [map_of(t.clone(), u.clone()), t.clone()], option_of(u.clone()), "$0.get($1)"),
        stdlib_fn!("Map", "set", [map_of(t.clone(), u.clone()), t.clone(), u.clone()], map_of(t.clone(), u.clone()), "$0.set($1, $2)"),
        stdlib_fn!("Map", "with", [map_of(t.clone(), u.clone()), t.clone(), u.clone()], map_of(t.clone(), u.clone()), "new Map($0).set($1, $2)"),
        stdlib_fn!("Map", "without", [map_of(t.clone(), u.clone()), t.clone()], map_of(t.clone(), u.clone()), "(() => { const $map = new Map($0); $map.delete($1); return $map; })()"),
        stdlib_fn!("Map", "delete", [map_of(t.clone(), u.clone()), t.clone()], Type::Bool, "$0.delete($1)"),
        stdlib_fn!("Map", "clear", [map_of(t.clone(), u.clone())], Type::Unit, "$0.clear()"),
        stdlib_fn!("Map", "getOrInsert", [map_of(t.clone(), u.clone()), t.clone(), u.clone()], u.clone(), "$0.getOrInsert($1, $2)"),
        stdlib_fn!("Map", "getOrInsertComputed", [map_of(t.clone(), u.clone()), t.clone(), fun(vec![t.clone()], u.clone())], u.clone(), "$0.getOrInsertComputed($1, $2)"),
        stdlib_fn!("Map", "has", [map_of(t.clone(), u.clone()), t.clone()], Type::Bool, "$0.has($1)"),
        stdlib_fn!("Map", "keys", [map_of(t.clone(), u.clone())], array_of(t.clone()), "[...$0.keys()]"),
        stdlib_fn!("Map", "values", [map_of(t.clone(), u.clone())], array_of(u.clone()), "[...$0.values()]"),
        stdlib_fn!("Map", "entries", [map_of(t.clone(), u.clone())], array_of(Type::Tuple(vec![t.clone(), u.clone()])), "[...$0.entries()]"),
        stdlib_fn!("Map", "size", [map_of(t.clone(), u.clone())], Type::Number, "$0.size"),
        stdlib_fn!("Map", "isEmpty", [map_of(t.clone(), u.clone())], Type::Bool, "$0.size === 0"),
        stdlib_fn!("Map", "merge", [map_of(t.clone(), u.clone()), map_of(t.clone(), u.clone())], map_of(t.clone(), u.clone()), "new Map([...$0, ...$1])"),
        stdlib_fn!("Map", "mapValues", [map_of(t.clone(), u.clone()), fun(vec![u.clone(), t.clone()], tv(2))], map_of(t.clone(), tv(2)), "(<K, V, U>($map: ReadonlyMap<K, V>, $callback: (value: V, key: K) => U): Map<K, U> => { const $result = new Map<K, U>(); for (const [$key, $value] of [...$map]) $result.set($key, $callback($value, $key)); return $result; })($0, $1)"),
        stdlib_fn!("Map", "filter", [map_of(t.clone(), u.clone()), fun(vec![u.clone(), t.clone()], Type::Bool)], map_of(t.clone(), u.clone()), "(<K, V>($map: ReadonlyMap<K, V>, $callback: (value: V, key: K) => boolean): Map<K, V> => { const $result = new Map<K, V>(); for (const [$key, $value] of [...$map]) { if ($callback($value, $key)) $result.set($key, $value); } return $result; })($0, $1)"),
    ]);
}
